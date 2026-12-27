//! The pointer: who gets a move, a button or the wheel first, and the
//! selection and the links of the terminal.

use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton as WinitMouseButton, MouseScrollDelta};
use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

use crate::bindings::Action;
use crate::blocks::render::block_output_x;
use crate::blocks::{BlockId, BlockMetrics, InputMode, extract_record_output};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::editor::render::hit_test_line_col;
use crate::editor::{format_for_pty, guard_after_resize};
use crate::event::TabId;
use crate::input::Mods;
use crate::input::mouse::{MouseAction, MouseButton, MouseReport, encode_mouse};
use crate::links::{allowed_scheme, link_at};
use crate::pointer::{MULTI_CLICK_MS, pixel_to_block_cell, pixel_to_cell};
use crate::scroll::alternate_scroll_bytes;
use crate::shell::record::AbsLine;
use crate::ui::anim::AnimKey;
use crate::ui::chrome::{self, ChromeHit, WindowButton};
use crate::ui::layout::Rect;
use crate::ui::palette::{self, PaletteButton};
use crate::ui::scrollbars::{ScrollTarget, row_for_offset};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::sidebar::{self, SidebarSection};
use crate::ui::state::WidgetId;
use crate::ui::stats::StatsPage;
use crate::ui::surface::{Dirty, Surface};
use crate::ui::toast::ToastKind;
use crate::ui::{design, topbar};

use super::{App, Prompt, SidebarTabDrag, TabDrag, detach_ui};

pub(super) fn link_modifier(mods: Mods) -> bool {
    if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.ctrl()
    }
}

pub(super) fn open_link(uri: &str) {
    if !allowed_scheme(uri) {
        log::debug!("link not opened, scheme not allowed: {uri}");
        return;
    }
    if let Err(err) = open::that_detached(uri) {
        log::warn!("failed to open {uri}: {err}");
    }
}

/// A handler of the pointer's motion; `true` takes it.
pub(super) type PointerStage = fn(&mut App, &Motion) -> bool;

/// A handler of a mouse button; `true` takes it.
pub(super) type MouseStage = fn(&mut App, &Click, &ActiveEventLoop) -> bool;

/// A handler of the wheel; `true` takes it.
pub(super) type WheelStage = fn(&mut App, &Wheel) -> bool;

/// A move of the pointer, in physical pixels.
pub(super) struct Motion {
    pub(super) position: PhysicalPosition<f64>,
    pub(super) now: Instant,
    pub(super) px: f32,
    pub(super) py: f32,
}

/// A mouse button that goes down or up.
pub(super) struct Click {
    pub(super) pressed: bool,
    pub(super) button: MouseButton,
    pub(super) pos: [f32; 2],
}

/// A turn of the wheel with the pointer at `px`, `py`; `line` is the height
/// of a row of the interface.
pub(super) struct Wheel {
    pub(super) delta: MouseScrollDelta,
    pub(super) px: f32,
    pub(super) py: f32,
    pub(super) line: f32,
}

/// Who gets a move of the pointer first.
pub(super) const POINTER_ORDER: &[(&str, PointerStage)] = &[
    ("scrollbars", App::pointer_scrollbars),
    ("panel_edges", App::pointer_panel_edges),
    ("side_panel", App::pointer_side_panel),
    ("mosaic", App::pointer_mosaic),
    ("session_drag", App::pointer_session_drag),
    ("drags", App::pointer_drags),
    ("window_border", App::pointer_window_border),
    ("hover", App::pointer_hover),
    ("terminal", App::pointer_terminal),
];

/// Who gets a mouse button first.
pub(super) const MOUSE_ORDER: &[(&str, MouseStage)] = &[
    ("closing", App::mouse_closing),
    ("app_menu", App::mouse_app_menu),
    ("remote_question", App::mouse_remote_question),
    ("remote_widgets", App::mouse_remote_widgets),
    ("scrollbars", App::mouse_scrollbars),
    ("settings", App::mouse_settings),
    ("question", App::mouse_question),
    ("clients", App::mouse_clients),
    ("file_question", App::mouse_file_question),
    ("welcome", App::mouse_welcome),
    ("leave_fields", App::mouse_leave_fields),
    ("commit_message", App::mouse_commit_message),
    ("leave_lists", App::mouse_leave_lists),
    ("files_edit", App::mouse_files_edit),
    ("profile_menu", App::mouse_profile_menu),
    ("completion", App::mouse_completion),
    ("stats", App::mouse_stats),
    ("extensions", App::mouse_extensions),
    ("history_search", App::mouse_history_search),
    ("branch_picker", App::mouse_branch_picker),
    ("palette", App::mouse_palette),
    ("middle", App::mouse_middle),
    ("menus", App::mouse_menus),
    ("right", App::mouse_right),
    ("left", App::mouse_left),
    ("links", App::mouse_links),
    ("terminal", App::mouse_terminal),
];

/// Who gets the wheel first.
pub(super) const WHEEL_ORDER: &[(&str, WheelStage)] = &[
    ("settings", App::wheel_settings),
    ("stats", App::wheel_stats),
    ("extensions", App::wheel_extensions),
    ("profile_menu", App::wheel_profile_menu),
    ("palette", App::wheel_palette),
    ("float", App::wheel_float),
    ("clients", App::wheel_clients),
    ("viewer", App::wheel_viewer),
    ("tabs", App::wheel_tabs),
    ("commit_message", App::wheel_commit_message),
    ("changes", App::wheel_changes),
    ("files", App::wheel_files),
    ("sessions", App::wheel_sessions),
    ("input_editor", App::wheel_input_editor),
    ("blocks", App::wheel_blocks),
    ("terminal", App::wheel_terminal),
];

impl App {
    /// Applies a scrollbar drag or track press: scrolls `target` to
    /// `offset` pixels from the top of its content.
    pub(super) fn set_scroll_offset(&mut self, target: ScrollTarget, offset: f32) {
        let scale = self.effective_ui_scale();
        let row = |logical: f32| (logical * scale).round();
        match target {
            ScrollTarget::Grid => {
                let cell_h = self.renderer.as_ref().map_or(1.0, |r| r.cell().height);
                let Some(tab) = self.tabs.active() else {
                    return;
                };
                let (history, current) = {
                    let term = tab.session.term().lock();
                    let grid = term.grid();
                    (grid.history_size(), grid.display_offset())
                };
                let top = (offset / cell_h.max(1.0)).round().max(0.0) as usize;
                let wanted = history.saturating_sub(top.min(history));
                let delta = wanted as i64 - current as i64;
                if delta != 0 {
                    self.scroll_viewport(Scroll::Delta(
                        i32::try_from(delta).unwrap_or(if delta > 0 { i32::MAX } else { i32::MIN }),
                    ));
                }
                return;
            }
            ScrollTarget::Blocks => {
                let vh = self.block_viewport_rect().h;
                if let Some(tab) = self.tabs.active_mut() {
                    let by = offset - tab.blocks.scroll_y;
                    tab.blocks.scroll_by(by, vh);
                }
            }
            ScrollTarget::Palette => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    let max = p.filtered.len().saturating_sub(palette::MAX_VISIBLE_ROWS);
                    p.scroll = row_for_offset(offset, row(design::metric_row_h()), max);
                }
            }
            ScrollTarget::HistorySearch => {
                if let Prompt::HistorySearch(s) = &mut self.prompt {
                    let max = s
                        .results_len()
                        .saturating_sub(crate::ui::history_search::MAX_VISIBLE_ROWS);
                    s.scroll = row_for_offset(offset, row(design::metric_row_compact_h()), max);
                }
            }
            ScrollTarget::Completion => {
                if let Some(popup) = &mut self.completion {
                    let max = popup
                        .items
                        .len()
                        .saturating_sub(crate::ui::completion_popup::MAX_VISIBLE_ROWS);
                    popup.scroll = row_for_offset(offset, row(design::metric_row_compact_h()), max);
                }
            }
            ScrollTarget::Settings => {
                if let Some(state) = &mut self.settings_ui {
                    state.scroll = offset.clamp(0.0, state.max_scroll);
                }
            }
            ScrollTarget::Stats => {
                if let Prompt::Stats(state) = &mut self.prompt {
                    state.scroll = offset.clamp(0.0, state.max_scroll);
                }
            }
            ScrollTarget::Extensions => {
                if let Prompt::Extensions(state) = &mut self.prompt {
                    state.detail_scroll = offset.clamp(0.0, state.detail_max_scroll);
                }
            }
            ScrollTarget::Viewer => self.viewer_set_offset(offset),
        }
        self.schedule_redraw();
    }

    /// Detects the link under the pointer while Ctrl (Cmd on macOS) is
    /// held: underline it and show the hand pointer. Runs only when the
    /// pointer cell or the modifiers change, so plain output costs nothing.
    pub(super) fn update_hover_link(&mut self) {
        let mods = Mods::from_winit(&self.modifiers);
        let link = match (self.active_session(), self.pointer.cell) {
            (Some(session), Some((point, _))) if link_modifier(mods) => {
                link_at(&session.term().lock(), point)
            }
            _ => None,
        };
        if link == self.hover_link {
            return;
        }
        let icon = if link.is_some() {
            CursorIcon::Pointer
        } else {
            CursorIcon::Text
        };
        if let Some(window) = &self.window {
            window.set_cursor(icon);
        }
        self.hover_link = link;
        self.schedule_redraw();
    }

    /// Whether mouse events go to the app: it enabled a mouse mode
    /// (1000/1002/1003) and Shift is not held (Shift forces local selection
    /// and scrolling).
    pub(super) fn app_has_mouse(&self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        session.mode().intersects(TermMode::MOUSE_MODE)
            && !Mods::from_winit(&self.modifiers).shift()
    }

    /// Reports a mouse event at the pointer's cell to the app. Returns the
    /// viewport cell reported.
    pub(super) fn report_mouse(
        &self,
        button: Option<MouseButton>,
        action: MouseAction,
    ) -> Option<(usize, usize)> {
        let session = self.active_session()?;
        let (point, _) = self.pointer.cell?;
        let offset = session.term().lock().grid().display_offset();
        let line = usize::try_from(point.line.0 + offset as i32).unwrap_or(0);
        let report = MouseReport {
            button,
            action,
            col: point.column.0,
            line,
            mods: Mods::from_winit(&self.modifiers),
        };
        if let Some(bytes) = encode_mouse(&report, session.mode()) {
            session.write_remote(&bytes);
        }
        Some((point.column.0, line))
    }

    /// Pointer motion: tracks the cell under the pointer, then reports the
    /// motion to the app or extends a local selection.
    pub(super) fn pointer_moved(&mut self, position: PhysicalPosition<f64>) {
        self.pointer.position = position;
        let motion = Motion {
            position,
            now: Instant::now(),
            px: position.x as f32,
            py: position.y as f32,
        };
        Self::run_stages(POINTER_ORDER, |stage| stage(self, &motion));
    }

    /// The shared scrollbars; a panel's resize handle over them wins.
    pub(super) fn pointer_scrollbars(&mut self, motion: &Motion) -> bool {
        let Motion { now, px, py, .. } = *motion;
        if let Some((target, offset)) = self.scrollbars.drag_to(py, now) {
            self.set_scroll_offset(target, offset);
            return true;
        }
        // A panel's resize handle wins over a scrollbar along the same
        // edge (the list's or the terminal's, even a hidden one).
        let on_handle = self.resize_handle_at([px, py]);
        if !on_handle && self.scrollbars.hover(px, py) {
            self.schedule_redraw();
        }
        if !on_handle
            && self.scrollbars.over(px, py)
            && !matches!(self.chrome_hit([px, py]), ChromeHit::Resize(_))
        {
            if self.ui_state.on_cursor_leave(now) {
                self.schedule_redraw();
            }
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::Default);
            }
            return true;
        }
        false
    }

    /// The docked browser's edge, the floating panels and the commit graph.
    pub(super) fn pointer_panel_edges(&mut self, motion: &Motion) -> bool {
        let Motion { px, py, .. } = *motion;
        // The docked browser's edge and the floating panels (SPEC 14).
        if self.browser_resizing {
            self.browser_resize_to(px);
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::ColResize);
            }
            return true;
        }
        if self.float_drag_to([px, py]) {
            return true;
        }
        if let Some((start_y, start_h)) = self.scm_graph_drag {
            self.scm_graph_resize_to(start_y, start_h, py);
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::RowResize);
            }
            return true;
        }
        false
    }

    /// A side panel being resized.
    pub(super) fn pointer_side_panel(&mut self, motion: &Motion) -> bool {
        let Motion { position, now, .. } = *motion;
        if let Some((section, start_x, start_w)) = self.panel_resizing {
            use crate::ui::dock::DockSide;
            let eff_scale = self.effective_ui_scale().max(0.1);
            let (surface_w, surface_h, win_scale) =
                self.renderer.as_ref().map_or((1024, 640, 1.0), |r| {
                    let [w, h] = r.surface_size();
                    (w, h, r.scale())
                });
            let delta = (position.x as f32 - start_x) / eff_scale;
            let desired = match self.dock.side_of(section) {
                DockSide::Left => start_w + delta,
                DockSide::Right => start_w - delta,
            };
            // The tools panel only keeps the terminals' room (v0.18.0);
            // Sessions keeps its 160–480 px and 45 % range.
            let clamped = if section == SidebarSection::Files || self.dock.merged {
                let window_w = surface_w as f32 / eff_scale;
                let max = self
                    .dock
                    .max_drag_width(section, window_w, |s| self.dock_shown(s));
                desired.min(max)
            } else {
                sidebar::clamp_width_logical(desired, surface_w as f32, eff_scale)
            };
            self.dock.set_width(section, clamped);
            for (key, side) in [
                (AnimKey::SidebarWidth, DockSide::Left),
                (AnimKey::DockRightWidth, DockSide::Right),
            ] {
                let target = self.dock_target_logical(side, surface_w, eff_scale);
                self.ui_state.anims.set_immediate(key, target, now);
            }
            let dock = self.dock_px(surface_w, eff_scale, now);
            let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                self.active_editor_height_px(self.active_input_mode(), r.cell().height, eff_scale)
            });
            let insets = self.pane_insets(
                self.interface_scale(),
                win_scale,
                surface_w,
                surface_h,
                dock,
                ed_h,
                self.dock_right_logical,
            );
            if let Some(renderer) = &mut self.renderer {
                renderer.set_insets(insets);
            }
            self.sidebar_resize_pending = true;
            self.session_meta_dirty = true;
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::ColResize);
            }
            self.schedule_redraw();
            return true;
        }
        false
    }

    /// A window or a gutter of the mosaic.
    pub(super) fn pointer_mosaic(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        self.mosaic_drag_move([position.x as f32, position.y as f32])
    }

    /// A session dragged in the top tabs or the sidebar.
    pub(super) fn pointer_session_drag(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        let drag_threshold = 6.0 * self.effective_ui_scale();
        if let Some(drag) = &mut self.tab_drag {
            let x = position.x as f32;
            drag.x = x;
            if !drag.active && (x - drag.start_x).abs() >= drag_threshold {
                drag.active = true;
            }
            if drag.active {
                let drag_id = drag.id;
                // The dragged tab's center picks the slot.
                let center = x - drag.grab
                    + self
                        .tab_bar
                        .tab_rects
                        .first()
                        .map_or(0.0, |(_, r)| r.w * 0.5);
                // Within its group: the names of the strip stay in place.
                let group = |id| self.tabs.get(id).map(|t| t.group);
                let target = self
                    .tab_bar
                    .nearest_tab(center)
                    .filter(|&to| group(to) == group(drag_id));
                if let (Some(from), Some(to)) = (
                    self.tabs.index_of(drag_id),
                    target.and_then(|id| self.tabs.index_of(id)),
                ) {
                    self.tabs.reorder(from, to);
                }
                self.schedule_redraw();
                return true;
            }
        }
        if let Some(drag) = &mut self.sidebar_tab_drag {
            let y = position.y as f32;
            drag.y = y;
            if !drag.active && (y - drag.start_y).abs() >= drag_threshold {
                drag.active = true;
            }
            if drag.active {
                let drag_id = drag.id;
                // The dragged row's center picks the slot.
                let center = y - drag.grab
                    + self
                        .sidebar
                        .item_rects
                        .first()
                        .map_or(0.0, |(_, r)| r.h * 0.5);
                let target = self.sidebar.nearest_session(center);
                if let (Some(from), Some(to)) = (
                    self.tabs.index_of(drag_id),
                    target.and_then(|id| self.tabs.index_of(id)),
                ) {
                    self.tabs.reorder(from, to);
                }
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// Every other drag: files, clients, editor, selections.
    pub(super) fn pointer_drags(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        let drag_threshold = 6.0 * self.effective_ui_scale();
        if self.files_drag_move([position.x as f32, position.y as f32], drag_threshold) {
            return true;
        }
        if self.api_drag([position.x as f32, position.y as f32]) {
            return true;
        }
        #[cfg(feature = "sql")]
        if self.sql_drag([position.x as f32, position.y as f32]) {
            return true;
        }
        if self.editor_problems_resize_move(position.y as f32) {
            return true;
        }
        if self.editor_tab_drag_move(position.x as f32, drag_threshold) {
            return true;
        }
        if self.color_drag([position.x as f32, position.y as f32]) {
            return true;
        }
        if self.viewer_dragging {
            self.viewer_drag([position.x as f32, position.y as f32]);
            return true;
        }
        if self.files_inline_drag(position.x as f32) {
            return true;
        }
        if self.scm_message_dragging {
            self.scm_message_drag([position.x as f32, position.y as f32]);
            return true;
        }
        if self.editor_dragging {
            let px = position.x as f32;
            let py = position.y as f32;
            if let Some(tab) = self.tabs.active_mut() {
                let (line, col) = hit_test_line_col(&tab.editor_layout, px, py);
                tab.editor.set_cursor_at_line_col(line, col, true);
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The window's own borders.
    pub(super) fn pointer_window_border(&mut self, motion: &Motion) -> bool {
        let Motion { position, now, .. } = *motion;
        if let ChromeHit::Resize(dir) = self.chrome_hit([position.x as f32, position.y as f32]) {
            let ui_out = self.ui_state.on_cursor_leave(now);
            if ui_out {
                self.schedule_redraw();
            }
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(chrome::resize_cursor(dir));
            }
            return true;
        }
        false
    }

    /// What is under the pointer in xlr8's own surface.
    pub(super) fn pointer_hover(&mut self, motion: &Motion) -> bool {
        let Motion { position, now, .. } = *motion;
        let before = self.ui_state.hovered;
        let ui_out = self
            .ui_state
            .on_cursor_move([position.x as f32, position.y as f32], now);
        self.on_viewer_hover_move([position.x as f32, position.y as f32], now);
        if let Some(menu) = &mut self.app_menu
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.selected != usize::from(idx)
        {
            menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::ContextMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::SettingsMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::ApiMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::BrowserMenu(menu) = &mut self.prompt
            && let Some(WidgetId::BrowserMenuItem(idx)) = self.ui_state.hovered
            && menu.selected != usize::from(idx)
        {
            menu.selected = usize::from(idx);
            self.schedule_redraw();
        }
        if let Prompt::ProfileMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ProfileMenuItem(idx)) = self.ui_state.hovered
            && idx < menu.profiles.len()
            && menu.selected != idx
        {
            menu.selected = idx;
            self.schedule_redraw();
        }
        if let Prompt::Palette(palette) = &mut self.prompt
            && let Some(WidgetId::PaletteItem(idx)) = self.ui_state.hovered
            && idx < palette.filtered.len()
            && palette.selected != idx
        {
            palette.selected = idx;
            self.schedule_redraw();
        }
        let hovered_toast = match self.ui_state.hovered {
            Some(
                WidgetId::ToastBody(id) | WidgetId::ToastClose(id) | WidgetId::ToastAction(id),
            ) => Some(id),
            _ => None,
        };
        self.toasts.set_hovered(hovered_toast, now);
        if ui_out.redraw {
            self.redraw_hover(before);
        }
        if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut())
            && json.dragging
        {
            json.pointer(position.x as f32, position.y as f32, true, false);
            self.schedule_redraw();
        }
        if let Some(state) = &mut self.settings_ui
            && let Some(outcome) = state.drag_color(position.x as f32)
        {
            self.run_settings_side_effects(outcome);
        }
        if let Some(state) = &mut self.settings_ui
            && state.drag_to(position.x as f32)
        {
            self.schedule_redraw();
        }
        if self.settings_ui.is_some() {
            // The settings screen covers the terminals: no terminal hover.
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(if ui_out.over_ui {
                    ui_out.cursor
                } else {
                    CursorIcon::Default
                });
            }
            return true;
        }
        // Block actions show while the pointer is over a block: redraw when
        // it moves to another one.
        let block = if self.blocks_view_active() {
            let area = self.block_viewport_rect();
            let (x, y) = (position.x as f32, position.y as f32);
            self.tabs
                .active()
                .filter(|_| area.contains(x, y))
                .and_then(|tab| tab.blocks.block_at(y - area.y))
        } else {
            None
        };
        if block != self.hovered_block {
            self.hovered_block = block;
            self.schedule_redraw_of(Surface::Pane);
        }
        if ui_out.over_ui
            || self.in_chrome_bars(position.x as f32, position.y as f32)
            || self.viewer_active()
        {
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(if ui_out.over_ui {
                    ui_out.cursor
                } else {
                    CursorIcon::Default
                });
            }
            return true;
        }
        if self.pointer_over_chrome {
            self.pointer_over_chrome = false;
            if let Some(window) = &self.window {
                window.set_cursor(if self.hover_link.is_some() {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Text
                });
            }
        }
        false
    }

    /// The terminal: links, reports to the program and selection.
    pub(super) fn pointer_terminal(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        let cell = if self.blocks_view_active() {
            let area = self.block_viewport_rect();
            let ui_scale = self.effective_ui_scale();
            let (Some(tab), Some(renderer)) = (self.tabs.active(), &self.renderer) else {
                return true;
            };
            let cell_m = renderer.cell();
            let metrics = BlockMetrics::scaled(cell_m.height, ui_scale);
            let output_x = block_output_x(area, ui_scale);
            let lines_to_history = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .lines_to_history();
            let term = tab.session.term().lock();
            let history_size = term.grid().history_size();
            let screen_lines = term.screen_lines();
            let cols = term.columns();
            drop(term);
            match pixel_to_block_cell(
                position,
                output_x,
                area.y,
                area.h,
                cell_m.width,
                cols,
                &tab.blocks,
                metrics,
                lines_to_history,
                history_size,
                screen_lines,
            ) {
                Some(c) => c,
                None => {
                    self.pointer.cell = None;
                    self.update_hover_link();
                    return true;
                }
            }
        } else {
            let (Some(session), Some(renderer)) = (self.active_session(), &self.renderer) else {
                return true;
            };
            let offset = session.term().lock().grid().display_offset();
            pixel_to_cell(position, renderer.layout(), session.size(), offset)
        };
        let Some(session) = self.active_session() else {
            return true;
        };
        let offset = session.term().lock().grid().display_offset();
        // Motion is only handled when the cell changes.
        if self.pointer.cell == Some(cell) {
            return true;
        }
        self.pointer.cell = Some(cell);
        self.update_hover_link();
        let Some(session) = self.active_session() else {
            return true;
        };

        let pressed = self.pointer.pressed;
        if self.pointer.press_reported || (pressed.is_none() && self.app_has_mouse()) {
            let mode = session.mode();
            let wanted = mode.contains(TermMode::MOUSE_MOTION)
                || (mode.contains(TermMode::MOUSE_DRAG) && pressed.is_some());
            let viewport = (
                cell.0.column.0,
                (cell.0.line.0 + offset as i32).max(0) as usize,
            );
            if wanted && self.pointer.last_reported != Some(viewport) {
                self.pointer.last_reported = self.report_mouse(pressed, MouseAction::Motion);
            }
            return true;
        }

        // Dragging with the left button extends the selection.
        if pressed == Some(MouseButton::Left) {
            let mut term = session.term().lock();
            if let Some(selection) = &mut term.selection {
                selection.update(cell.0, cell.1);
                drop(term);
                self.schedule_redraw();
            }
        }
        false
    }

    /// Mouse buttons: reported to the app when it has the mouse; otherwise
    /// the left button selects, the right one copies or pastes and, on
    /// Linux, the middle one pastes PRIMARY.
    pub(super) fn mouse_input(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
        event_loop: &ActiveEventLoop,
    ) {
        let button = match button {
            WinitMouseButton::Left => MouseButton::Left,
            WinitMouseButton::Middle => MouseButton::Middle,
            WinitMouseButton::Right => MouseButton::Right,
            _ => return,
        };
        let pressed = state == ElementState::Pressed;
        let pos = [
            self.pointer.position.x as f32,
            self.pointer.position.y as f32,
        ];
        let click = Click {
            pressed,
            button,
            pos,
        };
        Self::run_stages(MOUSE_ORDER, |stage| stage(self, &click, event_loop));
    }

    /// Closing (SPEC 14): only the window's own controls work.
    pub(super) fn mouse_closing(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Closing (SPEC 14): only the window's own controls work.
        if !self.shutdown.is_running() {
            if pressed && button == MouseButton::Left && self.custom_chrome() {
                match self.chrome_hit(pos) {
                    ChromeHit::Close => self.window_button(WindowButton::Close, event_loop),
                    ChromeHit::Minimize => self.window_button(WindowButton::Minimize, event_loop),
                    ChromeHit::None => {}
                    other => {
                        self.chrome_press(other, Instant::now());
                    }
                }
            }
            return true;
        }
        false
    }

    /// The application menu.
    pub(super) fn mouse_app_menu(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && self.app_menu.is_some() {
            self.app_menu_press(pos, button == MouseButton::Left, event_loop);
            return true;
        }
        false
    }

    /// `Kill process` and Remote's questions, also over Settings.
    pub(super) fn mouse_remote_question(
        &mut self,
        click: &Click,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Remote (SPEC 29), before Settings takes the clicks: a phone pairs
        // while its page is open.
        if matches!(self.prompt, Prompt::KillConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.kill_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::RemoteConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.remote_confirm_button(button, event_loop);
                }
            }
            return true;
        }
        false
    }

    /// Remote's indicator and its `Take back` button.
    pub(super) fn mouse_remote_widgets(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed
            && button == MouseButton::Left
            && matches!(self.prompt, Prompt::None)
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            && matches!(hit, WidgetId::RemoteIndicator | WidgetId::RemoteTakeBack)
        {
            if hit == WidgetId::RemoteIndicator {
                self.open_remote_indicator();
            } else {
                self.remote_release_size();
            }
            return true;
        }
        false
    }

    /// The shared scrollbars (SPEC 12).
    pub(super) fn mouse_scrollbars(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // The shared scrollbars (SPEC 12): the thumb drags, the track pages.
        if button == MouseButton::Left {
            if pressed {
                let on_border = matches!(self.chrome_hit(pos), ChromeHit::Resize(_));
                if !on_border
                    && !self.resize_handle_at(pos)
                    && let Some((target, offset)) =
                        self.scrollbars.press(pos[0], pos[1], Instant::now())
                {
                    if let Some(offset) = offset {
                        self.set_scroll_offset(target, offset);
                    }
                    self.schedule_redraw();
                    return true;
                }
            } else if self.scrollbars.release() {
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// The settings screen.
    pub(super) fn mouse_settings(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Settings take the terminals' place (v0.19.0) and stay until their
        // close button, `Esc` or their top bar button: a press on a panel, a
        // session or the top bar does its own thing and leaves them open.
        // The title bar and the window's borders keep working too.
        let outside_settings = self.settings_ui.as_ref().is_some_and(|state| {
            !state.area.contains(pos[0], pos[1]) && self.chrome_hit(pos) == ChromeHit::None
        });
        if self.settings_ui.is_some() && !outside_settings {
            // Resize borders stay live along the screen's edges.
            if button == MouseButton::Left && self.custom_chrome() {
                let hit = self.chrome_hit(pos);
                if hit != ChromeHit::None {
                    if pressed {
                        match hit {
                            ChromeHit::Minimize => {
                                self.window_button(WindowButton::Minimize, event_loop)
                            }
                            ChromeHit::MaximizeRestore => {
                                self.window_button(WindowButton::MaximizeRestore, event_loop)
                            }
                            ChromeHit::Close => self.window_button(WindowButton::Close, event_loop),
                            other => {
                                self.chrome_press(other, Instant::now());
                            }
                        }
                    }
                    return true;
                }
            }
            self.settings_mouse(pressed, button, pos, event_loop);
            return true;
        }
        false
    }

    /// The close dialog and the questions of Source Control and the API client.
    pub(super) fn mouse_question(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // The close dialog takes every click (SPEC 14).
        if matches!(self.prompt, Prompt::CloseConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::CloseDialogButton(button)) = hit {
                    self.close_dialog_button(button, event_loop);
                }
            }
            return true;
        }
        // So does a Source Control question (SPEC 17).
        if matches!(self.prompt, Prompt::ScmConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.scm_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::ExtensionConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.extension_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::ApiConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.api_confirm_button(button);
                }
            }
            return true;
        }
        false
    }

    /// The menus and dialogs of the SQL and API clients.
    pub(super) fn mouse_clients(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        #[cfg(feature = "sql")]
        if self.sql_mouse(pressed, button, pos) {
            return true;
        }
        if pressed && matches!(self.prompt, Prompt::ApiMenu(_)) {
            self.api_menu_press(pos, button == MouseButton::Left);
            return true;
        }
        if pressed
            && button == MouseButton::Right
            && let Some(WidgetId::Api(widget)) =
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            && self.api_right_press(widget, pos)
        {
            return true;
        }
        if matches!(self.prompt, Prompt::ApiDialog(_)) {
            if pressed
                && button == MouseButton::Left
                && let Some(WidgetId::Api(widget)) =
                    self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            {
                self.api_press(widget, pos);
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The questions of Files and the code editor.
    pub(super) fn mouse_file_question(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if matches!(self.prompt, Prompt::FilesConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.files_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::EditorConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.editor_confirm_button(button);
                }
            }
            return true;
        }
        false
    }

    /// The welcome screen.
    pub(super) fn mouse_welcome(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // The welcome screen takes every click; its buttons close it.
        if matches!(self.prompt, Prompt::Welcome(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                self.welcome_button(hit);
            }
            return true;
        }
        false
    }

    /// Fields that a press elsewhere leaves. Takes nothing.
    pub(super) fn mouse_leave_fields(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click { pressed, pos, .. } = *click;
        if pressed && matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.commit_rename_tab();
        }
        // A press in xlr8's own surface takes the keyboard back from the
        // browser's page (SPEC 14); one outside the address field or the
        // floating explorer's search leaves them.
        if pressed {
            self.browser_focus_back();
            // A press on a floating panel brings it to the front.
            if self.explorer_floating() && self.explorer_float_rect.contains(pos[0], pos[1]) {
                self.float_front = crate::ui::float::PanelKind::Explorer;
            } else if self.browser.mode == crate::ui::float::PanelMode::Floating
                && self.browser_layout.panel.contains(pos[0], pos[1])
            {
                self.float_front = crate::ui::float::PanelKind::Browser;
            }
            let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
            if matches!(self.prompt, Prompt::BrowserUrl)
                && hit
                    != Some(WidgetId::Browser(
                        crate::ui::browser_panel::BrowserPart::Url,
                    ))
            {
                self.prompt = Prompt::None;
                self.browser.field = None;
                self.schedule_redraw();
            }
            if matches!(self.prompt, Prompt::FloatSearch) && hit != Some(WidgetId::FloatSearch) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
        }
        // A press outside the sidebar's search field leaves it (the filter
        // stays).
        if pressed
            && matches!(self.prompt, Prompt::SidebarSearch)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::PanelSearch(_))
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// The commit message box.
    pub(super) fn mouse_commit_message(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // A press in the commit message box places its cursor and gives it
        // the keyboard; a right click opens its context menu preserving selection;
        // a press elsewhere takes the keyboard from it.
        if pressed && matches!(button, MouseButton::Left | MouseButton::Right) {
            let on_box = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
                == Some(WidgetId::ScmMessageBox);
            if on_box {
                if button == MouseButton::Right {
                    self.open_scm_message_menu(Rect::new(pos[0], pos[1], 0.0, 0.0));
                } else {
                    self.scm_message_press(pos);
                }
                return true;
            }
        }
        if pressed && matches!(self.prompt, Prompt::ScmMessage) {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// Lists that a press elsewhere leaves. Takes nothing.
    pub(super) fn mouse_leave_lists(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click { pressed, pos, .. } = *click;
        // The Source Control list keeps it only for presses on its rows.
        if pressed
            && matches!(self.prompt, Prompt::ScmList)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(
                    WidgetId::ScmFile(_)
                        | WidgetId::ScmSectionHeader(_)
                        | WidgetId::ScmRefresh
                        | WidgetId::ScmRowAction(..)
                        | WidgetId::ScmSectionAction(..)
                )
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        // The API tree keeps the keyboard only for presses on the client.
        if pressed
            && matches!(self.prompt, Prompt::ApiTree)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::Api(_))
            )
        {
            self.sidebar.api.rename = None;
            self.sidebar.api.filter_focused = false;
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// The inline create or rename field of Files.
    pub(super) fn mouse_files_edit(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // A press in the Files inline create/rename field places its cursor or
        // selects; a right click opens its menu.
        if pressed
            && matches!(self.prompt, Prompt::FilesInlineEdit)
            && self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
                == Some(WidgetId::FilesInlineInput)
        {
            match button {
                MouseButton::Left => self.files_inline_press(pos[0]),
                MouseButton::Right => {
                    self.open_inline_edit_menu(Rect::new(pos[0], pos[1], 0.0, 0.0));
                }
                _ => {}
            }
            return true;
        }
        // Clicking outside it cancels it.
        if pressed
            && matches!(self.prompt, Prompt::FilesInlineEdit)
            && self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
                != Some(WidgetId::FilesInlineInput)
        {
            self.files_cancel_inline_edit(false);
        }
        if pressed
            && matches!(self.prompt, Prompt::ProjectSearch)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::Search(_))
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        // Likewise the Files tree keeps the keyboard only for presses on it.
        if pressed
            && matches!(self.prompt, Prompt::FilesTree)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(
                    WidgetId::FileRow(_)
                        | WidgetId::FilesRepoRoot
                        | WidgetId::FilesHeaderAction(_)
                        | WidgetId::FilesListBg
                )
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// The menu of terminals.
    pub(super) fn mouse_profile_menu(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::ProfileMenu(_)) {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if button == MouseButton::Left
                && let Some(WidgetId::ProfileMenuItem(idx)) = hit_id
            {
                if let Prompt::ProfileMenu(menu) = std::mem::replace(&mut self.prompt, Prompt::None)
                {
                    self.pick_profile(menu, idx);
                }
                self.schedule_redraw();
                return true;
            }
            // Any click outside the menu closes it.
            let inside = matches!(&self.prompt, Prompt::ProfileMenu(m) if m.menu_rect.contains(pos[0], pos[1]));
            if !inside {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The completion popup.
    pub(super) fn mouse_completion(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Completion popup: a click on a row accepts it, anywhere else closes
        // the popup and is handled as usual.
        if pressed && let Some(popup) = &self.completion {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if let Some(WidgetId::CompletionItem(row)) = hit_id {
                if button == MouseButton::Left {
                    let item = popup.items.get(popup.index_of_row(row)).cloned();
                    self.completion = None;
                    if let Some(item) = item {
                        self.apply_completion(&item);
                    }
                }
                return true;
            }
            if !popup.rect.contains(pos[0], pos[1]) {
                self.completion = None;
                self.schedule_redraw();
            }
        }
        false
    }

    /// The Stats view (v0.16.0).
    pub(super) fn mouse_stats(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click { pressed, pos, .. } = *click;
        // The Stats view (v0.16.0) takes the terminal's place: a press in it
        // is its own; a press elsewhere (a panel, a session, the top bar)
        // goes on as usual and leaves it open until its close button, `Esc`
        // or its top bar button.
        if pressed && let Prompt::Stats(state) = &self.prompt {
            let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
            if state.modal_rect.contains(pos[0], pos[1]) {
                match hit {
                    Some(WidgetId::StatsNav(i)) => {
                        if let Prompt::Stats(state) = &mut self.prompt {
                            state.select(StatsPage::from_index(i));
                        }
                    }
                    Some(WidgetId::StatsTab(i)) => {
                        if let Prompt::Stats(state) = &mut self.prompt {
                            state.select_tab(i);
                        }
                    }
                    Some(WidgetId::StatsClose) => self.prompt = Prompt::None,
                    _ => {}
                }
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// The `Ctrl+R` search.
    pub(super) fn mouse_history_search(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && let Prompt::HistorySearch(state) = &self.prompt {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if let Some(WidgetId::HistorySearchItem(row)) = hit_id {
                if button == MouseButton::Left {
                    let command = state
                        .result(self.suggest.history(), state.index_of_row(row))
                        .map(|e| e.command.clone());
                    let tab_id = state.tab;
                    self.prompt = Prompt::None;
                    if let Some(command) = command {
                        self.set_editor_text(tab_id, &command);
                    }
                }
                return true;
            }
            if !state.rect.contains(pos[0], pos[1]) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The branch picker.
    pub(super) fn mouse_branch_picker(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::BranchPicker(_)) {
            if button == MouseButton::Left {
                self.branch_picker_press(pos);
            } else {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The palette.
    pub(super) fn mouse_palette(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::Palette(_)) {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if button == MouseButton::Left
                && let Some(WidgetId::Utility(part)) = hit_id
            {
                self.utility_press(part);
                return true;
            }
            if button == MouseButton::Left
                && let Some(WidgetId::PaletteField(idx)) = hit_id
            {
                if let Prompt::Palette(palette) = &mut self.prompt
                    && let Some(form) = &mut palette.form
                {
                    if !form.press_part(idx) {
                        form.focus = idx;
                    }
                    self.schedule_redraw();
                }
                return true;
            }
            if button == MouseButton::Left
                && let Some(WidgetId::PaletteButton(idx)) = hit_id
                && let Some(&pressed) = PaletteButton::ALL.get(idx)
            {
                self.palette_press(pressed, event_loop);
                return true;
            }
            if button == MouseButton::Left
                && let Some(WidgetId::PaletteItem(idx)) = hit_id
            {
                if let Prompt::Palette(palette) = &mut self.prompt {
                    palette.select(idx);
                }
                if self.palette_needs_confirm() {
                    return true;
                }
                let new = self.modifiers.state().control_key();
                self.palette_run(event_loop, new);
                return true;
            }
            let inside =
                matches!(&self.prompt, Prompt::Palette(p) if p.modal_rect.contains(pos[0], pos[1]));
            if !inside {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// A middle click on a tab closes it.
    pub(super) fn mouse_middle(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Middle-click on a tab closes it immediately.
        if pressed
            && button == MouseButton::Middle
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1])
        {
            match hit.id {
                WidgetId::Tab(id)
                | WidgetId::TabClose(id)
                | WidgetId::SidebarTab(id)
                | WidgetId::SidebarTabClose(id) => {
                    self.request_close_tab(id, event_loop);
                    return true;
                }
                WidgetId::EditorTab(pane, idx) | WidgetId::EditorTabClose(pane, idx) => {
                    self.editor_tab_close(pane, usize::from(idx));
                    return true;
                }
                WidgetId::SidebarWindow(id, file) | WidgetId::SidebarWindowClose(id, file) => {
                    self.close_session_window(id, usize::from(file), event_loop);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// The menus that are open.
    pub(super) fn mouse_menus(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::ContextMenu(_)) {
            self.context_menu_press(pos, button == MouseButton::Left);
            return true;
        }
        if pressed && matches!(self.prompt, Prompt::Forwards(_)) {
            self.forwards_press(pos);
            return true;
        }
        if pressed && matches!(self.prompt, Prompt::BrowserMenu(_)) {
            self.browser_menu_press(pos, button == MouseButton::Left);
            return true;
        }
        false
    }

    /// A right click opens the menu of what is under it.
    pub(super) fn mouse_right(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Right-click on a Files or Changes row opens its context menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && matches!(
                hit.id,
                WidgetId::FileRow(_)
                    | WidgetId::FileHit(_)
                    | WidgetId::FilesListBg
                    | WidgetId::ScmFile(_)
            )
        {
            let anchor = Rect::new(pos[0], pos[1], 0.0, 0.0);
            self.open_row_menu(hit.id, anchor);
            return true;
        }
        // The text of an API window has its own menu.
        if pressed
            && button == MouseButton::Right
            && self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id) == Some(WidgetId::ViewerText)
            && self.api_text_menu(pos)
        {
            return true;
        }
        // Right-click on the viewer's text opens its menu.
        if pressed
            && button == MouseButton::Right
            && matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::ViewerText | WidgetId::ViewerTip(_) | WidgetId::ViewerImage)
            )
        {
            self.open_viewer_menu(pos);
            return true;
        }
        // Right-click on a side panel's header: where it goes, how it closes.
        if pressed
            && button == MouseButton::Right
            && !self.solo_tools()
            && let Some(section) = self.sidebar.header_at(pos)
        {
            self.open_panel_menu(section, pos);
            return true;
        }
        // Right-click on a session (sidebar row or top tab): its menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && let WidgetId::Tab(id)
            | WidgetId::SidebarTab(id)
            | WidgetId::SidebarWindow(id, _)
            | WidgetId::Pane(id, crate::ui::mosaic::PanePart::Header) = hit.id
        {
            self.open_session_menu(id, Rect::new(pos[0], pos[1], 0.0, 0.0));
            return true;
        }
        // The same on the title bar of its own window.
        if pressed
            && button == MouseButton::Right
            && let Some(detach_ui::DetachKind::Tab(id)) = self.solo
            && pos[1] < topbar::height_px(self.effective_ui_scale())
        {
            self.open_session_menu(id, Rect::new(pos[0], pos[1], 0.0, 0.0));
            return true;
        }
        // Right-click on a group's header: its menu.
        // Right-click on a task of the Project tab: its menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            && let WidgetId::Project(hit) = hit
            && self.project_row_menu(hit, pos)
        {
            return true;
        }
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && let WidgetId::SessionGroup(group) = hit.id
        {
            self.open_group_menu(group, Rect::new(pos[0], pos[1], 0.0, 0.0));
            return true;
        }
        // Right-click on `+` / `▾` opens the profile menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && matches!(hit.id, WidgetId::NewTab | WidgetId::NewTabMenu)
        {
            self.open_profile_menu(Some(hit.rect));
            return true;
        }
        false
    }

    /// xlr8's own surface: what is under the pointer takes the click.
    pub(super) fn mouse_left(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if button != MouseButton::Left {
            self.in_chrome_bars(pos[0], pos[1])
        } else if pressed {
            self.left_press(pos)
        } else {
            self.left_release(pos, event_loop)
        }
    }

    /// The left button goes down on xlr8's own surface.
    pub(super) fn left_press(&mut self, pos: [f32; 2]) -> bool {
        let now = Instant::now();
        let hit_id = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| h.id);
        // Custom decorations: resize borders win over everything;
        // the free title bar moves the window.
        let chrome_hit = self.chrome_hit(pos);
        if matches!(chrome_hit, ChromeHit::Resize(_))
            || (chrome_hit == ChromeHit::Drag && hit_id.is_none())
        {
            self.chrome_press(chrome_hit, now);
            return true;
        }
        if !matches!(hit_id, Some(WidgetId::EditorColor(_))) {
            self.close_color();
        }
        if self.ui_state.on_mouse_down(pos, now) {
            match hit_id {
                Some(WidgetId::EditorColor(part)) => self.color_press(part, pos),
                Some(WidgetId::PanelResize(section)) => {
                    self.panel_resizing = Some((section, pos[0], self.dock.width(section)));
                }
                Some(WidgetId::ScmGraphResize) => {
                    self.scm_graph_drag = Some((pos[1], self.sidebar.scm.graph.height));
                }
                Some(WidgetId::Browser(crate::ui::browser_panel::BrowserPart::Resize)) => {
                    self.browser_resizing = true;
                }
                Some(WidgetId::Browser(_)) => {
                    self.float_front = crate::ui::float::PanelKind::Browser;
                }
                Some(WidgetId::Float(kind, part)) => self.float_press(kind, part, pos),
                Some(WidgetId::Pane(id, part)) => self.pane_press(id, part, pos),
                // A header button acts on the focused window: focus
                // the one it was pressed in.
                Some(WidgetId::ViewerAction(_)) => {
                    if let Some(id) = self.mosaic.pane_at(pos[0], pos[1])
                        && self.tabs.active_id() != Some(id)
                    {
                        self.focus_pane(id);
                    }
                }
                Some(WidgetId::MosaicGutter(i)) => self.gutter_press(i),
                Some(WidgetId::Tab(id)) => {
                    let is_double = self.last_tab_click.is_some_and(|(t, last_id)| {
                        last_id == id
                            && now.saturating_duration_since(t)
                                < Duration::from_millis(MULTI_CLICK_MS)
                    });
                    if is_double {
                        self.last_tab_click = None;
                        self.tab_drag = None;
                        self.start_rename_tab(id);
                        return true;
                    }
                    self.last_tab_click = Some((now, id));
                    if self.tabs.activate_id(id) {
                        self.on_active_tab_changed();
                    }
                    let grab = self
                        .tab_bar
                        .tab_rects
                        .iter()
                        .find(|(t, _)| *t == id)
                        .map_or(0.0, |(_, r)| pos[0] - r.x);
                    self.tab_drag = Some(TabDrag {
                        id,
                        start_x: pos[0],
                        active: false,
                        grab,
                        x: pos[0],
                    });
                }
                Some(WidgetId::SidebarTab(id)) => {
                    let is_double = self.last_tab_click.is_some_and(|(t, last_id)| {
                        last_id == id
                            && now.saturating_duration_since(t)
                                < Duration::from_millis(MULTI_CLICK_MS)
                    });
                    if is_double {
                        self.last_tab_click = None;
                        self.sidebar_tab_drag = None;
                        self.start_rename_tab(id);
                        return true;
                    }
                    self.last_tab_click = Some((now, id));
                    if self.tabs.activate_id(id) {
                        self.on_active_tab_changed();
                    }
                    // Reordering a filtered list would be ambiguous.
                    if self.sidebar.filter.is_empty() {
                        let grab = self
                            .sidebar
                            .item_rects
                            .iter()
                            .find(|(t, _)| *t == id)
                            .map_or(0.0, |(_, r)| pos[1] - r.y);
                        self.sidebar_tab_drag = Some(SidebarTabDrag {
                            id,
                            start_y: pos[1],
                            active: false,
                            grab,
                            y: pos[1],
                        });
                    }
                }
                Some(WidgetId::FileRow(node)) => self.files_drag_start(node, pos),
                Some(WidgetId::EditorTab(pane, idx)) => {
                    self.editor_tab_press(pane, usize::from(idx), pos[0]);
                }
                Some(WidgetId::ProblemsResize) => {
                    self.editor_problems_resize_start(pos[1]);
                }
                Some(WidgetId::Api(widget)) => self.api_press(widget, pos),
                #[cfg(feature = "sql")]
                Some(WidgetId::Sql(widget)) => self.sql_press(widget, pos),
                Some(WidgetId::Project(hit)) => self.project_drag_start(hit),
                Some(WidgetId::ViewerText | WidgetId::ViewerTip(_) | WidgetId::ViewerImage) => {
                    self.api_focus_editor(pos);
                    #[cfg(feature = "sql")]
                    self.sql_focus_editor(pos);
                    self.viewer_press(pos);
                }
                Some(WidgetId::InputEditor) => {
                    if let Some(tab) = self.tabs.active_mut() {
                        let (line, col) = hit_test_line_col(&tab.editor_layout, pos[0], pos[1]);
                        let clicks = match self.editor_last_click {
                            Some((t, prev_pos, count))
                                if prev_pos == (line, col)
                                    && now.saturating_duration_since(t)
                                        < Duration::from_millis(MULTI_CLICK_MS) =>
                            {
                                count % 3 + 1
                            }
                            _ => 1,
                        };
                        self.editor_last_click = Some((now, (line, col), clicks));
                        let extend = Mods::from_winit(&self.modifiers).shift();
                        match clicks {
                            2 => tab.editor.select_word_at_line_col(line, col),
                            3 => tab.editor.select_line_at(line),
                            _ => tab.editor.set_cursor_at_line_col(line, col, extend),
                        }
                        self.editor_dragging = clicks == 1;
                    }
                }
                _ => {}
            }
            self.schedule_redraw();
            return true;
        }
        if self.mosaic_background_press(pos) {
            return true;
        }
        if self.in_chrome_bars(pos[0], pos[1]) {
            #[cfg(target_os = "macos")]
            if pos[1] < topbar::height_px(self.effective_ui_scale())
                && let Some(window) = &self.window
            {
                let _ = window.drag_window();
            }
            return true;
        }
        false
    }

    /// The left button goes up: ends a drag, or clicks a widget.
    pub(super) fn left_release(&mut self, pos: [f32; 2], event_loop: &ActiveEventLoop) -> bool {
        self.color_pointer_up();
        self.api_release_drag();
        #[cfg(feature = "sql")]
        self.sql_release_drag();
        if self.mosaic_drag_end() {
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.viewer_dragging {
            self.viewer_dragging = false;
            self.ui_state.pressed = None;
            self.markdown_release(pos);
            self.schedule_redraw();
            return true;
        }
        if self.files_inline_release() {
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.scm_message_dragging {
            self.scm_message_dragging = false;
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.editor_dragging {
            self.editor_dragging = false;
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.browser_resizing || self.float_release() {
            self.browser_resizing = false;
            self.ui_state.pressed = None;
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                self.resize_session(size);
            }
            self.schedule_redraw();
            return true;
        }
        if self.scm_graph_drag.take().is_some() {
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.panel_resizing.take().is_some() {
            self.ui_state.pressed = None;
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                self.resize_session(size);
            }
            self.sidebar_resize_pending = false;
            self.schedule_redraw();
            return true;
        }
        let was_dragging = self.tab_drag.take().is_some_and(|d| d.active)
            || self.sidebar_tab_drag.take().is_some_and(|d| d.active)
            || self.project_drag_finish(pos)
            || self.files_drag_finish()
            || self.editor_tab_drag_finish()
            || self.editor_problems_resize_finish();
        if self.ui_state.pressed.is_some() || was_dragging {
            if let Some(clicked) = self.ui_state.on_mouse_up(pos)
                && !was_dragging
            {
                self.widget_clicked(clicked, pos, event_loop);
            }
            self.schedule_redraw();
            return true;
        }
        self.in_chrome_bars(pos[0], pos[1]) && self.pointer.pressed.is_none()
    }

    /// A click on `clicked`.
    pub(super) fn widget_clicked(
        &mut self,
        clicked: WidgetId,
        pos: [f32; 2],
        event_loop: &ActiveEventLoop,
    ) {
        match clicked {
            WidgetId::SshBar { tab, button } => {
                self.ssh_button(TabId(tab), button);
            }
            WidgetId::ToastClose(id) => {
                self.toasts.dismiss(id);
            }
            WidgetId::WindowButton(button) => {
                self.window_button(button, event_loop);
            }
            WidgetId::AppMenu => self.toggle_app_menu(),
            WidgetId::ExtensionsButton => self.toggle_extensions_view(),
            WidgetId::ToolsTab(tab)
                if self.solo_tools()
                    && matches!(
                        tab,
                        crate::ui::sidebar::ToolsTab::Browser
                            | crate::ui::sidebar::ToolsTab::Project
                    ) =>
            {
                // The browser stays in the main window: the
                // panel goes back there with it.
                self.tools_tab = tab;
                self.request_detach(detach_ui::DetachKind::Tools);
            }
            WidgetId::SessionsTab => {
                self.toggle_panel_open(SidebarSection::Sessions);
            }
            WidgetId::ToolsTab(tab) => {
                if tab == crate::ui::sidebar::ToolsTab::Browser && !self.browser_embedded() {
                    self.browser_button();
                } else {
                    self.open_tools(tab);
                }
            }
            WidgetId::Pane(id, part) => self.pane_click(id, part),
            WidgetId::Project(hit) => self.project_click(hit),
            WidgetId::SessionGroup(group) => self.focus_group(group),
            WidgetId::SessionGroupAdd(group) => {
                let profile = self.profile_for_new_tab();
                self.spawn_in_group(profile, group);
            }
            WidgetId::NewGroup => self.open_new_group(),
            WidgetId::StatusForwards => self.open_forwards(),
            WidgetId::StatusCwd => {
                let anchor = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .map(|h| h.rect)
                    .unwrap_or_default();
                self.open_cwd_menu(anchor);
            }
            WidgetId::PanelClose(_) if self.solo_tools() => {
                self.request_detach(detach_ui::DetachKind::Tools);
            }
            WidgetId::PanelClose(section) => self.close_panel(section),
            WidgetId::SidebarSectionTab(section) => {
                self.select_sidebar_section(section);
            }
            WidgetId::FileRow(node) => self.files_click(node),
            WidgetId::FileHit(i) => self.files_hit_click(i as usize),
            WidgetId::ScmFile(id) => self.scm_file_click(id),
            WidgetId::ScmSectionHeader(section) => {
                self.scm_toggle_section(section);
            }
            WidgetId::ScmRefresh => self.scm_refresh(),
            WidgetId::ScmRowAction(row, action) => {
                self.scm_row_action(row, action);
            }
            WidgetId::ScmSectionAction(_, action) => {
                self.scm_section_action(action);
            }
            WidgetId::ToastAction(id) => self.toast_action(id),
            WidgetId::ScmCommit => self.scm_commit(false),
            WidgetId::ScmBranchChip => self.open_branch_picker(),
            WidgetId::ScmAiGenerate => self.ai_generate(),
            WidgetId::ScmSync | WidgetId::ScmSyncChanges => self.scm_sync_click(),
            WidgetId::ScmPublishRepo => self.scm_publish_repo(),
            WidgetId::ScmInit => self.scm_init(),
            WidgetId::ScmClone => self.scm_clone(),
            WidgetId::StatusScmCancel => self.scm_cancel(),
            WidgetId::ScmContinue => self.scm_continue(false),
            WidgetId::ScmGraphButton(button) => self.scm_graph_button(button),
            WidgetId::ScmGraphRow(index) => self.scm_graph_row_click(index),
            WidgetId::ScmGraphFile(commit, file) => {
                self.scm_graph_file_click(commit, file);
            }
            WidgetId::ScmStash(index) => self.scm_stash_click(index),
            WidgetId::ScmStashAction(index, action) => {
                self.scm_stash_action(index, action);
            }
            WidgetId::ScmStashFile(stash, file) => {
                self.scm_stash_file_click(stash, file);
            }
            WidgetId::ScmAbort => self.scm_continue(true),
            WidgetId::ScmCommitMenu | WidgetId::ScmMore => {
                self.open_scm_menu(clicked);
            }
            WidgetId::Search(widget) => self.project_search_click(widget),
            WidgetId::FilesRepoRoot => self.files_go_to_repo_root(),
            WidgetId::FilesHeaderAction(action) => self.files_header_action(action),
            WidgetId::FilesDocsLink => self.open_shell_integration_docs(),
            WidgetId::ViewerAction(action) => self.viewer_action(action),
            id @ (WidgetId::DetailRow(_) | WidgetId::DetailCopy(_) | WidgetId::DetailMap(_)) => {
                self.media_detail(id)
            }
            WidgetId::PdfThumb(page) => self.media_go_to(page),
            WidgetId::ProblemsFilter(filter) => {
                self.editor_set_problems_filter(filter);
            }
            WidgetId::ProblemsRow(idx) => {
                self.editor_problems_row_click(idx as usize);
            }
            WidgetId::EditorCompletionItem(idx) => {
                self.editor_accept_completion_at(usize::from(idx));
            }
            WidgetId::EditorFold(line) => self.editor_toggle_fold(line),
            WidgetId::EditorTabClose(pane, idx) => {
                self.editor_tab_close(pane, usize::from(idx));
            }
            WidgetId::DiffModeSelect(mode) => self.set_diff_mode(mode),
            WidgetId::DiffFold(row) => self.expand_diff_fold(row),
            WidgetId::DiffHunk(hunk, action) => self.scm_hunk_action(hunk, action),
            WidgetId::UpdateButton => self.ask_to_update(),
            WidgetId::Browser(part) => self.browser_click(part),
            WidgetId::Float(kind, part) => self.float_click(kind, part),
            WidgetId::FloatSearch => {
                self.prompt = Prompt::FloatSearch;
                self.schedule_redraw();
            }
            WidgetId::SidebarDetach => {
                self.request_detach(detach_ui::DetachKind::Tools);
            }
            WidgetId::TabClose(id) | WidgetId::SidebarTabClose(id) => {
                self.request_close_tab(id, event_loop)
            }
            WidgetId::SidebarWindow(id, file) => {
                self.show_session_window(id, usize::from(file));
            }
            WidgetId::SidebarWindowClose(id, file) => {
                self.close_session_window(id, usize::from(file), event_loop);
            }
            WidgetId::SidebarWindows(id) => {
                let folded = &mut self.sidebar.folded_windows;
                if !folded.remove(&id) {
                    folded.insert(id);
                }
                self.schedule_redraw();
            }
            WidgetId::PanelSearch(section) => {
                self.sidebar.section = section;
                self.prompt = Prompt::SidebarSearch;
                self.schedule_redraw();
            }
            // `+` always opens the menu of every terminal
            // (v0.16.0); `Ctrl+T` opens the default one.
            WidgetId::NewTab | WidgetId::NewTabMenu => {
                let anchor = self.ui_state.rect_of(clicked);
                self.open_profile_menu(anchor);
            }
            WidgetId::DirectCancel => {
                if let Some(session) = self.active_session() {
                    session.write(&[0x03]);
                }
            }
            WidgetId::ScrollToBottom => {
                self.perform(Action::ScrollBottom, event_loop);
            }
            WidgetId::BlockHeader(id) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.blocks.select(Some(BlockId(id)));
                }
            }
            WidgetId::BlockToggleCollapse(id) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.blocks.toggle_collapsed(BlockId(id));
                }
            }
            WidgetId::BlockCopyCmd(id) => {
                let cmd = self.tabs.active().and_then(|tab| {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    log.records()
                        .iter()
                        .find(|r| r.id == id)
                        .and_then(|r| r.command.clone())
                });
                if let Some(cmd) = cmd {
                    self.clipboard.store(ClipboardKind::Clipboard, cmd);
                    self.copied_feedback = Some((WidgetId::BlockCopyCmd(id), Instant::now()));
                }
            }
            WidgetId::BlockCopyOut(id) => {
                let out_text = self.tabs.active().and_then(|tab| {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let rec = log.records().iter().find(|r| r.id == id)?.clone();
                    let lth = log.lines_to_history();
                    drop(log);
                    let term = tab.session.term().lock();
                    let cur_abs = AbsLine(lth + term.grid().cursor.point.line.0.max(0) as u64);
                    Some(extract_record_output(&term, &rec, cur_abs, lth))
                });
                if let Some(text) = out_text {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    self.copied_feedback = Some((WidgetId::BlockCopyOut(id), Instant::now()));
                }
            }
            WidgetId::BlockRerun(id) if self.rerun_restored(id) => {}
            WidgetId::BlockRerun(id) => {
                let mode = self.sync_active_input_mode();
                if mode == InputMode::DirectCommand {
                    self.push_toast(ToastKind::Info, "A command is already running".to_owned());
                } else {
                    let vh = self.block_viewport_rect().h;
                    if let Some(tab) = self.tabs.active_mut() {
                        let cmd = {
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            log.records()
                                .iter()
                                .find(|r| r.id == id)
                                .and_then(|r| r.command.clone())
                        };
                        if let Some(cmd) = cmd {
                            let bracketed = tab.session.mode().contains(TermMode::BRACKETED_PASTE);
                            let shell = tab.profile.kind();
                            let mut bytes = format_for_pty(&cmd, bracketed, shell);
                            guard_after_resize(&mut bytes, shell, tab.session.take_resized());
                            tab.session.write(&bytes);
                            tab.blocks.scroll_to_bottom(vh);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The viewer covers the grid; `Ctrl` opens a link.
    pub(super) fn mouse_links(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed, button, ..
        } = *click;
        // The viewer covers the grid: nothing below it gets the click.
        if self.viewer_active() {
            return true;
        }
        // Ctrl+click (Cmd+click) on a link opens it; the click is not
        // reported to the app and does not select.
        if pressed
            && button == MouseButton::Left
            && let Some(link) = &self.hover_link
        {
            // A file of an SSH host is not on this machine (SPEC 36).
            if link.uri.starts_with("file:")
                && self.active_tab().is_some_and(|t| t.session.ssh().is_some())
            {
                return true;
            }
            // Local servers open in the built-in browser (SPEC 14).
            let uri = link.uri.clone();
            if self.browser_embedded() && crate::browser::local_port(&uri).is_some() {
                self.open_url_in_panel(uri);
            } else {
                open_link(&uri);
            }
            return true;
        }
        false
    }

    /// The terminal: reports to the program, selection, copy and paste.
    pub(super) fn mouse_terminal(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed, button, ..
        } = *click;
        if pressed {
            self.pointer.pressed = Some(button);
            // A press goes to the app when it has the mouse; its release and
            // drag follow it, even if Shift changes meanwhile.
            self.pointer.press_reported = self.app_has_mouse();
        } else if self.pointer.pressed == Some(button) {
            self.pointer.pressed = None;
        }

        if self.pointer.press_reported {
            let action = if pressed {
                MouseAction::Press
            } else {
                self.pointer.press_reported = false;
                MouseAction::Release
            };
            self.pointer.last_reported = self.report_mouse(Some(button), action);
            return true;
        }

        match (button, pressed) {
            // Right click: with a selection, copies it and clears it;
            // without one, pastes.
            (MouseButton::Right, true) => {
                if !self.copy_selection(true) {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::Pty);
                }
            }
            // Linux: middle click pastes the PRIMARY selection.
            #[cfg(target_os = "linux")]
            (MouseButton::Middle, true) => {
                self.clipboard
                    .load(ClipboardKind::Primary, PasteTarget::Pty);
            }
            (MouseButton::Left, true) => self.start_selection(),
            (MouseButton::Left, false) => self.finish_selection(),
            _ => {}
        }
        false
    }

    /// Left release: on Linux the selection goes to PRIMARY; with
    /// `copy_on_select` a non-empty selection is also copied to the clipboard.
    pub(super) fn finish_selection(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(text) = self.selection_text() {
            self.clipboard.store(ClipboardKind::Primary, text);
        }
        if self.settings.config.behavior.copy_on_select {
            self.copy_selection(false);
        }
    }

    /// Left press without mouse reporting: starts, or with Shift extends, a
    /// selection. Double click selects a word, triple click a line and
    /// Alt+drag a block.
    pub(super) fn start_selection(&mut self) {
        let Some((point, side)) = self.pointer.cell else {
            return;
        };
        self.key_selection = None;
        let mods = Mods::from_winit(&self.modifiers);
        let clicks = self.pointer.clicks.click(Instant::now(), point);
        let Some(session) = self.active_session() else {
            return;
        };
        let mut term = session.term().lock();
        match &mut term.selection {
            // Shift+click extends the current selection to the clicked cell.
            Some(selection) if mods.shift() => selection.update(point, side),
            current => {
                let ty = match clicks {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ if mods.alt() => SelectionType::Block,
                    _ => SelectionType::Simple,
                };
                // A single click without drag leaves an empty selection:
                // nothing selected.
                *current = Some(Selection::new(ty, point, side));
            }
        }
        drop(term);
        self.schedule_redraw();
    }

    /// Mouse wheel: reported to the app when it has the mouse (one report
    /// per line); otherwise scrolls the scrollback, or sends arrow keys in
    /// the alternate screen when the app asked for `ALTERNATE_SCROLL`.
    pub(super) fn handle_wheel(&mut self, delta: MouseScrollDelta) {
        let wheel = Wheel {
            delta,
            px: self.pointer.position.x as f32,
            py: self.pointer.position.y as f32,
            line: (40.0 * self.effective_ui_scale()).round(),
        };
        Self::run_stages(WHEEL_ORDER, |stage| stage(self, &wheel));
    }

    /// The settings screen.
    pub(super) fn wheel_settings(&mut self, wheel: &Wheel) -> bool {
        let Wheel {
            delta,
            px,
            py,
            line,
        } = *wheel;
        if let Some(state) = &mut self.settings_ui
            && state.area.contains(px, py)
        {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y.signum() as isize * 3,
                MouseScrollDelta::PixelDelta(p) => {
                    -(p.y / f64::from(line.max(1.0))).round() as isize
                }
            };
            if state.page == SettingsPage::ConfigJson
                && let Some(json) = &mut state.json
                && json.layout.text_rect.contains(px, py)
            {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -(y * 3.0).round() as isize,
                    MouseScrollDelta::PixelDelta(p) => {
                        -(p.y / f64::from(json.layout.line_h.max(1.0))).round() as isize
                    }
                };
                json.wheel(lines, Mods::from_winit(&self.modifiers).shift());
                self.schedule_redraw();
                return true;
            }
            if let Some(moved) = state.wheel_picker(rows, px, py) {
                if moved {
                    self.schedule_redraw();
                }
                return true;
            }
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * line,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            if state.nav_rect.contains(px, py) {
                if state.scroll_nav_by(dy) {
                    self.schedule_redraw();
                }
                return true;
            }
            if state.content_rect.contains(px, py) && state.scroll_by(dy) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The Extensions view (SPEC 42): like Stats, a press outside it goes on.
    pub(super) fn mouse_extensions(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        if !click.pressed || !matches!(self.prompt, Prompt::Extensions(_)) {
            return false;
        }
        let [x, y] = click.pos;
        let hit = self.ui_state.hit_test(x, y).map(|h| h.id);
        self.extensions_press(x, y, hit)
    }

    pub(super) fn wheel_extensions(&mut self, wheel: &Wheel) -> bool {
        let Prompt::Extensions(state) = &mut self.prompt else {
            return false;
        };
        let dy = match wheel.delta {
            MouseScrollDelta::LineDelta(_, y) => -y * wheel.line,
            MouseScrollDelta::PixelDelta(p) => -p.y as f32,
        };
        if state.wheel(wheel.px, wheel.py, dy) {
            self.schedule_redraw();
        }
        true
    }

    /// The Stats view.
    pub(super) fn wheel_stats(&mut self, wheel: &Wheel) -> bool {
        let Wheel {
            delta,
            px,
            py,
            line,
        } = *wheel;
        if let Prompt::Stats(state) = &mut self.prompt {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * line,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            let moved = if state.nav_rect.contains(px, py) {
                state.scroll_nav_by(dy)
            } else {
                state.scroll_by(dy)
            };
            if moved {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The menu of terminals.
    pub(super) fn wheel_profile_menu(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, line, .. } = *wheel;
        if let Prompt::ProfileMenu(menu) = &mut self.prompt {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y.signum() as isize,
                MouseScrollDelta::PixelDelta(p) => {
                    -(p.y / f64::from(line.max(1.0))).round() as isize
                }
            };
            if menu.wheel(rows) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The palette.
    pub(super) fn wheel_palette(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if let Prompt::Palette(palette) = &mut self.prompt {
            if palette.list_rect.contains(px, py) {
                let rows = match delta {
                    MouseScrollDelta::LineDelta(_, y) => {
                        if y > 0.0 {
                            -1
                        } else if y < 0.0 {
                            1
                        } else {
                            0
                        }
                    }
                    MouseScrollDelta::PixelDelta(p) => {
                        if p.y > 0.0 {
                            -1
                        } else if p.y < 0.0 {
                            1
                        } else {
                            0
                        }
                    }
                };
                if rows != 0 && palette.scroll_by(rows) {
                    self.schedule_redraw();
                }
            }
            return true;
        }
        false
    }

    /// A floating panel (SPEC 14) keeps the wheel.
    pub(super) fn wheel_float(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        // A floating panel (SPEC 14) keeps the wheel: its list scrolls,
        // nothing below it does.
        if self.over_float([px, py]) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            let moved = if let Some(search) = &mut self.sidebar.files.search
                && search.list_rect.contains(px, py)
            {
                search.scroll_by(shift_px)
            } else if self.sidebar.files.list_rect.contains(px, py) {
                self.sidebar.files.scroll_by(shift_px)
            } else if self.sidebar.scm.list_rect.contains(px, py) {
                self.sidebar.scm.scroll_by(shift_px)
            } else {
                false
            };
            if moved {
                self.schedule_redraw_of(Dirty::PANELS);
            }
            return true;
        }
        false
    }

    /// The Project tab and the API and SQL clients.
    pub(super) fn wheel_clients(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.api.is_some() {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -(y * 3.0).round() as i32,
                MouseScrollDelta::PixelDelta(p) => -(p.y / 20.0).round() as i32,
            };
            if rows != 0 && self.project_wheel(rows, px, py) {
                return true;
            }
            if rows != 0 && self.api_wheel(rows, px, py) {
                return true;
            }
        }
        #[cfg(feature = "sql")]
        {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -(y * 3.0).round() as i32,
                MouseScrollDelta::PixelDelta(p) => -(p.y / 20.0).round() as i32,
            };
            if rows != 0 && self.sql_wheel(rows, px, py) {
                return true;
            }
        }
        false
    }

    /// The file viewer.
    pub(super) fn wheel_viewer(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        self.viewer_wheel(delta, px, py)
    }

    /// The tab strip, when its tabs overflow.
    pub(super) fn wheel_tabs(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        // Horizontal scroll over the tab strip when tabs overflow.
        if self.show_tabs() && self.tab_bar.strip_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(x, y) => {
                    let v = if x.abs() > y.abs() { -x } else { -y };
                    v * 40.0 * scale
                }
                MouseScrollDelta::PixelDelta(p) => {
                    let v = if p.x.abs() > p.y.abs() { -p.x } else { -p.y };
                    v as f32
                }
            };
            if self.tab_bar.scroll_by(shift_px) {
                self.schedule_redraw_of(Surface::TopBar);
            }
            return true;
        }
        false
    }

    /// The commit message box.
    pub(super) fn wheel_commit_message(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.explorer_visible()
            && let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone())
            && let Some(draft) = self.sidebar.scm.drafts.get_mut(&root)
            && draft.box_rect.contains(px, py)
        {
            let delta_rows: isize = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    let raw = (-y * 3.0).round() as isize;
                    if raw == 0 && y.abs() > 0.0 {
                        if y > 0.0 { -1 } else { 1 }
                    } else {
                        raw
                    }
                }
                MouseScrollDelta::PixelDelta(p) => {
                    let line_h = draft.line_h.max(1.0);
                    (-(p.y as f32) / line_h).round() as isize
                }
            };
            let scrolled = draft.scroll_by(delta_rows);
            let can_scroll = draft.can_scroll();
            if scrolled {
                self.schedule_redraw();
            }
            if can_scroll {
                return true;
            }
        }
        false
    }

    /// The commit graph and the list of changes.
    pub(super) fn wheel_changes(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.sidebar.scm.graph.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.scm.graph.scroll_by(shift_px) {
                self.scm_graph_more();
                self.schedule_redraw_of(Dirty::PANELS);
            }
            return true;
        }
        if self.sidebar.scm.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.scm.scroll_by(shift_px) {
                self.schedule_redraw_of(Dirty::PANELS);
            }
            return true;
        }
        false
    }

    /// The search results and the tree of Files.
    pub(super) fn wheel_files(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self
            .sidebar
            .files
            .search
            .as_ref()
            .is_some_and(|s| s.list_rect.contains(px, py))
        {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if let Some(search) = &mut self.sidebar.files.search
                && search.scroll_by(shift_px)
            {
                self.schedule_redraw();
            }
            return true;
        }
        if self.sidebar.files.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.files.scroll_by(shift_px) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The list of sessions.
    pub(super) fn wheel_sessions(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.sidebar.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.scroll_by(shift_px) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The input editor.
    pub(super) fn wheel_input_editor(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.active_input_mode() == InputMode::Editor
            && self
                .tabs
                .active()
                .is_some_and(|t| t.editor_layout.text_rect.contains(px, py))
        {
            let delta_lines: isize = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    if y > 0.0 {
                        -1
                    } else if y < 0.0 {
                        1
                    } else {
                        0
                    }
                }
                MouseScrollDelta::PixelDelta(p) => {
                    if p.y > 0.0 {
                        -1
                    } else if p.y < 0.0 {
                        1
                    } else {
                        0
                    }
                }
            };
            if delta_lines != 0
                && let Some(tab) = self.tabs.active_mut()
            {
                let max_vis = self.settings.config.editor.max_height_lines.max(1);
                let max_scroll = tab.editor.line_count().saturating_sub(max_vis);
                let next = (tab.editor.scroll_line() as isize + delta_lines)
                    .clamp(0, max_scroll as isize) as usize;
                tab.editor.set_scroll_line(next);
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The blocks view.
    pub(super) fn wheel_blocks(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, .. } = *wheel;
        if self.blocks_view_active() && !self.app_has_mouse() {
            let area = self.block_viewport_rect();
            let cell_h = self.renderer.as_ref().map_or(20.0, |r| r.cell().height);
            let delta_y = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * cell_h * 3.0,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if delta_y.abs() > 0.0 {
                let line_delta = matches!(delta, MouseScrollDelta::LineDelta(..));
                if self.settings.config.ui.smooth_scroll && line_delta {
                    let key = self.smooth_key();
                    if let (Some(key), Some(tab)) = (key, self.tabs.active_mut()) {
                        crate::smooth::wheel_blocks(
                            &mut tab.blocks,
                            &mut self.ui_state.anims,
                            key,
                            delta_y,
                            area.h,
                            Instant::now(),
                        );
                        self.schedule_redraw_of(Surface::Pane);
                    }
                } else {
                    // Touchpad pixels apply directly.
                    self.scroll_blocks_with(|blocks, vh| blocks.scroll_by(delta_y, vh));
                }
            }
            return true;
        }
        false
    }

    /// The terminal: reports to the program, or its scrollback.
    pub(super) fn wheel_terminal(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, .. } = *wheel;
        let Some(renderer) = &self.renderer else {
            return true;
        };
        let cell_height = renderer.cell().height;
        let lines = self.wheel.lines(delta, Instant::now(), cell_height);

        if self.app_has_mouse() {
            let vertical = if lines > 0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            for _ in 0..lines.unsigned_abs() {
                self.report_mouse(Some(vertical), MouseAction::Press);
            }
            // Horizontal wheel (tilt): one report per notch.
            if let MouseScrollDelta::LineDelta(x, _) = delta {
                // At least one report for a fractional notch.
                let notches = if x == 0.0 {
                    0
                } else {
                    (x.abs().round() as u32).max(1)
                };
                let horizontal = if x > 0.0 {
                    MouseButton::WheelRight
                } else {
                    MouseButton::WheelLeft
                };
                for _ in 0..notches {
                    self.report_mouse(Some(horizontal), MouseAction::Press);
                }
            }
            return true;
        }

        if lines == 0 {
            return true;
        }
        let Some(session) = self.active_session() else {
            return true;
        };
        let mode = session.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            if mode.contains(TermMode::ALTERNATE_SCROLL) {
                let app_cursor = mode.contains(TermMode::APP_CURSOR);
                session.write_remote(&alternate_scroll_bytes(lines, app_cursor));
            }
            return true;
        }
        if self.settings.config.ui.smooth_scroll && matches!(delta, MouseScrollDelta::LineDelta(..))
        {
            self.smooth_grid_scroll(lines);
        } else {
            self.scroll_viewport(Scroll::Delta(lines));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first handler that takes an event wins: its place is behavior
    /// (SPEC 41).
    #[test]
    fn the_mouse_and_the_wheel_keep_their_order() {
        fn names<S>(order: &[(&'static str, S)]) -> Vec<&'static str> {
            order.iter().map(|(name, _)| *name).collect()
        }
        assert_eq!(
            names(POINTER_ORDER),
            [
                "scrollbars",
                "panel_edges",
                "side_panel",
                "mosaic",
                "session_drag",
                "drags",
                "window_border",
                "hover",
                "terminal",
            ]
        );
        assert_eq!(
            names(MOUSE_ORDER),
            [
                "closing",
                "app_menu",
                "remote_question",
                "remote_widgets",
                "scrollbars",
                "settings",
                "question",
                "clients",
                "file_question",
                "welcome",
                "leave_fields",
                "commit_message",
                "leave_lists",
                "files_edit",
                "profile_menu",
                "completion",
                "stats",
                "extensions",
                "history_search",
                "branch_picker",
                "palette",
                "middle",
                "menus",
                "right",
                "left",
                "links",
                "terminal",
            ]
        );
        assert_eq!(
            names(WHEEL_ORDER),
            [
                "settings",
                "stats",
                "extensions",
                "profile_menu",
                "palette",
                "float",
                "clients",
                "viewer",
                "tabs",
                "commit_message",
                "changes",
                "files",
                "sessions",
                "input_editor",
                "blocks",
                "terminal",
            ]
        );
    }
}
