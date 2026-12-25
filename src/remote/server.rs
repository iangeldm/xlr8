//! The loopback listener and its connections (SPEC 29).
//!
//! `remote-accept` blocks in `accept()`. Each connection adds `remote-read`,
//! which does the handshake, the authentication and the permission checks,
//! and `remote-write`, which sends the outbox. Only one device is connected:
//! the next one replaces it. Nothing here runs on the UI thread.

use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::auth::{self, Expected, Pairing, RateLimiter};
use super::devices::{Device, DeviceBook, LockCredential, Permission, clean_name};
use super::protocol::{ClientMsg, MIN_PROTOCOL, PROTOCOL, ServerMsg};
use super::tap::{Next, Outbox};
use super::ws::{self, Message, Reader, WsError};
use crate::extensions::{ExtensionId, threads};

/// Time to finish the handshake and authenticate.
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
/// Time to answer the approval dialog or the lock prompt.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
const PING_EVERY: Duration = Duration::from_secs(20);
/// Silence that ends an authenticated connection.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// The same silence: a stalled socket is a dead one.
const WRITE_TIMEOUT: Duration = IDLE_TIMEOUT;
const MAX_UNAUTHENTICATED: usize = 4;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// 0 picks a free port (tests and the bench).
    pub port: u16,
    /// `name:port` of this PC in the tailnet, part of every signature.
    pub host: String,
    /// The only accepted `Origin` values.
    pub origins: Vec<String>,
    /// This PC's name, shown on the phone.
    pub pc: String,
}

/// What the UI thread hears.
pub enum ServerEvent {
    /// A right code: the user decides. Sending `None`, or dropping `reply`,
    /// denies.
    PairRequest {
        name: String,
        reply: SyncSender<Option<Permission>>,
    },
    Connected {
        conn: u64,
        device_id: String,
        name: String,
        outbox: Arc<Outbox>,
    },
    /// A message the device may send, from the connected device.
    Message {
        conn: u64,
        msg: ClientMsg,
    },
    Disconnected {
        conn: u64,
    },
    /// The pairing offer was used up or the device list changed.
    Changed,
}

pub type EventSink = Arc<dyn Fn(ServerEvent) + Send + Sync>;

struct Connection {
    id: u64,
    outbox: Arc<Outbox>,
    stream: TcpStream,
    device_id: Option<String>,
}

impl Connection {
    /// Says why, then drops the socket: the reader wakes at once, the writer
    /// sends what was queued and shuts it down.
    fn end(&self, reason: Option<&str>) {
        if let Some(reason) = reason {
            self.outbox.send(&ServerMsg::Closed {
                reason: reason.to_owned(),
            });
            self.outbox
                .send_frame(ws::encode_frame(ws::OP_CLOSE, &1000u16.to_be_bytes()));
        }
        self.outbox.close();
        let _ = self.stream.shutdown(Shutdown::Read);
    }
}

struct Shared {
    config: ServerConfig,
    book: DeviceBook,
    events: EventSink,
    pairing: Mutex<Option<Pairing>>,
    limiter: Mutex<RateLimiter>,
    /// Every open connection.
    connections: Mutex<Vec<Connection>>,
    /// When each device's last unlocked connection ended.
    unlocked: Mutex<HashMap<String, Instant>>,
    next_id: AtomicU64,
    unauthenticated: AtomicUsize,
    stop: AtomicBool,
}

/// Stops and joins `remote-accept` when dropped.
pub struct ServerHandle {
    shared: Arc<Shared>,
    port: u16,
    accept: Option<JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ServerHandle {
    /// Listens on `127.0.0.1` only.
    pub fn start(config: ServerConfig, book: DeviceBook, events: EventSink) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, config.port)))?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            config,
            book,
            events,
            pairing: Mutex::new(None),
            limiter: Mutex::new(RateLimiter::default()),
            connections: Mutex::new(Vec::new()),
            unlocked: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            unauthenticated: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let accepting = Arc::clone(&shared);
        let accept = threads::spawn(ExtensionId::Remote, "remote-accept", move || {
            accept_loop(&listener, &accepting)
        })?;
        Ok(Self {
            shared,
            port,
            accept: Some(accept),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Opens a pairing offer, replacing any other; the code to show.
    pub fn start_pairing(&self) -> Option<Pairing> {
        let pairing = Pairing::new(auth::new_code()?, Instant::now());
        *lock(&self.shared.pairing) = Some(pairing.clone());
        Some(pairing)
    }

    pub fn cancel_pairing(&self) {
        *lock(&self.shared.pairing) = None;
    }

    /// Ends the connected device's session.
    pub fn disconnect(&self) {
        for connection in lock(&self.shared.connections).iter() {
            if connection.device_id.is_some() {
                connection.end(Some("disconnected"));
            }
        }
    }

    /// Applies a revoke or a permission change to the open connection.
    pub fn devices_changed(&self) {
        for connection in lock(&self.shared.connections).iter() {
            let Some(id) = &connection.device_id else {
                continue;
            };
            let device = self.shared.book.read(|s| {
                s.get(id)
                    .map(|d| (d.permission, d.lock.is_some(), id.clone()))
            });
            match device {
                Some((permission, lock, device_id)) => {
                    connection.outbox.send(&ServerMsg::Ready {
                        device_id,
                        permission,
                        lock,
                        pc: self.shared.config.pc.clone(),
                    });
                }
                None => connection.end(Some("revoked")),
            }
        }
    }

    pub fn stop(&mut self) {
        if self.shared.stop.swap(true, Ordering::AcqRel) {
            return;
        }
        for connection in lock(&self.shared.connections).iter() {
            connection.end(Some("stopped"));
        }
        *lock(&self.shared.pairing) = None;
        // Wakes `accept()`.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)),
            Duration::from_millis(200),
        );
        if let Some(accept) = self.accept.take()
            && accept.join().is_err()
        {
            log::warn!("remote: the accept thread panicked");
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>) {
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(err) => {
                log::warn!("remote: accept failed: {err}");
                if shared.stop.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        if shared.unauthenticated.load(Ordering::Acquire) >= MAX_UNAUTHENTICATED {
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        }
        shared.unauthenticated.fetch_add(1, Ordering::AcqRel);
        let connection = Arc::clone(shared);
        let spawned = threads::spawn(ExtensionId::Remote, "remote-read", move || {
            serve(&connection, stream)
        });
        if let Err(err) = spawned {
            shared.unauthenticated.fetch_sub(1, Ordering::AcqRel);
            log::warn!("remote: cannot start a connection thread: {err}");
        }
    }
}

/// One slot of the unauthenticated limit, freed once.
struct Slot<'a> {
    shared: &'a Shared,
    held: bool,
}

impl Slot<'_> {
    fn free(&mut self) {
        if std::mem::take(&mut self.held) {
            self.shared.unauthenticated.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.free();
    }
}

/// Why a connection ends, for the log. Never holds codes, keys or content.
type Ended = &'static str;

fn serve(shared: &Arc<Shared>, stream: TcpStream) {
    let mut slot = Slot { shared, held: true };
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let outbox = Arc::new(Outbox::default());
    let mut writer = None;
    let ended = session(shared, stream, id, &outbox, &mut slot, &mut writer);
    let removed = {
        let mut connections = lock(&shared.connections);
        connections
            .iter()
            .position(|c| c.id == id)
            .map(|at| connections.remove(at))
    };
    outbox.close();
    if let Some(writer) = writer
        && writer.join().is_err()
    {
        log::warn!("remote: a writer thread panicked");
    }
    if let Some(device_id) = removed.and_then(|c| c.device_id) {
        lock(&shared.unlocked).insert(device_id, Instant::now());
        (shared.events)(ServerEvent::Disconnected { conn: id });
    }
    if let Err(why) = ended {
        log::info!("remote: connection {id} closed: {why}");
    }
}

fn deadline_read(reader: &mut Reader<TcpStream>, deadline: Instant) -> Result<Message, Ended> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out");
        }
        reader
            .source()
            .set_read_timeout(Some(left))
            .map_err(|_| "socket error")?;
        reader.set_deadline(Some(deadline));
        match reader.message().map_err(describe)? {
            Some(Message::Close) => return Err("closed by the device"),
            Some(Message::Ping(_) | Message::Pong(_)) => {}
            Some(message) => return Ok(message),
            None => {}
        }
    }
}

fn describe(err: WsError) -> Ended {
    match err {
        WsError::Io => "socket error",
        WsError::Eof => "closed",
        WsError::Protocol(why) => why,
        WsError::TooBig => "message too big",
    }
}

fn client_message(message: Message) -> Result<ClientMsg, Ended> {
    match message {
        Message::Text(text) => ClientMsg::parse(&text).ok_or("unknown message"),
        _ => Err("unexpected frame"),
    }
}

fn session(
    shared: &Arc<Shared>,
    stream: TcpStream,
    id: u64,
    outbox: &Arc<Outbox>,
    slot: &mut Slot,
    writer: &mut Option<JoinHandle<()>>,
) -> Result<(), Ended> {
    let deadline = Instant::now() + AUTH_TIMEOUT;
    let socket = |_| "socket error";
    stream.set_nodelay(true).map_err(socket)?;
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .map_err(socket)?;
    let mut out = stream.try_clone().map_err(socket)?;
    let mut reader = Reader::new(stream.try_clone().map_err(socket)?);

    reader.set_deadline(Some(deadline));
    let request = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out");
        }
        reader
            .source()
            .set_read_timeout(Some(left))
            .map_err(socket)?;
        if let Some(request) = reader.request().map_err(describe)? {
            break request;
        }
    };
    let origin = request
        .header("origin")
        .filter(|o| shared.config.origins.iter().any(|allowed| allowed == o))
        .map(str::to_owned);
    // Never from the internet: Funnel marks what it forwards.
    let funnel = request.header("tailscale-funnel-request").is_some();
    let (Some(origin), false) = (origin, funnel) else {
        let _ = out.write_all(ws::refusal(403).as_bytes());
        return Err("forbidden origin");
    };
    let Some(key) = request.upgrade_key() else {
        let _ = out.write_all(ws::refusal(400).as_bytes());
        return Err("not a WebSocket upgrade");
    };
    out.write_all(ws::upgrade_response(key).as_bytes())
        .map_err(socket)?;

    {
        let mut connections = lock(&shared.connections);
        if shared.stop.load(Ordering::Acquire) {
            return Err("stopped");
        }
        connections.push(Connection {
            id,
            outbox: Arc::clone(outbox),
            stream,
            device_id: None,
        });
    }
    let sending = Arc::clone(outbox);
    *writer = Some(
        threads::spawn(ExtensionId::Remote, "remote-write", move || {
            write_loop(out, &sending)
        })
        .map_err(|_| "cannot start the writer")?,
    );

    let nonce = STANDARD.encode(auth::random::<{ auth::NONCE_BYTES }>().ok_or("no randomness")?);
    outbox.send(&ServerMsg::Challenge {
        protocol: PROTOCOL,
        nonce: nonce.clone(),
        host: shared.config.host.clone(),
    });
    let device = authenticate(shared, &mut reader, outbox, &nonce, &origin, deadline)?;
    slot.free();
    reader.set_deadline(None);

    // Registers as the only device, replacing the previous one.
    {
        let mut connections = lock(&shared.connections);
        for other in connections.iter_mut().filter(|c| c.id != id) {
            if other.device_id.take().is_some() {
                other.end(Some("replaced"));
                (shared.events)(ServerEvent::Disconnected { conn: other.id });
            }
        }
        let Some(own) = connections.iter_mut().find(|c| c.id == id) else {
            return Err("closed");
        };
        own.device_id = Some(device.id.clone());
    }
    let now_unix = unix_now();
    shared.book.update(|s| {
        if let Some(d) = s.get_mut(&device.id) {
            d.last_seen_unix = Some(now_unix);
        }
    });
    outbox.send(&ServerMsg::Ready {
        device_id: device.id.clone(),
        permission: device.permission,
        lock: device.lock.is_some(),
        pc: shared.config.pc.clone(),
    });
    log::info!("remote: \"{}\" connected", device.name);
    (shared.events)(ServerEvent::Connected {
        conn: id,
        device_id: device.id.clone(),
        name: device.name.clone(),
        outbox: Arc::clone(outbox),
    });

    reader
        .source()
        .set_read_timeout(Some(IDLE_TIMEOUT))
        .map_err(socket)?;
    loop {
        let message = match reader.message().map_err(describe)? {
            Some(Message::Close) => return Ok(()),
            Some(Message::Ping(payload)) => {
                outbox.send_frame(ws::encode_frame(ws::OP_PONG, &payload));
                continue;
            }
            Some(Message::Pong(_)) => continue,
            Some(message) => message,
            None => return Err("no answer"),
        };
        let msg = client_message(message)?;
        // Read on every message, so a revoke or a downgrade is instant.
        let Some(permission) = shared
            .book
            .read(|s| s.get(&device.id).map(|d| d.permission))
        else {
            return Err("revoked");
        };
        if permission == Permission::ReadOnly && !msg.read_only_allowed() {
            outbox.send(&ServerMsg::error(
                msg.seq(),
                "read_only",
                "This device can only watch",
            ));
            continue;
        }
        match msg {
            ClientMsg::Pair { .. } | ClientMsg::Auth { .. } | ClientMsg::Unlock { .. } => {
                return Err("already authenticated");
            }
            ClientMsg::LockSet { seq, credential } => {
                set_lock(shared, outbox, &device.id, permission, seq, credential);
            }
            msg => (shared.events)(ServerEvent::Message { conn: id, msg }),
        }
    }
}

fn set_lock(
    shared: &Shared,
    outbox: &Outbox,
    device_id: &str,
    permission: Permission,
    seq: u64,
    credential: Option<super::protocol::NewCredential>,
) {
    if credential
        .as_ref()
        .is_some_and(|c| c.id.is_empty() || !auth::is_public_key(&c.public_key))
    {
        outbox.send(&ServerMsg::error(
            Some(seq),
            "bad_credential",
            "This device's lock is not supported",
        ));
        return;
    }
    let lock = credential.map(|c| LockCredential {
        id: c.id,
        public_key: c.public_key,
    });
    let on = lock.is_some();
    shared.book.update(|s| {
        if let Some(d) = s.get_mut(device_id) {
            d.lock = lock;
        }
    });
    outbox.send(&ServerMsg::Ready {
        device_id: device_id.to_owned(),
        permission,
        lock: on,
        pc: shared.config.pc.clone(),
    });
    (shared.events)(ServerEvent::Changed);
}

/// Pairing (optional), the signature and the lock. The device, verified.
fn authenticate(
    shared: &Shared,
    reader: &mut Reader<TcpStream>,
    outbox: &Outbox,
    nonce: &str,
    origin: &str,
    mut deadline: Instant,
) -> Result<Device, Ended> {
    let fail = |code: &str, message: &str, why: Ended| {
        lock(&shared.limiter).fail(Instant::now());
        outbox.send(&ServerMsg::error(None, code, message));
        why
    };
    let mut paired = false;
    loop {
        let msg = client_message(deadline_read(reader, deadline)?)?;
        if lock(&shared.limiter).blocked(Instant::now()) {
            outbox.send(&ServerMsg::error(
                None,
                "blocked",
                "Too many failed attempts. Try again in 5 minutes",
            ));
            return Err("blocked");
        }
        match msg {
            ClientMsg::Pair {
                protocol,
                code,
                name,
                public_key,
            } if !paired => {
                check_protocol(protocol, outbox)?;
                let redeemed = auth::is_public_key(&public_key)
                    && Pairing::redeem(&mut lock(&shared.pairing), &code, Instant::now());
                if !redeemed {
                    outbox.send(&ServerMsg::PairResult {
                        ok: false,
                        device_id: None,
                        error: Some("bad_code".to_owned()),
                    });
                    return Err(fail("bad_code", "Wrong or expired code", "bad code"));
                }
                pair(shared, reader, outbox, &name, public_key)?;
                paired = true;
                deadline = Instant::now() + AUTH_TIMEOUT;
            }
            ClientMsg::Auth {
                protocol,
                device_id,
                signature,
                name,
            } => {
                check_protocol(protocol, outbox)?;
                let Some(mut device) = shared.book.read(|s| s.get(&device_id).cloned()) else {
                    return Err(fail(
                        "revoked",
                        "This device is not paired",
                        "unknown device",
                    ));
                };
                let text = auth::auth_text(&shared.config.host, nonce, &device_id);
                if !auth::verify_auth(&device.public_key, &text, &signature) {
                    return Err(fail("bad_signature", "Cannot verify", "bad signature"));
                }
                if let Some(name) = name {
                    device.name = clean_name(&name);
                    let new = device.name.clone();
                    shared.book.update(|s| {
                        if let Some(d) = s.get_mut(&device_id) {
                            d.name = new;
                        }
                    });
                    (shared.events)(ServerEvent::Changed);
                }
                unlock(shared, reader, outbox, &device, origin)?;
                return Ok(device);
            }
            _ => return Err("unexpected message"),
        }
    }
}

fn check_protocol(protocol: u32, outbox: &Outbox) -> Result<(), Ended> {
    if (MIN_PROTOCOL..=PROTOCOL).contains(&protocol) {
        return Ok(());
    }
    let (code, message) = if protocol < MIN_PROTOCOL {
        ("update_app", "Reload the web app to update it")
    } else {
        ("update_pc", "Update xlr8 on the computer")
    };
    outbox.send(&ServerMsg::error(None, code, message));
    Err("protocol mismatch")
}

/// Asks the user and stores the device.
fn pair(
    shared: &Shared,
    reader: &mut Reader<TcpStream>,
    outbox: &Outbox,
    name: &str,
    public_key: String,
) -> Result<(), Ended> {
    let name = clean_name(name);
    let (reply, answer) = mpsc::sync_channel(1);
    (shared.events)(ServerEvent::PairRequest {
        name: name.clone(),
        reply,
    });
    let until = Instant::now() + APPROVAL_TIMEOUT;
    let permission = loop {
        match answer.try_recv() {
            Ok(permission) => break permission,
            Err(TryRecvError::Disconnected) => break None,
            Err(TryRecvError::Empty) => {}
        }
        if Instant::now() >= until || shared.stop.load(Ordering::Acquire) {
            break None;
        }
        // A phone that left must not end up paired.
        let poll = Duration::from_millis(200);
        reader.set_deadline(Some(Instant::now() + poll));
        reader
            .source()
            .set_read_timeout(Some(poll))
            .map_err(|_| "socket error")?;
        match reader.message().map_err(describe)? {
            None | Some(Message::Ping(_) | Message::Pong(_)) => {}
            Some(_) => return Err("left while waiting"),
        }
    };
    (shared.events)(ServerEvent::Changed);
    let added = permission.ok_or("denied").and_then(|permission| {
        let id = auth::device_id().ok_or("no randomness")?;
        let device = Device {
            id: id.clone(),
            name,
            public_key,
            permission,
            created_unix: unix_now(),
            last_seen_unix: None,
            lock: None,
        };
        shared
            .book
            .update(|s| s.add(device))
            .map_err(|_| "too_many_devices")?;
        Ok(id)
    });
    match added {
        Ok(id) => {
            log::info!("remote: a device was paired");
            outbox.send(&ServerMsg::PairResult {
                ok: true,
                device_id: Some(id),
                error: None,
            });
            (shared.events)(ServerEvent::Changed);
            Ok(())
        }
        Err(error) => {
            outbox.send(&ServerMsg::PairResult {
                ok: false,
                device_id: None,
                error: Some(error.to_owned()),
            });
            Err("pairing denied")
        }
    }
}

/// The lock (Face ID, fingerprint or PIN), when the device has one and was
/// not connected and unlocked in the last five minutes.
fn unlock(
    shared: &Shared,
    reader: &mut Reader<TcpStream>,
    outbox: &Outbox,
    device: &Device,
    origin: &str,
) -> Result<(), Ended> {
    let Some(credential) = &device.lock else {
        return Ok(());
    };
    let recent = lock(&shared.unlocked)
        .get(&device.id)
        .is_some_and(|at| at.elapsed() < auth::UNLOCK_GRACE)
        || lock(&shared.connections)
            .iter()
            .any(|c| c.device_id.as_deref() == Some(&device.id));
    if recent {
        return Ok(());
    }
    let challenge = auth::b64url(&auth::random::<32>().ok_or("no randomness")?);
    outbox.send(&ServerMsg::Unlock {
        challenge: challenge.clone(),
        credential_id: credential.id.clone(),
    });
    let message = deadline_read(reader, Instant::now() + APPROVAL_TIMEOUT)?;
    let ClientMsg::Unlock {
        authenticator_data,
        client_data,
        signature,
    } = client_message(message)?
    else {
        return Err("expected the unlock");
    };
    let expected = Expected {
        public_key: &credential.public_key,
        challenge: &challenge,
        origin,
    };
    auth::verify_assertion(&expected, &authenticator_data, &client_data, &signature).inspect_err(
        |_| {
            lock(&shared.limiter).fail(Instant::now());
            outbox.send(&ServerMsg::error(None, "unlock_failed", "Could not unlock"));
        },
    )
}

fn write_loop(mut stream: TcpStream, outbox: &Arc<Outbox>) {
    loop {
        let frame = match outbox.next(Some(PING_EVERY)) {
            Next::Frame(frame) => frame,
            Next::Capture(source) => {
                outbox.capture(&source);
                continue;
            }
            Next::Ping => ws::encode_frame(ws::OP_PING, b""),
            Next::Close => break,
        };
        if stream.write_all(&frame).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn unix_now() -> i64 {
    crate::history::unix_secs(std::time::SystemTime::now()) as i64
}

#[cfg(test)]
mod tests;
