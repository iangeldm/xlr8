//! TLS for PostgreSQL (SPEC 37): `SSLRequest` and `rustls` by `sslmode`.
//! `prefer` and `require` encrypt without checking the certificate, as
//! `libpq` does; `verify-full` checks the chain and the host name.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};

use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};

use super::wire;
use crate::sql::store::SslMode;

pub enum Stream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Stream {
    pub fn socket(&self) -> &TcpStream {
        match self {
            Self::Plain(socket) => socket,
            Self::Tls(tls) => &tls.sock,
        }
    }

    pub fn is_encrypted(&self) -> bool {
        matches!(self, Self::Tls(_))
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buf),
            Self::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.write(buf),
            Self::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(socket) => socket.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

/// Asks the server for TLS and does the handshake, as `mode` wants.
pub fn negotiate(mut socket: TcpStream, host: &str, mode: SslMode) -> Result<Stream, String> {
    if mode == SslMode::Disable {
        return Ok(Stream::Plain(socket));
    }
    let failed = |err: io::Error| format!("Connection failed: {err}");
    socket.write_all(&wire::ssl_request()).map_err(failed)?;
    // Exactly one byte: anything after it belongs to the handshake.
    let mut answer = [0];
    socket.read_exact(&mut answer).map_err(failed)?;
    if answer[0] != b'S' {
        return match mode {
            SslMode::Prefer => Ok(Stream::Plain(socket)),
            _ => Err("The server does not support SSL".to_owned()),
        };
    }
    let name =
        ServerName::try_from(host.to_owned()).map_err(|_| format!("Invalid host name: {host}"))?;
    // `prefer` and `require` encrypt without authenticating the server.
    let trusted = (mode == SslMode::VerifyFull).then(roots);
    let config = crate::api::http::client_config(trusted).map_err(|err| format!("TLS: {err}"))?;
    let mut tls = ClientConnection::new(config, name).map_err(|err| format!("TLS: {err}"))?;
    while tls.is_handshaking() {
        tls.complete_io(&mut socket)
            .map_err(|err| format!("TLS: {err}"))?;
    }
    Ok(Stream::Tls(Box::new(StreamOwned::new(tls, socket))))
}

/// The bundled roots plus the system's, read on the first `verify-full`.
fn roots() -> Arc<rustls::RootCertStore> {
    static ROOTS: OnceLock<Arc<rustls::RootCertStore>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let mut store = rustls::RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            };
            let found = rustls_native_certs::load_native_certs();
            for err in &found.errors {
                log::warn!("sql: system certificates: {err}");
            }
            store.add_parsable_certificates(found.certs);
            Arc::new(store)
        })
        .clone()
}
