//! PostgreSQL protocol 3.0 messages (SPEC 37): only what the simple query
//! flow needs.

/// Largest message accepted from the server.
pub const MAX_MESSAGE: usize = 256 * 1024 * 1024;
const PROTOCOL: u32 = 196_608;
const SSL_REQUEST: u32 = 80_877_103;
const CANCEL_REQUEST: u32 = 80_877_102;

/// A message with its length filled in; `tag` 0 for the startup ones.
fn message(tag: u8, body: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    if tag != 0 {
        out.push(tag);
    }
    let at = out.len();
    out.extend_from_slice(&[0; 4]);
    body(&mut out);
    let len = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&len.to_be_bytes());
    out
}

fn cstr(out: &mut Vec<u8>, text: &str) {
    out.extend(text.bytes().filter(|&b| b != 0));
    out.push(0);
}

pub fn startup(user: &str, database: &str) -> Vec<u8> {
    message(0, |out| {
        out.extend_from_slice(&PROTOCOL.to_be_bytes());
        for (key, value) in [
            ("user", user),
            ("database", database),
            ("client_encoding", "UTF8"),
            ("application_name", "xlr8"),
        ] {
            if !value.is_empty() {
                cstr(out, key);
                cstr(out, value);
            }
        }
        out.push(0);
    })
}

pub fn ssl_request() -> Vec<u8> {
    message(0, |out| out.extend_from_slice(&SSL_REQUEST.to_be_bytes()))
}

pub fn cancel_request(process: u32, secret: u32) -> Vec<u8> {
    message(0, |out| {
        out.extend_from_slice(&CANCEL_REQUEST.to_be_bytes());
        out.extend_from_slice(&process.to_be_bytes());
        out.extend_from_slice(&secret.to_be_bytes());
    })
}

pub fn query(sql: &str) -> Vec<u8> {
    message(b'Q', |out| cstr(out, sql))
}

/// A password, plain or hashed. The caller wipes the buffer.
pub fn password(password: &[u8]) -> Vec<u8> {
    message(b'p', |out| {
        out.extend_from_slice(password);
        out.push(0);
    })
}

pub fn sasl_initial(mechanism: &str, data: &[u8]) -> Vec<u8> {
    message(b'p', |out| {
        cstr(out, mechanism);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
    })
}

pub fn sasl_response(data: &[u8]) -> Vec<u8> {
    message(b'p', |out| out.extend_from_slice(data))
}

pub fn terminate() -> Vec<u8> {
    message(b'X', |_| {})
}

pub fn copy_fail(why: &str) -> Vec<u8> {
    message(b'f', |out| cstr(out, why))
}

/// Reads the fields of a message body.
pub struct Body<'a>(pub &'a [u8]);

impl<'a> Body<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(head)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The bytes up to a zero, which is taken too.
    fn cstr(&mut self) -> Option<&'a [u8]> {
        let end = self.0.iter().position(|&b| b == 0)?;
        self.take(end + 1).map(|text| &text[..end])
    }

    pub fn str(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.cstr()?).ok()
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    /// A value of `DataRow`: `None` is `NULL`.
    pub fn value(&mut self) -> Option<Option<&'a [u8]>> {
        match self.u32()? {
            u32::MAX => Some(None),
            len => self.take(len as usize).map(Some),
        }
    }
}

/// Name and type OID of each column of `RowDescription`.
pub fn row_description(body: &[u8]) -> Option<Vec<(String, u32)>> {
    let mut body = Body(body);
    let count = body.u16()?;
    (0..count)
        .map(|_| {
            let name = body.str()?.to_owned();
            body.take(6)?;
            let oid = body.u32()?;
            body.take(8)?;
            Some((name, oid))
        })
        .collect()
}

/// The fields of `ErrorResponse` and `NoticeResponse` this client shows.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ServerError {
    pub message: String,
    pub code: String,
    pub position: Option<u32>,
}

pub fn server_error(body: &[u8]) -> ServerError {
    let mut body = Body(body);
    let mut error = ServerError::default();
    while let Some(field) = body.u8().filter(|&f| f != 0) {
        let Some(value) = body.cstr() else { break };
        // Before the login the server writes in its own encoding.
        let value = String::from_utf8_lossy(value);
        match field {
            b'M' => error.message = value.into_owned(),
            b'C' => error.code = value.into_owned(),
            b'P' => error.position = value.parse().ok(),
            _ => {}
        }
    }
    error
}

/// The rows a `CommandComplete` tag reports as changed.
pub fn affected(tag: &str) -> Option<u64> {
    let mut words = tag.split(' ');
    match words.next()? {
        "INSERT" => words.nth(1)?.parse().ok(),
        "UPDATE" | "DELETE" | "MERGE" | "COPY" | "MOVE" => words.next()?.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_carry_their_length() {
        assert_eq!(query("a"), [b'Q', 0, 0, 0, 6, b'a', 0]);
        assert_eq!(ssl_request(), [0, 0, 0, 8, 4, 210, 22, 47]);
        assert_eq!(cancel_request(1, 2).len(), 16);
        assert_eq!(terminate(), [b'X', 0, 0, 0, 4]);
        let start = startup("u", "d");
        assert_eq!(start.len(), usize::from(start[3]));
        assert!(start.ends_with(&[0, 0]));
    }

    #[test]
    fn errors_and_tags() {
        let body = b"SERROR\0C42601\0Msyntax error\0P8\0\0";
        assert_eq!(
            server_error(body),
            ServerError {
                message: "syntax error".into(),
                code: "42601".into(),
                position: Some(8),
            }
        );
        let latin1 = server_error(b"C28P01\0Mautenticaci\xf3n fallida\0\0");
        assert_eq!(latin1.code, "28P01");
        assert_eq!(latin1.message, "autenticaci\u{fffd}n fallida");
        assert_eq!(affected("INSERT 0 3"), Some(3));
        assert_eq!(affected("UPDATE 2"), Some(2));
        assert_eq!(affected("CREATE TABLE"), None);
        assert_eq!(affected("SELECT 4"), None);
    }

    #[test]
    fn truncated_bodies_are_rejected() {
        assert_eq!(row_description(&[0, 1, b'a']), None);
        assert_eq!(Body(&[0, 0, 0, 9, 1]).value(), None);
        assert_eq!(Body(&[255, 255, 255, 255]).value(), Some(None));
    }
}
