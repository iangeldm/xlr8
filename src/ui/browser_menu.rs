//! The Browser menu (SPEC 14): under the top bar's Browser button, the
//! local server URLs of the active tab (most recent first) with their
//! state, a separator and `Open port…`, a small field for a port number.
//! Styled like the context menu of SPEC 13 (a level 2 popup).

use crate::config::theme::Theme;
use crate::ports::{DetectedUrl, PortState};
use crate::renderer::Renderer;

use super::design::{
    BODY, CAPTION, Elevation, ICON_SM, MENU_W, MIN_POPUP_W, SPACE, metric_row_compact_h, radius_lg,
};
use super::icons::Icon;
use super::layout::{Padding, Rect, rgba};
use super::primitives::UiDrawList;
use super::profile_menu::place_menu;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::TextCache;
use super::widgets::{self, Painter};

/// Longest port number typed (65535).
const PORT_DIGITS: usize = 5;

/// An open Browser menu. Its URLs are read from the active tab every
/// frame, so a port that stops listening leaves it while it is open.
#[derive(Debug, Clone, Default)]
pub struct BrowserMenu {
    /// Selected row: a URL index (most recent first), or `urls` for the
    /// `Open port…` field.
    pub selected: usize,
    /// What was typed in `Open port…`.
    pub port_text: String,
    pub anchor: Rect,
    /// Where it was drawn last frame (clicks outside close it).
    pub rect: Rect,
}

impl BrowserMenu {
    pub fn new(anchor: Rect, urls: usize, field: bool) -> Self {
        Self {
            selected: if field { urls } else { 0 },
            anchor,
            ..Self::default()
        }
    }

    /// Whether the `Open port…` field is selected among `urls` rows.
    pub fn field_selected(&self, urls: usize) -> bool {
        self.selected >= urls
    }

    pub fn move_by(&mut self, delta: isize, urls: usize) {
        let n = urls + 1;
        self.selected = (self.selected.min(urls) as isize + delta).rem_euclid(n as isize) as usize;
    }

    /// A key typed in the field: digits only, at most five.
    pub fn type_digit(&mut self, c: char, urls: usize) -> bool {
        if !c.is_ascii_digit() || self.port_text.len() >= PORT_DIGITS {
            return false;
        }
        self.selected = urls;
        self.port_text.push(c);
        true
    }

    /// The typed port if it is 1–65535.
    pub fn port(&self) -> Option<u16> {
        self.port_text.parse::<u16>().ok().filter(|&p| p > 0)
    }
}

/// `http://localhost:<port>`.
pub fn port_url(port: u16) -> String {
    format!("http://localhost:{port}")
}

/// Only `http`/`https` URLs to this machine are opened from the menu.
pub fn openable(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    ["localhost:", "127.0.0.1:", "[::1]:"]
        .iter()
        .any(|host| rest.starts_with(host))
}

/// Draws `menu` with `urls` (oldest first, as the tab keeps them).
#[allow(clippy::too_many_arguments)]
pub fn render_browser_menu(
    menu: &mut BrowserMenu,
    urls: &[DetectedUrl],
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let pad = p.s(SPACE[2]);
    let item_h = p.s(metric_row_compact_h());
    let sep_h = p.s(SPACE[3]);
    let icon_px = p.s(ICON_SM);
    let row_pad = p.s(SPACE[3]);
    let n = urls.len();
    let rows = n.max(1) + 1;
    let mut label_w: f32 = p.styled("No local servers detected", BODY, None).width;
    for url in urls {
        label_w = label_w.max(p.styled(&url.url, BODY, None).width);
    }
    let status_w = p.styled("checking…", CAPTION, None).width;
    let width = (label_w + status_w + icon_px + row_pad * 4.0 + pad * 2.0)
        .clamp(p.s(MIN_POPUP_W), p.s(MENU_W) * 1.8)
        .min((viewport.w - p.s(SPACE[5])).max(p.s(MIN_POPUP_W)));
    let height = rows as f32 * item_h + sep_h + pad * 2.0;
    let rect = place_menu(Some(menu.anchor), width, height, p.s(SPACE[3]), viewport);
    menu.rect = rect;
    let style = p.design.elevation(Elevation::Floating);
    p.surface(rect, &style, p.s(radius_lg()), viewport);

    let inner = rect.inset(Padding::all(pad));
    let mut y = inner.y;
    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 1.0);
    if urls.is_empty() {
        let row = Rect::new(inner.x, y, inner.w, item_h);
        let shaped = p.styled(
            "No local servers detected",
            BODY,
            Some(row.w - row_pad * 2.0),
        );
        p.emit_centered_y(&shaped, row.x + row_pad, row.y, row.h, muted, rect);
        y += item_h;
    }
    // Most recent first.
    for (i, url) in urls.iter().rev().enumerate() {
        let row = Rect::new(inner.x, y, inner.w, item_h);
        y += item_h;
        let id = WidgetId::BrowserMenuItem(u16::try_from(i).unwrap_or(u16::MAX));
        let selected = i == menu.selected;
        widgets::list_row(&mut p, ui_state, hits, row, selected, Some(id), rect);
        let icon_color = if selected { t.accent } else { t.text_muted };
        p.icon(
            Icon::Globe,
            Rect::new(row.x + row_pad, row.y, icon_px, row.h),
            icon_px,
            rgba(icon_color, 1.0),
            rect,
        );
        let (status, color) = match url.state {
            PortState::Listening => ("listening", rgba(t.git_added, 1.0)),
            PortState::Checking { .. } => ("checking…", muted),
        };
        let status = p.styled(status, CAPTION, None);
        let status_x = row.right() - row_pad - status.width.ceil();
        p.emit_centered_y(&status, status_x, row.y, row.h, color, rect);
        let x = row.x + row_pad * 2.0 + icon_px;
        let w = (status_x - row_pad - x).max(0.0);
        if w > 4.0 {
            let shaped = p.styled(&url.url, BODY, Some(w));
            p.emit_centered_y(&shaped, x, row.y, row.h, fg, rect);
        }
    }
    // Separator.
    let line = p.hairline();
    p.rect(
        Rect::new(
            inner.x + row_pad,
            y + ((sep_h - line) * 0.5).floor(),
            inner.w - row_pad * 2.0,
            line,
        ),
        rgba(t.border, 1.0),
        None,
        0.0,
        rect,
    );
    y += sep_h;

    // `Open port…` and its field.
    let row = Rect::new(inner.x, y, inner.w, item_h);
    let field_selected = menu.field_selected(n);
    widgets::list_row(
        &mut p,
        ui_state,
        hits,
        row,
        field_selected,
        Some(WidgetId::BrowserPortField),
        rect,
    );
    let label = p.styled("Open port…", BODY, None);
    let label_x = row.x + row_pad * 2.0 + icon_px;
    p.icon(
        Icon::ExternalLink,
        Rect::new(row.x + row_pad, row.y, icon_px, row.h),
        icon_px,
        rgba(
            if field_selected {
                t.accent
            } else {
                t.text_muted
            },
            1.0,
        ),
        rect,
    );
    p.emit_centered_y(&label, label_x, row.y, row.h, fg, rect);
    let field_w = p.s(64.0);
    let field_h = (item_h - p.s(SPACE[2])).max(1.0);
    let field = Rect::new(
        row.right() - row_pad - field_w,
        row.y + (item_h - field_h) * 0.5,
        field_w,
        field_h,
    );
    widgets::field_box(&mut p, field, field_selected, false, rect);
    let (text, color) = if menu.port_text.is_empty() {
        ("port".to_owned(), muted)
    } else {
        (menu.port_text.clone(), fg)
    };
    let shaped = p.styled(&text, BODY, Some(field.w - p.s(SPACE[2]) * 2.0));
    let text_x = field.x + p.s(SPACE[2]);
    p.emit_centered_y(&shaped, text_x, field.y, field.h, color, rect);
    if field_selected {
        // The caret after the digits.
        let caret_x = if menu.port_text.is_empty() {
            text_x
        } else {
            text_x + shaped.width
        };
        let caret_h = (field.h * 0.6).round();
        p.rect(
            Rect::new(
                caret_x,
                field.y + (field.h - caret_h) * 0.5,
                p.s(1.0).max(1.0),
                caret_h,
            ),
            rgba(t.accent, 1.0),
            None,
            0.0,
            rect,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_http_urls_open() {
        for url in [
            "http://localhost:5173/",
            "https://localhost:8443/app",
            "http://127.0.0.1:3000",
            "http://[::1]:4000",
        ] {
            assert!(openable(url), "{url}");
        }
        for url in [
            "http://example.com:80",
            "file:///etc/passwd",
            "http://localhost.evil.com:80",
            "javascript:alert(1)",
            "http://0.0.0.0:8080",
            "ftp://localhost:21",
        ] {
            assert!(!openable(url), "{url}");
        }
        assert_eq!(port_url(4000), "http://localhost:4000");
    }

    #[test]
    fn port_field_takes_digits_up_to_65535() {
        let mut menu = BrowserMenu::new(Rect::default(), 2, false);
        assert!(!menu.field_selected(2));
        assert!(!menu.type_digit('x', 2));
        assert!(menu.type_digit('4', 2));
        assert!(menu.field_selected(2));
        for c in "0000".chars() {
            menu.type_digit(c, 2);
        }
        assert_eq!(menu.port(), Some(40_000));
        assert!(!menu.type_digit('1', 2), "five digits at most");
        menu.port_text = "70000".into();
        assert_eq!(menu.port(), None);
        menu.port_text = "0".into();
        assert_eq!(menu.port(), None);
        menu.port_text.clear();
        assert_eq!(menu.port(), None);
    }

    #[test]
    fn navigation_wraps_over_urls_and_the_field() {
        let mut menu = BrowserMenu::new(Rect::default(), 2, false);
        menu.move_by(-1, 2);
        assert!(menu.field_selected(2));
        menu.move_by(1, 2);
        assert_eq!(menu.selected, 0);
        let field_first = BrowserMenu::new(Rect::default(), 0, true);
        assert!(field_first.field_selected(0));
    }
}
