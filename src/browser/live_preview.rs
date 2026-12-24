//! Pure-Rust local HTTP static server for HTML/CSS/JS Live Preview (SPEC 25).
//!
//! - Lazily started on `127.0.0.1:0` (ephemeral port) only while a Live Preview
//!   is active; a single server instance per `xlr8` process retargets when
//!   previewing another `.html`/`.htm` file and shuts down cleanly on drop.
//! - Sandboxed strictly to the canonical parent folder of the previewed HTML
//!   file (`canonicalize()` + `starts_with(&root)`), blocking `..` and symlink
//!   escapes with `403 Forbidden`.
//! - Serves static assets with `Cache-Control: no-store` and injects a tiny
//!   EventSource (`/__xlr8_reload`) client into served HTML so both the
//!   integrated browser and the system browser reload automatically on save or
//!   on-disk change.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Maximum number of asset subdirectories tracked for `DirWatcher`.
const MAX_WATCHED_SUBDIRS: usize = 32;

/// Small SSE live-reload client injected into served HTML documents.
const RELOAD_SCRIPT: &str = r#"<script>(function(){try{var es=new EventSource("/__xlr8_reload");es.onmessage=function(){location.reload();};}catch(e){}})();</script>"#;

/// Returns `true` for `.html` and `.htm` files (case-insensitive).
pub fn is_html_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// Canonical root directory and entry HTML file currently served.
#[derive(Debug, Clone)]
pub struct LivePreviewTarget {
    pub root: PathBuf,
    pub entry_name: String,
    pub entry_path: PathBuf,
}

impl LivePreviewTarget {
    fn from_entry(entry: &Path) -> Result<Self, String> {
        let entry_path = entry
            .canonicalize()
            .map_err(|e| format!("Cannot resolve {}: {e}", entry.display()))?;
        if !entry_path.is_file() {
            return Err(format!("Not a file: {}", entry_path.display()));
        }
        let root = entry_path
            .parent()
            .ok_or_else(|| "HTML file has no parent directory".to_owned())?
            .to_path_buf();
        let file_name = entry_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Invalid HTML filename".to_owned())?;
        Ok(Self {
            root,
            entry_name: percent_encode_segment(file_name),
            entry_path,
        })
    }
}

/// Lazily spawned local HTTP server on `127.0.0.1:0` for Live Preview.
pub struct LivePreviewServer {
    port: u16,
    target: Arc<RwLock<LivePreviewTarget>>,
    reload_seq: Arc<AtomicU64>,
    watched_subdirs: Arc<Mutex<Vec<PathBuf>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LivePreviewServer {
    /// Starts the local HTTP server rooted at `entry`'s parent directory.
    pub fn start(entry: &Path) -> Result<Self, String> {
        let target = LivePreviewTarget::from_entry(entry)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("Cannot bind local preview server: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Cannot read preview server port: {e}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Cannot configure preview listener: {e}"))?;

        let target = Arc::new(RwLock::new(target));
        let reload_seq = Arc::new(AtomicU64::new(0));
        let watched_subdirs = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let t_target = Arc::clone(&target);
        let t_seq = Arc::clone(&reload_seq);
        let t_subdirs = Arc::clone(&watched_subdirs);
        let t_stop = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("html-preview".to_owned())
            .spawn(move || serve_loop(listener, t_target, t_seq, t_subdirs, t_stop))
            .map_err(|e| format!("Cannot spawn html-preview thread: {e}"))?;

        Ok(Self {
            port,
            target,
            reload_seq,
            watched_subdirs,
            stop,
            handle: Some(handle),
        })
    }

    /// Switches the served root and entry HTML file to `entry` and returns its URL.
    pub fn set_target(&self, entry: &Path) -> Result<String, String> {
        let next = LivePreviewTarget::from_entry(entry)?;
        let entry_name = next.entry_name.clone();
        if let Ok(mut guard) = self.target.write() {
            *guard = next;
        }
        if let Ok(mut dirs) = self.watched_subdirs.lock() {
            dirs.clear();
        }
        Ok(format!("http://127.0.0.1:{}/{entry_name}", self.port))
    }

    /// Full localhost URL of the currently previewed HTML file.
    pub fn url(&self) -> String {
        let entry_name = self
            .target
            .read()
            .map(|t| t.entry_name.clone())
            .unwrap_or_default();
        format!("http://127.0.0.1:{}/{entry_name}", self.port)
    }

    /// Origin prefix (`http://127.0.0.1:<port>/`) of this server.
    pub fn origin_prefix(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    /// Canonical root directory currently served.
    pub fn root(&self) -> PathBuf {
        self.target
            .read()
            .map(|t| t.root.clone())
            .unwrap_or_default()
    }

    /// Root directory plus any served asset subdirectories (bounded) for `DirWatcher`.
    pub fn watched_dirs(&self) -> Vec<PathBuf> {
        let mut out = vec![self.root()];
        if let Ok(subdirs) = self.watched_subdirs.lock() {
            for dir in subdirs.iter() {
                if !out.contains(dir) {
                    out.push(dir.clone());
                }
            }
        }
        out
    }

    /// Returns `true` if `path` lies inside the served root directory.
    pub fn contains_path(&self, path: &Path) -> bool {
        let root = self.root();
        if root.as_os_str().is_empty() {
            return false;
        }
        if let Ok(canon) = path.canonicalize() {
            return canon.starts_with(&root);
        }
        path.starts_with(&root)
    }

    /// Signals all connected SSE clients to reload.
    pub fn notify_reload(&self) {
        self.reload_seq.fetch_add(1, Ordering::Release);
    }
}

impl Drop for LivePreviewServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve_loop(
    listener: TcpListener,
    target: Arc<RwLock<LivePreviewTarget>>,
    reload_seq: Arc<AtomicU64>,
    watched_subdirs: Arc<Mutex<Vec<PathBuf>>>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let target = Arc::clone(&target);
                let reload_seq = Arc::clone(&reload_seq);
                let watched_subdirs = Arc::clone(&watched_subdirs);
                let stop = Arc::clone(&stop);
                let _ = thread::Builder::new()
                    .name("html-preview-req".to_owned())
                    .spawn(move || {
                        handle_connection(stream, &target, &reload_seq, &watched_subdirs, &stop);
                    });
            }
            Err(ref err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    target: &RwLock<LivePreviewTarget>,
    reload_seq: &AtomicU64,
    watched_subdirs: &Mutex<Vec<PathBuf>>,
    stop: &AtomicBool,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut request_line = String::new();
    {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
            return;
        }
        // Drain remaining request headers until empty line.
        let mut line = String::new();
        for _ in 0..64 {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line == "\r\n" || line == "\n" => break,
                Ok(_) => {}
            }
        }
    }

    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        return;
    };
    let Some(raw_target) = parts.next() else {
        return;
    };
    if method != "GET" && method != "HEAD" {
        write_status(&mut stream, "405 Method Not Allowed", "Method Not Allowed");
        return;
    }

    let path_only = raw_target.split('?').next().unwrap_or("/");
    if path_only == "/__xlr8_reload" {
        handle_sse(&mut stream, reload_seq, stop);
        return;
    }

    let Ok(snap) = target.read().map(|t| t.clone()) else {
        write_status(
            &mut stream,
            "500 Internal Server Error",
            "Internal Server Error",
        );
        return;
    };

    let decoded = match percent_decode(path_only) {
        Some(p) => p,
        None => {
            write_status(&mut stream, "400 Bad Request", "Bad Request");
            return;
        }
    };

    let rel = decoded.trim_start_matches('/');
    let candidate = if rel.is_empty() {
        snap.entry_path.clone()
    } else {
        let mut clean = PathBuf::new();
        for comp in Path::new(rel).components() {
            match comp {
                Component::Normal(seg) => clean.push(seg),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    write_status(&mut stream, "403 Forbidden", "Forbidden");
                    return;
                }
            }
        }
        snap.root.join(clean)
    };
    let mut canon = match candidate.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            write_status(&mut stream, "404 Not Found", "Not Found");
            return;
        }
    };
    if !canon.starts_with(&snap.root) {
        write_status(&mut stream, "403 Forbidden", "Forbidden");
        return;
    }
    if canon.is_dir() {
        let index = canon.join("index.html");
        match index.canonicalize() {
            Ok(p) if p.starts_with(&snap.root) && p.is_file() => canon = p,
            _ => {
                write_status(&mut stream, "404 Not Found", "Not Found");
                return;
            }
        }
    }

    // Track served asset subdirectories so DirWatcher reloads on CSS/JS edits.
    if let Some(parent) = canon.parent()
        && parent != snap.root
        && parent.starts_with(&snap.root)
        && let Ok(mut dirs) = watched_subdirs.lock()
        && dirs.len() < MAX_WATCHED_SUBDIRS
        && !dirs.iter().any(|d| d == parent)
    {
        dirs.push(parent.to_path_buf());
    }

    let Ok(bytes) = std::fs::read(&canon) else {
        write_status(&mut stream, "404 Not Found", "Not Found");
        return;
    };

    let content_type = match mime_type(&canon) {
        // The page says its own encoding.
        _ if is_html_path(&canon) && std::str::from_utf8(&bytes).is_err() => "text/html",
        known => known,
    };
    let body = if is_html_path(&canon) {
        inject_reload_script(bytes)
    } else {
        bytes
    };

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    if method == "GET" {
        let _ = stream.write_all(&body);
    }
    let _ = stream.flush();
}

fn handle_sse(stream: &mut TcpStream, reload_seq: &AtomicU64, stop: &AtomicBool) {
    let mut last = reload_seq.load(Ordering::Acquire);
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n: connected\n\n";
    if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    while !stop.load(Ordering::Acquire) {
        let current = reload_seq.load(Ordering::Acquire);
        if current != last {
            last = current;
            if stream.write_all(b"data: reload\n\n").is_err() || stream.flush().is_err() {
                break;
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
}

fn write_status(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn inject_reload_script(mut html: Vec<u8>) -> Vec<u8> {
    // The script is ASCII: UTF-16 cannot take it.
    if html.starts_with(&[0xFF, 0xFE]) || html.starts_with(&[0xFE, 0xFF]) {
        return html;
    }
    let lower = html.to_ascii_lowercase();
    let at = memchr::memmem::rfind(&lower, b"</body>")
        .or_else(|| memchr::memmem::rfind(&lower, b"</html>"))
        .unwrap_or(html.len());
    html.splice(at..at, RELOAD_SCRIPT.bytes());
    html
}

fn mime_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn percent_encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn http_get(port: u16, path: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("timeout");
        let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).expect("write");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read");
        resp
    }

    #[test]
    fn a_page_that_is_not_utf8_is_served() {
        let page = inject_reload_script(b"<BODY>caf\xe9</BODY></html>".to_vec());
        assert!(page.starts_with(b"<BODY>caf\xe9<script>"), "{page:?}");
        assert!(page.ends_with(b"</script></BODY></html>"));
        let utf16 = b"\xff\xfe<\0".to_vec();
        assert_eq!(inject_reload_script(utf16.clone()), utf16);
    }

    #[test]
    fn serves_html_css_js_blocks_traversal_and_delivers_sse_reload() {
        let base =
            std::env::temp_dir().join(format!("xlr8-live-preview-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let site = base.join("site");
        let css_dir = site.join("css");
        std::fs::create_dir_all(&css_dir).expect("mkdir");
        std::fs::write(base.join("secret.txt"), "top-secret").expect("write secret");
        let entry = site.join("index.html");
        std::fs::write(&entry, "<html><body><h1>Hi</h1></body></html>").expect("write html");
        std::fs::write(css_dir.join("app.css"), "body { color: red; }").expect("write css");
        std::fs::write(site.join("app.js"), "console.log(1);").expect("write js");

        let server = LivePreviewServer::start(&entry).expect("start server");
        let port = server.port;

        // HTML with MIME, no-store, and injected SSE script.
        let html_resp = http_get(port, "/index.html");
        assert!(html_resp.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(html_resp.contains("Content-Type: text/html; charset=utf-8"));
        assert!(html_resp.contains("Cache-Control: no-store"));
        assert!(html_resp.contains("/__xlr8_reload"));
        assert!(html_resp.contains("<h1>Hi</h1>"));

        // CSS in subdir records watched_subdirs and returns text/css.
        let css_resp = http_get(port, "/css/app.css");
        assert!(css_resp.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(css_resp.contains("Content-Type: text/css; charset=utf-8"));
        assert!(css_resp.contains("color: red"));
        assert!(server.watched_dirs().len() >= 2);

        // JS returns application/javascript.
        let js_resp = http_get(port, "/app.js");
        assert!(js_resp.contains("Content-Type: application/javascript; charset=utf-8"));

        // Path traversal is blocked with 403 and never leaks secret.txt.
        let trav = http_get(port, "/../secret.txt");
        assert!(trav.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{trav}");
        assert!(!trav.contains("top-secret"));
        let trav_enc = http_get(port, "/%2e%2e/secret.txt");
        assert!(
            trav_enc.starts_with("HTTP/1.1 403 Forbidden\r\n"),
            "{trav_enc}"
        );
        assert!(!trav_enc.contains("top-secret"));

        // SSE /__xlr8_reload sends `data: reload` after notify_reload().
        let mut sse = TcpStream::connect(("127.0.0.1", port)).expect("connect sse");
        sse.set_read_timeout(Some(Duration::from_secs(3)))
            .expect("sse timeout");
        sse.write_all(b"GET /__xlr8_reload HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .expect("write sse");
        let mut reader = BufReader::new(sse);
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).expect("read sse header");
            assert!(n > 0);
            if line == "\r\n" {
                break;
            }
        }
        // Read `: connected\n\n`
        line.clear();
        let _ = reader.read_line(&mut line);
        line.clear();
        let _ = reader.read_line(&mut line);

        server.notify_reload();
        line.clear();
        reader.read_line(&mut line).expect("read sse reload");
        assert_eq!(line, "data: reload\n");

        drop(reader);
        drop(server);
        // Clean shutdown: port is closed.
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
