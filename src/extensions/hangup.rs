//! Cancelling a request (SPEC 42): `ureq` blocks its thread until the server
//! answers or the time limit ends, so cancelling closes its connection.

use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ureq::{ReadWrite, TlsConnector};

/// Cancels the requests that were made with it. Clones are the same one.
#[derive(Debug, Clone, Default)]
pub struct Hangup(Arc<Line>);

#[derive(Debug, Default)]
struct Line {
    cancelled: AtomicBool,
    sockets: Mutex<Vec<TcpStream>>,
}

impl Hangup {
    pub fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    /// Ends the requests under way and the later ones.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        for socket in self.sockets().drain(..) {
            // It may have ended on its own.
            let _ = socket.shutdown(Shutdown::Both);
            #[cfg(windows)]
            wake(&socket);
        }
    }

    /// The requests made so far ended: their connections close.
    pub fn done(&self) {
        self.sockets().clear();
    }

    /// `tls`, with its connections closed by [`Hangup::cancel`].
    pub fn connector(&self, tls: Arc<rustls::ClientConfig>) -> Arc<Connector> {
        Arc::new(Connector {
            line: self.clone(),
            tls: Some(tls),
        })
    }

    /// The same without TLS.
    pub fn plain(&self) -> Arc<Connector> {
        Arc::new(Connector {
            line: self.clone(),
            tls: None,
        })
    }

    fn sockets(&self) -> std::sync::MutexGuard<'_, Vec<TcpStream>> {
        self.0
            .sockets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn hold(&self, io: &dyn ReadWrite) {
        if let Some(socket) = io.socket().and_then(|s| s.try_clone().ok()) {
            self.sockets().push(socket);
        }
        // Cancelled meanwhile: this one too.
        if self.cancelled() {
            self.cancel();
        }
    }
}

/// On Windows `shutdown` leaves a read that already waits as it was.
#[cfg(windows)]
fn wake(socket: &TcpStream) {
    use std::os::windows::io::AsRawSocket;
    // SAFETY: the socket is open while it is borrowed, and a null OVERLAPPED
    // means everything pending on it. Nothing pending is not a problem.
    unsafe {
        windows_sys::Win32::System::IO::CancelIoEx(socket.as_raw_socket() as _, std::ptr::null());
    }
}

/// A client that keeps the sockets of its connections at hand.
pub struct Connector {
    line: Hangup,
    tls: Option<Arc<rustls::ClientConfig>>,
}

impl TlsConnector for Connector {
    fn connect(
        &self,
        dns_name: &str,
        io: Box<dyn ReadWrite>,
    ) -> Result<Box<dyn ReadWrite>, ureq::Error> {
        self.line.hold(io.as_ref());
        match &self.tls {
            Some(tls) => tls.connect(dns_name, io),
            None => Ok(io),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn cancelling_ends_a_request_that_waits() {
        // A server that accepts and never answers.
        let server = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("https://{}/", server.local_addr().expect("address"));
        let hangup = Hangup::default();
        let tls = crate::api::http::bundled_client_config().expect("tls");
        let agent = ureq::AgentBuilder::new()
            .tls_connector(hangup.connector(tls))
            .timeout(Duration::from_secs(60))
            .build();
        let request = std::thread::spawn(move || agent.get(&url).call().is_err());
        let (held, _) = server.accept().expect("accept");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!request.is_finished());
        let started = Instant::now();
        hangup.cancel();
        assert!(request.join().expect("join"), "it fails");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(hangup.cancelled());
        drop(held);
    }
}
