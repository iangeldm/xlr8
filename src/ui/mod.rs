//! Custom GPU UI toolkit built on `wgpu` and `cosmic-text`.

pub mod anim;
pub mod api;
pub mod brands;
pub mod browser_menu;
pub mod browser_panel;
pub mod chrome;
pub mod close_dialog;
pub mod completion_popup;
pub mod confirm_dialog;
pub mod context_menu;
pub mod design;
pub mod dock;
pub mod extensions;
pub mod files;
pub mod float;
pub mod forwards_menu;
pub mod guides;
pub mod history_search;
pub mod icons;
pub mod layout;
pub mod logo;
pub mod mosaic;
pub mod motion;
pub mod palette;
pub mod palette_form;
pub mod palette_utility;
pub mod primitives;
pub mod profile_menu;
pub mod project;
pub mod scm;
pub mod scrollbars;
pub mod settings;
pub mod sidebar;
pub mod split;
#[cfg(feature = "sql")]
pub mod sql;
pub mod state;
pub mod stats;
pub mod statusbar;
pub mod surface;
pub mod text;
pub mod toast;
pub mod topbar;
pub mod viewer;
pub mod welcome;
pub mod widgets;
pub mod window_bar;

use std::time::Instant;

use crate::config::theme::Theme;
use crate::renderer::Renderer;

use self::layout::Rect;
use self::primitives::UiDrawList;
use self::state::{UiState, place_tooltip};
use self::text::TextCache;

/// Renders the active tooltip (if any) in the topmost z-layer of `out`: the
/// shared level 2 tooltip component, fading in.
#[allow(clippy::too_many_arguments)]
pub fn render_tooltip(
    ui_state: &mut UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    now: Instant,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
) {
    let cursor = ui_state.cursor_pos;
    let Some((region, alpha)) = ui_state.active_tooltip(now) else {
        return;
    };
    let Some(text) = region.tooltip.clone() else {
        return;
    };
    let anchor = region.rect;
    if alpha <= 0.01 {
        return;
    }
    out.finish_layer();
    let mut p = widgets::Painter::new(renderer, text_cache, out, theme, scale);
    let gap = p.s(design::SPACE[2] + design::SPACE[1]);
    let margin = p.s(design::SPACE[3]);
    // A list row is much wider than tall: a tip centered under the whole
    // row read as the next row being hovered. It hangs from the pointer.
    let pointer_h = p.s(design::SPACE[5]);
    let row = anchor.w > anchor.h * 3.0;
    widgets::tooltip(&mut p, &text, alpha, viewport, |w, h| match cursor {
        Some([x, y]) if row => {
            place_tooltip(Rect::new(x, y, w, pointer_h), w, h, 0.0, margin, viewport)
        }
        _ => place_tooltip(anchor, w, h, gap, margin, viewport),
    });
}
