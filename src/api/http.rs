//! The transport (SPEC 28): `ureq` over rustls, redirects followed here so
//! the chain can be shown, limits, cancellation between 64 KB blocks and
//! proxies. Blocking: runs on an `api-req-N` thread.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::model::Method;
use super::multipart::{Multipart, Part};
use crate::extensions::hangup::Hangup;

/// Bytes read between two checks of the cancel flag.
const BLOCK: usize = 64 * 1024;

/// What is sent as the body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Payload {
    #[default]
    None,
    Bytes(Vec<u8>),
    File(PathBuf),
    Multipart(Vec<Part>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

/// A request with every variable and secret already in place.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub payload: Payload,
    pub timeout: Duration,
    /// Bytes of the body kept; more truncates it.
    pub max_bytes: u64,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    /// Accept any certificate.
    pub insecure_tls: bool,
    /// The project's proxy; without one the environment variables apply.
    pub proxy: Option<Proxy>,
    pub use_system_certs: bool,
    /// Stream the whole body to this file instead of keeping it.
    pub save_to: Option<PathBuf>,
}

impl Request {
    pub fn new(method: Method, url: &str) -> Self {
        Self {
            method,
            url: url.to_owned(),
            headers: Vec::new(),
            payload: Payload::None,
            timeout: Duration::from_secs(60),
            max_bytes: 50 << 20,
            follow_redirects: true,
            max_redirects: 10,
            insecure_tls: false,
            proxy: None,
            use_system_certs: true,
            save_to: None,
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    /// Empty when the body went to a file.
    pub body: Vec<u8>,
    /// Bytes of the (decompressed) body received.
    pub size: u64,
    pub truncated: bool,
    pub elapsed: Duration,
    /// The URLs followed after the first one.
    pub redirects: Vec<String>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    Timeout,
    Tls(String),
    Other(String),
}

impl From<String> for Error {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled => f.write_str("Cancelled"),
            Error::Timeout => f.write_str("Time limit reached"),
            Error::Tls(why) => write!(f, "Certificate error: {why}"),
            Error::Other(why) => f.write_str(why),
        }
    }
}

/// The root certificates with the system's store, read on the first HTTPS
/// request and kept while the client is open.
#[derive(Debug, Clone, Default)]
pub struct Roots(Arc<Mutex<Option<Arc<rustls::RootCertStore>>>>);

impl Roots {
    #[cfg(test)]
    pub fn loaded(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    fn get(&self) -> Arc<rustls::RootCertStore> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        slot.get_or_insert_with(|| {
            let mut store = bundled_roots();
            let found = rustls_native_certs::load_native_certs();
            for err in &found.errors {
                log::warn!("api: system certificates: {err}");
            }
            let (added, ignored) = store.add_parsable_certificates(found.certs);
            log::debug!("api: {added} system certificates ({ignored} ignored)");
            Arc::new(store)
        })
        .clone()
    }
}

fn bundled_roots() -> rustls::RootCertStore {
    rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

/// Accepts any certificate: the endpoint's «accept unverified
/// certificates» option, and PostgreSQL's `prefer` and `require`.
#[derive(Debug)]
struct AcceptAny(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn tls_config(request: &Request, roots: &Roots) -> Result<Arc<rustls::ClientConfig>, Error> {
    let store = if request.insecure_tls {
        None
    } else if request.use_system_certs {
        Some(roots.get())
    } else {
        Some(Arc::new(bundled_roots()))
    };
    client_config(store).map_err(Error::Tls)
}

/// TLS that trusts the certificates that come with xlr8.
pub(crate) fn bundled_client_config() -> Result<Arc<rustls::ClientConfig>, String> {
    client_config(Some(Arc::new(bundled_roots())))
}

/// TLS that trusts `roots`; `None` accepts any certificate.
// `ureq` builds rustls with ring; the deprecation is about post-quantum key
// exchange, which the other provider would add at the cost of a second one.
#[allow(deprecated)]
pub(crate) fn client_config(
    roots: Option<Arc<rustls::RootCertStore>>,
) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|err| err.to_string())?;
    let config = match roots {
        Some(roots) => builder.with_root_certificates(roots).with_no_client_auth(),
        None => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny(provider)))
            .with_no_client_auth(),
    };
    Ok(Arc::new(config))
}

/// The proxy of the environment for `url`: `HTTPS_PROXY`/`HTTP_PROXY` by
/// scheme, else `ALL_PROXY`, unless `NO_PROXY` covers the host.
pub fn env_proxy(url: &url::Url, env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let var = |name: &str| {
        env(name)
            .or_else(|| env(&name.to_ascii_lowercase()))
            .filter(|v| !v.trim().is_empty())
    };
    let host = url
        .host_str()?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let port = url.port_or_known_default();
    let skipped = var("NO_PROXY").is_some_and(|list| {
        list.split(',').any(|entry| {
            let entry = entry.trim().to_ascii_lowercase();
            if entry == "*" {
                return true;
            }
            let (name, want) = match entry.rsplit_once(':') {
                Some((name, p)) if p.parse::<u16>().is_ok() => (name, p.parse().ok()),
                _ => (entry.as_str(), None),
            };
            let name = name.trim_start_matches("*").trim_start_matches('.');
            !name.is_empty()
                && (host == name || host.ends_with(&format!(".{name}")))
                && want.is_none_or(|w| Some(w) == port)
        })
    });
    if skipped {
        return None;
    }
    let specific = if url.scheme() == "https" {
        "HTTPS_PROXY"
    } else {
        "HTTP_PROXY"
    };
    var(specific).or_else(|| var("ALL_PROXY"))
}

/// `ureq` takes `[http://][user:pass@]host:port`.
fn proxy_of(request: &Request, url: &url::Url) -> Result<Option<ureq::Proxy>, Error> {
    let text = match &request.proxy {
        Some(p) => {
            let rest = p.url.trim();
            let rest = rest.strip_prefix("http://").unwrap_or(rest);
            let rest = rest.trim_end_matches('/');
            match &p.username {
                Some(user) => format!(
                    "http://{user}:{}@{rest}",
                    p.password.as_deref().unwrap_or("")
                ),
                None => format!("http://{rest}"),
            }
        }
        None => match env_proxy(url, |name| std::env::var(name).ok()) {
            Some(text) => text.trim_end_matches('/').to_owned(),
            None => return Ok(None),
        },
    };
    ureq::Proxy::new(&text)
        .map(Some)
        .map_err(|err| Error::Other(format!("Invalid proxy: {err}")))
}

/// Sends `request`, following redirects. `cancel` is checked between
/// blocks, and cancelling closes the connection. Finding the host, the first
/// contact with it, and plain `http` through a proxy end with the time limit.
pub fn send(request: &Request, cancel: &Hangup, roots: &Roots) -> Result<Response, Error> {
    let result = exchange(request, cancel, roots);
    cancel.done();
    // Its connection was closed: the error says nothing else.
    if cancel.cancelled() {
        return Err(Error::Cancelled);
    }
    result
}

/// `ureq` only hands over the connections of `https`, and [`Hangup`] needs
/// those of `http` too: the same request with the other scheme.
fn as_https(url: &url::Url) -> Option<url::Url> {
    let mut other = url.clone();
    other.set_scheme("https").ok()?;
    other.set_port(url.port_or_known_default()).ok()?;
    Some(other)
}

fn exchange(request: &Request, cancel: &Hangup, roots: &Roots) -> Result<Response, Error> {
    let started = Instant::now();
    let deadline = started + request.timeout;
    let mut url = parse_url(&request.url)?;
    let mut method = request.method;
    let mut headers = request.headers.clone();
    let mut payload = request.payload.clone();
    let mut redirects = Vec::new();
    loop {
        if cancel.cancelled() {
            return Err(Error::Cancelled);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout);
        }
        let mut agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(left)
            .try_proxy_from_env(false);
        let proxy = proxy_of(request, &url)?;
        let mut target = url.clone();
        let mut call_headers = headers.clone();
        if url.scheme() == "https" {
            agent = agent.tls_connector(cancel.connector(tls_config(request, roots)?));
        } else if proxy.is_none()
            && let Some(other) = as_https(&url)
        {
            agent = agent.tls_connector(cancel.plain());
            target = other;
            if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("host")) {
                let host = url.host_str().unwrap_or_default();
                let host = match url.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_owned(),
                };
                call_headers.push(("Host".to_owned(), host));
            }
        }
        if let Some(proxy) = proxy {
            agent = agent.proxy(proxy);
        }
        let call = build(&agent.build(), method, &target, &call_headers);
        let reply = match dispatch(call, &payload) {
            Ok(reply) => reply,
            Err(Fail::Body(err)) => return Err(Error::Other(err.to_string())),
            Err(Fail::Ureq(err)) => match *err {
                ureq::Error::Status(_, reply) => reply,
                ureq::Error::Transport(err) => {
                    let text = err.to_string().replace(target.as_str(), url.as_str());
                    return Err(classify(&text, Instant::now() >= deadline));
                }
            },
        };
        let status = reply.status();
        let location = reply.header("location").map(str::to_owned);
        if request.follow_redirects
            && matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = location
        {
            if redirects.len() as u32 >= request.max_redirects {
                return Err(Error::Other(format!(
                    "Too many redirects (more than {})",
                    request.max_redirects
                )));
            }
            let next = url
                .join(&location)
                .map_err(|err| Error::Other(format!("Bad redirect to {location}: {err}")))?;
            if next.origin() != url.origin() {
                headers.retain(|(n, _)| {
                    !["authorization", "cookie", "proxy-authorization"]
                        .iter()
                        .any(|s| n.eq_ignore_ascii_case(s))
                });
            }
            let to_get = (status == 303 && method != Method::Head)
                || (matches!(status, 301 | 302) && method == Method::Post);
            if to_get {
                method = Method::Get;
                payload = Payload::None;
                headers.retain(|(n, _)| !n.eq_ignore_ascii_case("content-type"));
            }
            url = next;
            redirects.push(url.to_string());
            continue;
        }
        let mut response = Response {
            status,
            status_text: reply.status_text().to_owned(),
            headers: response_headers(&reply),
            redirects,
            ..Response::default()
        };
        if method != Method::Head {
            receive(reply, request, cancel, deadline, &mut response)?;
        }
        response.elapsed = started.elapsed();
        return Ok(response);
    }
}

fn parse_url(text: &str) -> Result<url::Url, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Other("The URL is empty".to_owned()));
    }
    let full = if text.contains("://") {
        text.to_owned()
    } else {
        format!("http://{text}")
    };
    let url = url::Url::parse(&full).map_err(|err| Error::Other(format!("Invalid URL: {err}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::Other(format!(
            "Only http and https are supported, not {}",
            url.scheme()
        )));
    }
    Ok(url)
}

fn build(
    agent: &ureq::Agent,
    method: Method,
    url: &url::Url,
    headers: &[(String, String)],
) -> ureq::Request {
    let mut call = agent.request_url(method.as_str(), url);
    let mut seen: Vec<String> = Vec::new();
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        // `set` replaces: repeated headers are joined.
        if seen.contains(&lower) {
            let joined = format!("{}, {value}", call.header(name).unwrap_or_default());
            call = call.set(name, &joined);
        } else {
            call = call.set(name, value);
            seen.push(lower);
        }
    }
    if !seen.iter().any(|n| n == "user-agent") {
        call = call.set("User-Agent", concat!("xlr8/", env!("CARGO_PKG_VERSION")));
    }
    call
}

enum Fail {
    Ureq(Box<ureq::Error>),
    /// The body's file cannot be read.
    Body(io::Error),
}

fn dispatch(call: ureq::Request, payload: &Payload) -> Result<ureq::Response, Fail> {
    let named = |path: &Path, err: io::Error| {
        Fail::Body(io::Error::new(
            err.kind(),
            format!("{}: {err}", path.display()),
        ))
    };
    let result = match payload {
        Payload::None => call.call(),
        Payload::Bytes(bytes) => call.send_bytes(bytes),
        Payload::File(path) => {
            let file = File::open(path).map_err(|err| named(path, err))?;
            let length = file.metadata().map_err(|err| named(path, err))?.len();
            call.set("Content-Length", &length.to_string()).send(file)
        }
        Payload::Multipart(parts) => {
            let body = Multipart::new(parts).map_err(Fail::Body)?;
            call.set("Content-Type", &body.content_type())
                .set("Content-Length", &body.length.to_string())
                .send(body)
        }
    };
    result.map_err(|err| Fail::Ureq(Box::new(err)))
}

fn response_headers(reply: &ureq::Response) -> Vec<(String, String)> {
    let mut names = reply.headers_names();
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.to_ascii_lowercase()));
    names
        .iter()
        .flat_map(|name| {
            reply
                .all(name)
                .into_iter()
                .map(|value| (name.clone(), value.to_owned()))
        })
        .collect()
}

fn receive(
    reply: ureq::Response,
    request: &Request,
    cancel: &Hangup,
    deadline: Instant,
    response: &mut Response,
) -> Result<(), Error> {
    match &request.save_to {
        // What the file held stays until the download ends well.
        Some(path) => crate::files::ops::replace_file(path, |file| {
            read_body(reply, request, cancel, deadline, response, Some(file))
        }),
        None => read_body(reply, request, cancel, deadline, response, None),
    }
}

fn read_body(
    reply: ureq::Response,
    request: &Request,
    cancel: &Hangup,
    deadline: Instant,
    response: &mut Response,
    mut file: Option<&File>,
) -> Result<(), Error> {
    let mut reader = reply.into_reader();
    let mut block = vec![0; BLOCK];
    loop {
        if cancel.cancelled() {
            return Err(Error::Cancelled);
        }
        let n = match reader.read(&mut block) {
            // Outside Windows a connection closed by `cancel` looks like the end.
            Ok(0) if cancel.cancelled() => return Err(Error::Cancelled),
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(classify(&err.to_string(), Instant::now() >= deadline)),
        };
        match &mut file {
            Some(file) => {
                file.write_all(&block[..n])
                    .map_err(|err| Error::Other(err.to_string()))?;
                response.size += n as u64;
            }
            None => {
                let room = request.max_bytes.saturating_sub(response.size);
                let keep = (n as u64).min(room) as usize;
                response.body.extend_from_slice(&block[..keep]);
                response.size += keep as u64;
                if keep < n {
                    response.truncated = true;
                    break;
                }
            }
        }
    }
    Ok(())
}

fn classify(message: &str, past_deadline: bool) -> Error {
    let lower = message.to_ascii_lowercase();
    if past_deadline || lower.contains("timed out") {
        Error::Timeout
    } else if lower.contains("certificate") {
        let why = if lower.contains("unknownissuer") || lower.contains("unknown issuer") {
            "the certificate's issuer is not trusted (self-signed?)"
        } else if lower.contains("notvalidforname") || lower.contains("not valid for name") {
            "the certificate is not valid for this host"
        } else if lower.contains("expired") {
            "the certificate has expired"
        } else {
            message
        };
        Error::Tls(why.to_owned())
    } else {
        Error::Other(message.to_owned())
    }
}

/// A local server for the tests: answers each connection with what `reply`
/// makes of the request (head and body).
#[cfg(test)]
pub(crate) fn test_server(
    reply: impl Fn(String, Vec<u8>, &mut std::net::TcpStream) + Send + Sync + 'static,
) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let reply = Arc::new(reply);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let reply = Arc::clone(&reply);
            std::thread::spawn(move || {
                let mut stream = stream;
                if let Some((head, body)) = read_request(&mut stream) {
                    reply(head, body, &mut stream);
                }
            });
        }
    });
    url
}

/// The head and body (`Content-Length`) of one request, for the local
/// servers of the tests and of `--bench api`.
pub(crate) fn read_request(stream: &mut std::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut data = Vec::new();
    let mut block = [0; 8192];
    loop {
        let n = stream.read(&mut block).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&block[..n]);
        let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&data[..at]).into_owned();
        let length: usize = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.trim().parse().ok())
            .unwrap_or(0);
        let mut body = data.split_off(at + 4);
        while body.len() < length {
            let n = stream.read(&mut block).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&block[..n]);
        }
        return Some((head, body));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(url: &str) -> Result<Response, Error> {
        send(
            &Request::new(Method::Get, url),
            &Hangup::default(),
            &Roots::default(),
        )
    }

    fn answer(stream: &mut std::net::TcpStream, status: &str, headers: &str, body: &[u8]) {
        let head = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
    }

    #[test]
    fn status_headers_and_body() {
        let base = test_server(|head, body, s| {
            let echo = format!("{head}|{}", String::from_utf8_lossy(&body));
            answer(s, "404 Not Found", "X-A: 1\r\nX-A: 2\r\n", echo.as_bytes());
        });
        let mut request = Request::new(Method::Post, &format!("{base}/p?q=a b"));
        request.headers = vec![("X-Test".to_owned(), "yes".to_owned())];
        request.payload = Payload::Bytes(b"hello".to_vec());
        let response = send(&request, &Hangup::default(), &Roots::default()).expect("sent");
        assert_eq!(response.status, 404);
        assert_eq!(response.status_text, "Not Found");
        let echo = String::from_utf8(response.body.clone()).expect("utf8");
        assert!(echo.starts_with("POST /p?q=a%20b HTTP/1.1"), "{echo}");
        assert!(
            echo.contains("X-Test: yes") && echo.ends_with("|hello"),
            "{echo}"
        );
        assert!(echo.contains(concat!("User-Agent: xlr8/", env!("CARGO_PKG_VERSION"))));
        let repeated: Vec<_> = response
            .headers
            .iter()
            .filter(|(n, _)| n == "x-a")
            .collect();
        assert_eq!(repeated.len(), 2);
        assert_eq!(response.size, response.body.len() as u64);
    }

    #[test]
    fn redirects_are_followed_and_listed() {
        let base = test_server(|head, _, s| {
            let n: u32 = head
                .split_whitespace()
                .nth(1)
                .and_then(|p| p.trim_start_matches('/').parse().ok())
                .unwrap_or(0);
            if n > 0 {
                let location = format!("Location: /{}\r\n", n - 1);
                answer(s, "302 Found", &location, b"");
            } else {
                answer(s, "200 OK", "", b"end");
            }
        });
        let response = get(&format!("{base}/3")).expect("sent");
        assert_eq!((response.status, response.redirects.len()), (200, 3));
        let mut request = Request::new(Method::Get, &format!("{base}/3"));
        request.follow_redirects = false;
        let response = send(&request, &Hangup::default(), &Roots::default()).expect("sent");
        assert_eq!((response.status, response.redirects.len()), (302, 0));
        request.follow_redirects = true;
        request.max_redirects = 2;
        let err = send(&request, &Hangup::default(), &Roots::default()).expect_err("too many");
        assert!(err.to_string().contains("redirects"), "{err}");
    }

    #[test]
    fn time_limit_truncation_and_save_to_file() {
        let base = test_server(|head, _, s| {
            if head.contains("/slow") {
                std::thread::sleep(Duration::from_secs(2));
            }
            answer(s, "200 OK", "", &[b'a'; 200_000]);
        });
        let mut request = Request::new(Method::Get, &format!("{base}/slow"));
        request.timeout = Duration::from_millis(200);
        let cancel = Hangup::default();
        let err = send(&request, &cancel, &Roots::default()).expect_err("slow");
        assert_eq!(err, Error::Timeout);

        let mut request = Request::new(Method::Get, &base);
        request.max_bytes = 100_000;
        let response = send(&request, &cancel, &Roots::default()).expect("sent");
        assert!(response.truncated);
        assert_eq!((response.body.len(), response.size), (100_000, 100_000));

        let dir = crate::api::store::TempDir::new("http");
        request.save_to = Some(dir.0.join("out"));
        let response = send(&request, &cancel, &Roots::default()).expect("sent");
        assert!(!response.truncated && response.body.is_empty());
        assert_eq!(response.size, 200_000);
        let saved = std::fs::metadata(dir.0.join("out")).expect("file").len();
        assert_eq!(saved, 200_000);
    }

    #[test]
    fn cancelling_ends_a_request_without_answer() {
        let base = test_server(|_, _, _| std::thread::sleep(Duration::from_secs(20)));
        let cancel = Hangup::default();
        let other = cancel.clone();
        let started = Instant::now();
        let request = Request::new(Method::Get, &base);
        let sent = std::thread::spawn(move || send(&request, &other, &Roots::default()));
        std::thread::sleep(Duration::from_millis(150));
        cancel.cancel();
        assert_eq!(sent.join().expect("join"), Err(Error::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_plain_request_says_its_own_host() {
        let base = test_server(|head, _, s| answer(s, "200 OK", "", head.as_bytes()));
        let response = get(&base).expect("sent");
        let head = String::from_utf8_lossy(&response.body).into_owned();
        let host = base.trim_start_matches("http://");
        assert!(head.contains(&format!("Host: {host}\r\n")), "{head}");
        assert_eq!(head.matches("Host:").count(), 1);
        let default = as_https(&url::Url::parse("http://a.com/x").expect("url"));
        assert_eq!(default.expect("url").as_str(), "https://a.com:80/x");
        // The other scheme stays out of the errors.
        let err = get("http://127.0.0.1:1/x").expect_err("closed").to_string();
        assert!(!err.contains("https"), "{err}");
    }

    #[test]
    fn cancelling_stops_the_download() {
        let base = test_server(|_, _, s| {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let block = [0; 4096];
            while s.write_all(&block).is_ok() {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let cancel = Hangup::default();
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            flag.cancel();
        });
        let started = Instant::now();
        let mut request = Request::new(Method::Get, &base);
        let dir = crate::api::store::TempDir::new("cancel");
        let out = dir.0.join("out");
        std::fs::write(&out, "before").expect("write");
        request.save_to = Some(out.clone());
        assert_eq!(
            send(&request, &cancel, &Roots::default()),
            Err(Error::Cancelled)
        );
        // Half a download replaces nothing and leaves nothing.
        assert_eq!(std::fs::read(&out).expect("read"), b"before");
        assert_eq!(std::fs::read_dir(&dir.0).expect("dir").count(), 1);
        assert!(started.elapsed() < Duration::from_millis(1_000));
    }

    #[test]
    fn files_and_multipart_arrive() {
        let base = test_server(|_, body, s| answer(s, "200 OK", "", &body));
        let dir = crate::api::store::TempDir::new("upload");
        let path = dir.0.join("f.bin");
        std::fs::write(&path, vec![7; 100_000]).expect("write");
        let mut request = Request::new(Method::Put, &base);
        request.payload = Payload::File(path.clone());
        let cancel = Hangup::default();
        let response = send(&request, &cancel, &Roots::default()).expect("sent");
        assert_eq!(response.body, vec![7; 100_000]);
        request.payload = Payload::Multipart(vec![Part::File {
            name: "up".to_owned(),
            path,
        }]);
        let response = send(&request, &cancel, &Roots::default()).expect("sent");
        assert!(response.body.len() > 100_000);
        request.payload = Payload::File(dir.0.join("missing"));
        assert!(send(&request, &cancel, &Roots::default()).is_err());
    }

    #[test]
    fn environment_proxies() {
        let env = |name: &str| match name {
            "https_proxy" => Some("http://secure:1".to_owned()),
            "ALL_PROXY" => Some("all:2".to_owned()),
            "NO_PROXY" => Some("localhost,.corp.com, 10.0.0.1:81".to_owned()),
            _ => None,
        };
        let proxy = |u: &str| env_proxy(&url::Url::parse(u).expect("url"), env);
        assert_eq!(proxy("https://a.com").as_deref(), Some("http://secure:1"));
        assert_eq!(proxy("http://a.com").as_deref(), Some("all:2"));
        assert_eq!(proxy("http://localhost:3000"), None);
        assert_eq!(proxy("http://api.corp.com"), None);
        assert_eq!(proxy("http://10.0.0.1:81"), None);
        assert!(proxy("http://10.0.0.1:82").is_some());
    }

    #[test]
    fn a_plain_request_goes_through_the_project_proxy() {
        let proxy = test_server(|head, _, s| answer(s, "200 OK", "", head.as_bytes()));
        let mut request = Request::new(Method::Get, "http://example.invalid/x");
        request.proxy = Some(Proxy {
            url: proxy,
            username: None,
            password: None,
        });
        let response =
            send(&request, &Hangup::default(), &Roots::default()).expect("through proxy");
        let head = String::from_utf8_lossy(&response.body).into_owned();
        assert!(head.contains("example.invalid"), "{head}");
    }

    #[test]
    fn plain_http_loads_no_certificates() {
        let base = test_server(|_, _, s| answer(s, "200 OK", "", b""));
        let roots = Roots::default();
        send(
            &Request::new(Method::Get, &base),
            &Hangup::default(),
            &roots,
        )
        .expect("sent");
        assert!(!roots.loaded());
    }
}
