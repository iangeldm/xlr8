//! Profile dropdown menu listing visible shell profiles (SPEC 05/07),
//! anchored to the split `+` / `▾` button or opened via `new_tab_with_profile`.

use std::path::Path;

use crate::config::theme::Theme;
use crate::renderer::Renderer;
use crate::shell::profiles::Profile;
#[allow(unused_imports)]
use crate::ui::design::*;

use super::design::{BODY, CAPTION, Elevation, ICON_MD, SPACE, metric_row_compact_h, radius_lg};
use super::layout::{Padding, Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::statusbar;
use super::text::TextCache;
use super::widgets::{self, Painter};

/// Active state of the open profile dropdown menu.
#[derive(Debug, Clone)]
pub struct ProfileMenuState {
    /// The local profiles, then the SSH ones (SPEC 36).
    pub profiles: Vec<Profile>,
    pub selected: usize,
    pub anchor: Option<Rect>,
    pub menu_rect: Rect,
    /// No `ssh` program: the SSH rows are disabled.
    pub ssh_missing: bool,
    /// First row drawn, when they do not all fit.
    scroll: usize,
    /// Rows that fit, from the last draw.
    visible_rows: usize,
}

impl ProfileMenuState {
    pub fn new(mut profiles: Vec<Profile>, anchor: Option<Rect>) -> Self {
        profiles.sort_by_key(|p| p.ssh.is_some());
        Self {
            profiles,
            selected: 0,
            anchor,
            menu_rect: Rect::default(),
            ssh_missing: false,
            scroll: 0,
            visible_rows: usize::MAX,
        }
    }

    /// The hosts of `~/.ssh/config` and where `ssh` is. They go at the end,
    /// so no row moves under the pointer.
    pub fn add_ssh(&mut self, imported: Vec<Profile>, program: Option<&Path>) {
        self.profiles.extend(imported);
        match program {
            Some(program) => {
                for profile in self.profiles.iter_mut().filter(|p| p.ssh.is_some()) {
                    program.clone_into(&mut profile.command);
                }
            }
            None => self.ssh_missing = true,
        }
    }

    /// Whether row `index` is an SSH profile that cannot run.
    pub fn disabled(&self, index: usize) -> bool {
        self.ssh_missing && self.profiles.get(index).is_some_and(|p| p.ssh.is_some())
    }

    /// The first SSH profile: the «SSH» header goes above it.
    fn ssh_start(&self) -> Option<usize> {
        self.profiles.iter().position(|p| p.ssh.is_some())
    }

    /// The row of profile `index`, counting the header.
    fn row_of(&self, index: usize) -> usize {
        index + usize::from(self.ssh_start().is_some_and(|start| index >= start))
    }

    fn rows(&self) -> usize {
        self.profiles.len() + usize::from(self.ssh_start().is_some())
    }

    /// Scrolls by `delta` rows; whether it moved.
    pub fn wheel(&mut self, delta: isize) -> bool {
        let max = self.rows().saturating_sub(self.visible_rows);
        let next = self.scroll.saturating_add_signed(delta).min(max);
        let moved = next != self.scroll;
        self.scroll = next;
        moved
    }

    fn show_selected(&mut self) {
        let row = self.row_of(self.selected);
        // The header stays with the first host.
        let top = if Some(self.selected) == self.ssh_start() {
            row - 1
        } else {
            row
        };
        if top < self.scroll {
            self.scroll = top;
        } else if row >= self.scroll.saturating_add(self.visible_rows) {
            self.scroll = row + 1 - self.visible_rows;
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
        self.show_selected();
    }

    pub fn move_down(&mut self) {
        if self.profiles.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.profiles.len();
        self.show_selected();
    }

    #[cfg(test)]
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
    let fit = (((max_h - pad * 2.0) / item_h).floor() as usize).max(1);
    state.visible_rows = fit;
    state.wheel(0);
    let height = state.rows().min(fit) as f32 * item_h + pad * 2.0;
    let margin = p.s(SPACE[3]);
    let menu_rect = place_menu(state.anchor, width, height, margin, viewport);
    state.menu_rect = menu_rect;
    let style = p.design.elevation(Elevation::Floating);
    let radius = p.s(radius_lg());
    p.surface(menu_rect, &style, radius, viewport);

    let inner = menu_rect.inset(Padding::all(pad));
    let icon_px = p.s(ICON_MD);
    let row_pad = p.s(SPACE[3]);
    let ssh_start = state.ssh_start();
    if let Some(start) = ssh_start
        && let Some(line) = state.row_of(start).checked_sub(state.scroll + 1)
        && line < fit
    {
        let y = inner.y + line as f32 * item_h;
        let shaped = p.styled("SSH", CAPTION, None);
        let fg = rgba(t.text_muted, 1.0);
        p.emit_centered_y(&shaped, inner.x + row_pad, y, item_h, fg, menu_rect);
    }
    for (i, profile) in state.profiles.iter().enumerate() {
        let Some(line) = state.row_of(i).checked_sub(state.scroll) else {
            continue;
        };
        if line >= fit {
            break;
        }
        let y = inner.y + line as f32 * item_h;
        let row = Rect::new(inner.x, y, inner.w, item_h);
        let id = WidgetId::ProfileMenuItem(i);
        let disabled = state.disabled(i);
        let selected = i == state.selected;
        widgets::list_row(&mut p, ui_state, hits, row, selected, Some(id), menu_rect);
        let icon_color = if selected && !disabled {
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
        let mut w = (row.right() - row_pad - x).max(0.0);
        // Where a host comes from, or why it cannot open.
        let note = match &profile.ssh {
            Some(_) if disabled => Some(crate::ssh::NO_PROGRAM),
            Some(target) if target.imported => Some("~/.ssh/config"),
            _ => None,
        };
        if let Some(note) = note {
            let shaped = p.styled(note, CAPTION, None);
            let at = row.right() - row_pad - shaped.width;
            if at > x + p.s(SPACE[7]) {
                let fg = rgba(t.text_muted, 1.0);
                p.emit_centered_y(&shaped, at, row.y, row.h, fg, menu_rect);
                w = (at - p.s(SPACE[3]) - x).max(0.0);
            }
        }
        if w > 4.0 {
            let shaped = p.styled(&profile.name, BODY, Some(w));
            let fg = if disabled {
                rgba(t.text_muted, 1.0)
            } else {
                p.fg(1.0)
            };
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
    fn ssh_hosts_go_last_and_scroll_into_view() {
        let host = |name: &str| Profile {
            ssh: Some(Box::default()),
            ..Profile::detected(name, PathBuf::from("ssh"))
        };
        let mut profiles = vec![host("api")];
        profiles.extend(sample_profiles());
        let mut menu = ProfileMenuState::new(profiles, None);
        assert_eq!(menu.profiles[3].name, "api");
        assert_eq!(menu.rows(), 5, "four profiles and the header");
        menu.add_ssh(vec![host("SSH: box")], None);
        assert!(menu.disabled(3) && menu.disabled(4) && !menu.disabled(0));
        menu.visible_rows = 3;
        menu.move_up();
        assert_eq!((menu.selected, menu.scroll), (4, 3));
        menu.move_down();
        assert_eq!((menu.selected, menu.scroll), (0, 0));
        assert!(menu.wheel(10) && menu.scroll == 3);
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
