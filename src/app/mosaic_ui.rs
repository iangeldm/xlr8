//! The mosaic in the app (v0.17.0): which windows show, where (the focused
//! one gets the native terminal pipeline through the renderer's insets),
//! focus by click (a window, or the app between them), drag to reorder,
//! gutters to resize, maximize, and file/diff windows.

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use super::tabs_ui::SpawnSlot;
use super::{App, Prompt};
use crate::blocks::InputMode;
use crate::event::TabId;
use crate::renderer::ViewportInsets;
use crate::session::TermSession;
use crate::tabs::{Tab, TabKind};
use crate::ui::layout::Rect;
use crate::ui::mosaic::{self, PanePart, PaneRect};
use crate::ui::sidebar::{WindowKind, WindowRow};
use crate::ui::surface::Dirty;
use crate::ui::viewer::TabView;

/// Two presses of a gutter this close are a double click.
const GUTTER_DOUBLE: Duration = Duration::from_millis(400);

/// Minimum interval between coalesced `Term::resize` + PTY resizes while
/// dragging a mosaic gutter (exact commit always runs on release).
pub(super) const GUTTER_RESIZE_COALESCE: Duration = Duration::from_millis(70);

/// Coalesces PTY resizes while dragging a mosaic gutter (SPEC 25).
#[derive(Debug, Clone, Copy)]
pub(super) struct PendingPaneResize {
    pub last_sent: Instant,
    pub dirty: bool,
}

/// A window being dragged by its header.
#[derive(Debug, Clone, Copy)]
pub(super) struct PaneDrag {
    pub id: TabId,
    pub start: [f32; 2],
    /// Pointer minus the window's top left at the press.
    pub grab: [f32; 2],
    /// Last pointer position.
    pub pos: [f32; 2],
    pub active: bool,
}

impl App {
    /// The windows of the main window (`(id, group)`): the ones not moved
    /// into a window of their own.
    fn main_windows(&self) -> Vec<(TabId, u64)> {
        self.tabs
            .tabs()
            .iter()
            .filter(|t| !self.is_detached(t.id))
            .map(|t| (t.id, t.group))
            .collect()
    }

    /// The windows of the mosaic, in order: the active group's, or its
    /// focused one while the group is maximized.
    pub(super) fn visible_panes(&self) -> Vec<TabId> {
        // A detached window shows its tab alone (v0.19.0).
        match self.solo {
            Some(super::detach_ui::DetachKind::Tab(id)) => return vec![id],
            Some(super::detach_ui::DetachKind::Tools) => return Vec::new(),
            None => {}
        }
        let Some(active) = self.tabs.active() else {
            return Vec::new();
        };
        self.mosaic
            .shown(&self.main_windows(), active.group, active.id)
    }

    /// Whether the window `id` shows in a maximized session.
    pub(super) fn is_maximized(&self, id: TabId) -> bool {
        self.tabs
            .get(id)
            .is_some_and(|t| self.mosaic.maximized_groups.contains(&t.group))
    }

    /// Ends the maximized mode of the sessions left with a single window.
    pub(super) fn prune_maximized(&mut self) {
        let windows = self.main_windows();
        self.mosaic.prune_maximized(&windows);
    }

    /// Gap around the windows (physical); none in a window of its own, whose
    /// content reaches its edges.
    pub(super) fn pane_gap(eff: f32, solo: bool) -> f32 {
        if solo {
            0.0
        } else {
            (mosaic::gap() * eff).round()
        }
    }

    /// Border of a window's card (physical); none in a window of its own.
    pub(super) fn pane_border(eff: f32, solo: bool) -> f32 {
        if solo { 0.0 } else { eff.max(1.0).round() }
    }

    /// Where the windows tile (physical): between the side panels, under
    /// the top bar and above the status line, a gap from each.
    pub(super) fn mosaic_area(
        work: ViewportInsets,
        surface_w: u32,
        surface_h: u32,
        eff: f32,
        solo: bool,
    ) -> Rect {
        let gap = Self::pane_gap(eff, solo);
        let w = surface_w as f32;
        let h = surface_h as f32;
        Rect::new(
            work.left + gap,
            work.top + gap,
            (w - work.left - work.right - gap * 2.0).max(1.0),
            (h - work.top - work.bottom - gap * 2.0).max(1.0),
        )
    }

    /// The group whose windows the mosaic shows: the active one's, or the one
    /// of the window that is alone in its own.
    pub(super) fn visible_group(&self) -> u64 {
        let tab = match self.solo {
            Some(super::detach_ui::DetachKind::Tab(id)) => self.tabs.get(id),
            _ => self.tabs.active(),
        };
        tab.map_or(0, |t| t.group)
    }

    /// Every window of `group`, also the ones in a window of their own.
    pub(super) fn group_members(&self, group: u64) -> Vec<TabId> {
        self.tabs
            .tabs()
            .iter()
            .filter(|t| t.group == group)
            .map(|t| t.id)
            .collect()
    }

    /// The smallest a window of a split may be, in physical pixels.
    pub(super) fn split_min(eff: f32) -> [f32; 2] {
        [160.0 * eff, 90.0 * eff]
    }

    /// The windows tiled in `area` (on a copy of the weights).
    pub(super) fn panes_in(&self, area: Rect, eff: f32) -> Vec<PaneRect> {
        let mut state = self.mosaic.clone();
        let gap = Self::pane_gap(eff, self.solo.is_some());
        let border = Self::pane_border(eff, self.solo.is_some());
        let ids = self.visible_panes();
        let headers = self.pane_headers(&ids, eff);
        let group = self.visible_group();
        let members = self.group_members(group);
        let windows = mosaic::GroupWindows {
            id: group,
            members: &members,
            active: self.tabs.active_id(),
            min: Self::split_min(eff),
        };
        mosaic::layout(&mut state, &windows, area, &ids, gap, &headers, border)
    }

    /// Header height of each window: none for a file or diff window, nor in
    /// a window of its own (its title bar is the header).
    pub(super) fn pane_headers(&self, ids: &[TabId], eff: f32) -> Vec<f32> {
        let header = (mosaic::header_h() * eff).round();
        ids.iter()
            .map(|&id| {
                if self.solo.is_some() || self.tabs.get(id).is_some_and(Tab::is_viewer) {
                    0.0
                } else {
                    header
                }
            })
            .collect()
    }

    /// Exact content insets for the first terminal pane before it is pushed to
    /// `self.tabs`, so the initial `TermSession::spawn` starts at the final
    /// grid size without redundant startup PTY resizes (SPEC 20).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn initial_pane_insets(
        &self,
        ui_scale: f32,
        window_scale: f32,
        surface_w: u32,
        surface_h: u32,
        dock: (f32, f32),
        editor_height_px: f32,
        dock_right_logical: f32,
    ) -> ViewportInsets {
        let work = Self::chrome_insets(
            ui_scale,
            window_scale,
            surface_w,
            surface_h,
            dock,
            0.0,
            dock_right_logical,
            self.solo.is_none(),
        );
        let eff = ui_scale * window_scale;
        let area = Self::mosaic_area(work, surface_w, surface_h, eff, self.solo.is_some());
        let mut state = self.mosaic.clone();
        let gap = Self::pane_gap(eff, self.solo.is_some());
        let border = Self::pane_border(eff, self.solo.is_some());
        let header = (mosaic::header_h() * eff).round();
        let dummy = TabId(0);
        let windows = mosaic::GroupWindows {
            id: 0,
            members: &[dummy],
            active: Some(dummy),
            min: Self::split_min(eff),
        };
        let Some(pane) =
            mosaic::layout(&mut state, &windows, area, &[dummy], gap, &[header], border)
                .into_iter()
                .next()
        else {
            return work;
        };
        content_insets(pane.content, surface_w, surface_h, editor_height_px)
    }

    /// The renderer's insets: the focused window's content (its input
    /// editor at its bottom). Without windows, the space between the
    /// chrome bars.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pane_insets(
        &self,
        ui_scale: f32,
        window_scale: f32,
        surface_w: u32,
        surface_h: u32,
        dock: (f32, f32),
        editor_height_px: f32,
        dock_right_logical: f32,
    ) -> ViewportInsets {
        let work = Self::chrome_insets(
            ui_scale,
            window_scale,
            surface_w,
            surface_h,
            dock,
            0.0,
            dock_right_logical,
            self.solo.is_none(),
        );
        let eff = ui_scale * window_scale;
        let area = Self::mosaic_area(work, surface_w, surface_h, eff, self.solo.is_some());
        let active = self.tabs.active_id();
        let Some(content) = self
            .panes_in(area, eff)
            .into_iter()
            .find(|p| Some(p.id) == active)
            .map(|p| p.content)
        else {
            return Self::chrome_insets(
                ui_scale,
                window_scale,
                surface_w,
                surface_h,
                dock,
                editor_height_px,
                dock_right_logical,
                self.solo.is_none(),
            );
        };
        content_insets(content, surface_w, surface_h, editor_height_px)
    }

    /// The space between the chrome bars and the side panels (what the
    /// status line, Stats and Settings use).
    pub(super) fn work_insets(&self) -> ViewportInsets {
        let Some(renderer) = &self.renderer else {
            return ViewportInsets::default();
        };
        let [w, h] = renderer.surface_size();
        let eff = self.effective_ui_scale();
        let dock = self.dock_px(w, eff, Instant::now());
        let win = renderer.scale();
        Self::chrome_insets(
            eff / win.max(0.01),
            win,
            w,
            h,
            dock,
            0.0,
            self.dock_right_logical,
            self.solo.is_none(),
        )
    }

    /// Resizes every currently visible terminal pane to its rectangle (with
    /// its input editor and block padding reserved). Hidden tabs and tabs in
    /// other groups keep their existing size until they become visible again.
    pub(super) fn resize_panes(&mut self, surface_w: u32, surface_h: u32) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let cell = renderer.cell();
        let padding = renderer.padding();
        let eff = self.effective_ui_scale();
        let work = self.work_insets();
        let area = Self::mosaic_area(work, surface_w, surface_h, eff, self.solo.is_some());
        let panes = self.panes_in(area, eff);
        let max_lines = self.settings.config.editor.max_height_lines;
        let block_extra_x = (crate::blocks::render::block_pad_x_px(eff) - padding).max(0.0);
        let sizes: Vec<(TabId, crate::session::TermSize)> = self
            .tabs
            .tabs()
            .iter()
            // Each window sizes its own visible tabs (v0.19.0, SPEC 25).
            .filter(|tab| self.tab_in_context(tab.id))
            .filter_map(|tab| {
                let p = panes.iter().find(|p| p.id == tab.id)?;
                let editor = editor_px(tab, max_lines, cell.height, eff);
                let mut insets = content_insets(p.content, surface_w, surface_h, editor);
                if matches!(tab.input_mode, InputMode::Editor | InputMode::DirectCommand)
                    && block_extra_x > 0.0
                {
                    insets.left += block_extra_x;
                    insets.right += block_extra_x;
                }
                Some((
                    tab.id,
                    crate::session::TermSize::from_pixels(
                        surface_w, surface_h, cell, padding, insets,
                    ),
                ))
            })
            .collect();
        for (id, size) in sizes {
            if let Some(tab) = self.tabs.get_mut(id) {
                tab.session.resize(size);
            }
        }
    }

    /// Focuses the window `id` (its session becomes the active one).
    pub(super) fn focus_pane(&mut self, id: TabId) {
        self.mosaic.app_focus = false;
        if self.tabs.activate_id(id) {
            self.on_active_tab_changed();
        }
        self.schedule_redraw();
    }

    /// A press on a part of a window.
    pub(super) fn pane_press(&mut self, id: TabId, part: PanePart, pos: [f32; 2]) {
        match part {
            // Alone in its own window there is nowhere to move it to.
            PanePart::Header if self.solo.is_some() => self.focus_pane(id),
            PanePart::Header => {
                self.focus_pane(id);
                let frame = self
                    .mosaic
                    .panes
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.frame)
                    .unwrap_or_default();
                self.pane_drag = Some(PaneDrag {
                    id,
                    start: pos,
                    grab: [pos[0] - frame.x, pos[1] - frame.y],
                    pos,
                    active: false,
                });
            }
            PanePart::Body => self.focus_pane(id),
            PanePart::Maximize | PanePart::Close | PanePart::Detach => {}
        }
    }

    /// A click (press and release) on a window's button.
    pub(super) fn pane_click(&mut self, id: TabId, part: PanePart) {
        match part {
            PanePart::Close => self.pending_closes.push(id),
            PanePart::Maximize => self.toggle_maximize(id),
            PanePart::Detach => {
                self.request_detach(super::detach_ui::DetachKind::Tab(id));
            }
            PanePart::Header | PanePart::Body => {}
        }
        self.schedule_redraw();
    }

    /// Turns the maximized mode of the session of `id` on (showing `id`
    /// alone) or off.
    pub(super) fn toggle_maximize(&mut self, id: TabId) {
        let Some(group) = self.tabs.get(id).map(|t| t.group) else {
            return;
        };
        // Focused first: moving the focus may end the mode.
        self.focus_pane(id);
        self.mosaic.toggle_maximize(group);
        self.relayout();
    }

    /// The layout changed (windows added, removed, moved, resized): the
    /// terminals take their new sizes.
    pub(super) fn relayout(&mut self) {
        self.prune_maximized();
        if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
            self.resize_session(size);
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.damage_all();
        }
        self.schedule_redraw();
    }

    /// A press in the mosaic's area outside every window: the app takes
    /// the focus (no terminal gets the keyboard).
    pub(super) fn mosaic_background_press(&mut self, pos: [f32; 2]) -> bool {
        let area = self.mosaic.area;
        if !area.contains(pos[0], pos[1]) {
            return false;
        }
        if self.mosaic.pane_at(pos[0], pos[1]).is_some() {
            // Inside the focused window: it keeps (or takes back) the focus.
            if self.mosaic.app_focus {
                self.mosaic.app_focus = false;
                let focused = self.window_focused;
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_focused(focused);
                }
                self.schedule_redraw();
            }
            return false;
        }
        self.mosaic.app_focus = true;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_focused(false);
        }
        self.schedule_redraw();
        true
    }

    /// The pointer moved while a window or a gutter is dragged. Returns
    /// whether it was used.
    pub(super) fn mosaic_drag_move(&mut self, pos: [f32; 2]) -> bool {
        if let Some(g) = self.gutter_drag {
            let eff = self.effective_ui_scale();
            let gap = (mosaic::gap() * eff).round();
            let at = if g.is_vertical(&self.mosaic) {
                pos[0]
            } else {
                pos[1]
            };
            let group = self.visible_group();
            self.mosaic
                .drag_gutter(group, g, at, gap, Self::split_min(eff));
            let now = Instant::now();
            let due = self.pending_pane_resize.is_none_or(|p| {
                now.saturating_duration_since(p.last_sent) >= GUTTER_RESIZE_COALESCE
            });
            if due {
                if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                    self.resize_session(size);
                }
                self.pending_pane_resize = Some(PendingPaneResize {
                    last_sent: now,
                    dirty: false,
                });
            } else if let Some(p) = &mut self.pending_pane_resize {
                p.dirty = true;
            }
            if let Some(renderer) = &mut self.renderer {
                renderer.damage_all();
            }
            // The panels and the bars stay where they are.
            self.schedule_redraw_of(Dirty::PANES);
            return true;
        }
        let threshold = 6.0 * self.effective_ui_scale();
        let Some(drag) = &mut self.pane_drag else {
            return false;
        };
        drag.pos = pos;
        if !drag.active
            && ((pos[0] - drag.start[0]).abs() >= threshold
                || (pos[1] - drag.start[1]).abs() >= threshold)
        {
            drag.active = true;
        }
        if !drag.active {
            return true;
        }
        let id = drag.id;
        let (w, h) = self
            .mosaic
            .panes
            .iter()
            .find(|p| p.id == id)
            .map_or((0.0, 0.0), |p| (p.frame.w, p.frame.h));
        let center = [
            pos[0] - drag.grab[0] + w * 0.5,
            pos[1] - drag.grab[1] + h * 0.5,
        ];
        let panes: Vec<TabId> = self.mosaic.panes.iter().map(|p| p.id).collect();
        if let Some(slot) = self.mosaic.nearest_slot(center[0], center[1])
            && let Some(&target) = panes.get(slot)
            && target != id
        {
            // By hand the window and the one under it swap places; tiled
            // automatically they swap their order.
            let group = self.visible_group();
            if let Some(manual) = self.mosaic.manual_mut(group) {
                manual.tree.swap(id, target);
                self.mark_session_dirty();
            } else if let (Some(from), Some(to)) =
                (self.tabs.index_of(id), self.tabs.index_of(target))
            {
                self.tabs.reorder(from, to);
                self.mark_session_dirty();
            }
        }
        self.schedule_redraw();
        true
    }

    /// The button was released: a window drag or a gutter drag ends.
    /// Returns whether one was in progress.
    pub(super) fn mosaic_drag_end(&mut self) -> bool {
        if self.gutter_drag.take().is_some() {
            self.pending_pane_resize = None;
            self.mark_session_dirty();
            self.relayout();
            return true;
        }
        match self.pane_drag.take() {
            Some(drag) if drag.active => {
                self.relayout();
                true
            }
            _ => false,
        }
    }

    /// `close_tab` with the app focused: the last opened window shown.
    pub(super) fn last_opened_pane(&self) -> Option<TabId> {
        self.visible_panes().into_iter().max_by_key(|id| id.0)
    }

    /// The group a new terminal joins: the active one (a first terminal
    /// opens «Group A»).
    pub(super) fn current_group(&mut self) -> u64 {
        match self.tabs.active().map(|t| t.group) {
            Some(g) if self.groups.iter().any(|x| x.id == g) => g,
            _ => self.new_group(),
        }
    }

    /// A new, empty group named after the first free letter.
    pub(super) fn new_group(&mut self) -> u64 {
        self.next_group += 1;
        let id = self.next_group;
        let name = next_group_name(&self.groups);
        self.groups.push(GroupInfo { id, name });
        id
    }

    /// The group named `name` (created when missing).
    pub(super) fn group_named(&mut self, name: &str) -> u64 {
        if let Some(g) = self.groups.iter().find(|g| g.name == name) {
            return g.id;
        }
        self.next_group += 1;
        let id = self.next_group;
        self.groups.push(GroupInfo {
            id,
            name: name.to_owned(),
        });
        id
    }

    pub(super) fn group_name(&self, id: u64) -> Option<&str> {
        self.groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.as_str())
    }

    /// Drops the groups without windows and keeps every group's windows
    /// together in the list, in the groups' order.
    pub(super) fn tidy_groups(&mut self) {
        let used: Vec<u64> = self.tabs.tabs().iter().map(|t| t.group).collect();
        self.groups.retain(|g| used.contains(&g.id));
        let order: Vec<u64> = self.groups.iter().map(|g| g.id).collect();
        self.tabs.sort_stable_by_key(|t| {
            order
                .iter()
                .position(|&g| g == t.group)
                .unwrap_or(usize::MAX)
        });
    }

    /// `new_group` (`Ctrl+Shift+G`) and the Sessions panel's group button:
    /// a new group with one terminal of the default profile; the mosaic
    /// shows it.
    pub(super) fn open_new_group(&mut self) {
        let group = self.new_group();
        self.spawn_in_group(self.default_profile(), group);
    }

    /// A new terminal of `profile` in `group`.
    pub(super) fn spawn_in_group(&mut self, profile: crate::shell::profiles::Profile, group: u64) {
        self.next_spawn_group = Some(group);
        self.spawn_tab(profile);
    }

    /// Focuses `group`: its last focused window, else its first.
    pub(super) fn focus_group(&mut self, group: u64) {
        let target = self
            .group_focus
            .get(&group)
            .copied()
            .filter(|id| self.tabs.get(*id).is_some_and(|t| t.group == group))
            .or_else(|| {
                self.tabs
                    .tabs()
                    .iter()
                    .find(|t| t.group == group)
                    .map(|t| t.id)
            });
        if let Some(id) = target {
            self.focus_pane(id);
            self.relayout();
        }
    }

    /// Where a window of `group` goes in the list: after its last window.
    pub(super) fn group_end(&self, group: u64) -> usize {
        self.tabs
            .tabs()
            .iter()
            .rposition(|t| t.group == group)
            .map_or(self.tabs.len(), |i| i + 1)
    }

    /// A file or diff opens in a window of its own (v0.17.0): one file
    /// window and one diff window per group; opening another file (or
    /// diff) replaces what it shows. It becomes the active tab; the caller
    /// then sets its view.
    pub(super) fn ensure_viewer_tab(&mut self, diff: bool) {
        let opener = self.opener();
        let group = self.tabs.active().map(|t| t.group);
        let existing = self.tabs.tabs().iter().find(|t| {
            t.is_viewer()
                && Some(t.group) == group
                && !t.view.is_git_output()
                && (t.view.is_terminal() || t.view.diff().is_some() == diff)
        });
        if let Some(id) = existing.map(|t| t.id) {
            if let Some(tab) = self.tabs.get_mut(id) {
                tab.opener = opener;
            }
            self.focus_pane(id);
            return;
        }
        self.spawn_viewer_tab();
    }

    /// The terminal a window opened now belongs to: the focused one, or the
    /// one the focused window came from.
    fn opener(&self) -> Option<TabId> {
        let tab = self.tabs.active()?;
        if tab.is_viewer() {
            tab.opener
        } else {
            Some(tab.id)
        }
    }

    /// The windows that are not terminals, for the Sessions panel: each file
    /// of a file window, the diffs, the endpoints and the Git output, with
    /// the terminal each one goes under.
    pub(super) fn session_windows(&self) -> Vec<WindowRow> {
        let mut rows = Vec::new();
        let active = self.tabs.active_id();
        for tab in self.tabs.tabs().iter().filter(|t| t.is_viewer()) {
            let terminals: Vec<Terminal<'_>> = self
                .tabs
                .tabs()
                .iter()
                .filter(|t| t.group == tab.group && !t.is_viewer())
                .map(|t| Terminal {
                    id: t.id,
                    cwd: t.cwd.as_deref(),
                    root: t.project_root.as_deref(),
                })
                .collect();
            let mut push =
                |index: usize, title: String, kind, path: Option<&Path>, shown, dirty| {
                    rows.push(WindowRow {
                        tab: tab.id,
                        index: u16::try_from(index).unwrap_or(u16::MAX),
                        group: tab.group,
                        owner: owner_of(path, tab.opener, &terminals),
                        title,
                        kind,
                        active: shown && active == Some(tab.id),
                        dirty,
                    });
                };
            match &tab.view {
                TabView::File(editor) => {
                    for (i, file) in editor.tabs.iter().enumerate() {
                        let (kind, path) = if file.git_output.is_some() {
                            (WindowKind::Output, None)
                        } else {
                            (WindowKind::File, Some(file.path.as_path()))
                        };
                        let shown = i == editor.active;
                        push(i, file.file_name(), kind, path, shown, file.is_dirty());
                    }
                }
                TabView::Diff(diff) => {
                    let name = diff.path.file_name().unwrap_or_default();
                    let title = name.to_string_lossy().into_owned();
                    push(
                        0,
                        title,
                        WindowKind::Diff,
                        Some(&diff.path),
                        true,
                        diff.is_dirty(),
                    );
                }
                TabView::Api(window) => {
                    let title = window.ep.name.clone();
                    push(0, title, WindowKind::Api, None, true, window.dirty);
                }
                #[cfg(feature = "sql")]
                TabView::Sql(window) => {
                    let title = window.name();
                    push(0, title, WindowKind::Sql, None, true, window.dirty());
                }
                TabView::Terminal => {}
            }
        }
        rows
    }

    /// Creates a new viewer pane in the active group (used for a new editor,
    /// diff, or dedicated Git Output window).
    pub(super) fn spawn_viewer_tab(&mut self) {
        let opener = self.opener();
        let Some(active) = self.tabs.active() else {
            return;
        };
        let (profile, cwd, group) = (active.profile.clone(), active.cwd.clone(), active.group);
        let index = self.group_end(group);
        let id = self.tabs.allocate_id();
        let session = TermSession::detached(
            id,
            self.current_term_size(),
            self.proxy.clone(),
            &self.settings.config,
        );
        let mut tab = Tab::new(id, session, profile, cwd);
        tab.kind = TabKind::Viewer;
        tab.group = group;
        tab.opener = opener;
        self.tabs.insert_at(index, tab);
        self.tabs.activate_id(id);
        self.mosaic.app_focus = false;
        self.on_active_tab_changed();
        self.relayout();
    }

    /// A gutter was pressed: its drag starts; pressed twice, its two sides
    /// take the same size.
    pub(super) fn gutter_press(&mut self, index: u16) {
        let now = Instant::now();
        let again = self
            .gutter_last_press
            .is_some_and(|(i, at)| i == index && now.saturating_duration_since(at) < GUTTER_DOUBLE);
        self.gutter_last_press = (!again).then_some((index, now));
        let gutter = self.mosaic.gutters.get(usize::from(index)).map(|(g, _)| *g);
        if again && let Some(gutter) = gutter {
            let group = self.visible_group();
            self.mosaic.equalize(group, gutter);
            self.gutter_drag = None;
            self.mark_session_dirty();
            self.relayout();
            return;
        }
        self.gutter_drag = gutter;
        if self.gutter_drag.is_some() {
            self.pending_pane_resize = None;
        }
    }

    /// The terminal whose profile and folder a split takes: the focused
    /// one, or the last focused when a file window has the focus.
    fn split_source(
        &self,
    ) -> Option<(crate::shell::profiles::Profile, Option<std::path::PathBuf>)> {
        let tab = self
            .tabs
            .active()
            .filter(|t| t.view.is_terminal())
            .or_else(|| self.search_terminal())?;
        Some((tab.relaunch_profile(), tab.cwd.clone()))
    }

    /// `split_right` and `split_down`: a new terminal halves the focused
    /// window. The group is arranged by hand from the first one.
    pub(super) fn split_window(&mut self, axis: crate::ui::split::SplitAxis) {
        if self.solo.is_some() {
            return;
        }
        let Some(active) = self.tabs.active() else {
            return;
        };
        let (group, focus) = (active.group, active.id);
        let Some((profile, cwd)) = self.split_source() else {
            return;
        };
        // Splitting a maximized group restores it first.
        if self.mosaic.maximized_groups.contains(&group) {
            self.mosaic.toggle_maximize(group);
        }
        let eff = self.effective_ui_scale();
        let gap = (mosaic::gap() * eff).round();
        let ids = self.visible_panes();
        let area = self.mosaic.area;
        let min = Self::split_min(eff);
        if !self
            .mosaic
            .can_split(group, &ids, focus, axis, area, gap, min)
        {
            self.push_toast(
                crate::ui::toast::ToastKind::Warning,
                "Not enough room to split".to_owned(),
            );
            self.relayout();
            return;
        }
        self.mosaic.make_manual(group, &ids, area, gap);
        if let Some(manual) = self.mosaic.manual_mut(group) {
            manual.focus = Some(focus);
            manual.pending = Some(axis);
        }
        let slot = SpawnSlot {
            index: self.group_end(group),
            custom_title: None,
        };
        self.next_spawn_group = Some(group);
        self.spawn_tab_at(profile, cwd, slot);
        self.mark_session_dirty();
        self.relayout();
    }

    /// `reset_layout`: the focused group tiles automatically again with
    /// equal sizes. No window closes.
    pub(super) fn reset_layout(&mut self) {
        let group = self.visible_group();
        self.mosaic.reset(group);
        self.mark_session_dirty();
        self.relayout();
    }

    /// Flushes a coalesced gutter resize once its cooldown has elapsed, or
    /// returns the next deadline to wake up.
    pub(super) fn flush_gutter_resize(&mut self, now: Instant) -> Option<Instant> {
        self.gutter_drag?;
        let pending = self.pending_pane_resize?;
        if !pending.dirty {
            return None;
        }
        let next_at = pending.last_sent + GUTTER_RESIZE_COALESCE;
        if now >= next_at {
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                self.resize_session(size);
            }
            self.pending_pane_resize = Some(PendingPaneResize {
                last_sent: now,
                dirty: false,
            });
            self.schedule_redraw_of(Dirty::PANES);
            None
        } else {
            Some(next_at)
        }
    }

    /// Whether the keyboard goes to no terminal (the app has the focus, or
    /// a file window is focused and no prompt is open).
    pub(super) fn keyboard_to_app(&self) -> bool {
        self.mosaic.app_focus && matches!(self.prompt, Prompt::None)
    }
}

/// A terminal a window may go under.
struct Terminal<'a> {
    id: TabId,
    cwd: Option<&'a Path>,
    root: Option<&'a Path>,
}

/// The terminal the window of `path` goes under in the Sessions panel: the
/// one whose folder holds the file, the deepest first, then the one whose
/// repository does. Among equals, or with no folder, the one it was opened
/// from.
fn owner_of(
    path: Option<&Path>,
    opener: Option<TabId>,
    terminals: &[Terminal<'_>],
) -> Option<TabId> {
    let depth = |dir: Option<&Path>| {
        let (path, dir) = (path?, dir?);
        holds(dir, path).then(|| dir.components().count())
    };
    let score = |t: &Terminal<'_>| {
        let place = match (depth(t.cwd), depth(t.root)) {
            (Some(n), _) => (2, n),
            (None, Some(n)) => (1, n),
            (None, None) => (0, 0),
        };
        (place, opener == Some(t.id))
    };
    // The first one of the best: `max_by_key` would give the last.
    terminals
        .iter()
        .rev()
        .max_by_key(|t| score(t))
        .map(|t| t.id)
}

/// Whether `dir` holds `path`; Windows paths differ in case and separators.
/// Asked for every open file and terminal on each frame: it only allocates
/// to compare names that are not ASCII.
fn holds(dir: &Path, path: &Path) -> bool {
    let same = |a: &OsStr, b: &OsStr| {
        a == b
            || cfg!(windows)
                && (a.eq_ignore_ascii_case(b)
                    || !(a.is_ascii() && b.is_ascii())
                        && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
    };
    let mut parts = path.components();
    dir.components().all(|d| {
        parts
            .next()
            .is_some_and(|p| same(d.as_os_str(), p.as_os_str()))
    })
}

/// A group of windows (a session of several terminals).
#[derive(Debug, Clone)]
pub(super) struct GroupInfo {
    pub id: u64,
    pub name: String,
}

/// «Group A», «Group B»… the first letter no group uses (then numbers).
fn next_group_name(groups: &[GroupInfo]) -> String {
    let taken = |name: &str| groups.iter().any(|g| g.name == name);
    for c in 'A'..='Z' {
        let name = format!("Group {c}");
        if !taken(&name) {
            return name;
        }
    }
    (27..)
        .map(|n| format!("Group {n}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| "Group".to_owned())
}

/// Insets that leave `content` (with an input editor of `editor_px` at its
/// bottom) to the terminal.
fn content_insets(content: Rect, surface_w: u32, surface_h: u32, editor_px: f32) -> ViewportInsets {
    let w = surface_w as f32;
    let h = surface_h as f32;
    let max_h = (h - 1.0).max(0.0);
    let top = content.y.clamp(0.0, max_h);
    let bottom = (h - content.bottom() + editor_px).clamp(0.0, (max_h - top).max(0.0));
    let max_w = (w - 1.0).max(0.0);
    let left = content.x.clamp(0.0, max_w);
    let right = (w - content.right()).clamp(0.0, (max_w - left).max(0.0));
    ViewportInsets {
        left,
        top,
        right,
        bottom,
    }
}

/// Height of `tab`'s input editor in its window.
pub(super) fn editor_px(tab: &Tab, max_lines: usize, cell_h: f32, eff: f32) -> f32 {
    use crate::blocks::InputMode;
    match tab.input_mode {
        InputMode::Editor => crate::editor::render::compute_editor_height_px(
            tab.editor.line_count(),
            max_lines,
            cell_h,
            eff,
            false,
        ),
        InputMode::DirectCommand => {
            crate::editor::render::compute_editor_height_px(1, 1, cell_h, eff, true)
        }
        InputMode::DirectTui | InputMode::Classic => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_goes_under_the_terminal_of_its_folder() {
        let dirs = [
            ("/work/app", "/work/app"),
            ("/work/app/api", "/work/app"),
            ("/other", "/other"),
        ];
        let terminals: Vec<Terminal<'_>> = dirs
            .iter()
            .zip(1..)
            .map(|((cwd, root), id)| Terminal {
                id: TabId(id),
                cwd: Some(Path::new(*cwd)),
                root: Some(Path::new(*root)),
            })
            .collect();
        let owner = |path: &str, opener| owner_of(Some(Path::new(path)), opener, &terminals);
        assert_eq!(owner("/work/app/src/a.rs", None), Some(TabId(1)));
        assert_eq!(owner("/work/app/api/b.rs", None), Some(TabId(2)));
        // The folder wins over where it was opened from.
        assert_eq!(owner("/other/c.rs", Some(TabId(1))), Some(TabId(3)));
        // Outside every folder: its opener, else the first terminal.
        assert_eq!(owner("/tmp/d.rs", Some(TabId(2))), Some(TabId(2)));
        assert_eq!(owner("/tmp/d.rs", None), Some(TabId(1)));
        assert_eq!(owner_of(None, Some(TabId(3)), &terminals), Some(TabId(3)));
        assert_eq!(owner_of(None, None, &[]), None);
    }

    #[test]
    fn group_names_take_the_first_free_letter() {
        let g = |name: &str| GroupInfo {
            id: 1,
            name: name.to_owned(),
        };
        assert_eq!(next_group_name(&[]), "Group A");
        assert_eq!(next_group_name(&[g("Group A"), g("Group C")]), "Group B");
    }
}
