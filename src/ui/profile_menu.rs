//! Profile dropdown menu listing visible shell profiles (SPEC 05/07),
//! anchored to the split `+` / `▾` button or opened via `new_tab_with_profile`.

use crate::config::theme::Theme;
use crate::renderer::Renderer;
use crate::shell::profiles::Profile;
#[allow(unused_imports)]
use crate::ui::design::*;

use super::design::{BODY, Elevation, ICON_MD, SPACE, metric_row_compact_h, radius_lg};
use super::layout::{Padding, Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::statusbar;
use super::text::TextCache;
use super::widgets::{self, Painter};

/// Active state of the open profile dropdown menu.
#[derive(Debug, Clone)]
pub struct ProfileMenuState {
    pub profiles: Vec<Profile>,
    pub selected: usize,
    pub anchor: Option<Rect>,
    pub menu_rect: Rect,
}

impl ProfileMenuState {
    pub fn new(profiles: Vec<Profile>, anchor: Option<Rect>) -> Self {
        Self {
            profiles,
            selected: 0,
            anchor,
            menu_rect: Rect::default(),
        }
    }

    pub fn move_up(&mut self) {
        if self.profiles.is_empty() {
            return;
        }
        self.selected = if self.selected == 0 {
            self.profiles.len() - 1
        } else {
            self.selected - 1
        };
    }

    pub fn move_down(&mut self) {
        if self.profiles.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.profiles.len();
    }

    pub fn selected_profile(&self) -> Option<Profile> {
        self.profiles.get(self.selected).cloned()
    }
}

/// Computes the popup rectangle anchored to `anchor` (or near top-center when
/// `anchor` is `None`), clamped inside `viewport`.
pub fn place_menu(anchor: Option<Rect>, w: f32, h: f32, margin: f32, viewport: Rect) -> Rect {
    let (ideal_x, ideal_y) = match anchor {
        Some(a) => {
            let gap = (margin * 0.5).max(4.0);
            let below = a.bottom() + gap;
            let y = if below + h + margin <= viewport.bottom() {
                below
            } else {
                (a.y - gap - h).max(viewport.y + margin)
            };
            (a.x, y)
        }
        None => (
            viewport.x + (viewport.w - w) * 0.5,
            viewport.y + (viewport.h * 0.18).max(margin * 5.0),
        ),
    };
    let min_x = viewport.x + margin;
    let max_x = (viewport.right() - margin - w).max(min_x);
    let min_y = viewport.y + margin;
    let max_y = (viewport.bottom() - margin - h).max(min_y);
    Rect::new(
        ideal_x.clamp(min_x, max_x).round(),
        ideal_y.clamp(min_y, max_y).round(),
        w,
        h,
    )
}

/// Renders the profile menu: a level 2 menu with `metric_row_compact_h()` rows, the
/// selected one on `accent_soft`.
#[allow(clippy::too_many_arguments)]
pub fn render_profile_menu(
    state: &mut ProfileMenuState,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if state.profiles.is_empty() {
        state.menu_rect = Rect::default();
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let pad = p.s(SPACE[2]);
    let item_h = p.s(metric_row_compact_h());
    let width = p
        .s(MENU_W)
        .min((viewport.w - p.s(SPACE[5])).max(p.s(MIN_POPUP_W)));
    let max_h = (viewport.h * 0.65).max(item_h + pad * 2.0);
    let height = (state.profiles.len() as f32 * item_h + pad * 2.0).min(max_h);
    let margin = p.s(SPACE[3]);
    let menu_rect = place_menu(state.anchor, width, height, margin, viewport);
    state.menu_rect = menu_rect;
    let style = p.design.elevation(Elevation::Floating);
    let radius = p.s(radius_lg());
    p.surface(menu_rect, &style, radius, viewport);

    let inner = menu_rect.inset(Padding::all(pad));
    let icon_px = p.s(ICON_MD);
    let row_pad = p.s(SPACE[3]);
    for (i, profile) in state.profiles.iter().enumerate() {
        let y = inner.y + i as f32 * item_h;
        if y + item_h > inner.bottom() + 1.0 {
            break;
        }
        let row = Rect::new(inner.x, y, inner.w, item_h);
        let id = WidgetId::ProfileMenuItem(i);
        let selected = i == state.selected;
        widgets::list_row(&mut p, ui_state, hits, row, selected, Some(id), menu_rect);
        let icon_color = if selected {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        // The shell's own logo when xlr8 has it (PowerShell, Bash, cmd),
        // else the profile's icon.
        let slot = Rect::new(row.x + row_pad, row.y, icon_px, row.h);
        match super::brands::shell_brand(profile) {
            Some(brand) => p.brand(brand, slot, icon_px, 1.0, menu_rect),
            None => p.icon(
                statusbar::profile_icon(Some(profile)),
                slot,
                icon_px,
                icon_color,
                menu_rect,
            ),
        }
        let x = row.x + row_pad + icon_px + p.s(SPACE[3]);
        let w = (row.right() - row_pad - x).max(0.0);
        if w > 4.0 {
            let shaped = p.styled(&profile.name, BODY, Some(w));
            let fg = p.fg(1.0);
            p.emit_centered_y(&shaped, x, row.y, row.h, fg, menu_rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_profiles() -> Vec<Profile> {
        vec![
            Profile::detected("PowerShell", PathBuf::from("pwsh.exe")),
            Profile::detected("Git Bash", PathBuf::from("bash.exe")),
            Profile::detected("Command Prompt", PathBuf::from("cmd.exe")),
        ]
    }

    #[test]
    fn navigation_wraps_around() {
        let mut menu = ProfileMenuState::new(sample_profiles(), None);
        assert_eq!(menu.selected, 0);
        menu.move_up();
        assert_eq!(menu.selected, 2);
        menu.move_down();
        assert_eq!(menu.selected, 0);
        menu.move_down();
        assert_eq!(menu.selected, 1);
        assert_eq!(menu.selected_profile().unwrap().name, "Git Bash");
    }

    #[test]
    fn place_menu_clamps_inside_viewport() {
        let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
        let r = place_menu(
            Some(Rect::new(760.0, 10.0, 20.0, 24.0)),
            220.0,
            100.0,
            8.0,
            vp,
        );
        assert_eq!(r.x, 572.0);
        assert_eq!(r.y, 38.0);

        let centered = place_menu(None, 220.0, 100.0, 8.0, vp);
        assert_eq!(centered.x, 290.0);
    }
}
