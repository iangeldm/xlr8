//! Pure-Rust Mermaid diagram renderer (`mermaid-svg` + `resvg`) and lazy
//! background worker `mermaid-worker` (SPEC 24).
//!
//! - Spawned lazily on the first Mermaid diagram that scrolls near view
//!   (never created when `markdown.mermaid` is `false` or no diagram is seen).
//! - Renders Mermaid syntax to SVG with colors derived from the app theme
//!   (transparent background) and rasterizes with `resvg`.
//! - Enforces a 2 s timeout per diagram and caches results by `hash(source, theme)`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use winit::event_loop::EventLoopProxy;

use crate::config::contrast::relative_luminance;
use crate::config::theme::{ResolvedUiTokens, Rgb, Theme};
use crate::event::UserEvent;
use crate::media::{DecodedImage, svg};
use crate::renderer::VRAM_BUDGET;

/// Thread name for the Mermaid worker.
pub const THREAD: &str = "mermaid-worker";
/// Per-diagram render timeout (2 s per SPEC 24).
pub const TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum cached rendered diagram pixels in memory per session (32 MB LRU).
pub const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;

/// Byte-bounded LRU cache for rendered Mermaid diagrams (SPEC 25).
#[derive(Debug)]
pub struct MermaidLruCache {
    cap_bytes: usize,
    used_bytes: usize,
    clock: u64,
    entries: HashMap<u64, (DecodedImage, usize, u64)>,
}

impl MermaidLruCache {
    pub fn new(cap_bytes: usize) -> Self {
        Self {
            cap_bytes,
            used_bytes: 0,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, hash: u64) -> Option<DecodedImage> {
        let entry = self.entries.get_mut(&hash)?;
        self.clock = self.clock.wrapping_add(1);
        entry.2 = self.clock;
        Some(entry.0.clone())
    }

    pub fn insert(&mut self, hash: u64, image: DecodedImage) {
        let bytes = image.pixels.len().max(1);
        if bytes > self.cap_bytes {
            return;
        }
        if let Some((_, prev_bytes, _)) = self.entries.remove(&hash) {
            self.used_bytes = self.used_bytes.saturating_sub(prev_bytes);
        }
        while self.used_bytes + bytes > self.cap_bytes {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, ts))| *ts)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some((_, removed_bytes, _)) = self.entries.remove(&oldest) {
                self.used_bytes = self.used_bytes.saturating_sub(removed_bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.used_bytes += bytes;
        self.entries.insert(hash, (image, bytes, self.clock));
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

/// App-theme colors projected onto a Mermaid diagram (transparent background).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MermaidThemeColors {
    pub dark: bool,
    pub fg: String,
    pub fg_muted: String,
    pub surface: String,
    pub surface_elevated: String,
    pub border: String,
    pub accent: String,
}

impl MermaidThemeColors {
    pub fn from_theme(theme: &Theme, tokens: &ResolvedUiTokens) -> Self {
        Self {
            dark: relative_luminance(theme.background) < 0.25,
            fg: hex(theme.foreground),
            fg_muted: hex(tokens.text_muted),
            surface: hex(tokens.surface),
            surface_elevated: hex(tokens.surface_elevated),
            border: hex(tokens.border),
            accent: hex(tokens.accent),
        }
    }

    pub fn to_mermaid_theme(&self) -> mermaid_svg::Theme {
        let mut t = if self.dark {
            mermaid_svg::Theme::dark()
        } else {
            mermaid_svg::Theme::default()
        };
        t.bg = Cow::Borrowed("none");
        t.fg = Cow::Owned(self.fg.clone());
        t.fg_muted = Cow::Owned(self.fg_muted.clone());
        t.flow_node_fill = Cow::Owned(self.surface.clone());
        t.flow_node_stroke = Cow::Owned(self.accent.clone());
        t.flow_edge_stroke = Cow::Owned(self.fg_muted.clone());
        t.flow_label_bg = Cow::Owned(self.surface_elevated.clone());
        t.flow_cluster_fill = Cow::Owned(self.surface.clone());
        t.flow_cluster_stroke = Cow::Owned(self.border.clone());
        t.actor_fill = Cow::Owned(self.surface.clone());
        t.actor_stroke = Cow::Owned(self.accent.clone());
        t.lifeline = Cow::Owned(self.border.clone());
        t.arrow_stroke = Cow::Owned(self.fg_muted.clone());
        t.note_fill = Cow::Owned(self.surface_elevated.clone());
        t.note_stroke = Cow::Owned(self.border.clone());
        t
    }
}

fn hex(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

/// Stable cache key combining diagram source and active theme colors.
pub fn diagram_hash(source: &str, colors: &MermaidThemeColors) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    colors.hash(&mut hasher);
    hasher.finish()
}

/// Renders a Mermaid diagram to RGBA pixels using `mermaid-svg` + `resvg`.
pub fn render_mermaid_to_image(
    source: &str,
    colors: &MermaidThemeColors,
    max_side: u32,
) -> Result<DecodedImage, String> {
    let theme = colors.to_mermaid_theme();
    let svg_str =
        mermaid_svg::render_with(source, &theme).map_err(|e| format!("Mermaid syntax: {e}"))?;
    let fonts = svg::system_fonts();
    svg::rasterize(&svg_str, 2.0, &fonts, max_side.max(128), VRAM_BUDGET).map(|(img, _)| img)
}

struct MermaidJob {
    hash: u64,
    source: Arc<str>,
    colors: MermaidThemeColors,
    max_side: u32,
}

/// Handle to the lazily spawned `mermaid-worker` thread.
pub struct MermaidWorker {
    tx: mpsc::Sender<MermaidJob>,
    cache: Arc<Mutex<MermaidLruCache>>,
}

impl MermaidWorker {
    /// Spawns `mermaid-worker`, delivering [`UserEvent::MermaidRendered`] via `proxy`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with(TIMEOUT, move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    /// Spawns `mermaid-worker` with a custom timeout and event sink (for tests).
    pub fn spawn_with<F>(timeout: Duration, emit: F) -> Self
    where
        F: Fn(UserEvent) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<MermaidJob>();
        let cache = Arc::new(Mutex::new(MermaidLruCache::new(MAX_CACHE_BYTES)));
        let loop_cache = Arc::clone(&cache);
        let _ = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || worker_loop(rx, loop_cache, timeout, emit));
        Self { tx, cache }
    }

    /// Returns a cached diagram synchronously if available, otherwise queues it.
    pub fn render_or_cached(
        &self,
        hash: u64,
        source: Arc<str>,
        colors: MermaidThemeColors,
        max_side: u32,
    ) -> Option<DecodedImage> {
        if let Ok(mut guard) = self.cache.lock()
            && let Some(img) = guard.get(hash)
        {
            return Some(img);
        }
        let _ = self.tx.send(MermaidJob {
            hash,
            source,
            colors,
            max_side,
        });
        None
    }
}

struct RenderRunner {
    req_tx: mpsc::Sender<(u64, Arc<str>, MermaidThemeColors, u32)>,
    res_rx: mpsc::Receiver<(u64, Result<DecodedImage, String>)>,
}

impl RenderRunner {
    fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<(u64, Arc<str>, MermaidThemeColors, u32)>();
        let (res_tx, res_rx) = mpsc::channel::<(u64, Result<DecodedImage, String>)>();
        let _ = thread::Builder::new()
            .name("mermaid-render".to_owned())
            .spawn(move || {
                while let Ok((job_gen, source, colors, max_side)) = req_rx.recv() {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        render_mermaid_to_image(&source, &colors, max_side)
                    }))
                    .unwrap_or_else(|_| Err("Mermaid renderer panicked".to_owned()));
                    if res_tx.send((job_gen, res)).is_err() {
                        break;
                    }
                }
            });
        Self { req_tx, res_rx }
    }
}

fn worker_loop<F>(
    rx: mpsc::Receiver<MermaidJob>,
    cache: Arc<Mutex<MermaidLruCache>>,
    timeout: Duration,
    emit: F,
) where
    F: Fn(UserEvent),
{
    let mut seen: HashSet<u64> = HashSet::new();
    let mut runner: Option<RenderRunner> = None;
    let mut generation: u64 = 0;

    while let Ok(job) = rx.recv() {
        if let Ok(mut guard) = cache.lock()
            && let Some(hit) = guard.get(job.hash)
        {
            emit(UserEvent::MermaidRendered {
                hash: job.hash,
                result: Ok(hit),
            });
            continue;
        }
        if !seen.insert(job.hash) {
            continue;
        }
        generation = generation.wrapping_add(1);
        let job_gen = generation;
        let active = runner.get_or_insert_with(RenderRunner::spawn);
        let result = if active
            .req_tx
            .send((job_gen, job.source, job.colors, job.max_side))
            .is_err()
        {
            runner = None;
            Err("Diagram render aborted".to_owned())
        } else {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                match active.res_rx.recv_timeout(remaining) {
                    Ok((got_gen, res)) if got_gen == job_gen => break res,
                    Ok(_) => continue,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // Detach the timed-out runner; a fresh one spawns on demand.
                        runner = None;
                        break Err("Diagram render timed out (2 s)".to_owned());
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        runner = None;
                        break Err("Diagram render aborted".to_owned());
                    }
                }
            }
        };
        if let Ok(ref img) = result
            && let Ok(mut guard) = cache.lock()
        {
            guard.insert(job.hash, img.clone());
        }
        seen.remove(&job.hash);
        emit(UserEvent::MermaidRendered {
            hash: job.hash,
            result,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_colors() -> MermaidThemeColors {
        MermaidThemeColors {
            dark: true,
            fg: "#e0e0e0".into(),
            fg_muted: "#909090".into(),
            surface: "#252526".into(),
            surface_elevated: "#2d2d30".into(),
            border: "#3e3e42".into(),
            accent: "#569cd6".into(),
        }
    }

    #[test]
    fn renders_four_required_diagram_types_with_theme_colors() {
        let colors = sample_colors();
        let samples = [
            "flowchart TD\nA[Start] --> B{Check}\nB -->|Yes| C[Done]",
            "sequenceDiagram\nAlice->>Bob: Hi\nBob-->>Alice: Hello",
            "classDiagram\nclass Animal { +String name }\nAnimal <|-- Dog",
            "stateDiagram-v2\n[*] --> Idle\nIdle --> Active : run\nActive --> [*]",
        ];
        for src in samples {
            let img = render_mermaid_to_image(src, &colors, 1024)
                .unwrap_or_else(|e| panic!("failed for `{src}`: {e}"));
            assert!(img.width > 0 && img.height > 0);
            assert!(!img.pixels.is_empty());
        }
    }

    #[test]
    fn invalid_diagram_returns_error() {
        let res = render_mermaid_to_image("notADiagramType\nfoo --> bar", &sample_colors(), 512);
        assert!(res.is_err());
    }

    #[test]
    fn worker_emits_rendered_event_and_caches_by_hash() {
        let (tx, rx) = mpsc::channel();
        // Debug builds scanning system fonts under parallel test load on macOS
        // can exceed the 2 s runtime timeout; give the test generous headroom.
        let worker = MermaidWorker::spawn_with(Duration::from_secs(15), move |ev| {
            let _ = tx.send(ev);
        });
        let colors = sample_colors();
        let src: Arc<str> = Arc::from("graph LR\nA --> B");
        let h = diagram_hash(&src, &colors);
        assert!(
            worker
                .render_or_cached(h, src.clone(), colors.clone(), 512)
                .is_none()
        );
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("event");
        match ev {
            UserEvent::MermaidRendered { hash, result } => {
                assert_eq!(hash, h);
                assert!(result.is_ok(), "mermaid render failed: {result:?}");
            }
            other => panic!("unexpected: {other:?}"),
        }
        // Second request hits in-memory cache synchronously.
        assert!(worker.render_or_cached(h, src, colors, 512).is_some());
    }

    #[test]
    fn mermaid_lru_cache_evicts_oldest_under_byte_cap() {
        let mut cache = MermaidLruCache::new(100);
        let make = |bytes: usize| DecodedImage {
            width: 1,
            height: 1,
            pixels: vec![0u8; bytes].into(),
        };
        cache.insert(1, make(40));
        cache.insert(2, make(40));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.used_bytes(), 80);
        // Touch key 1 so key 2 becomes LRU.
        assert!(cache.get(1).is_some());
        cache.insert(3, make(40));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.used_bytes(), 80);
        assert!(cache.get(1).is_some());
        assert!(cache.get(2).is_none());
        assert!(cache.get(3).is_some());
    }
}
