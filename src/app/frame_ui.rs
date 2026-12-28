//! Draws a frame of the window: what it needs, and the order of its parts.

use super::mosaic_ui::PaneDrag;
use crate::files::tree::GitBadge;
use crate::renderer::{CellMetrics, Renderer, ViewportInsets};
use crate::ui::anim::AnimKey;
use crate::ui::browser_panel::Server;
use crate::ui::primitives::DrawMark;
use crate::ui::sidebar::WindowRow;
use crate::ui::topbar::WindowButtons;
use crate::ui::viewer::{DiffLayout, ViewerWindow};
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use crate::blocks::InputMode;
use crate::event::TabId;
use crate::renderer::RenderError;
use crate::tabs::{Tab, TabActivity};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::motion::OverlayKind;
use crate::ui::settings::PageContext;
use crate::ui::sidebar::SidebarSection;
use crate::ui::state::{HitRegion, WidgetId};
use crate::ui::statusbar;
use crate::ui::surface::{Dirty, Surface};

use super::bench_run::BenchRun;
use super::{App, COPY_FEEDBACK, DEFAULT_REFRESH_MILLIHERTZ, detach_ui};

/// Icon of a session: a file or diff window's, else its profile's.
pub(super) fn tab_icon(tab: &Tab) -> Icon {
    if !tab.is_viewer() {
        statusbar::profile_icon(Some(&tab.profile))
    } else if tab.view.diff().is_some() {
        Icon::GitCompare
    } else {
        Icon::FileCode
    }
}

/// Frame interval for a monitor refresh rate in millihertz (60 Hz if
/// unknown or zero).
pub(super) fn refresh_interval(millihertz: Option<u32>) -> Duration {
    let mhz = millihertz
        .filter(|mhz| *mhz > 0)
        .unwrap_or(DEFAULT_REFRESH_MILLIHERTZ);
    Duration::from_secs_f64(1000.0 / f64::from(mhz))
}

/// When the next frame may start: `None` if now, otherwise the instant one
/// `interval` after the last frame.
pub(super) fn frame_deadline(
    now: Instant,
    last_frame: Option<Instant>,
    interval: Duration,
) -> Option<Instant> {
    last_frame
        .map(|last| last + interval)
        .filter(|deadline| *deadline > now)
}

/// The dot of a tab: an SSH one that is still connecting has its own.
pub(super) fn shown_activity(tab: &Tab) -> TabActivity {
    match tab.session.ssh() {
        Some(ssh) if ssh.state() == crate::ssh::session::SshState::Connecting => {
            TabActivity::Connecting
        }
        _ => tab.activity,
    }
}

/// What every part of a frame needs to know.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) now: Instant,
    pub(super) ui_scale: f32,
    pub(super) win_scale: f32,
    pub(super) cell_metrics: CellMetrics,
    pub(super) viewport: Rect,
    pub(super) insets: ViewportInsets,
    pub(super) work_insets: ViewportInsets,
    pub(super) editor_h_px: f32,
    pub(super) statusbar_h_px: f32,
    pub(super) mode: InputMode,
    pub(super) viewer_font_px: f32,
    pub(super) editor_font_px: f32,
    pub(super) editor_line_h: f32,
    pub(super) viewer_top: f32,
    pub(super) viewer_badge: Option<GitBadge>,
    pub(super) viewer_diff_layout: Option<DiffLayout>,
    pub(super) hovered_widget: Option<WidgetId>,
    pub(super) copied_widget: Option<WidgetId>,
    pub(super) phone_sized: Option<TabId>,
    pub(super) phone_active: bool,
    pub(super) viewer_on: bool,
    pub(super) blocks_active: bool,
    pub(super) pane_drag: Option<PaneDrag>,
    pub(super) drag_active: bool,
    pub(super) tools_solo: bool,
    pub(super) tools_away: bool,
    pub(super) alerts_count: usize,
    pub(super) right_panels_px: f32,
    pub(super) browser_shown: bool,
    pub(super) browser_float_px: Option<Rect>,
    pub(super) explorer_float_px: Option<Rect>,
    pub(super) window_buttons: Option<WindowButtons>,
    pub(super) tabs_visible: bool,
    pub(super) sidebar_sections: &'static [SidebarSection],
    pub(super) drop_zone: Option<(Rect, bool)>,
}

/// The texts and the lists of a frame, gathered before it draws.
pub(super) struct FrameData {
    pub(super) settings_ctx: PageContext,
    pub(super) viewer_editor: String,
    pub(super) viewer_hunk: Option<String>,
    pub(super) left_panels: Vec<(SidebarSection, f32)>,
    pub(super) right_panels: Vec<(SidebarSection, f32)>,
    pub(super) update_label: Option<String>,
    pub(super) remote_name: Option<String>,
    pub(super) browser_servers: Vec<Server>,
    pub(super) session_windows: Vec<WindowRow>,
    pub(super) group_heads: Vec<(TabId, u64, String, usize)>,
    pub(super) active_group: Option<u64>,
    pub(super) tab_titles: Vec<String>,
}

/// The windows of the mosaic (v0.17.0), gathered before the frame draws.
pub(super) struct Panes {
    pub(super) pane_ids: Vec<TabId>,
    pub(super) pane_group: u64,
    pub(super) pane_members: Vec<TabId>,
    pub(super) pane_active: Option<TabId>,
    pub(super) pane_headers: Vec<f32>,
    pub(super) pane_detach: Vec<(TabId, bool)>,
    pub(super) focused_window: Option<ViewerWindow>,
    pub(super) pane_windows: Vec<(TabId, ViewerWindow)>,
    pub(super) pane_titles: Vec<(TabId, String)>,
}

/// What the place and the look of every surface depend on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FrameKey {
    viewport: Rect,
    scales: [f32; 2],
    work_insets: ViewportInsets,
    right_panels_px: f32,
    /// Zoom, font and theme.
    render_gen: u64,
    glyph_gen: u64,
    /// The panels, in their order.
    panels: [Vec<SidebarSection>; 2],
}

/// What a menu or a view drew, for its motion.
pub(super) type OverlaySpan = (OverlayKind, DrawMark, DrawMark);

impl App {
    /// Requests a redraw, at most one per refresh interval: immediately if
    /// the last frame is old enough, otherwise deferred to the next slot.
    pub(super) fn schedule_redraw(&mut self) {
        self.reuse.ask_all();
        self.ask_frame();
    }

    /// Like [`Self::schedule_redraw`] when only `dirty` changes.
    pub(super) fn schedule_redraw_of(&mut self, dirty: impl Into<Dirty>) {
        self.reuse.ask(dirty.into());
        self.ask_frame();
    }

    /// The pointer went from the widget `from` to the one under it now.
    pub(super) fn redraw_hover(&mut self, from: Option<WidgetId>) {
        let mut dirty = Dirty::NONE;
        for id in [from, self.ui_state.hovered].into_iter().flatten() {
            dirty |= self.reuse.surfaces_of(id, self.ui_state.hits());
        }
        self.schedule_redraw_of(dirty);
    }

    /// The surfaces an animation is changing.
    pub(super) fn moving(&self, now: Instant) -> Dirty {
        let mut dirty = Dirty::NONE;
        for key in self.ui_state.anims.active(now) {
            dirty |= match key {
                AnimKey::Hover(id) => self.reuse.surfaces_of(id, self.ui_state.hits()),
                AnimKey::SmoothScroll(id)
                | AnimKey::SmoothCursor(id)
                | AnimKey::ViewerScroll(id) => self.window_of(TabId(id)),
                AnimKey::TabBarOpacity | AnimKey::TabIndicator | AnimKey::TabOffset(_) => {
                    Surface::TopBar.into()
                }
                AnimKey::SidebarOffset(_) => Dirty::PANELS,
                AnimKey::TooltipFade
                | AnimKey::SidebarWidth
                | AnimKey::DockRightWidth
                | AnimKey::PopupEnter(_)
                | AnimKey::ModalEnter
                | AnimKey::Pane(..) => Dirty::ALL,
            };
        }
        dirty
    }

    /// Where the tab `id` is drawn, on the screen.
    pub(super) fn window_of(&self, id: TabId) -> Dirty {
        if self.tabs.active_id() == Some(id) {
            Surface::Pane.into()
        } else {
            Surface::Windows.into()
        }
    }

    /// Where the spinners turn.
    pub(super) fn spinner_surfaces(&self, decoding: bool) -> Dirty {
        let mut dirty = Dirty::NONE;
        if decoding {
            dirty |= Dirty::PANES;
        }
        if self.project_search_running() {
            dirty |= Dirty::PANELS;
        }
        if self.scm_spins() {
            dirty |= Dirty::PANELS | Surface::StatusBar.into();
        }
        dirty
    }

    fn ask_frame(&mut self) {
        self.usage_frame = false;
        let Some(window) = &self.window else {
            return;
        };
        match frame_deadline(Instant::now(), self.last_frame, self.frame_interval) {
            None => window.request_redraw(),
            Some(at) => self.redraw_at = Some(self.redraw_at.map_or(at, |t| t.min(at))),
        }
    }

    /// Draws a frame of the window whose context is swapped in.
    pub(super) fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some((f, data, panes)) = self.begin_frame() else {
            return;
        };
        let mut hits = self.start_reuse(&f, &data);
        let mut overlay_drawn = None;
        let (from, first) = (self.ui_draw.mark(), hits.len());
        if !self.reuse.draws(Surface::Pane) {
            self.reuse
                .repeat(Surface::Pane, &mut self.ui_draw, &mut hits);
        } else if f.drag_active || f.tools_solo {
            // While a window is dragged every window is drawn by
            // the mosaic, so the dragged one can follow the pointer.
        } else if f.viewer_on {
            self.draw_viewer(&f, &data, &panes, &mut hits);
        } else if f.phone_active {
            self.draw_phone(&f);
        } else if f.blocks_active {
            self.draw_blocks(&f, &mut hits, &mut overlay_drawn);
        } else {
            self.draw_grid(&f, &mut hits);
        }
        self.reuse
            .drawn(Surface::Pane, from, first, &mut self.ui_draw, hits.len());
        self.draw_surface(Surface::Windows, &mut hits, |app, hits| {
            app.draw_mosaic(&f, &data, &panes, hits);
        });
        self.draw_surface(Surface::TopBar, &mut hits, |app, hits| {
            app.draw_top_bar(&f, &data, hits);
        });
        self.draw_side_panels(&f, &data, &mut hits);
        self.draw_surface(Surface::StatusBar, &mut hits, |app, hits| {
            app.draw_status_bar(&f, hits);
        });
        self.draw_floats(&f, &data, &mut hits);
        let surfaces_end = self.ui_draw.mark();
        self.draw_over_panes(&f, &data, &mut hits);
        // A handle covers nothing of a surface that is not drawn with it.
        let handle = self.ui_draw.mark();
        let mut covered = handle != surfaces_end;
        self.draw_handle(&f, &hits);
        let handle_end = self.ui_draw.mark();
        self.draw_toasts(&f, &mut hits);
        self.draw_prompt_menus(&f, &mut hits, &mut overlay_drawn);
        self.draw_palette_and_welcome(&f, &mut hits, &mut overlay_drawn);
        self.draw_dialogs(&f, &data, &mut hits);
        self.draw_section_menus(&f, &mut hits, &mut overlay_drawn);
        self.overlay_motion.frame(
            overlay_drawn,
            &mut self.ui_draw,
            &mut self.ui_state.anims,
            f.ui_scale,
            f.now,
        );
        self.draw_drop_zone(&f);
        let hover_moved = self.ui_state.set_hits(hits, f.now);
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        crate::ui::render_tooltip(
            &mut self.ui_state,
            &self.settings.theme,
            f.viewport,
            f.ui_scale,
            f.now,
            renderer,
            &mut self.text_cache,
            &mut self.ui_draw,
        );
        covered |= overlay_drawn.is_some() || self.ui_draw.mark() != handle_end;
        let moving = self.moving(f.now);
        self.reuse.end(covered, moving);
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if let Some(run) = self.bench.as_ref().and_then(|r| r.files.as_ref()) {
            run.draw_image(&mut self.ui_draw, f.viewport);
        }
        if let Err(RenderError::OutOfMemory) = renderer.render(&mut self.ui_draw, self.reuse.last())
        {
            log::error!("GPU out of memory, exiting");
            event_loop.exit();
        }
        if self.solo.is_none() {
            self.after_present(event_loop);
        }
        self.dispatch_markdown_requests();
        if hover_moved {
            // The layout moved under a still pointer: draw the hover
            // where it is now.
            self.schedule_redraw();
        }
        if let Some(opened) = self.settings_ui.as_mut().and_then(|s| s.opened_at.take()) {
            log::debug!(
                "settings opened in {} ms",
                opened.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    /// Starts the lists of a frame, knowing what it has to draw again.
    fn start_reuse(&mut self, f: &Frame, data: &FrameData) -> Vec<HitRegion> {
        let sections = |panels: &[(SidebarSection, f32)]| panels.iter().map(|p| p.0).collect();
        let key = FrameKey {
            viewport: f.viewport,
            scales: [f.ui_scale, f.win_scale],
            work_insets: f.work_insets,
            right_panels_px: f.right_panels_px,
            render_gen: self.render_gen,
            glyph_gen: self.renderer.as_ref().map_or(0, Renderer::glyph_gen),
            panels: [sections(&data.left_panels), sections(&data.right_panels)],
        };
        let dragging = f.drag_active
            || self.tab_drag.as_ref().is_some_and(|d| d.active)
            || self.sidebar_tab_drag.as_ref().is_some_and(|d| d.active)
            || self.sidebar.files.drag.as_ref().is_some_and(|d| d.active);
        // Its popup is drawn with the pane.
        let whole = dragging || self.completion.is_some();
        if std::mem::replace(&mut self.pane_place, (f.insets, f.editor_h_px))
            != (f.insets, f.editor_h_px)
        {
            self.reuse.widen(Dirty::PANES);
        }
        let mut hits = self.ui_state.take_hits();
        self.reuse
            .start(&mut self.ui_draw, &mut hits, key, whole, f.now);
        if self.reuse.draws(Surface::Pane) {
            self.scrollbars.begin_frame();
        }
        hits
    }

    /// Draws `surface`, or repeats what it drew in the last frame.
    pub(super) fn draw_surface(
        &mut self,
        surface: Surface,
        hits: &mut Vec<HitRegion>,
        draw: impl FnOnce(&mut Self, &mut Vec<HitRegion>),
    ) {
        let (from, first) = (self.ui_draw.mark(), hits.len());
        if self.reuse.draws(surface) {
            draw(self, hits);
        } else {
            self.reuse.repeat(surface, &mut self.ui_draw, hits);
        }
        self.reuse
            .drawn(surface, from, first, &mut self.ui_draw, hits.len());
    }

    /// Everything a frame needs, and the renderer ready for it. `None` without
    /// a renderer.
    fn begin_frame(&mut self) -> Option<(Frame, FrameData, Panes)> {
        // Data of the settings pages, gathered before the renderer
        // is borrowed (nothing when the screen is closed).
        let settings_ctx = if self.settings_ui.is_some() {
            self.settings_page_context()
        } else {
            PageContext::default()
        };
        self.last_frame = Some(Instant::now());
        self.redraw_at = None;
        let now = Instant::now();
        if self
            .bench
            .as_ref()
            .is_some_and(BenchRun::times_viewer_frames)
            && let Some(renderer) = &mut self.renderer
        {
            renderer.mark_frame_start();
        }
        if let Some((_, at)) = self.copied_feedback
            && now.saturating_duration_since(at) >= COPY_FEEDBACK
        {
            self.copied_feedback = None;
            self.reuse.widen(Dirty::PANES);
        }
        let phone_sized = self.remote_sized_tab();
        let phone_active = phone_sized.is_some() && phone_sized == self.tabs.active_id();
        let remote_name = self.remote_client_name().map(str::to_owned);
        let mode = self.sync_active_input_mode();
        let blocks_active = matches!(mode, InputMode::Editor | InputMode::DirectCommand);
        let window_buttons = self.window_buttons_state();
        let (surface_w, surface_h, win_scale, cell_metrics) = {
            let r = self.renderer.as_ref()?;
            let [w, h] = r.surface_size();
            (w, h, r.scale(), r.cell())
        };
        let ui_scale = self.interface_scale() * win_scale;
        let sb_w_px = self.dock_px(surface_w, ui_scale, now);
        let editor_h_px = self.active_editor_height_px(mode, cell_metrics.height, ui_scale);
        let statusbar_h_px = statusbar::height_px(ui_scale);
        let insets = self.pane_insets(
            self.interface_scale(),
            win_scale,
            surface_w,
            surface_h,
            sb_w_px,
            editor_h_px,
            self.dock_right_logical,
        );
        let work_insets = Self::chrome_insets(
            self.interface_scale(),
            win_scale,
            surface_w,
            surface_h,
            sb_w_px,
            0.0,
            self.dock_right_logical,
            self.solo.is_none(),
        );
        let insets_changed = self.renderer.as_mut().is_some_and(|r| r.set_insets(insets));
        if ((insets_changed && !self.sidebar_resize_pending && self.gutter_drag.is_none())
            || self.first_frame.is_none())
            && let Some(size) = self.window.as_ref().map(|w| w.inner_size())
        {
            self.resize_session(size);
        }
        let sidebar_sections = self.sidebar_sections();
        let update_label = self.update_label();
        let (left_panels, right_panels) = {
            use crate::ui::dock::DockSide;
            let window_w = surface_w as f32 / ui_scale.max(0.1);
            match self.solo {
                // The tools panel's own window: the panel fills it.
                Some(detach_ui::DetachKind::Tools) => {
                    (Vec::new(), vec![(SidebarSection::Files, window_w)])
                }
                Some(detach_ui::DetachKind::Tab(_)) => (Vec::new(), Vec::new()),
                None => (
                    self.dock
                        .visible(DockSide::Left, window_w, |s| self.dock_shown(s)),
                    self.dock
                        .visible(DockSide::Right, window_w, |s| self.dock_shown(s)),
                ),
            }
        };
        let right_panels_px = sb_w_px.1;
        let tabs_visible = self.show_tabs();
        // The file viewer (SPEC 13), gathered before the renderer is
        // borrowed.
        let viewer_on = self.viewer_active();
        if viewer_on {
            self.request_highlights(now);
        }
        let viewer_top = self.viewer_top(now);
        let viewer_badge = self.viewer_badge();
        let viewer_editor = if viewer_on {
            self.editor_name()
        } else {
            String::new()
        };
        let viewer_diff_layout = self.diff_layout_preference();
        let viewer_hunk = self.diff_hunk_label();
        let content_zoom = self.settings.config.layout.content_zoom;
        let viewer_font_px =
            ((self.settings.config.font.size + self.font_zoom) * content_zoom * win_scale)
                .round()
                .max(8.0);
        let code_editor = &self.settings.config.code_editor;
        let editor_font_px = (code_editor.font_px(self.settings.config.font.size)
            * self.zoom_factor()
            * content_zoom
            * win_scale)
            .round()
            .max(8.0);
        let editor_line_h = (editor_font_px * code_editor.line_height).round();
        // The browser panel and the floating explorer (SPEC 14).
        // The browser stays in the main window (v0.19.0).
        let browser_shown = self.solo.is_none() && self.browser.open && self.browser_embedded();
        let browser_servers = if browser_shown {
            self.browser_servers()
        } else {
            Vec::new()
        };
        let browser_float_px =
            if browser_shown && self.browser.mode == crate::ui::float::PanelMode::Floating {
                self.float_rect_px(crate::ui::float::PanelKind::Browser)
            } else {
                None
            };
        let explorer_float_px = if self.explorer_floating() {
            self.float_rect_px(crate::ui::float::PanelKind::Explorer)
        } else {
            None
        };
        let panes = self.frame_panes();
        let active_group = self.tabs.active().map(|t| t.group);
        // The files, diffs and endpoints, under their terminals.
        let session_windows = self.session_windows();
        let alerts_count = self.alerts_count();
        // The Sessions panel: each group's header over its sessions.
        let group_heads: Vec<(TabId, u64, String, usize)> = {
            let mut out = Vec::new();
            let mut last = None;
            for t in self.tabs.tabs().iter().filter(|t| !t.is_viewer()) {
                if last != Some(t.group) {
                    let count = self
                        .tabs
                        .tabs()
                        .iter()
                        .filter(|x| x.group == t.group && !x.is_viewer())
                        .count();
                    let name = self.group_name(t.group).unwrap_or("Group").to_owned();
                    out.push((t.id, t.group, name, count));
                    last = Some(t.group);
                }
            }
            out
        };
        let pane_drag = self.pane_drag.filter(|d| d.active);
        let drag_active = pane_drag.is_some();
        // The tools panel's own window draws no terminal.
        let tools_solo = self.solo_tools();
        let tools_away = self.solo.is_none() && self.tools_detached();
        // A detached window moving: where dropping it docks it.
        let drop_zone = if self.solo.is_none() {
            self.drop_zone()
        } else {
            None
        };
        let tab_titles: Vec<String> = self.tabs.tabs().iter().map(|t| t.display_title()).collect();
        let interface_scale = self.interface_scale();
        let renderer = self.renderer.as_mut()?;
        renderer.set_suppress_native_grid(
            blocks_active || viewer_on || drag_active || tools_solo || phone_active,
        );
        let bell_visible = self.tabs.active().is_some_and(|tab| tab.bell.visible(now));
        renderer.set_bell(bell_visible);
        let [w, h] = renderer.surface_size();
        let viewport = Rect::new(0.0, 0.0, w as f32, h as f32);
        let ui_scale = interface_scale * renderer.scale();
        let insets = renderer.insets();
        self.text_cache.set_scale(ui_scale);
        let hovered_widget = self.ui_state.hovered;
        let copied_widget = self.copied_feedback.map(|(id, _)| id);
        let f = Frame {
            now,
            ui_scale,
            win_scale,
            cell_metrics,
            viewport,
            insets,
            work_insets,
            editor_h_px,
            statusbar_h_px,
            mode,
            viewer_font_px,
            editor_font_px,
            editor_line_h,
            viewer_top,
            viewer_badge,
            viewer_diff_layout,
            hovered_widget,
            copied_widget,
            phone_sized,
            phone_active,
            viewer_on,
            blocks_active,
            pane_drag,
            drag_active,
            tools_solo,
            tools_away,
            alerts_count,
            right_panels_px,
            browser_shown,
            browser_float_px,
            explorer_float_px,
            window_buttons,
            tabs_visible,
            sidebar_sections,
            drop_zone,
        };
        let data = FrameData {
            settings_ctx,
            viewer_editor,
            viewer_hunk,
            left_panels,
            right_panels,
            update_label,
            remote_name,
            browser_servers,
            session_windows,
            group_heads,
            active_group,
            tab_titles,
        };
        Some((f, data, panes))
    }

    /// The windows of the mosaic, for a frame.
    fn frame_panes(&self) -> Panes {
        // The mosaic's windows (v0.17.0), gathered before the
        // renderer is borrowed.
        let pane_ids = self.visible_panes();
        let pane_group = self.visible_group();
        let pane_members = self.group_members(pane_group);
        let pane_active = self.tabs.active_id();
        let pane_headers = self.pane_headers(&pane_ids, self.effective_ui_scale());
        // The detach button of each window (v0.19.0); the title bar
        // has the one of a window of its own.
        let detach_of = |id: TabId| self.solo.is_none() && self.can_detach(id);
        let pane_detach: Vec<(TabId, bool)> =
            pane_ids.iter().map(|&id| (id, detach_of(id))).collect();
        let viewer_window = |tab: &Tab| {
            tab.is_viewer().then(|| crate::ui::viewer::ViewerWindow {
                id: tab.id,
                maximized: self.is_maximized(tab.id),
                can_maximize: pane_ids.len() > 1,
                detach: detach_of(tab.id),
                alone: self.solo.is_some(),
            })
        };
        let focused_window = self.tabs.active().and_then(viewer_window);
        let pane_windows: Vec<(TabId, crate::ui::viewer::ViewerWindow)> = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|t| viewer_window(t).map(|w| (t.id, w)))
            .collect();
        let pane_titles: Vec<(TabId, String)> = pane_ids
            .iter()
            .filter_map(|&id| {
                let tab = self.tabs.get(id)?;
                let title = if tab.is_viewer() {
                    tab.view
                        .path()
                        .map(|p| self.viewer_relative(p))
                        .unwrap_or_else(|| tab.display_title())
                } else {
                    tab.display_title()
                };
                Some((id, title))
            })
            .collect();
        Panes {
            pane_ids,
            pane_group,
            pane_members,
            pane_active,
            pane_headers,
            pane_detach,
            focused_window,
            pane_windows,
            pane_titles,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use alacritty_terminal::vte::ansi::Processor;
    use winit::dpi::PhysicalPosition;
    use winit::window::Window;

    use super::super::test_app::TestApp;
    use super::*;
    use crate::session::TermSession;
    use crate::tabs::Tab;
    use crate::ui::dock::DockSide;
    use crate::ui::sidebar::ToolsTab;

    #[test]
    fn refresh_interval_defaults_to_60_hz() {
        let expected = Duration::from_secs_f64(1.0 / 60.0);
        assert_eq!(refresh_interval(None), expected);
        assert_eq!(refresh_interval(Some(0)), expected);
        assert_eq!(
            refresh_interval(Some(144_000)),
            Duration::from_secs_f64(1.0 / 144.0)
        );
    }

    #[test]
    fn frame_deadline_defers_only_within_interval() {
        let interval = Duration::from_millis(16);
        let start = Instant::now();
        assert_eq!(frame_deadline(start, None, interval), None);
        assert_eq!(
            frame_deadline(start + Duration::from_millis(5), Some(start), interval),
            Some(start + interval)
        );
        assert_eq!(
            frame_deadline(start + interval, Some(start), interval),
            None
        );
        assert_eq!(
            frame_deadline(start + Duration::from_millis(40), Some(start), interval),
            None
        );
    }

    /// Gives the app a window nobody sees. `false` without a GPU.
    fn show_hidden(app: &mut App, event_loop: &ActiveEventLoop) -> bool {
        let attrs = Window::default_attributes().with_visible(false);
        let Ok(window) = event_loop.create_window(attrs) else {
            return false;
        };
        let window = Arc::new(window);
        let renderer = Renderer::new(
            Arc::clone(&window),
            &app.settings.theme,
            &app.font_params(),
            app.settings.config.padding,
            app.settings.config.gpu.power_preference,
            false,
        );
        app.renderer = renderer.ok();
        app.window = Some(window);
        quiet_terminal(app);
        app.renderer.is_some()
    }

    /// A terminal with no shell in place of the one of the app: a shell
    /// writes when it likes, also between two frames that must be the same.
    fn quiet_terminal(app: &mut App) {
        let shell = app.tabs.active().expect("a tab");
        let (old, profile, cwd) = (shell.id, shell.profile.clone(), shell.cwd.clone());
        let id = app.tabs.allocate_id();
        let size = app.current_term_size();
        let session = TermSession::detached(id, size, app.proxy.clone(), &app.settings.config);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *session.term().lock(), b"some output\r\n$ ");
        app.tabs.insert_at(0, Tab::new(id, session, profile, cwd));
        app.tabs.activate_id(id);
        if let Some((mut tab, _)) = app.tabs.close(old) {
            tab.session.kill();
        }
    }

    /// Everything a frame drew, and where it takes the pointer.
    fn drawn(app: &App) -> impl PartialEq + std::fmt::Debug + Send + 'static {
        let list = &app.ui_draw;
        (
            (list.rects.clone(), list.backdrops.clone()),
            (list.glyphs.clone(), list.images.clone()),
            list.image_ids.clone(),
            app.ui_state.hits().to_vec(),
        )
    }

    /// AC-22: a frame that repeats the other surfaces is the same as one that
    /// draws them all.
    #[test]
    fn a_partial_frame_is_the_same_as_a_whole_one() {
        let config = serde_json::json!({"ui": {"animations": "off"}});
        let Some(test) = TestApp::start(&[], config) else {
            return;
        };
        if !test.run(show_hidden) {
            eprintln!("skipped: no GPU here");
            return;
        }
        test.run(|app, event_loop| {
            app.toggle_panel_open(SidebarSection::Sessions);
            app.open_tools(ToolsTab::Files);
            app.dock.set_side(SidebarSection::Sessions, DockSide::Left);
            app.dock.set_side(SidebarSection::Files, DockSide::Right);
            app.sync_layout_anims();
            app.schedule_redraw();
            app.redraw(event_loop);
        });
        for surface in Surface::ALL {
            // The pointer goes over something of it.
            let at = test.run(move |app, _| {
                let hits = app.ui_state.hits();
                let on = |h: &&HitRegion| {
                    h.enabled && app.reuse.surfaces_of(h.id, hits) == surface.into()
                };
                let free = |h: &&HitRegion| {
                    let [x, y] = center(h.rect);
                    app.ui_state
                        .hit_test(x, y)
                        .is_some_and(|top| top.id == h.id)
                };
                hits.iter().filter(on).find(free).map(|h| center(h.rect))
            });
            assert!(
                at.is_some() || surface == Surface::Pane,
                "nothing in {surface:?}"
            );
            test.run(move |app, event_loop| {
                app.schedule_redraw();
                app.redraw(event_loop);
                match (at, app.active_session()) {
                    (Some([x, y]), _) => {
                        app.pointer_moved(PhysicalPosition::new(f64::from(x), f64::from(y)));
                    }
                    // A terminal has nothing to press: it gets text.
                    (None, Some(session)) => {
                        let mut parser: Processor = Processor::new();
                        parser.advance(&mut *session.term().lock(), b"some text\r\nmore");
                        app.schedule_redraw_of(surface);
                    }
                    (None, None) => panic!("no terminal"),
                }
                app.redraw(event_loop);
                assert!(app.reuse.draws(surface), "{surface:?}");
                let whole = Surface::ALL.iter().all(|&s| app.reuse.draws(s));
                assert!(!whole, "{surface:?} drew everything");
                let partial = drawn(app);
                let painted = scene(app);
                app.schedule_redraw();
                app.redraw(event_loop);
                assert!(Surface::ALL.iter().all(|&s| app.reuse.draws(s)));
                assert!(partial == drawn(app), "{surface:?} is not the same");
                // Painted over the last frame, or all of it: the same pixels.
                if let Some(renderer) = &mut app.renderer {
                    renderer.drop_scene();
                }
                app.schedule_redraw();
                app.redraw(event_loop);
                let whole = scene(app);
                assert_eq!(painted.is_some(), whole.is_some());
                assert!(painted == whole, "{surface:?} is not painted the same");
            });
        }
    }

    /// The overlay row is not in the lists of the interface: it has to be
    /// painted, and go, on its own.
    #[test]
    fn the_search_row_comes_and_goes_with_its_pixels() {
        let config = serde_json::json!({"ui": {"animations": "off"}});
        let Some(test) = TestApp::start(&[], config) else {
            return;
        };
        if !test.run(show_hidden) {
            eprintln!("skipped: no GPU here");
            return;
        }
        for blocks in [false, true] {
            test.run(move |app, event_loop| {
                app.open_tools(ToolsTab::Files);
                app.sync_layout_anims();
                if blocks {
                    let session = app.active_session().expect("a terminal");
                    let now = (std::time::SystemTime::now(), Instant::now());
                    let mut log = session.command_log().lock().expect("its log");
                    let line = crate::shell::record::AbsLine(0);
                    log.apply(crate::shell::marks::Mark::PromptStart, line, now);
                    log.apply(crate::shell::marks::Mark::InputStart, line, now);
                }
                app.schedule_redraw();
                app.redraw(event_loop);
                app.schedule_redraw();
                app.redraw(event_loop);
                assert_eq!(app.blocks_view_active(), blocks);
                let same = |app: &mut App, what: &str| {
                    app.redraw(event_loop);
                    let painted = scene(app);
                    if let Some(renderer) = &mut app.renderer {
                        renderer.drop_scene();
                    }
                    app.schedule_redraw();
                    app.redraw(event_loop);
                    assert!(painted == scene(app), "{what}, blocks {blocks}");
                    painted
                };
                app.schedule_redraw();
                let before = same(app, "without it");
                app.perform(crate::bindings::Action::OpenSearch, event_loop);
                let open = same(app, "open");
                assert!(open.is_none() || open != before, "blocks {blocks}");
                app.prompt = crate::app::Prompt::None;
                app.show_bar(None);
                assert!(same(app, "closed") == before, "blocks {blocks}");
            });
        }
    }

    /// The pixels of the frame, where the driver lets the window take a copy.
    fn scene(app: &App) -> Option<Vec<u8>> {
        app.renderer.as_ref()?.read_scene()
    }

    fn center(rect: Rect) -> [f32; 2] {
        [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5]
    }
}
