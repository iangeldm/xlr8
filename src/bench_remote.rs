//! `xlr8 --bench remote` (SPEC 29): a client on a thread that behaves like
//! the PWA, and the report. The phases run in `app/bench_remote_ui.rs`.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde::Serialize;

use crate::remote::auth::auth_text;
use crate::remote::devices::{Device, DeviceBook, Permission};
use crate::remote::ws;

/// The signed host of the bench: there is no tailnet.
pub const HOST: &str = "bench";
/// Keys typed to measure the echo.
pub const ECHO_KEYS: usize = 500;
const DEVICE_ID: &str = "d_bench";

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Dump {
    pub mb_per_s: f64,
    pub frame_p99_ms: f64,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Sample {
    pub threads: u32,
    pub rss_bytes: u64,
    pub redraws: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RemoteBenchReport {
    /// Before Remote starts.
    pub off: Sample,
    /// On, nobody connected, after 10 s.
    pub on_idle: Sample,
    /// A client watching a quiet terminal, after 10 s.
    pub watching_idle: Sample,
    pub dump_without_client: Dump,
    pub dump_fast_client: Dump,
    pub dump_blocked_client: Dump,
    pub echo_ms_p99: f64,
    /// 10 s after stopping.
    pub stopped: Sample,
}

/// What the bench tells its client.
pub enum Command {
    Open(u64),
    /// Stop reading from the socket, or start again.
    Block(bool),
    Echo(u64),
}

/// The client's side of the bench.
pub struct Client {
    commands: Sender<Command>,
    connected: Arc<AtomicBool>,
    echo: Arc<Mutex<Option<Vec<Duration>>>>,
    received: Arc<AtomicU64>,
}

impl Client {
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// The echo latencies, once all keys went round.
    pub fn take_echo(&self) -> Option<Vec<Duration>> {
        self.echo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }
}

/// A device list holding one device with a fresh key.
/// The key comes as PKCS#8, to sign from more than one connection.
pub fn paired_book() -> Option<(DeviceBook, Vec<u8>)> {
    let rng = SystemRandom::new();
    let alg = &ECDSA_P256_SHA256_FIXED_SIGNING;
    let document = EcdsaKeyPair::generate_pkcs8(alg, &rng).ok()?;
    let key = EcdsaKeyPair::from_pkcs8(alg, document.as_ref(), &rng).ok()?;
    let book = DeviceBook::in_memory();
    let public_key = STANDARD.encode(key.public_key().as_ref());
    book.update(|s| {
        s.add(Device {
            id: DEVICE_ID.to_owned(),
            name: "bench".to_owned(),
            public_key,
            permission: Permission::Full,
            created_unix: 0,
            last_seen_unix: None,
            lock: None,
        })
    })
    .ok()?;
    Some((book, document.as_ref().to_vec()))
}

/// Connects to the local server on its own thread.
pub fn connect(port: u16, origin: String, pkcs8: &[u8]) -> io::Result<Client> {
    let key = EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        pkcs8,
        &SystemRandom::new(),
    )
    .map_err(|_| io::Error::other("bad key"))?;
    let (commands, inbox) = channel();
    let connected = Arc::new(AtomicBool::new(false));
    let echo = Arc::new(Mutex::new(None));
    let received = Arc::new(AtomicU64::new(0));
    let client = Client {
        commands,
        connected: Arc::clone(&connected),
        echo: Arc::clone(&echo),
        received: Arc::clone(&received),
    };
    thread::Builder::new()
        .name("bench-client".into())
        .spawn(move || {
            let run = Run {
                connected,
                echo,
                received,
            };
            if let Err(err) = run.run(port, &origin, &key, &inbox) {
                log::info!("bench remote: client ended: {err}");
            }
        })?;
    Ok(client)
}

struct Run {
    connected: Arc<AtomicBool>,
    echo: Arc<Mutex<Option<Vec<Duration>>>>,
    received: Arc<AtomicU64>,
}

/// Server frames are unmasked: `(opcode, payload)`.
struct Frames {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Frames {
    /// The next frame, `None` if none arrives within the read timeout.
    fn next(&mut self) -> io::Result<Option<(u8, Vec<u8>)>> {
        let mut chunk = [0u8; 64 * 1024];
        loop {
            if self.buf.len() >= 2 {
                let (len, header) = match self.buf[1] {
                    126 if self.buf.len() >= 4 => (
                        usize::from(u16::from_be_bytes([self.buf[2], self.buf[3]])),
                        4,
                    ),
                    127 if self.buf.len() >= 10 => {
                        let mut len = [0u8; 8];
                        len.copy_from_slice(&self.buf[2..10]);
                        (u64::from_be_bytes(len) as usize, 10)
                    }
                    126 | 127 => (usize::MAX / 2, 10),
                    n => (usize::from(n), 2),
                };
                if self.buf.len() >= header + len {
                    let frame: Vec<u8> = self.buf.drain(..header + len).collect();
                    return Ok(Some((frame[0] & 0x0f, frame[header..].to_vec())));
                }
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None);
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        // A client frame: masked, here with a zero mask.
        let mut frame = ws::encode_frame(opcode, payload);
        let header = frame.len() - payload.len();
        frame[1] |= 0x80;
        frame.splice(header..header, [0u8; 4]);
        self.stream.write_all(&frame)
    }

    fn json(&mut self) -> io::Result<serde_json::Value> {
        loop {
            if let Some((ws::OP_TEXT, payload)) = self.next()? {
                return serde_json::from_slice(&payload).map_err(io::Error::other);
            }
        }
    }
}

impl Run {
    fn run(
        &self,
        port: u16,
        origin: &str,
        key: &EcdsaKeyPair,
        inbox: &Receiver<Command>,
    ) -> io::Result<()> {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        stream.set_read_timeout(Some(Duration::from_millis(20)))?;
        stream.set_nodelay(true)?;
        write!(
            stream,
            "GET / HTTP/1.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Origin: {origin}\r\n\r\n"
        )?;
        let mut frames = Frames {
            stream,
            buf: Vec::new(),
        };
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(end) = frames.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                frames.buf.drain(..end + 4);
                break;
            }
            match frames.stream.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => frames.buf.extend_from_slice(&chunk[..n]),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) if err.kind() == io::ErrorKind::TimedOut => {}
                Err(err) => return Err(err),
            }
        }
        let challenge = frames.json()?;
        let nonce = challenge["nonce"].as_str().unwrap_or_default();
        let signature = key
            .sign(
                &SystemRandom::new(),
                auth_text(HOST, nonce, DEVICE_ID).as_bytes(),
            )
            .map_err(|_| io::Error::other("cannot sign"))?;
        let auth = serde_json::json!({
            "t": "auth",
            "protocol": 1,
            "device_id": DEVICE_ID,
            "signature": STANDARD.encode(signature.as_ref()),
        });
        frames.send(ws::OP_TEXT, auth.to_string().as_bytes())?;
        self.connected.store(true, Ordering::Release);

        let mut blocked = false;
        let mut seq = 0u64;
        let mut keys: Option<(u64, Vec<Duration>)> = None;
        loop {
            match inbox.try_recv() {
                Ok(Command::Open(tab)) => {
                    seq += 1;
                    let open = serde_json::json!({"t": "open", "seq": seq, "tab": tab});
                    frames.send(ws::OP_TEXT, open.to_string().as_bytes())?;
                }
                Ok(Command::Block(on)) => blocked = on,
                Ok(Command::Echo(tab)) => keys = Some((tab, Vec::with_capacity(ECHO_KEYS))),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
            if blocked {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            if let Some((tab, times)) = &mut keys {
                // Quiet first, so the next output is this key's echo.
                while frames.next()?.is_some() {}
                seq += 1;
                let key = if times.len() % 40 == 39 {
                    serde_json::json!({"key": "c", "ctrl": true})
                } else {
                    serde_json::json!({"key": "a"})
                };
                let message = serde_json::json!({"t": "key", "seq": seq, "tab": tab, "press": key});
                let sent = Instant::now();
                frames.send(ws::OP_TEXT, message.to_string().as_bytes())?;
                while sent.elapsed() < Duration::from_secs(1) {
                    if let Some((ws::OP_BINARY, _)) = frames.next()? {
                        break;
                    }
                }
                times.push(sent.elapsed());
                if times.len() == ECHO_KEYS {
                    let times = keys.take().map(|(_, t)| t);
                    *self.echo.lock().unwrap_or_else(PoisonError::into_inner) = times;
                }
                continue;
            }
            match frames.next()? {
                Some((ws::OP_PING, payload)) => frames.send(ws::OP_PONG, &payload)?,
                Some((_, payload)) => {
                    self.received
                        .fetch_add(payload.len() as u64, Ordering::Relaxed);
                }
                None => {}
            }
        }
    }
}
