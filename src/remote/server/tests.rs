//! The server against a real socket and a client that behaves like the PWA.

use std::io::Read;
use std::sync::mpsc::{Receiver, channel};

use super::*;
use crate::remote::auth::tests::TestKey;
use crate::remote::ws::tests::client_frame;

const ORIGIN: &str = "https://xlr8-terminal-website.vercel.app";
const HOST: &str = "pc.tail.ts.net:8443";
const WAIT: Duration = Duration::from_secs(5);

struct Harness {
    server: ServerHandle,
    book: DeviceBook,
    events: Receiver<ServerEvent>,
}

fn harness() -> Harness {
    let (tx, events) = channel();
    let tx = Mutex::new(tx);
    let book = DeviceBook::in_memory();
    let server = ServerHandle::start(
        ServerConfig {
            port: 0,
            host: HOST.to_owned(),
            origins: vec![ORIGIN.to_owned()],
            pc: "pc".to_owned(),
        },
        book.clone(),
        Arc::new(move |event| {
            let _ = lock(&tx).send(event);
        }),
    )
    .unwrap();
    Harness {
        server,
        book,
        events,
    }
}

/// Server frames are unmasked.
struct Client {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Client {
    fn open(port: u16, headers: &str) -> (Self, String) {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        let mut client = Self {
            stream,
            buf: Vec::new(),
        };
        let request = format!(
            "GET / HTTP/1.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             {headers}\r\n"
        );
        client.stream.write_all(request.as_bytes()).unwrap();
        let head = loop {
            if let Some(end) = client.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8(client.buf.drain(..end + 4).collect()).unwrap();
                break head;
            }
            assert!(client.fill(), "no HTTP answer");
        };
        (client, head)
    }

    /// Connected and challenged: `(client, nonce)`.
    fn challenged(port: u16) -> (Self, String) {
        let (mut client, head) = Self::open(port, &format!("Origin: {ORIGIN}\r\n"));
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        let challenge = client.json();
        assert_eq!(challenge["host"], HOST);
        let nonce = challenge["nonce"].as_str().unwrap().to_owned();
        (client, nonce)
    }

    fn fill(&mut self) -> bool {
        let mut chunk = [0u8; 4096];
        match self.stream.read(&mut chunk) {
            Ok(0) | Err(_) => false,
            Ok(n) => {
                self.buf.extend_from_slice(&chunk[..n]);
                true
            }
        }
    }

    fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        loop {
            if self.buf.len() >= 2 {
                let (len, header) = match self.buf[1] {
                    126 if self.buf.len() >= 4 => (
                        usize::from(u16::from_be_bytes([self.buf[2], self.buf[3]])),
                        4,
                    ),
                    126 | 127 => (usize::MAX / 2, 4),
                    n => (usize::from(n), 2),
                };
                if self.buf.len() >= header + len {
                    let frame: Vec<u8> = self.buf.drain(..header + len).collect();
                    return Some((frame[0] & 0x0f, frame[header..].to_vec()));
                }
            }
            if !self.fill() {
                return None;
            }
        }
    }

    /// The next text message; panics if the connection ends.
    fn json(&mut self) -> serde_json::Value {
        loop {
            let (opcode, payload) = self.frame().expect("connection ended");
            if opcode == ws::OP_TEXT {
                return serde_json::from_slice(&payload).unwrap();
            }
        }
    }

    fn closed(&mut self) -> bool {
        while self.frame().is_some() {}
        true
    }

    fn send(&mut self, text: &str) {
        self.stream
            .write_all(&client_frame(true, ws::OP_TEXT, text.as_bytes()))
            .unwrap();
    }

    fn auth(&mut self, key: &TestKey, host: &str, nonce: &str, id: &str) {
        let signature = key.sign(auth::auth_text(host, nonce, id).as_bytes());
        self.send(&format!(
            r#"{{"t":"auth","protocol":1,"device_id":"{id}","signature":"{signature}"}}"#
        ));
    }
}

fn enroll(book: &DeviceBook, id: &str, key: &TestKey, permission: Permission) {
    book.update(|s| {
        s.add(Device {
            id: id.to_owned(),
            name: id.to_owned(),
            public_key: key.public(),
            permission,
            created_unix: 0,
            last_seen_unix: None,
            lock: None,
        })
    })
    .unwrap();
}

fn connect(h: &Harness, key: &TestKey, id: &str) -> (Client, String) {
    let (mut client, nonce) = Client::challenged(h.server.port());
    client.auth(key, HOST, &nonce, id);
    let ready = client.json();
    assert_eq!(ready["t"], "ready", "{ready}");
    (client, nonce)
}

fn next_message(events: &Receiver<ServerEvent>) -> ClientMsg {
    loop {
        if let ServerEvent::Message { msg, .. } = events.recv_timeout(WAIT).unwrap() {
            return msg;
        }
    }
}

#[test]
fn a_missing_or_foreign_origin_and_funnel_get_403() {
    let h = harness();
    let funnel = format!("Origin: {ORIGIN}\r\nTailscale-Funnel-Request: ?1\r\n");
    for headers in ["", "Origin: https://evil.com\r\n", funnel.as_str()] {
        let (_, head) = Client::open(h.server.port(), headers);
        assert!(head.starts_with("HTTP/1.1 403"), "{headers}: {head}");
    }
}

#[test]
fn pairing_needs_the_code_and_the_approval() {
    let h = harness();
    let key = TestKey::device();
    let pair = |code: &str, key: &TestKey| {
        format!(
            r#"{{"t":"pair","protocol":1,"code":"{code}","name":"iPhone","public_key":"{}"}}"#,
            key.public()
        )
    };
    // Denied: nothing is stored, and the code is spent.
    let code = h.server.start_pairing().unwrap().code;
    let (mut client, _) = Client::challenged(h.server.port());
    client.send(&pair(&code, &key));
    loop {
        if let ServerEvent::PairRequest { reply, name, .. } = h.events.recv_timeout(WAIT).unwrap() {
            assert_eq!(name, "iPhone");
            reply.send(None).unwrap();
            break;
        }
    }
    assert_eq!(client.json()["ok"], false);
    assert!(h.book.read(|s| s.devices.is_empty()));
    let (mut client, _) = Client::challenged(h.server.port());
    client.send(&pair(&code, &key));
    assert_eq!(client.json()["ok"], false);

    // Approved.
    let code = h.server.start_pairing().unwrap().code;
    let (mut client, nonce) = Client::challenged(h.server.port());
    client.send(&pair(&code, &key));
    loop {
        if let ServerEvent::PairRequest { reply, .. } = h.events.recv_timeout(WAIT).unwrap() {
            reply.send(Some(Permission::Full)).unwrap();
            break;
        }
    }
    let result = client.json();
    assert_eq!(result["ok"], true, "{result}");
    let id = result["device_id"].as_str().unwrap().to_owned();
    client.auth(&key, HOST, &nonce, &id);
    assert_eq!(client.json()["t"], "ready");
}

#[test]
fn reused_nonce_other_host_and_revoked_device_are_refused() {
    let h = harness();
    let key = TestKey::device();
    enroll(&h.book, "d_1", &key, Permission::Full);
    let (first, nonce) = connect(&h, &key, "d_1");
    drop(first);
    for (host, nonce) in [(HOST, Some(nonce)), ("evil:8443", None)] {
        let (mut client, fresh) = Client::challenged(h.server.port());
        client.auth(&key, host, nonce.as_deref().unwrap_or(&fresh), "d_1");
        assert_eq!(client.json()["code"], "bad_signature");
        assert!(client.closed());
    }
    h.book.update(|s| s.remove("d_1"));
    let (mut client, nonce) = Client::challenged(h.server.port());
    client.auth(&key, HOST, &nonce, "d_1");
    assert_eq!(client.json()["code"], "revoked");
}

#[test]
fn a_second_device_replaces_the_first_and_revoking_cuts_it() {
    let h = harness();
    let (one, two) = (TestKey::device(), TestKey::device());
    enroll(&h.book, "d_1", &one, Permission::Full);
    enroll(&h.book, "d_2", &two, Permission::Full);
    let (mut first, _) = connect(&h, &one, "d_1");
    let (mut second, _) = connect(&h, &two, "d_2");
    assert_eq!(first.json()["reason"], "replaced");
    assert!(first.closed());

    let started = Instant::now();
    h.book.update(|s| s.remove("d_2"));
    h.server.devices_changed();
    assert_eq!(second.json()["reason"], "revoked");
    assert!(second.closed());
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn read_only_cannot_change_anything() {
    let h = harness();
    let key = TestKey::device();
    enroll(&h.book, "d_1", &key, Permission::ReadOnly);
    let (mut client, _) = connect(&h, &key, "d_1");
    for (seq, message) in [
        r#"{"t":"key","seq":1,"tab":1,"press":{"key":"a"}}"#,
        r#"{"t":"run","seq":2,"tab":1,"text":"ls"}"#,
        r#"{"t":"paste","seq":3,"tab":1,"text":"ls"}"#,
        r#"{"t":"new","seq":4,"group":null,"profile":"x"}"#,
        r#"{"t":"close","seq":5,"tab":1}"#,
        r#"{"t":"fit","seq":6,"tab":1,"cols":40,"rows":20}"#,
        r#"{"t":"history","seq":7,"tab":1,"query":""}"#,
        r#"{"t":"scroll","seq":8,"tab":1,"lines":1}"#,
        r#"{"t":"list","seq":9,"tab":1,"path":""}"#,
        r#"{"t":"read","seq":10,"tab":1,"path":"a","offset":0}"#,
        r#"{"t":"changes","seq":11,"tab":1}"#,
        r#"{"t":"diff","seq":12,"tab":1,"path":"a","staged":false,"commit":null}"#,
        r#"{"t":"log","seq":13,"tab":1}"#,
        r#"{"t":"commit","seq":14,"tab":1,"hash":"abcd"}"#,
        r#"{"t":"project","seq":15,"tab":1}"#,
        r#"{"t":"ports","seq":16}"#,
        r#"{"t":"share","seq":17,"port":3000}"#,
        r#"{"t":"unshare","seq":18,"port":3000}"#,
        r#"{"t":"kill","seq":19,"port":3000}"#,
    ]
    .iter()
    .enumerate()
    {
        client.send(message);
        let error = client.json();
        assert_eq!(error["code"], "read_only");
        assert_eq!(error["seq"], seq + 1);
    }
    // Only what it may send reaches the UI.
    client.send(r#"{"t":"open","seq":20,"tab":1}"#);
    assert_eq!(next_message(&h.events), ClientMsg::Open { seq: 20, tab: 1 });
}

#[test]
fn ten_failures_block_new_attempts_but_not_the_connected_one() {
    let h = harness();
    let key = TestKey::device();
    enroll(&h.book, "d_1", &key, Permission::Full);
    let (mut connected, _) = connect(&h, &key, "d_1");
    for _ in 0..10 {
        let (mut client, nonce) = Client::challenged(h.server.port());
        client.auth(&key, "evil", &nonce, "d_1");
        assert!(client.closed());
    }
    let (mut client, nonce) = Client::challenged(h.server.port());
    client.auth(&key, HOST, &nonce, "d_1");
    assert_eq!(client.json()["code"], "blocked");
    connected.send(r#"{"t":"leave","seq":1}"#);
    assert_eq!(next_message(&h.events), ClientMsg::Leave { seq: 1 });
}

#[test]
fn an_unknown_message_closes_and_silence_times_out() {
    let h = harness();
    let key = TestKey::device();
    enroll(&h.book, "d_1", &key, Permission::Full);
    let (mut client, _) = connect(&h, &key, "d_1");
    client.send(r#"{"t":"nope"}"#);
    assert!(client.closed());
    let (mut silent, _) = Client::challenged(h.server.port());
    let started = Instant::now();
    silent
        .stream
        .set_read_timeout(Some(AUTH_TIMEOUT * 2))
        .unwrap();
    assert!(silent.closed());
    assert!(started.elapsed() < AUTH_TIMEOUT * 2);
}

#[test]
fn stopping_closes_the_port() {
    let mut h = harness();
    let port = h.server.port();
    h.server.stop();
    // Other tests run at the same time: one may hold the port for a moment,
    // as its own or in a process it is starting.
    let deadline = Instant::now() + WAIT;
    while let Err(err) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        assert!(Instant::now() < deadline, "the port is still taken: {err}");
        thread::sleep(Duration::from_millis(20));
    }
}
