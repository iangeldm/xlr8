//! The WebSocket subset Remote needs (RFC 6455, SPEC 29): the server side of
//! the handshake, masked client frames with fragmentation, ping, pong and
//! close. No extensions, no compression, no runtime.

use std::io::{ErrorKind, Read};
use std::time::Instant;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// Largest HTTP request head.
pub const MAX_HEADER_BYTES: usize = 8 * 1024;
/// Largest incoming message, fragments included.
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const READ_CHUNK: usize = 4 * 1024;

pub const OP_CONTINUATION: u8 = 0x0;
pub const OP_TEXT: u8 = 0x1;
pub const OP_BINARY: u8 = 0x2;
pub const OP_CLOSE: u8 = 0x8;
pub const OP_PING: u8 = 0x9;
pub const OP_PONG: u8 = 0xa;

/// The HTTP request that asks for the upgrade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub path: String,
    headers: Vec<(String, String)>,
}

impl Request {
    /// The first header named `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn has_token(&self, name: &str, token: &str) -> bool {
        self.header(name)
            .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    }

    /// The `Sec-WebSocket-Key` of a well-formed version 13 upgrade.
    pub fn upgrade_key(&self) -> Option<&str> {
        let key = self.header("sec-websocket-key")?;
        (self.has_token("upgrade", "websocket")
            && self.has_token("connection", "upgrade")
            && self.header("sec-websocket-version") == Some("13")
            && STANDARD.decode(key).is_ok_and(|k| k.len() == 16))
        .then_some(key)
    }
}

/// Parses a request head (without the final empty line).
pub fn parse_request(head: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path, version) = (first.next()?, first.next()?, first.next()?);
    if method != "GET" || !version.starts_with("HTTP/1.1") || first.next().is_some() {
        return None;
    }
    let mut headers = Vec::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    Some(Request {
        path: path.to_owned(),
        headers,
    })
}

/// `Sec-WebSocket-Accept` for a client key.
pub fn accept_key(key: &str) -> String {
    let mut context = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    context.update(key.as_bytes());
    context.update(GUID);
    STANDARD.encode(context.finish())
}

/// The `101` answer to an accepted upgrade.
pub fn upgrade_response(key: &str) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(key)
    )
}

/// The answer to a refused request.
pub fn refusal(status: u16) -> String {
    let reason = match status {
        403 => "Forbidden",
        503 => "Service Unavailable",
        _ => "Bad Request",
    };
    format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

/// One unfragmented, unmasked (server to client) frame.
pub fn encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | opcode);
    let len = payload.len();
    if len < 126 {
        out.push(len as u8);
    } else if let Ok(len) = u16::try_from(len) {
        out.push(126);
        out.extend_from_slice(&len.to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}

/// Why a connection has to end.
#[derive(Debug)]
pub enum WsError {
    Io,
    /// The peer closed the socket.
    Eof,
    Protocol(&'static str),
    TooBig,
}

/// Buffers what the socket gives, so a read that times out in the middle of
/// a frame loses nothing.
pub struct Reader<R> {
    source: R,
    buf: Vec<u8>,
    /// Opcode and payload of a fragmented message so far.
    partial: Option<(u8, Vec<u8>)>,
    /// No read after this: a peer that trickles bytes cannot outlast it.
    deadline: Option<Instant>,
}

impl<R: Read> Reader<R> {
    pub fn new(source: R) -> Self {
        Self {
            source,
            buf: Vec::new(),
            partial: None,
            deadline: None,
        }
    }

    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    pub fn source(&self) -> &R {
        &self.source
    }

    /// Reads once from the source. `Ok(false)` on a timeout.
    fn fill(&mut self) -> Result<bool, WsError> {
        if self.deadline.is_some_and(|at| Instant::now() >= at) {
            return Ok(false);
        }
        let mut chunk = [0u8; READ_CHUNK];
        loop {
            match self.source.read(&mut chunk) {
                Ok(0) => return Err(WsError::Eof),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    return Ok(true);
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(false);
                }
                Err(_) => return Err(WsError::Io),
            }
        }
    }

    /// The request head, once complete. `Ok(None)` on a timeout.
    pub fn request(&mut self) -> Result<Option<Request>, WsError> {
        loop {
            if let Some(end) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                if end + 4 > MAX_HEADER_BYTES {
                    return Err(WsError::TooBig);
                }
                let request = parse_request(&self.buf[..end])
                    .ok_or(WsError::Protocol("malformed request"))?;
                self.buf.drain(..end + 4);
                return Ok(Some(request));
            }
            if self.buf.len() > MAX_HEADER_BYTES {
                return Err(WsError::TooBig);
            }
            if !self.fill()? {
                return Ok(None);
            }
        }
    }

    /// The next complete message. `Ok(None)` on a timeout.
    pub fn message(&mut self) -> Result<Option<Message>, WsError> {
        loop {
            while let Some(frame) = self.frame()? {
                if let Some(message) = self.assemble(frame)? {
                    return Ok(Some(message));
                }
            }
            if !self.fill()? {
                return Ok(None);
            }
        }
    }

    /// Takes one whole frame out of the buffer: `(fin, opcode, payload)`.
    fn frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, WsError> {
        let [first, second, ..] = self.buf[..] else {
            return Ok(None);
        };
        if first & 0x70 != 0 {
            return Err(WsError::Protocol("reserved bits set"));
        }
        if second & 0x80 == 0 {
            return Err(WsError::Protocol("unmasked client frame"));
        }
        let (fin, opcode) = (first & 0x80 != 0, first & 0x0f);
        let (len, header) = match second & 0x7f {
            126 => match self.buf.get(2..4) {
                Some(b) => (u64::from(u16::from_be_bytes([b[0], b[1]])), 4),
                None => return Ok(None),
            },
            127 => match self.buf.get(2..10).and_then(|b| b.try_into().ok()) {
                Some(b) => (u64::from_be_bytes(b), 10),
                None => return Ok(None),
            },
            n => (u64::from(n), 2),
        };
        if opcode >= OP_CLOSE && (!fin || len > 125) {
            return Err(WsError::Protocol("bad control frame"));
        }
        let held = self.partial.as_ref().map_or(0, |(_, p)| p.len()) as u64;
        if len > MAX_MESSAGE_BYTES as u64 - held {
            return Err(WsError::TooBig);
        }
        let len = len as usize;
        let total = header + 4 + len;
        if self.buf.len() < total {
            return Ok(None);
        }
        let mut mask = [0u8; 4];
        mask.copy_from_slice(&self.buf[header..header + 4]);
        let payload = self.buf[header + 4..total]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect();
        self.buf.drain(..total);
        Ok(Some((fin, opcode, payload)))
    }

    fn assemble(
        &mut self,
        (fin, opcode, payload): (bool, u8, Vec<u8>),
    ) -> Result<Option<Message>, WsError> {
        let (opcode, payload) = match opcode {
            OP_CLOSE => return Ok(Some(Message::Close)),
            OP_PING => return Ok(Some(Message::Ping(payload))),
            OP_PONG => return Ok(Some(Message::Pong(payload))),
            OP_TEXT | OP_BINARY => {
                if self.partial.is_some() {
                    return Err(WsError::Protocol("unfinished message"));
                }
                if !fin {
                    self.partial = Some((opcode, payload));
                    return Ok(None);
                }
                (opcode, payload)
            }
            OP_CONTINUATION => {
                let Some((first, mut whole)) = self.partial.take() else {
                    return Err(WsError::Protocol("continuation without a message"));
                };
                whole.extend_from_slice(&payload);
                if !fin {
                    self.partial = Some((first, whole));
                    return Ok(None);
                }
                (first, whole)
            }
            _ => return Err(WsError::Protocol("unknown opcode")),
        };
        if opcode == OP_TEXT {
            let text = String::from_utf8(payload).map_err(|_| WsError::Protocol("not UTF-8"))?;
            Ok(Some(Message::Text(text)))
        } else {
            Ok(Some(Message::Binary(payload)))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io;

    use super::*;

    /// A masked client frame.
    pub(crate) fn client_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [0x37, 0xfa, 0x21, 0x3d];
        let mut out = vec![if fin { 0x80 } else { 0 } | opcode];
        let len = payload.len();
        if len < 126 {
            out.push(0x80 | len as u8);
        } else if let Ok(len) = u16::try_from(len) {
            out.push(0x80 | 126);
            out.extend_from_slice(&len.to_be_bytes());
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        out
    }

    fn read(bytes: &[u8]) -> Result<Option<Message>, WsError> {
        Reader::new(bytes).message()
    }

    fn text(s: &str) -> Option<Message> {
        Some(Message::Text(s.to_owned()))
    }

    #[test]
    fn rfc_6455_vectors() {
        // Section 1.3.
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        // Section 5.7: a masked "Hello".
        let masked = [
            0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
        ];
        assert_eq!(read(&masked).unwrap(), text("Hello"));
        assert_eq!(encode_frame(OP_TEXT, b"Hello"), b"\x81\x05Hello");
        assert_eq!(&encode_frame(OP_BINARY, &[0; 256])[..4], [0x82, 126, 1, 0]);
        assert_eq!(
            &encode_frame(OP_BINARY, &vec![0; 65536])[..10],
            [0x82, 127, 0, 0, 0, 0, 0, 1, 0, 0]
        );
    }

    #[test]
    fn fragments_are_joined_around_a_ping() {
        let mut bytes = client_frame(false, OP_TEXT, b"Hel");
        bytes.extend(client_frame(true, OP_PING, b"p"));
        bytes.extend(client_frame(true, OP_CONTINUATION, b"lo"));
        let mut reader = Reader::new(&bytes[..]);
        assert_eq!(
            reader.message().unwrap(),
            Some(Message::Ping(b"p".to_vec()))
        );
        assert_eq!(reader.message().unwrap(), text("Hello"));
        assert!(matches!(reader.message(), Err(WsError::Eof)));
    }

    #[test]
    fn a_frame_split_across_reads_is_kept() {
        struct Trickle(Vec<u8>, usize, bool);
        impl Read for Trickle {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.2 = !self.2;
                if self.2 {
                    return Err(ErrorKind::WouldBlock.into());
                }
                let Some(&byte) = self.0.get(self.1) else {
                    return Ok(0);
                };
                buf[0] = byte;
                self.1 += 1;
                Ok(1)
            }
        }
        let mut reader = Reader::new(Trickle(client_frame(true, OP_TEXT, b"ok"), 0, false));
        let message = loop {
            if let Some(message) = reader.message().unwrap() {
                break message;
            }
        };
        assert_eq!(Some(message), text("ok"));
    }

    #[test]
    fn malformed_frames_are_refused() {
        // Unmasked, reserved bit, unknown opcode, lone continuation, long or
        // fragmented control frame, invalid UTF-8.
        for bytes in [
            b"\x81\x02hi".to_vec(),
            client_frame(true, 0x40 | OP_TEXT, b"x"),
            client_frame(true, 0x3, b"x"),
            client_frame(true, OP_CONTINUATION, b"x"),
            client_frame(true, OP_PING, &[0; 126]),
            client_frame(false, OP_PING, b""),
            client_frame(true, OP_TEXT, &[0xff, 0xfe]),
        ] {
            assert!(
                matches!(read(&bytes), Err(WsError::Protocol(_))),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn oversized_messages_are_refused_before_they_arrive() {
        let mut huge = vec![0x82, 0x80 | 127];
        huge.extend_from_slice(&u64::MAX.to_be_bytes());
        assert!(matches!(read(&huge), Err(WsError::TooBig)));
        let half = vec![0u8; MAX_MESSAGE_BYTES / 2 + 1];
        let mut bytes = client_frame(false, OP_BINARY, &half);
        bytes.extend(client_frame(true, OP_CONTINUATION, &half));
        assert!(matches!(read(&bytes), Err(WsError::TooBig)));
    }

    #[test]
    fn a_deadline_stops_a_trickle() {
        struct Endless;
        impl Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                buf[0] = b'a';
                Ok(1)
            }
        }
        let mut reader = Reader::new(Endless);
        reader.set_deadline(Some(Instant::now()));
        assert!(matches!(reader.request(), Ok(None)));
        assert!(matches!(reader.message(), Ok(None)));
    }

    #[test]
    fn upgrade_requests() {
        let head = "GET /ws HTTP/1.1\r\nHost: pc\r\nUpgrade: websocket\r\n\
                    Connection: keep-alive, Upgrade\r\nSec-WebSocket-Version: 13\r\n\
                    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: https://x\r\n\r\n";
        let request = Reader::new(head.as_bytes()).request().unwrap().unwrap();
        assert_eq!(request.path, "/ws");
        assert_eq!(request.header("origin"), Some("https://x"));
        assert!(request.upgrade_key().is_some());
        for bad in [
            "POST / HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.0\r\n\r\n",
            "GET / HTTP/1.1\r\nno colon\r\n\r\n",
        ] {
            assert!(Reader::new(bad.as_bytes()).request().is_err(), "{bad}");
        }
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(9000));
        assert!(matches!(
            Reader::new(long.as_bytes()).request(),
            Err(WsError::TooBig)
        ));
    }
}
