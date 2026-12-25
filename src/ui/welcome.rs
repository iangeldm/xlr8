//! Welcome screen (SPEC 12): on the first run, a level 3 card over the
//! scrim with six shortcuts shown as keycaps, taken from the real
//! `keybindings`, and where the optional features are (SPEC 42). `Esc`, `Enter` or `Get started` dismiss it (and record
//! `welcome_seen` in `state.json`); the palette's `Show welcome` brings it
//! back.

use crate::bindings::Action;
use crate::config::theme::Theme;
use crate::renderer::Renderer;
#[allow(unused_imports)]
use crate::ui::design::*;

use super::design::{BODY, Elevation, SPACE, TITLE, metric_row_h, radius_lg};
use super::layout::{Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::TextCache;
use super::widgets::{self, ButtonKind, Painter};

/// The six shortcuts the welcome screen shows, with their labels.
pub const SHORTCUTS: [(Action, &str); 6] = [
    (Action::OpenPalette, "Command palette"),
    (Action::NewTab, "New tab"),
    (Action::OpenSettings, "Settings"),
    (Action::OpenSearch, "Search the output"),
    (Action::ToggleSidebar, "Sidebar"),
    (Action::HistorySearch, "Search the history"),
];

/// Under the shortcuts, with the button that opens the view.
const EXTENSIONS: &str = "APIs, SQL, SSH, a browser and more are in Extensions.";

/// State of the open welcome screen.
#[derive(Debug, Clone, Default)]
pub struct WelcomeState {
    /// `(label, shortcut)` for each of [`SHORTCUTS`]; an empty shortcut is
    /// a disabled one.
    pub rows: Vec<(&'static str, String)>,
    pub card_rect: Rect,
}

impl WelcomeState {
    /// The welcome screen with the shortcut labels `combo` gives for each
    /// action (`None`: disabled).
    pub fn new(combo: impl Fn(Action) -> Option<String>) -> Self {
        Self {
            rows: SHORTCUTS
                .iter()
                .map(|&(action, label)| (label, combo(action).unwrap_or_default()))
                .collect(),
            card_rect: Rect::default(),
        }
    }
}

/// Draws the welcome screen over `viewport`.
#[allow(clippy::too_many_arguments)]
pub fn render_welcome(
    state: &mut WelcomeState,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if viewport.w <= 0.0 || viewport.h <= 0.0 {
        state.card_rect = Rect::default();
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Overlay);
    if let Some(scrim) = style.scrim {
        p.rect(viewport, scrim, None, 0.0, viewport);
    }

    let pad = p.s(SPACE[6]);
    let row_h = p.s(metric_row_h());
    let title = p.styled("Welcome to xlr8", TITLE, None);
    let hint = p.styled(
        "A few shortcuts to get started. Change them in Settings → Keybindings.",
        BODY,
        Some(p.s(WELCOME_W) - pad * 2.0),
    );
    let extensions = p.styled(EXTENSIONS, BODY, Some(p.s(WELCOME_W) - pad * 2.0));
    let button_h = p.s(super::design::metric_control_h());
    let logo = p.s(super::design::LOGO_HERO).round();
    let h = pad
        + logo
        + p.s(SPACE[5])
        + title.height
        + p.s(SPACE[2])
        + hint.height
        + p.s(SPACE[5])
        + row_h * state.rows.len() as f32
        + p.s(SPACE[5])
        + extensions.height
        + p.s(SPACE[5])
        + button_h
        + pad;
    let w = p
        .s(WELCOME_W)
        .min((viewport.w - p.s(SPACE[7])).max(p.s(MIN_DIALOG_W)));
    let card = Rect::new(
        (viewport.x + (viewport.w - w) * 0.5).round(),
        (viewport.y + (viewport.h - h) * 0.5)
            .max(viewport.y)
            .round(),
        w,
        h,
    );
    state.card_rect = card;
    let radius = p.s(radius_lg());
    p.surface(card, &style, radius, viewport);

    let x = card.x + pad;
    let inner_w = card.w - pad * 2.0;
    let mut y = card.y + pad;
    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 1.0);
    p.logo(Rect::new(x, y, logo, logo), logo, 1.0, card);
    y += logo + p.s(SPACE[5]);
    p.emit(&title, x, y, fg, card);
    y += title.height + p.s(SPACE[2]);
    p.emit(&hint, x, y, muted, card);
    y += hint.height + p.s(SPACE[5]);

    let cap_h = p.s(super::design::CAPTION.line() + SPACE[1] * 2.0);
    for (label, shortcut) in &state.rows {
        let row = Rect::new(x, y, inner_w, row_h);
        let shaped = p.styled(label, BODY, Some(inner_w * 0.6));
        p.emit_centered_y(&shaped, row.x, row.y, row.h, fg, card);
        let cap_y = row.y + ((row.h - cap_h) * 0.5).floor();
        if shortcut.is_empty() {
            let none = p.styled("Not set", BODY, None);
            p.emit_centered_y(&none, row.right() - none.width, row.y, row.h, muted, card);
        } else {
            let caps_w = widgets::keycaps_width(&mut p, shortcut);
            widgets::keycaps(&mut p, row.right() - caps_w, cap_y, shortcut, card);
        }
        y += row_h;
    }
    y += p.s(SPACE[5]);
    p.emit(&extensions, x, y, muted, card);
    y += extensions.height + p.s(SPACE[5]);

    widgets::button(
        &mut p,
        ui_state,
        hits,
        x,
        y,
        "Open Extensions",
        None,
        ButtonKind::Secondary,
        WidgetId::WelcomeExtensions,
        card,
    );
    // `Get started`, right-aligned: measure, then place.
    let label = "Get started";
    let label_w = p.styled(label, super::design::LABEL, None).width;
    let button_w = (label_w + p.s(SPACE[4]) * 2.0).ceil();
    widgets::button(
        &mut p,
        ui_state,
        hits,
        card.right() - pad - button_w,
        y,
        label,
        None,
        ButtonKind::Primary,
        WidgetId::WelcomeStart,
        card,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_the_shortcuts_and_mark_disabled_ones() {
        let state = WelcomeState::new(|a| match a {
            Action::OpenPalette => Some("Ctrl+Shift+P".to_owned()),
            Action::HistorySearch => None,
            _ => Some("Ctrl+X".to_owned()),
        });
        assert_eq!(state.rows.len(), 6);
        assert_eq!(
            state.rows[0],
            ("Command palette", "Ctrl+Shift+P".to_owned())
        );
        assert_eq!(state.rows[5], ("Search the history", String::new()));
    }
}
