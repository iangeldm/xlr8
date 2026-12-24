//! Lazy remote image fetcher (`md-fetch`) and 64 MB session LRU cache (SPEC 24).
//!
//! - Spawned lazily on the first remote image request (never created when
//!   `markdown.remote_images` is `false` or no remote image scrolls near view).
//! - At most 4 concurrent HTTP(S) downloads.
//! - 10 s timeout, 20 MB max download size, no cookies or credentials.
//! - Rasterizes SVG badges with `resvg` and decodes raster formats off UI thread.
//! - 64 MB in-memory LRU cache shared across all tabs for the session.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use image::imageops::{self, FilterType};
use winit::event_loop::EventLoopProxy;

use super::{ImageKey, MdImage};
use crate::event::UserEvent;
use crate::media::{DecodedImage, svg};
use crate::renderer::VRAM_BUDGET;

/// Thread name for the dispatcher.
pub const THREAD: &str = "md-fetch";
/// Maximum number of concurrent HTTP downloads.
pub const MAX_CONCURRENT: usize = 4;
/// Request timeout (10 s per SPEC 24).
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum response body size (20 MB per SPEC 24).
pub const MAX_BYTES: usize = 20 * 1024 * 1024;
/// In-memory LRU cache capacity (64 MB per SPEC 24).
pub const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Session-wide in-memory LRU cache of decoded remote images bounded by bytes.
#[derive(Debug)]
pub struct ImageLruCache {
    cap_bytes: usize,
    used_bytes: usize,
    clock: u64,
    entries: HashMap<String, CacheEntry>,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    image: MdImage,
    bytes: usize,
    last_used: u64,
}

impl ImageLruCache {
    pub fn new(cap_bytes: usize) -> Self {
        Self {
            cap_bytes,
            used_bytes: 0,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    /// Returns a cached image and refreshes its recency stamp.
    pub fn get(&mut self, url: &str) -> Option<MdImage> {
        let entry = self.entries.get_mut(url)?;
        self.clock = self.clock.wrapping_add(1);
        entry.last_used = self.clock;
        Some(entry.image.clone())
    }

    /// Inserts `image` for `url`, evicting least-recently-used entries until
    /// total bytes fit within `cap_bytes`. Images larger than `cap_bytes` are
    /// not cached.
    pub fn insert(&mut self, url: String, image: MdImage) {
        let bytes = image.image.pixels.len().max(1);
        if bytes > self.cap_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&url) {
            self.used_bytes = self.used_bytes.saturating_sub(prev.bytes);
        }
        while self.used_bytes + bytes > self.cap_bytes {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.used_bytes += bytes;
        self.entries.insert(
            url,
            CacheEntry {
                image,
                bytes,
                last_used: self.clock,
            },
        );
    }

    #[cfg(test)]
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

enum FetchMsg {
    Request { url: String, max_side: u32 },
    Done { url: String },
}

/// Handle to the lazily spawned `md-fetch` worker.
pub struct RemoteImageFetcher {
    tx: mpsc::Sender<FetchMsg>,
    cache: Arc<Mutex<ImageLruCache>>,
}

impl RemoteImageFetcher {
    /// Spawns `md-fetch`, delivering [`UserEvent::MarkdownImageReady`] via `proxy`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with(TIMEOUT, MAX_BYTES, MAX_CACHE_BYTES, move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    /// Spawns `md-fetch` with custom limits and event sink (used by tests).
    pub fn spawn_with<F>(timeout: Duration, max_bytes: usize, cache_bytes: usize, emit: F) -> Self
    where
        F: Fn(UserEvent) + Send + Sync + 'static,
    {
        let (tx, rx) = mpsc::channel::<FetchMsg>();
        let cache = Arc::new(Mutex::new(ImageLruCache::new(cache_bytes)));
        let loop_tx = tx.clone();
        let loop_cache = Arc::clone(&cache);
        let emit = Arc::new(emit);

        let _ = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                dispatcher_loop(rx, loop_tx, loop_cache, timeout, max_bytes, emit);
            });

        Self { tx, cache }
    }

    /// Requests a remote image; if already present in the 64 MB session LRU
    /// cache, returns it immediately without waking the network worker.
    pub fn fetch_or_cached(&self, url: String, max_side: u32) -> Option<MdImage> {
        if let Ok(mut guard) = self.cache.lock()
            && let Some(hit) = guard.get(&url)
        {
            return Some(hit);
        }
        let _ = self.tx.send(FetchMsg::Request { url, max_side });
        None
    }
}

fn dispatcher_loop<F>(
    rx: mpsc::Receiver<FetchMsg>,
    tx: mpsc::Sender<FetchMsg>,
    cache: Arc<Mutex<ImageLruCache>>,
    timeout: Duration,
    max_bytes: usize,
    emit: Arc<F>,
) where
    F: Fn(UserEvent) + Send + Sync + 'static,
{
    let mut queued: VecDeque<(String, u32)> = VecDeque::new();
    let mut in_flight: HashSet<String> = HashSet::new();
    let mut active = 0usize;
    let agent = Arc::new(ureq::AgentBuilder::new().timeout(timeout).build());
    let (work_tx, work_rx) = mpsc::channel::<(String, u32)>();
    let work_rx = Arc::new(Mutex::new(work_rx));
    let mut workers_spawned = 0usize;

    while let Ok(msg) = rx.recv() {
        match msg {
            FetchMsg::Request { url, max_side } => {
                if !in_flight.insert(url.clone()) {
                    continue;
                }
                queued.push_back((url, max_side));
            }
            FetchMsg::Done { url } => {
                in_flight.remove(&url);
                active = active.saturating_sub(1);
            }
        }

        while active < MAX_CONCURRENT {
            let Some((url, max_side)) = queued.pop_front() else {
                break;
            };
            // Double-check cache in case another request populated it meanwhile.
            if let Ok(mut guard) = cache.lock()
                && let Some(hit) = guard.get(&url)
            {
                in_flight.remove(&url);
                emit(UserEvent::MarkdownImageReady {
                    key: ImageKey::Remote(url),
                    result: Ok(hit),
                });
                continue;
            }
            if workers_spawned < MAX_CONCURRENT && active >= workers_spawned {
                workers_spawned += 1;
                let rx_shared = Arc::clone(&work_rx);
                let done_tx = tx.clone();
                let cache_ref = Arc::clone(&cache);
                let emit_ref = Arc::clone(&emit);
                let agent_ref = Arc::clone(&agent);
                let _ = thread::Builder::new()
                    .name(format!("md-fetch-{workers_spawned}"))
                    .spawn(move || {
                        loop {
                            let job = {
                                let Ok(guard) = rx_shared.lock() else {
                                    break;
                                };
                                guard.recv()
                            };
                            let Ok((url, max_side)) = job else {
                                break;
                            };
                            let result =
                                download_and_decode_with(&agent_ref, &url, max_side, max_bytes);
                            if let Ok(ref img) = result
                                && let Ok(mut guard) = cache_ref.lock()
                            {
                                guard.insert(url.clone(), img.clone());
                            }
                            emit_ref(UserEvent::MarkdownImageReady {
                                key: ImageKey::Remote(url.clone()),
                                result,
                            });
                            let _ = done_tx.send(FetchMsg::Done { url });
                        }
                    });
            }
            active += 1;
            let _ = work_tx.send((url, max_side));
        }
    }
}

/// Downloads an `http(s)` image with timeout and byte limit, then decodes
/// raster or SVG bytes off the UI thread.
#[cfg(test)]
fn download_and_decode(
    url: &str,
    max_side: u32,
    timeout: Duration,
    max_bytes: usize,
) -> Result<MdImage, String> {
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    download_and_decode_with(&agent, url, max_side, max_bytes)
}

fn download_and_decode_with(
    agent: &ureq::Agent,
    url: &str,
    max_side: u32,
    max_bytes: usize,
) -> Result<MdImage, String> {
    if let Some(data) = strip_scheme(url, "data:") {
        let (content_type, bytes) = data_bytes(data)?;
        return decode(bytes, content_type.contains("svg"), max_side);
    }
    if strip_scheme(url, "http://")
        .or_else(|| strip_scheme(url, "https://"))
        .is_none()
    {
        return Err("Unsupported URL scheme".to_owned());
    }
    let resp = agent
        .get(url)
        .set("User-Agent", "xlr8-markdown-preview")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("The server answered {code}"),
            ureq::Error::Transport(e) => format!("No answer from the server: {}", e.kind()),
        })?;

    if let Some(len_hdr) = resp.header("Content-Length")
        && let Ok(len) = len_hdr.parse::<usize>()
        && len > max_bytes
    {
        return Err(format!(
            "Image exceeds {} MB limit",
            max_bytes / (1024 * 1024)
        ));
    }

    let content_type = resp.content_type().to_ascii_lowercase();
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Read error: {e}"))?;
    if bytes.len() > max_bytes {
        return Err("Image exceeds size limit".to_owned());
    }
    if bytes.is_empty() {
        return Err("Empty image response".to_owned());
    }

    let looks_svg = content_type.contains("svg")
        || url
            .split('?')
            .next()
            .is_some_and(|p| p.to_ascii_lowercase().ends_with(".svg"));
    decode(bytes, looks_svg, max_side)
}

fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let head = url.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme)
        .then(|| &url[scheme.len()..])
}

/// The type and the content of a `data:` address, without its scheme.
fn data_bytes(data: &str) -> Result<(String, Vec<u8>), String> {
    let (header, body) = data.split_once(',').ok_or("Incomplete data: address")?;
    let header = header.to_ascii_lowercase();
    let body = super::percent_decode(body);
    let bytes = if header.ends_with(";base64") {
        let body: String = body.split_ascii_whitespace().collect();
        STANDARD_NO_PAD
            .decode(body.trim_end_matches('='))
            .map_err(|_| "Broken data: address")?
    } else {
        body.into_bytes()
    };
    Ok((header, bytes))
}

fn decode(bytes: Vec<u8>, is_svg: bool, max_side: u32) -> Result<MdImage, String> {
    if is_svg || sniff_svg(&bytes) {
        let source =
            String::from_utf8(bytes).map_err(|_| "SVG response is not valid UTF-8".to_owned())?;
        let fonts = svg::system_fonts();
        svg::rasterize(&source, 2.0, &fonts, max_side.max(64), VRAM_BUDGET)
            .map(|(image, natural)| MdImage { image, natural })
    } else {
        decode_raster_bytes(&bytes, max_side.max(64))
    }
}

fn sniff_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let Ok(s) = std::str::from_utf8(head) else {
        return false;
    };
    let lower = s.to_ascii_lowercase();
    lower.contains("<svg")
}

fn decode_raster_bytes(bytes: &[u8], max_side: u32) -> Result<MdImage, String> {
    let dyn_img = image::load_from_memory(bytes).map_err(|e| format!("Decode error: {e}"))?;
    let mut rgba = dyn_img.to_rgba8();
    let natural = rgba.dimensions();
    let (w, h) = natural;
    if w > max_side || h > max_side {
        let scale = (max_side as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        rgba = imageops::resize(&rgba, nw, nh, FilterType::Triangle);
    }
    // Premultiply alpha after downscaling to match the renderer's pipeline.
    for pixel in rgba.pixels_mut() {
        let a = u16::from(pixel[3]);
        if a < 255 {
            for ch in &mut pixel.0[..3] {
                *ch = ((u16::from(*ch) * a + 127) / 255) as u8;
            }
        }
    }
    let (w, h) = rgba.dimensions();
    Ok(MdImage {
        image: DecodedImage {
            width: w,
            height: h,
            pixels: rgba.into_raw().into(),
        },
        natural,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn dummy_img(bytes: usize) -> MdImage {
        MdImage::from(DecodedImage {
            width: 1,
            height: (bytes / 4).max(1) as u32,
            pixels: vec![255u8; bytes].into(),
        })
    }

    #[test]
    fn data_addresses_need_no_request() {
        let open = |url: &str| download_and_decode(url, 512, Duration::from_millis(1), 1024);
        let gif = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
        assert_eq!(open(gif).expect("gif").natural, (1, 1));
        let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='8' height='4'%3E%3C/svg%3E";
        let svg = open(svg).expect("svg");
        assert_eq!((svg.natural, svg.image.width), ((8, 4), 16));
        assert!(open("data:image/png;base64").is_err());
        assert!(open("ftp://a.b/c.png").is_err());
    }

    #[test]
    fn lru_evicts_oldest_and_respects_byte_cap() {
        let mut cache = ImageLruCache::new(100);
        cache.insert("a".into(), dummy_img(40));
        cache.insert("b".into(), dummy_img(40));
        assert_eq!(cache.used_bytes(), 80);
        // Touch "a" so "b" becomes least-recently-used.
        assert!(cache.get("a").is_some());
        cache.insert("c".into(), dummy_img(40));
        assert_eq!(cache.len(), 2);
        assert!(cache.get("a").is_some());
        assert!(cache.get("c").is_some());
        assert!(cache.get("b").is_none());
        assert_eq!(cache.used_bytes(), 80);

        // Oversized entry (> cap) is ignored without evicting existing entries.
        cache.insert("huge".into(), dummy_img(200));
        assert_eq!(cache.len(), 2);
    }

    fn spawn_test_server(
        routes: Vec<(String, String, Vec<u8>, Duration)>,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().unwrap();
        let count = routes.len();
        let handle = thread::spawn(move || {
            for _ in 0..count {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 1024];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if let Some((_, ct, body, delay)) = routes.iter().find(|(p, _, _, _)| p == path) {
                    if !delay.is_zero() {
                        thread::sleep(*delay);
                    }
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn fetch_png_svg_oversize_and_404_against_local_server() {
        // Minimal valid 1x1 PNG.
        let mut png_bytes = Vec::new();
        {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
            let mut cursor = std::io::Cursor::new(&mut png_bytes);
            img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        }
        let svg_bytes =
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"80\" height=\"20\"><rect width=\"80\" height=\"20\" fill=\"#4c1\"/></svg>".to_vec();
        let big_bytes = vec![0u8; 4096];

        let (base, handle) = spawn_test_server(vec![
            (
                "/ok.png".into(),
                "image/png".into(),
                png_bytes,
                Duration::ZERO,
            ),
            (
                "/badge.svg".into(),
                "image/svg+xml".into(),
                svg_bytes,
                Duration::ZERO,
            ),
            (
                "/big.png".into(),
                "image/png".into(),
                big_bytes,
                Duration::ZERO,
            ),
            (
                "/missing.png".into(),
                "text/plain".into(),
                Vec::new(),
                Duration::ZERO,
            ),
        ]);

        let (tx, rx) = mpsc::channel();
        // Debug builds scanning system fonts for `/badge.svg` under parallel
        // test load on Windows CI can exceed 5 s; give the test headroom.
        let fetcher = RemoteImageFetcher::spawn_with(
            Duration::from_secs(20),
            1024, // 1 KB cap for test
            MAX_CACHE_BYTES,
            move |ev| {
                let _ = tx.send(ev);
            },
        );

        let url_png = format!("{base}/ok.png");
        let url_svg = format!("{base}/badge.svg");
        let url_big = format!("{base}/big.png");
        let url_404 = format!("{base}/notfound.png");

        assert!(fetcher.fetch_or_cached(url_png.clone(), 512).is_none());
        assert!(fetcher.fetch_or_cached(url_svg.clone(), 512).is_none());
        assert!(fetcher.fetch_or_cached(url_big.clone(), 512).is_none());
        assert!(fetcher.fetch_or_cached(url_404.clone(), 512).is_none());

        let mut results = HashMap::new();
        for _ in 0..4 {
            let ev = rx
                .recv_timeout(Duration::from_secs(20))
                .expect("fetch event");
            if let UserEvent::MarkdownImageReady {
                key: ImageKey::Remote(u),
                result,
            } = ev
            {
                results.insert(u, result);
            }
        }
        let _ = handle.join();

        let png = results.get(&url_png).unwrap().as_ref().expect("png ok");
        assert_eq!((png.image.width, png.natural), (2, (2, 2)));

        let svg_img = results.get(&url_svg).unwrap().as_ref().expect("svg ok");
        // Drawn larger than it says it is.
        assert_eq!((svg_img.image.width, svg_img.natural), (160, (80, 20)));

        assert!(results.get(&url_big).unwrap().is_err());
        assert!(results.get(&url_404).unwrap().is_err());

        // Subsequent fetch of ok.png hits the LRU cache synchronously.
        assert!(fetcher.fetch_or_cached(url_png, 512).is_some());
    }

    #[test]
    fn fetch_respects_timeout() {
        let (base, handle) = spawn_test_server(vec![(
            "/slow.png".into(),
            "image/png".into(),
            vec![1, 2, 3],
            Duration::from_millis(400),
        )]);
        let res = download_and_decode(
            &format!("{base}/slow.png"),
            512,
            Duration::from_millis(80),
            1024,
        );
        assert!(res.is_err());
        let _ = handle.join();
    }
}
