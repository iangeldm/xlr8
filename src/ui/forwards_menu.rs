//! The popover of an SSH tab's port forwardings (SPEC 36), above the status
//! bar's `⇄ N`: each one with its state, «Copy address» and, for local
//! ones, «Open in Browser».

use crate::config::theme::Theme;
use crate::renderer::Renderer;
use crate::ssh::forward::{ForwardState, ForwardStatus};

use super::design::{
    BODY, CAPTION, Elevation, MIN_POPUP_W, SPACE, metric_row_compact_h, radius_lg,
};
use super::layout::{Padding, Rect, rgba};
use super::primitives::UiDrawList;
use super::profile_menu::place_menu;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::TextCache;
use super::widgets::{self, Painter};

/// Width of the popover, logical px.
const WIDTH: f32 = 440.0;

/// An open popover.
#[derive(Debug, Clone, Copy)]
pub struct ForwardsMenu {
    pub tab: crate::event::TabId,
    pub anchor: Rect,
    /// Where it was drawn last frame (clicks outside close it).
    pub rect: Rect,
}

/// Draws the popover. `stale`: the profile's list changed since the tab
/// connected.
#[allow(clippy::too_many_arguments)]
pub fn render(
    menu: &mut ForwardsMenu,
    forwards: &[ForwardState],
    stale: bool,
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
    let row_pad = p.s(SPACE[3]);
    let item_h = p.s(metric_row_compact_h());
    let rows = forwards.len() * 2 + usize::from(stale);
    let width = p
        .s(WIDTH)
        .min((viewport.w - p.s(SPACE[5])).max(p.s(MIN_POPUP_W)));
    let height = rows as f32 * item_h + pad * 2.0;
    let rect = place_menu(Some(menu.anchor), width, height, p.s(SPACE[3]), viewport);
    menu.rect = rect;
    let style = p.design.elevation(Elevation::Floating);
    p.surface(rect, &style, p.s(radius_lg()), viewport);

    let inner = rect.inset(Padding::all(pad));
    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 1.0);
    let mut y = inner.y;
    for (i, forward) in forwards.iter().enumerate() {
        let index = u16::try_from(i).unwrap_or(u16::MAX);
        let status = p.styled(forward.status.label(), CAPTION, None);
        let status_x = inner.right() - row_pad - status.width.ceil();
        let color = match forward.status {
            ForwardStatus::Listening => rgba(t.git_added, 1.0),
            ForwardStatus::Failed => rgba(t.error, 1.0),
            _ => muted,
        };
        p.emit_centered_y(&status, status_x, y, item_h, color, rect);
        let width = (status_x - inner.x - row_pad * 2.0).max(0.0);
        let label = p.styled(&forward.label(), BODY, Some(width));
        p.emit_centered_y(&label, inner.x + row_pad, y, item_h, fg, rect);
        y += item_h;

        let mut x = inner.x + row_pad;
        let mut button = |p: &mut Painter, label: &str, id: WidgetId| {
            let shaped = p.styled(label, CAPTION, None);
            let slot = Rect::new(x, y, (shaped.width + row_pad * 2.0).ceil(), item_h);
            widgets::list_row(p, ui_state, hits, slot, false, Some(id), rect);
            let color = rgba(t.accent, 1.0);
            p.emit_centered_y(&shaped, slot.x + row_pad, slot.y, slot.h, color, rect);
            x = slot.right() + pad;
        };
        button(&mut p, "Copy address", WidgetId::ForwardCopy(index));
        if forward.url().is_some() {
            button(&mut p, "Open in Browser", WidgetId::ForwardOpen(index));
        }
        y += item_h;
    }
    if stale {
        let note = p.styled("Reconnect to apply", CAPTION, None);
        let color = rgba(t.warning, 1.0);
        p.emit_centered_y(&note, inner.x + row_pad, y, item_h, color, rect);
    }
}
