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
/// Maximum cached rendered diagrams in memory per session.
const MAX_CACHED_DIAGRAMS: usize = 64;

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
    cache: Arc<Mutex<HashMap<u64, DecodedImage>>>,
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
        let cache = Arc::new(Mutex::new(HashMap::new()));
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
        if let Ok(guard) = self.cache.lock()
            && let Some(img) = guard.get(&hash)
        {
            return Some(img.clone());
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

fn worker_loop<F>(
    rx: mpsc::Receiver<MermaidJob>,
    cache: Arc<Mutex<HashMap<u64, DecodedImage>>>,
    timeout: Duration,
    emit: F,
) where
    F: Fn(UserEvent),
{
    let mut seen: HashSet<u64> = HashSet::new();
    while let Ok(job) = rx.recv() {
        if let Ok(guard) = cache.lock()
            && let Some(hit) = guard.get(&job.hash)
        {
            emit(UserEvent::MermaidRendered {
                hash: job.hash,
                result: Ok(hit.clone()),
            });
            continue;
        }
        if !seen.insert(job.hash) {
            continue;
        }
        let result = render_with_timeout(job.source, job.colors, job.max_side, timeout);
        if let Ok(ref img) = result
            && let Ok(mut guard) = cache.lock()
        {
            if guard.len() >= MAX_CACHED_DIAGRAMS {
                guard.clear();
            }
            guard.insert(job.hash, img.clone());
        }
        seen.remove(&job.hash);
        emit(UserEvent::MermaidRendered {
            hash: job.hash,
            result,
        });
    }
}

fn render_with_timeout(
    source: Arc<str>,
    colors: MermaidThemeColors,
    max_side: u32,
    timeout: Duration,
) -> Result<DecodedImage, String> {
    let (res_tx, res_rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("mermaid-job".to_owned())
        .spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                render_mermaid_to_image(&source, &colors, max_side)
            }))
            .unwrap_or_else(|_| Err("Mermaid renderer panicked".to_owned()));
            let _ = res_tx.send(res);
        });
    match res_rx.recv_timeout(timeout) {
        Ok(res) => res,
        Err(mpsc::RecvTimeoutError::Timeout) => Err("Diagram render timed out (2 s)".to_owned()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("Diagram render aborted".to_owned()),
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
}
