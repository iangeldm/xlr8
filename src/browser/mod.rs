//! The built-in browser panel (SPEC 14): its state, what the address field
//! understands (a port, a host, a URL or a search) and the script injected
//! in every page. The native webview lives in [`view`]; the toolbar is
//! drawn by `ui::browser_panel`.

pub mod live_preview;
pub mod view;

use serde::{Deserialize, Serialize};

use crate::input::reach::Reach;
use crate::ui::float::{FloatRect, PanelMode};

/// Docked width range, in logical pixels.
pub const DOCK_WIDTH_RANGE: (f32, f32) = (320.0, 1600.0);
/// Default docked width, in logical pixels.
pub const DEFAULT_DOCK_WIDTH: f32 = 520.0;
/// The docked panel leaves the terminal at least this wide (logical).
pub const MIN_TERMINAL_W: f32 = 320.0;
/// Zoom steps of the page.
pub const ZOOM_RANGE: (f64, f64) = (0.25, 5.0);
pub const ZOOM_STEP: f64 = 0.1;
/// Longest console message kept for the toolbar tooltip.
pub const CONSOLE_MSG_MAX: usize = 300;

/// Viewport presets of the device button: the page gets this many logical
/// pixels, centered in the panel (never more than the panel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    /// The whole panel.
    #[default]
    Responsive,
    Mobile,
    Tablet,
}

impl Device {
    pub fn next(self) -> Self {
        match self {
            Self::Responsive => Self::Mobile,
            Self::Mobile => Self::Tablet,
            Self::Tablet => Self::Responsive,
        }
    }

    /// Logical width and height; `None` for the whole panel.
    pub fn size(self) -> Option<(f32, f32)> {
        match self {
            Self::Responsive => None,
            Self::Mobile => Some((390.0, 844.0)),
            Self::Tablet => Some((820.0, 1180.0)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Responsive => "Responsive",
            Self::Mobile => "Mobile · 390 × 844",
            Self::Tablet => "Tablet · 820 × 1180",
        }
    }
}

/// Where the page goes inside `area` (physical pixels) for `device`.
pub fn device_viewport(
    area: crate::ui::layout::Rect,
    device: Device,
    scale: f32,
) -> crate::ui::layout::Rect {
    let Some((w, h)) = device.size() else {
        return area;
    };
    let w = (w * scale).round().min(area.w);
    let h = (h * scale).round().min(area.h);
    crate::ui::layout::Rect::new(
        area.x + ((area.w - w) * 0.5).floor(),
        area.y,
        w.max(0.0),
        h.max(0.0),
    )
}

/// The address field: its text while it has the keyboard.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlField {
    pub text: String,
    /// Byte offset of the caret.
    pub cursor: usize,
    /// Everything is selected: typing replaces it.
    pub all_selected: bool,
}

impl UrlField {
    /// Starts editing `current` with everything selected.
    pub fn begin(current: &str) -> Self {
        Self {
            text: current.to_owned(),
            cursor: current.len(),
            all_selected: true,
        }
    }

    pub fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        if s.is_empty() {
            return;
        }
        if self.all_selected {
            self.text.clear();
            self.cursor = 0;
            self.all_selected = false;
        }
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self, reach: Reach) {
        if self.all_selected {
            self.clear();
            return;
        }
        let start = reach.back(&self.text, self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn delete(&mut self, reach: Reach) {
        if self.all_selected {
            self.clear();
            return;
        }
        let end = reach.forward(&self.text, self.cursor);
        self.text.replace_range(self.cursor..end, "");
    }

    pub fn left(&mut self) {
        if self.all_selected {
            self.all_selected = false;
            self.cursor = 0;
            return;
        }
        if let Some((i, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = i;
        }
    }

    pub fn right(&mut self) {
        if self.all_selected {
            self.all_selected = false;
            self.cursor = self.text.len();
            return;
        }
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.cursor += c.len_utf8();
        }
    }

    pub fn home(&mut self) {
        self.all_selected = false;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.all_selected = false;
        self.cursor = self.text.len();
    }

    pub fn select_all(&mut self) {
        self.all_selected = true;
        self.cursor = self.text.len();
    }

    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.all_selected = false;
    }
}

/// Errors and warnings the page logged since it loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsoleCounts {
    pub errors: u32,
    pub warnings: u32,
    /// The last error (or warning when there is no error).
    pub last: Option<String>,
}

impl ConsoleCounts {
    pub fn push(&mut self, error: bool, msg: &str) {
        let msg: String = msg.chars().take(CONSOLE_MSG_MAX).collect();
        if error {
            self.errors = self.errors.saturating_add(1);
            self.last = Some(msg);
        } else {
            self.warnings = self.warnings.saturating_add(1);
            if self.errors == 0 {
                self.last = Some(msg);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.errors == 0 && self.warnings == 0
    }
}

/// The page shown in the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// Committed URL (empty: the start page).
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
}

/// The browser panel: where it is and what it shows. One per window.
#[derive(Debug, Clone)]
pub struct BrowserPanel {
    pub open: bool,
    pub mode: PanelMode,
    /// Docked width, logical pixels.
    pub dock_width: f32,
    /// Floating rectangle, logical pixels (`None`: placed on first float).
    pub float_rect: Option<FloatRect>,
    pub page: Page,
    /// `Some` while the address field has the keyboard.
    pub field: Option<UrlField>,
    pub device: Device,
    pub zoom: f64,
    pub console: ConsoleCounts,
    /// A server of the shown port printed its URL again: reload once it
    /// answers (`browser.reload_on_restart`).
    pub reload_pending: Option<u16>,
    /// Why the native view cannot be created (no WebView2, Wayland…):
    /// pages go to the system browser.
    pub unavailable: Option<String>,
    /// Which native view its events must come from: it changes when one is
    /// created or destroyed.
    view: u64,
}

impl Default for BrowserPanel {
    fn default() -> Self {
        Self {
            open: false,
            mode: PanelMode::Docked,
            dock_width: DEFAULT_DOCK_WIDTH,
            float_rect: None,
            page: Page::default(),
            field: None,
            device: Device::Responsive,
            zoom: 1.0,
            console: ConsoleCounts::default(),
            reload_pending: None,
            unavailable: None,
            view: 0,
        }
    }
}

impl BrowserPanel {
    /// The port of the shown page when it is a local server.
    pub fn local_port(&self) -> Option<u16> {
        local_port(&self.page.url)
    }

    /// A native view is about to be created: the number its events carry.
    pub fn new_view(&mut self) -> u64 {
        self.view += 1;
        self.view
    }

    /// Whether an event of `view` still counts: those of a view already
    /// destroyed arrive late.
    pub fn is_current(&self, view: u64) -> bool {
        self.view == view
    }

    /// Back to the start page (SPEC 39). The viewport, the zoom and the
    /// site data stay.
    pub fn close_page(&mut self) {
        self.view += 1;
        self.page = Page::default();
        self.console = ConsoleCounts::default();
        self.reload_pending = None;
        self.field = None;
    }

    pub fn zoom_by(&mut self, delta: f64) {
        let z = ((self.zoom + delta) * 100.0).round() / 100.0;
        self.zoom = z.clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
    }
}

/// Clamps a docked width (logical) to its range and so that the terminal
/// keeps [`MIN_TERMINAL_W`] of a `window_w` logical-pixel window.
pub fn clamp_dock_width(width: f32, window_w: f32) -> f32 {
    let upper = (window_w - MIN_TERMINAL_W)
        .min(DOCK_WIDTH_RANGE.1)
        .max(DOCK_WIDTH_RANGE.0.min(window_w * 0.5));
    width.clamp(DOCK_WIDTH_RANGE.0.min(upper), upper)
}

/// What the address field (or `Open port…`) turns into a URL to load:
///
/// - `3000`, `:3000`, `3000/api` → `http://localhost:3000/…`;
/// - `localhost:5173`, `127.0.0.1:8080/x`, `[::1]:3000`, `0.0.0.0:8080` →
///   `http://…` (with `0.0.0.0` and `[::]` as `localhost`);
/// - a URL with a scheme (`http`, `https`, `file`, `about`) → itself;
/// - `example.com/docs` (a dotted host, no spaces) → `https://…`;
/// - anything else → `search_url` with `%s` replaced by the text.
pub fn resolve_input(input: &str, search_url: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if ["http://", "https://", "file://", "about:"]
        .iter()
        .any(|s| lower.starts_with(s))
    {
        return Some(normalize_local(text));
    }
    let bare = text.strip_prefix(':').unwrap_or(text);
    let (head, tail) = match bare.find(['/', '?', '#']) {
        Some(i) => bare.split_at(i),
        None => (bare, ""),
    };
    if !head.is_empty() && head.len() <= 5 && head.bytes().all(|b| b.is_ascii_digit()) {
        let port = head.parse::<u16>().ok().filter(|&p| p > 0)?;
        return Some(format!("http://localhost:{port}{tail}"));
    }
    if text.contains(char::is_whitespace) {
        return Some(search(text, search_url));
    }
    let host = host_of(head);
    if is_local_host(host) {
        return Some(normalize_local(&format!("http://{text}")));
    }
    if looks_like_host(host) {
        return Some(format!("https://{text}"));
    }
    Some(search(text, search_url))
}

/// `host:port` → `host` (also `[::1]:3000` → `[::1]`).
fn host_of(authority: &str) -> &str {
    if authority.starts_with('[') {
        return authority.find(']').map_or(authority, |i| &authority[..=i]);
    }
    authority.split(':').next().unwrap_or(authority)
}

fn is_local_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]"
    )
}

/// A dotted host name or an IPv4 address (`example.com`, `10.0.0.2`).
fn looks_like_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    if labels.iter().all(|l| l.bytes().all(|b| b.is_ascii_digit())) {
        return labels.len() == 4;
    }
    let tld = labels[labels.len() - 1];
    tld.len() >= 2
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
        && labels
            .iter()
            .all(|l| l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// `0.0.0.0` and `[::]` cannot be browsed: they become `localhost`.
fn normalize_local(url: &str) -> String {
    url.replacen("://0.0.0.0", "://localhost", 1)
        .replacen("://[::]", "://localhost", 1)
}

fn search(text: &str, search_url: &str) -> String {
    search_url.replace("%s", &percent_encode(text))
}

/// Percent-encodes a query (spaces as `+`).
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The port of a local `http(s)` URL (`http://localhost:5173/` → 5173).
pub fn local_port(url: &str) -> Option<u16> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = host_of(authority);
    if !is_local_host(host) {
        return None;
    }
    authority
        .get(host.len()..)?
        .strip_prefix(':')?
        .parse::<u16>()
        .ok()
}

/// Whether the webview may load `url` itself; other schemes (`mailto:`,
/// editor links…) are handed to the system.
pub fn browsable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["http:", "https:", "about:", "data:", "blob:", "file:"]
        .iter()
        .any(|s| lower.starts_with(s))
}

/// A message posted by [`PAGE_SCRIPT`] through `window.ipc`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum PageMessage {
    Console { level: String, msg: String },
    Key { k: String },
}

/// Shortcuts the page hands back to xlr8 (the webview has the keyboard).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKey {
    FocusUrl,
    TogglePanel,
    /// `Ctrl+B`: the Sessions panel.
    Sessions,
    DevTools,
    Reload,
}

impl PageMessage {
    pub fn parse(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    pub fn key(&self) -> Option<PageKey> {
        let Self::Key { k } = self else {
            return None;
        };
        match k.as_str() {
            "focus-url" => Some(PageKey::FocusUrl),
            "toggle" => Some(PageKey::TogglePanel),
            "sessions" => Some(PageKey::Sessions),
            "devtools" => Some(PageKey::DevTools),
            "reload" => Some(PageKey::Reload),
            _ => None,
        }
    }
}

/// Injected in every page's main frame: reports console errors and
/// warnings, uncaught errors and rejected promises, and the shortcuts
/// xlr8 keeps while the page has the keyboard (`Ctrl+L`, `Ctrl+B`, `Ctrl+Shift+B`,
/// `F12`, `F5` — `Cmd` on macOS).
#[cfg_attr(not(feature = "browser"), allow(dead_code))]
pub const PAGE_SCRIPT: &str = r#"(function () {
  if (window.__xlr8) return;
  window.__xlr8 = true;
  var post = function (m) {
    try { window.ipc.postMessage(JSON.stringify(m)); } catch (_) {}
  };
  var text = function (x) {
    try {
      if (typeof x === 'string') return x;
      if (x instanceof Error) return x.stack || String(x);
      return JSON.stringify(x);
    } catch (_) { return String(x); }
  };
  ['error', 'warn'].forEach(function (level) {
    var orig = console[level];
    console[level] = function () {
      try {
        var parts = Array.prototype.map.call(arguments, text);
        post({ t: 'console', level: level, msg: parts.join(' ').slice(0, 500) });
      } catch (_) {}
      return orig.apply(this, arguments);
    };
  });
  window.addEventListener('error', function (e) {
    post({ t: 'console', level: 'error', msg: String(e.message || e).slice(0, 500) });
  });
  window.addEventListener('unhandledrejection', function (e) {
    var r = e.reason;
    post({ t: 'console', level: 'error', msg: ('Unhandled rejection: ' + text(r && (r.stack || r))).slice(0, 500) });
  });
  window.addEventListener('keydown', function (e) {
    var mod = e.ctrlKey || e.metaKey;
    var key = (e.key || '').toLowerCase();
    var k = null;
    if (mod && !e.shiftKey && !e.altKey && key === 'l') k = 'focus-url';
    else if (mod && e.shiftKey && key === 'b') k = 'toggle';
    else if (mod && !e.altKey && key === 'b') k = 'sessions';
    else if (e.key === 'F12') k = 'devtools';
    else if (e.key === 'F5' || (mod && !e.shiftKey && key === 'r')) k = 'reload';
    if (k) { e.preventDefault(); e.stopPropagation(); post({ t: 'key', k: k }); }
  }, true);
})();"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_SEARCH_URL;
    use crate::ui::layout::Rect;

    fn r(input: &str) -> Option<String> {
        resolve_input(input, DEFAULT_SEARCH_URL)
    }

    #[test]
    fn ports_open_on_localhost() {
        assert_eq!(r("3000").as_deref(), Some("http://localhost:3000"));
        assert_eq!(r(" :5173 ").as_deref(), Some("http://localhost:5173"));
        assert_eq!(
            r("8080/api/users?x=1").as_deref(),
            Some("http://localhost:8080/api/users?x=1")
        );
        assert_eq!(r("0"), None);
        assert_eq!(r("70000"), None);
        assert_eq!(r(""), None);
    }

    #[test]
    fn local_hosts_get_http_and_are_normalized() {
        assert_eq!(
            r("localhost:5173").as_deref(),
            Some("http://localhost:5173")
        );
        assert_eq!(
            r("127.0.0.1:8000/docs").as_deref(),
            Some("http://127.0.0.1:8000/docs")
        );
        assert_eq!(r("[::1]:3000").as_deref(), Some("http://[::1]:3000"));
        assert_eq!(r("0.0.0.0:8080").as_deref(), Some("http://localhost:8080"));
        assert_eq!(
            r("http://0.0.0.0:4000/").as_deref(),
            Some("http://localhost:4000/")
        );
    }

    #[test]
    fn urls_hosts_and_searches() {
        assert_eq!(
            r("https://example.com/a").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(r("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(r("docs.rs/wry").as_deref(), Some("https://docs.rs/wry"));
        assert_eq!(r("10.0.0.2:3000").as_deref(), Some("https://10.0.0.2:3000"));
        assert_eq!(
            r("rust borrow checker").as_deref(),
            Some("https://duckduckgo.com/?q=rust+borrow+checker")
        );
        assert_eq!(
            r("c++").as_deref(),
            Some("https://duckduckgo.com/?q=c%2B%2B")
        );
        assert_eq!(
            r("readme.x1").as_deref(),
            Some("https://duckduckgo.com/?q=readme.x1")
        );
    }

    #[test]
    fn local_port_of_urls() {
        assert_eq!(local_port("http://localhost:5173/"), Some(5173));
        assert_eq!(local_port("https://127.0.0.1:8443/x"), Some(8443));
        assert_eq!(local_port("http://[::1]:3000"), Some(3000));
        assert_eq!(local_port("http://localhost/"), None);
        assert_eq!(local_port("https://example.com:3000/"), None);
        assert_eq!(local_port(""), None);
    }

    #[test]
    fn browsable_schemes() {
        assert!(browsable("https://a.b"));
        assert!(browsable("about:blank"));
        assert!(!browsable("mailto:a@b.c"));
        assert!(!browsable("vscode://file/x"));
    }

    #[test]
    fn url_field_edits() {
        let mut f = UrlField::begin("http://localhost:3000");
        f.insert("5173");
        assert_eq!(f.text, "5173");
        f.left();
        f.backspace(Reach::Char);
        assert_eq!(f.text, "513");
        f.home();
        f.insert(":");
        assert_eq!(f.text, ":513");
        f.end();
        f.backspace(Reach::Char);
        f.delete(Reach::Char);
        assert_eq!(f.text, ":51");
        f.select_all();
        f.backspace(Reach::Char);
        assert_eq!(f.text, "");
        f.insert("a\nb");
        assert_eq!(f.text, "ab");
        f.insert("é");
        f.left();
        f.right();
        f.backspace(Reach::Char);
        assert_eq!(f.text, "ab");
    }

    #[test]
    fn console_counts_keep_the_last_error() {
        let mut c = ConsoleCounts::default();
        assert!(c.is_empty());
        c.push(false, "careful");
        assert_eq!(c.last.as_deref(), Some("careful"));
        c.push(true, "boom");
        c.push(false, "later warning");
        assert_eq!((c.errors, c.warnings), (1, 2));
        assert_eq!(c.last.as_deref(), Some("boom"));
        c.push(true, &"x".repeat(1000));
        assert_eq!(c.last.as_ref().map(String::len), Some(CONSOLE_MSG_MAX));
    }

    #[test]
    fn page_messages_parse() {
        let m = PageMessage::parse(r#"{"t":"console","level":"error","msg":"x"}"#);
        assert_eq!(
            m,
            Some(PageMessage::Console {
                level: "error".into(),
                msg: "x".into()
            })
        );
        let k = PageMessage::parse(r#"{"t":"key","k":"focus-url"}"#);
        assert_eq!(k.and_then(|k| k.key()), Some(PageKey::FocusUrl));
        assert_eq!(PageMessage::parse("not json"), None);
        assert_eq!(PageMessage::parse(r#"{"t":"other"}"#), None);
    }

    #[test]
    fn device_viewport_fits_the_panel() {
        let area = Rect::new(100.0, 50.0, 1000.0, 600.0);
        assert_eq!(device_viewport(area, Device::Responsive, 1.0), area);
        let m = device_viewport(area, Device::Mobile, 1.0);
        assert_eq!(m, Rect::new(405.0, 50.0, 390.0, 600.0));
        let t = device_viewport(area, Device::Tablet, 2.0);
        assert_eq!(t.w, 1000.0);
        assert_eq!(Device::Tablet.next(), Device::Responsive);
    }

    #[test]
    fn dock_width_leaves_room_for_the_terminal() {
        assert_eq!(clamp_dock_width(520.0, 1600.0), 520.0);
        assert_eq!(clamp_dock_width(100.0, 1600.0), DOCK_WIDTH_RANGE.0);
        assert_eq!(clamp_dock_width(1500.0, 1200.0), 880.0);
        // A tiny window still gets a usable panel.
        assert_eq!(clamp_dock_width(520.0, 500.0), 250.0);
    }

    #[test]
    fn zoom_steps_and_clamps() {
        let mut b = BrowserPanel::default();
        b.zoom_by(ZOOM_STEP);
        assert!((b.zoom - 1.1).abs() < 1e-9);
        b.zoom_by(-10.0);
        assert_eq!(b.zoom, ZOOM_RANGE.0);
    }

    #[test]
    fn a_closed_page_leaves_nothing_and_its_late_events_do_not_count() {
        let mut panel = BrowserPanel {
            open: true,
            device: Device::Mobile,
            zoom: 1.5,
            reload_pending: Some(3000),
            ..BrowserPanel::default()
        };
        let first = panel.new_view();
        assert!(panel.is_current(first));
        panel.page.url = "http://localhost:3000".to_owned();
        panel.page.title = "App".to_owned();
        panel.page.loading = true;
        panel.console.push(true, "boom");

        panel.close_page();
        assert!(!panel.is_current(first), "its events are late");
        assert_eq!(panel.page, Page::default());
        assert!(panel.console.is_empty());
        assert_eq!(panel.reload_pending, None);
        assert!(panel.open);
        assert_eq!((panel.device, panel.zoom), (Device::Mobile, 1.5));

        let second = panel.new_view();
        assert!(panel.is_current(second) && !panel.is_current(first));
    }
}
