//! Draws a frame of the window.

use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::TermMode;
use winit::event_loop::ActiveEventLoop;

use crate::bindings::Action;
use crate::blocks::render::{
    BlocksRenderContext, format_duration, render_blocks_sticky, render_blocks_surfaces,
};
use crate::blocks::{BlockMetrics, InputMode, abs_line_to_grid_line, detect_banner_lines};
use crate::editor::render::{EditorRenderContext, render_editor};
use crate::event::TabId;
use crate::history::unix_secs;
use crate::renderer::{Highlights, ProjectedRow, RenderError};
use crate::shell::record::{AbsLine, CommandState};
use crate::tabs::{Tab, TabActivity};
use crate::ui::anim::{self, AnimKey};
#[cfg(windows)]
use crate::ui::chrome;
use crate::ui::completion_popup::render_completion_popup;
use crate::ui::history_search::render_history_search;
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::motion::OverlayKind;
use crate::ui::scm::ScmView;
use crate::ui::scrollbars::{ScrollTarget, row_metrics};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::{PageContext, render_settings};
use crate::ui::sidebar::{self, SidebarParams, SidebarSection, SidebarTabItem};
use crate::ui::state::WidgetId;
use crate::ui::stats::{StatsData, render_stats_panel};
use crate::ui::toast::render_toasts;
use crate::ui::topbar::{self, TabItem, TopbarParams};
use crate::ui::welcome::render_welcome;
use crate::ui::widgets::{Painter, ScrollMetrics};
use crate::ui::{design, palette, profile_menu, statusbar};

use super::bench_run::BenchRun;
use super::{
    APP_NAME, App, COPY_FEEDBACK, DEFAULT_REFRESH_MILLIHERTZ, Prompt, ai_ui, detach_ui, mosaic_ui,
    remote_ui, session_ui, ssh_ui, zoom_factor,
};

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

impl App {
    /// Requests a redraw, at most one per refresh interval: immediately if
    /// the last frame is old enough, otherwise deferred to the next slot.
    pub(super) fn schedule_redraw(&mut self) {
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
        }
        let phone_sized = self.remote_sized_tab();
        let phone_active = phone_sized.is_some() && phone_sized == self.tabs.active_id();
        let remote_name = self.remote_client_name().map(str::to_owned);
        let mode = self.sync_active_input_mode();
        let blocks_active = matches!(mode, InputMode::Editor | InputMode::DirectCommand);
        let window_buttons = self.window_buttons_state();
        let (surface_w, surface_h, win_scale, cell_metrics) = match &self.renderer {
            Some(r) => {
                let [w, h] = r.surface_size();
                (w, h, r.scale(), r.cell())
            }
            None => return,
        };
        let ui_scale = self.settings.config.ui_scale
            * zoom_factor(self.settings.config.font.size, self.font_zoom)
            * win_scale;
        let sb_w_px = self.dock_px(surface_w, ui_scale, now);
        let editor_h_px = self.active_editor_height_px(mode, cell_metrics.height, ui_scale);
        let statusbar_h_px = statusbar::height_px(ui_scale);
        let insets = self.pane_insets(
            self.settings.config.ui_scale
                * zoom_factor(self.settings.config.font.size, self.font_zoom),
            win_scale,
            surface_w,
            surface_h,
            sb_w_px,
            editor_h_px,
            self.dock_right_logical,
        );
        let work_insets = Self::chrome_insets(
            self.settings.config.ui_scale
                * zoom_factor(self.settings.config.font.size, self.font_zoom),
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
        let pane_titles: Vec<(TabId, String)> = pane_ids
            .iter()
            .filter_map(|&id| {
                let tab = self.tabs.get(id)?;
                let title = if tab.is_viewer() {
                    tab.view
                        .path()
                        .map(|p| self.viewer_relative(p))
                        .unwrap_or_else(|| tab.display_title(self.home_dir.as_deref()))
                } else {
                    tab.display_title(self.home_dir.as_deref())
                };
                Some((id, title))
            })
            .collect();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        renderer.set_suppress_native_grid(
            blocks_active || viewer_on || drag_active || tools_solo || phone_active,
        );
        let bell_visible = self.tabs.active().is_some_and(|tab| tab.bell.visible(now));
        renderer.set_bell(bell_visible);
        self.ui_draw.clear();
        let [w, h] = renderer.surface_size();
        let viewport = Rect::new(0.0, 0.0, w as f32, h as f32);
        let ui_scale = self.settings.config.ui_scale
            * zoom_factor(self.settings.config.font.size, self.font_zoom)
            * renderer.scale();
        let insets = renderer.insets();
        self.text_cache.set_scale(ui_scale);
        let mut hits = self.ui_state.take_hits_scratch();
        let mut overlay_drawn = None;
        self.scrollbars.begin_frame();
        let hovered_widget = self.ui_state.hovered;
        let copied_widget = self.copied_feedback.map(|(id, _)| id);

        if drag_active || tools_solo {
            // While a window is dragged every window is drawn by
            // the mosaic, so the dragged one can follow the pointer.
        } else if viewer_on {
            let area = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (viewport.h - insets.top - insets.bottom + editor_h_px).max(0.0),
            );
            if let Some(tab) = self.tabs.active_mut() {
                let key = AnimKey::ViewerScroll(tab.id.0);
                if self.ui_state.anims.has(key) && !self.ui_state.anims.is_key_active(key, now) {
                    self.ui_state.anims.remove(key);
                }
                {
                    let view = &mut tab.view;
                    let indent = view.text().map_or(
                        crate::files::indent::FileIndent {
                            tab_size: self.settings.config.code_editor.tab_size,
                            insert_spaces: self.settings.config.code_editor.insert_spaces,
                        },
                        |fv| {
                            fv.effective_indent(
                                self.settings.config.code_editor.tab_size,
                                self.settings.config.code_editor.insert_spaces,
                            )
                        },
                    );
                    let params = crate::ui::viewer::ViewerParams {
                        details_open: self.media_details,
                        area,
                        font_px: viewer_font_px,
                        line_h: cell_metrics.height,
                        top: viewer_top,
                        badge: viewer_badge,
                        editor_name: &viewer_editor,
                        diff_layout: viewer_diff_layout,
                        hunk_label: viewer_hunk.clone(),
                        window: focused_window,
                        focused: self.window_focused && matches!(self.prompt, Prompt::None),
                        tab_size: indent.tab_size,
                        insert_spaces: indent.insert_spaces,
                        editor_font_px,
                        editor_line_h,
                        indent_guides: self.settings.config.code_editor.indent_guides,
                        color_swatches: self.settings.config.code_editor.color_swatches,
                        inline_diagnostics: self.settings.config.code_editor.inline_diagnostics,
                        word_wrap: self.settings.config.code_editor.word_wrap,
                        bracket_matching: self.settings.config.code_editor.bracket_matching,
                        code: self.code_colors,
                        markdown: self.settings.config.markdown,
                    };
                    crate::ui::viewer::render_viewer(
                        view,
                        &params,
                        &self.ui_state,
                        &self.settings.theme,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    {
                        let showing_image = view.showing_image();
                        let md_scroll = view.markdown().map(|md| {
                            (
                                view.layout().body,
                                ScrollMetrics {
                                    content: md.total_height.max(md.body.h),
                                    view: md.body.h,
                                    offset: md.scroll_y,
                                },
                            )
                        });
                        let layout = view.layout();
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        let drawn = showing_image || md_scroll.is_some();
                        if let Some(diff) = view.diff().filter(|_| !drawn) {
                            crate::ui::viewer::diff::render_hunk_marks(&mut p, diff, layout.body);
                        }
                        if !showing_image {
                            let (track_rect, metrics) = md_scroll.unwrap_or_else(|| {
                                (
                                    layout.body,
                                    ScrollMetrics {
                                        content: view.max_scroll() * layout.line_h + layout.body.h,
                                        view: layout.body.h,
                                        offset: viewer_top * layout.line_h,
                                    },
                                )
                            });
                            self.scrollbars.draw(
                                &mut p,
                                ScrollTarget::Viewer,
                                track_rect,
                                metrics,
                                now,
                            );
                        }
                    }
                }
            }
            self.ui_draw.finish_layer();
        } else if phone_active {
            // Sized by the phone: its rows, clipped to the window.
            let layout = renderer.layout();
            let cell = layout.cell;
            let padding = layout.origin[0] - insets.left;
            let content = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (viewport.h - insets.top - insets.bottom + editor_h_px).max(0.0),
            );
            if let Some(tab) = self.tabs.active_mut() {
                let lth = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .lines_to_history();
                let mut term = tab.session.term().lock();
                term.reset_damage();
                let area = remote_ui::phone_area(&term, content, padding, cell.width, cell.height);
                let rows = remote_ui::phone_rows(&term, lth, content, area, cell.height);
                let cursor = remote_ui::phone_cursor(&term, content, area, cell.width, cell.height);
                let snap = crate::renderer::snapshot_projected_rows(&term, &rows, lth);
                drop(term);
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                remote_ui::draw_phone_frame(&mut p, content, area, padding);
                self.ui_draw.finish_layer();
                renderer.emit_projected_snapshot(&snap, &Highlights::default(), &mut self.ui_draw);
                if let Some(cursor) = cursor {
                    let color = crate::ui::layout::rgba(self.settings.theme.cursor, 0.6);
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    p.rect(cursor, color, None, 0.0, content);
                }
            }
            self.ui_draw.finish_layer();
        } else if blocks_active {
            let block_area = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (viewport.h - insets.top - insets.bottom).max(0.0),
            );
            let metrics = BlockMetrics::scaled(cell_metrics.height, ui_scale);
            if let Some(tab) = self.tabs.active_mut() {
                let git_branch = tab.git_status.as_ref().map(|g| g.branch.clone());
                let log = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let lines_to_history = log.lines_to_history();
                let oldest_available = log.oldest_available_line();
                let running_elapsed = log.running_elapsed();
                let (cur_abs, banner) = {
                    let term = tab.session.term().lock();
                    let cur_abs =
                        AbsLine(lines_to_history + term.grid().cursor.point.line.0.max(0) as u64);
                    let banner =
                        detect_banner_lines(&term, log.first_prompt_line(), lines_to_history);
                    (cur_abs, banner)
                };
                let restored = log.restored().cloned();
                tab.blocks.restored_separator = restored.as_ref().map(|r| r.separator);
                let restored_label = restored.as_ref().map(|r| {
                    crate::restore::prelude::separator_label(
                        r,
                        crate::localtime::cached_offset_secs(),
                    )
                });
                let moved = tab.blocks.rebuild(
                    log.records(),
                    cur_abs,
                    oldest_available,
                    banner,
                    git_branch.as_deref(),
                    metrics,
                    block_area.h,
                );
                crate::smooth::apply_blocks(
                    &mut tab.blocks,
                    &mut self.ui_state.anims,
                    AnimKey::SmoothScroll(tab.id.0),
                    moved,
                    block_area.h,
                    now,
                );
                renderer.set_grid_scroll(0.0);
                let blocks_ctx = BlocksRenderContext {
                    restored_label: restored_label.as_deref(),
                    area: block_area,
                    records: log.records(),
                    running_elapsed,
                    home: self.home_dir.as_deref(),
                    metrics,
                    scale: ui_scale,
                    theme: &self.settings.theme,
                    hovered: hovered_widget,
                    copied_widget,
                    hovered_block: self.hovered_block,
                    utc_offset_secs: crate::localtime::cached_offset_secs(),
                };
                // Pass 1 (lock-free): block surfaces, headers & banners.
                let projected_rows = render_blocks_surfaces(
                    &tab.blocks,
                    &blocks_ctx,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &mut hits,
                );
                // Brief `term.lock()` ONLY for search range, selection &
                // copying the visible projected cells (no shaping or GPU upload).
                let (highlights, snapshot) = {
                    let mut term = tab.session.term().lock();
                    let (matches, current_match) = match self.prompt {
                        Prompt::Search => {
                            let vis_range = tab.blocks.visible_range(block_area.h);
                            let history_size = term.grid().history_size();
                            let screen_lines = term.screen_lines();
                            let mut min_g: Option<alacritty_terminal::index::Line> = None;
                            let mut max_g: Option<alacritty_terminal::index::Line> = None;
                            for idx in vis_range {
                                let entry = &tab.blocks.entries[idx];
                                if let Some(first) = entry.first_visible_line
                                    && entry.visible_line_count > 0
                                {
                                    let last = AbsLine(
                                        first.0.saturating_add(entry.visible_line_count - 1),
                                    );
                                    if let Some(g0) = abs_line_to_grid_line(
                                        first,
                                        lines_to_history,
                                        history_size,
                                        screen_lines,
                                    ) {
                                        min_g = Some(min_g.map_or(g0, |m| m.min(g0)));
                                    }
                                    if let Some(g1) = abs_line_to_grid_line(
                                        last,
                                        lines_to_history,
                                        history_size,
                                        screen_lines,
                                    ) {
                                        max_g = Some(max_g.map_or(g1, |m| m.max(g1)));
                                    }
                                }
                            }
                            if let (Some(t), Some(b)) = (min_g, max_g) {
                                tab.search.update_visible_range(&term, t, b);
                            } else {
                                tab.search.visible.clear();
                            }
                            (tab.search.visible.clone(), tab.search.current.clone())
                        }
                        _ => (Vec::new(), None),
                    };
                    let highlights = Highlights {
                        selection: term.selection.as_ref().and_then(|s| s.to_range(&term)),
                        matches,
                        current_match,
                        hover_link: self.hover_link.as_ref().map(|link| (link.start, link.end)),
                        restored_before: restored
                            .as_ref()
                            .map(|r| session_ui::grid_line(r.separator, lines_to_history)),
                    };
                    let snapshot = (!projected_rows.is_empty()).then(|| {
                        crate::renderer::snapshot_projected_rows(
                            &term,
                            &projected_rows,
                            lines_to_history,
                        )
                    });
                    if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
                        renderer.update_grid(&mut term, &highlights);
                    } else {
                        term.reset_damage();
                    }
                    (highlights, snapshot)
                };
                // Pass 2 (lock-free): shape, rasterize & upload projected rows.
                if let Some(snap) = snapshot.as_ref().filter(|s| !s.is_empty()) {
                    self.ui_draw.finish_layer();
                    renderer.emit_projected_snapshot(snap, &highlights, &mut self.ui_draw);
                }
                // Pass 3 (lock-free): sticky header.
                render_blocks_sticky(
                    &tab.blocks,
                    &blocks_ctx,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &mut hits,
                );
                let elapsed_str = running_elapsed.map(format_duration);
                let last_status = log
                    .records()
                    .iter()
                    .rev()
                    .find(|r| r.state != CommandState::Running)
                    .map(|r| (r.state, r.exit_code, r.duration));
                drop(log);
                {
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    let metrics = ScrollMetrics {
                        content: tab.blocks.total_height,
                        view: block_area.h,
                        offset: tab.blocks.scroll_y,
                    };
                    self.scrollbars
                        .draw(&mut p, ScrollTarget::Blocks, block_area, metrics, now);
                    if tab.blocks.is_scrolled_up(block_area.h) {
                        crate::ui::widgets::scroll_to_bottom_button(
                            &mut p,
                            &self.ui_state,
                            &mut hits,
                            block_area,
                            &self.nav_tooltips.scroll_bottom,
                        );
                    }
                }

                self.ui_draw.finish_layer();
                let editor_rect = Rect::new(
                    insets.left,
                    (viewport.h - insets.bottom).max(insets.top),
                    (viewport.w - insets.left - insets.right).max(0.0),
                    editor_h_px,
                );
                let ed_font_px = ((self.settings.config.font.size + self.font_zoom) * win_scale)
                    .round()
                    .max(10.0);
                self.editor_area = editor_rect;
                let ed_ctx = EditorRenderContext {
                    area: editor_rect,
                    profile: Some(&tab.profile),
                    cwd: tab.cwd.as_deref(),
                    home: self.home_dir.as_deref(),
                    git_branch: git_branch.as_deref(),
                    shell: tab.profile.kind(),
                    max_height_lines: self.settings.config.editor.max_height_lines,
                    font_size_px: ed_font_px,
                    line_height_px: cell_metrics.height,
                    cell_width_px: cell_metrics.width,
                    scale: ui_scale,
                    theme: &self.settings.theme,
                    command_index: &self.command_index,
                    finished_command: tab.last_finished_cmd_id,
                    completion_provider: &self.suggest,
                    project: tab.project_root.as_deref(),
                    ghost_enabled: mode == InputMode::Editor && self.completion.is_none(),
                    dimmed_direct: mode == InputMode::DirectCommand,
                    running_elapsed: elapsed_str.as_deref(),
                    hovered: hovered_widget,
                    cursor_visible: true,
                    focused: self.window_focused
                        && mode == InputMode::Editor
                        && matches!(self.prompt, Prompt::None)
                        && self.settings_ui.is_none(),
                    last_status,
                };
                let caret_motion = self.settings.config.ui.smooth_cursor.then_some((
                    &mut self.ui_state.anims,
                    tab.id.0,
                    now,
                ));
                tab.editor_layout = render_editor(
                    &mut tab.editor,
                    &ed_ctx,
                    caret_motion,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &mut hits,
                );
                self.ui_draw.finish_layer();
                // The popup lives only with the editor of its tab.
                if mode != InputMode::Editor
                    || self.completion.as_ref().is_some_and(|p| p.tab != tab.id)
                {
                    self.completion = None;
                }
                if let Some(popup) = &mut self.completion {
                    let bounds = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom + editor_h_px).max(0.0),
                    );
                    let from = self.ui_draw.mark();
                    render_completion_popup(
                        popup,
                        tab.editor.cursor_pixel_rect(),
                        bounds,
                        &self.ui_state,
                        &self.settings.theme,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    {
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        let row_h = p.s(design::metric_row_compact_h());
                        let metrics = row_metrics(
                            popup.items.len(),
                            crate::ui::completion_popup::MAX_VISIBLE_ROWS,
                            popup.scroll,
                            row_h,
                        );
                        self.scrollbars.draw(
                            &mut p,
                            ScrollTarget::Completion,
                            popup.rect,
                            metrics,
                            now,
                        );
                    }
                    overlay_drawn = Some((OverlayKind::Completion, from, self.ui_draw.mark()));
                }
            }
        } else if let Some(tab) = self.tabs.active_mut() {
            let mut term = tab.session.term().lock();
            // Smooth scroll (SPEC 12): the whole lines go to the
            // display offset, the fraction moves the grid in pixels.
            let cell_h = renderer.cell().height;
            let lth = tab.session.lines_to_history();
            let frac = crate::smooth::apply_grid(
                &mut term,
                &mut self.ui_state.anims,
                AnimKey::SmoothScroll(tab.id.0),
                lth,
                &mut tab.scroll_seen,
                now,
            );
            renderer.set_grid_scroll((frac * cell_h).round());
            let (matches, current_match) = match self.prompt {
                Prompt::Search => {
                    tab.search.update_visible(&term);
                    (tab.search.visible.clone(), tab.search.current.clone())
                }
                _ => (Vec::new(), None),
            };
            let (classic_lth, restored) = {
                let log = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (log.lines_to_history(), log.restored().cloned())
            };
            let restored_line = restored
                .as_ref()
                .map(|r| session_ui::grid_line(r.separator, classic_lth));
            let highlights = Highlights {
                selection: term.selection.as_ref().and_then(|s| s.to_range(&term)),
                matches,
                current_match,
                hover_link: self.hover_link.as_ref().map(|link| (link.start, link.end)),
                // On the alternate screen nothing is restored.
                restored_before: restored_line
                    .filter(|_| !term.mode().contains(TermMode::ALT_SCREEN)),
            };
            renderer.update_grid(&mut term, &highlights);
            let layout = renderer.layout();
            if frac > 0.0 {
                // The line coming in at the top, above the screen.
                let display = term.grid().display_offset() as u64;
                let lth = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .lines_to_history();
                if lth > display {
                    let clip = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom).max(0.0),
                    );
                    let row = ProjectedRow {
                        abs_line: AbsLine(lth - display - 1),
                        x_px: layout.origin[0],
                        y_px: layout.origin[1] - cell_h + (frac * cell_h).round(),
                        clip: clip.clip_array(),
                    };
                    let snap = crate::renderer::snapshot_projected_rows(&term, &[row], lth);
                    renderer.emit_projected_snapshot(&snap, &highlights, &mut self.ui_draw);
                }
            }
            // Smooth cursor (SPEC 12, `ui.smooth_cursor`): it slides
            // to its new cell; never on the alternate screen, and it
            // jumps while the view scrolls.
            let display_now = term.grid().display_offset();
            let cursor_keys = (
                AnimKey::SmoothCursor(tab.id.0 << 2),
                AnimKey::SmoothCursor((tab.id.0 << 2) | 1),
            );
            let slide = self.settings.config.ui.smooth_cursor
                && !term.mode().contains(TermMode::ALT_SCREEN);
            let mut offset = [0.0; 2];
            if slide && let Some((col, row)) = renderer.cursor_cell() {
                let cell = renderer.cell();
                let tx = col as f32 * cell.width;
                let ty = row as f32 * cell.height;
                let anims = &mut self.ui_state.anims;
                let snap = !anims.has(cursor_keys.0)
                    || !anims.has(cursor_keys.1)
                    || frac > 0.0
                    || self.cursor_display != Some((tab.id, display_now));
                let x = anims.slide(cursor_keys.0, tx, anim::CURSOR, snap, now);
                let y = anims.slide(cursor_keys.1, ty, anim::CURSOR, snap, now);
                offset = [(x - tx).round(), (y - ty).round()];
            } else {
                self.ui_state.anims.remove(cursor_keys.0);
                self.ui_state.anims.remove(cursor_keys.1);
            }
            self.cursor_display = Some((tab.id, display_now));
            renderer.set_cursor_offset(offset);
            let grid = term.grid();
            let (history, rows, display) = (
                grid.history_size(),
                grid.screen_lines(),
                grid.display_offset(),
            );
            let alt_screen = term.mode().contains(TermMode::ALT_SCREEN);
            drop(term);
            let area = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (viewport.h - insets.top - insets.bottom).max(0.0),
            );
            // The restored session's band over its blank line (SPEC 14).
            if let (Some(r), Some(line), false) = (&restored, restored_line, alt_screen) {
                let row = line.0 + display as i32;
                if (0..rows as i32).contains(&row) {
                    let y = layout.origin[1] + row as f32 * cell_h + (frac * cell_h).round();
                    let band = Rect::new(
                        area.x + (crate::ui::design::SPACE[2] * ui_scale).round(),
                        y,
                        (area.w - 2.0 * (crate::ui::design::SPACE[2] * ui_scale).round()).max(0.0),
                        cell_h,
                    );
                    let label = crate::restore::prelude::separator_label(
                        r,
                        crate::localtime::cached_offset_secs(),
                    );
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::blocks::render::render_restored_separator(&mut p, band, area, &label);
                }
            }
            let metrics = ScrollMetrics {
                content: (history + rows) as f32 * cell_h,
                view: rows as f32 * cell_h,
                offset: history.saturating_sub(display) as f32 * cell_h,
            };
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            self.scrollbars
                .draw(&mut p, ScrollTarget::Grid, area, metrics, now);
            if display > 0 && !alt_screen {
                crate::ui::widgets::scroll_to_bottom_button(
                    &mut p,
                    &self.ui_state,
                    &mut hits,
                    area,
                    &self.nav_tooltips.scroll_bottom,
                );
            }
        }
        // The mosaic (v0.17.0): each window's card, the content of
        // the windows the native pipeline does not draw (all of them
        // while one is dragged), the gutters, and the dragged window
        // over the rest, faded under the pointer.
        // Under the settings or the Stats view nothing of the mosaic
        // takes the pointer: no gutter hover, no window headers.
        let overlay_over_mosaic =
            self.settings_ui.is_some() || matches!(self.prompt, Prompt::Stats(_));
        let hits_before_mosaic = hits.len();
        {
            use crate::ui::mosaic::{self, PaneItem};
            let eff = ui_scale;
            let area = Self::mosaic_area(work_insets, w, h, eff, self.solo.is_some());
            let gap = Self::pane_gap(eff, self.solo.is_some());
            let border = Self::pane_border(eff, self.solo.is_some());
            let windows = mosaic::GroupWindows {
                id: pane_group,
                members: &pane_members,
                active: pane_active,
                min: Self::split_min(eff),
            };
            let targets = mosaic::layout(
                &mut self.mosaic,
                &windows,
                area,
                &pane_ids,
                gap,
                &pane_headers,
                border,
            );
            self.mosaic.panes = targets.clone();
            if self.solo.is_none() {
                let frames: Vec<_> = targets.iter().map(|p| p.frame).collect();
                let around = crate::ui::layout::Rect::new(
                    area.x - gap,
                    area.y - gap,
                    area.w + gap * 2.0,
                    area.h + gap * 2.0,
                );
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                mosaic::render_backdrop(&mut p, around, &frames);
            }
            let active_id = self.tabs.active_id();
            let dragged = pane_drag.map(|d| d.id);
            // The terminal a file of the tree is dragged over.
            let drop_target = self
                .sidebar
                .files
                .drag
                .as_ref()
                .filter(|d| d.active)
                .and_then(|d| d.terminal);
            let mut order: Vec<&mosaic::PaneRect> =
                targets.iter().filter(|p| Some(p.id) != dragged).collect();
            order.extend(targets.iter().filter(|p| Some(p.id) == dragged));
            let line_h = cell_metrics.height;
            let padding = renderer.padding();
            for pane in order {
                let id = pane.id;
                // Windows slide to their new place (a new one appears
                // there at once).
                // Only a drag slides the windows: opening, closing and
                // resizing place them at once, with their content.
                let snap = !drag_active || !self.ui_state.anims.has(AnimKey::Pane(id.0, 0));
                let mut v = [0.0f32; 4];
                for (i, target) in [pane.frame.x, pane.frame.y, pane.frame.w, pane.frame.h]
                    .into_iter()
                    .enumerate()
                {
                    v[i] = self.ui_state.anims.slide(
                        AnimKey::Pane(id.0, i as u8),
                        target,
                        crate::ui::anim::BASE,
                        snap,
                        now,
                    );
                }
                let frame = Rect::new(v[0], v[1], v[2], v[3]);
                let header = pane.content.y - pane.frame.y;
                let content = Rect::new(
                    frame.x + border,
                    frame.y + header,
                    (frame.w - border * 2.0).max(0.0),
                    (frame.h - header - border).max(0.0),
                );
                if Some(id) == dragged || Some(id) == drop_target {
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    mosaic::render_drop_slot(&mut p, pane.frame, viewport);
                }
                let from = self.ui_draw.mark();
                let native = Some(id) == active_id && !drag_active;
                let blocks_mode = self.tabs.get(id).is_some_and(|t| {
                    t.view.is_terminal()
                        && matches!(t.input_mode, InputMode::Editor | InputMode::DirectCommand)
                });
                if !native
                    && phone_sized == Some(id)
                    && let Some(tab) = self.tabs.get_mut(id)
                {
                    let lth = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .lines_to_history();
                    let term = tab.session.term().lock();
                    let cell_w = cell_metrics.width;
                    let area = remote_ui::phone_area(&term, content, padding, cell_w, line_h);
                    let rows = remote_ui::phone_rows(&term, lth, content, area, line_h);
                    let snap = crate::renderer::snapshot_projected_rows(&term, &rows, lth);
                    drop(term);
                    renderer.emit_projected_snapshot(
                        &snap,
                        &Highlights::default(),
                        &mut self.ui_draw,
                    );
                } else if !native
                    && blocks_mode
                    && let Some(tab) = self.tabs.get_mut(id)
                {
                    // Its blocks and its input editor, as when it is
                    // focused (no caret, no hover).
                    let max_lines = self.settings.config.editor.max_height_lines;
                    let ed_h = mosaic_ui::editor_px(tab, max_lines, line_h, ui_scale);
                    let block_area =
                        Rect::new(content.x, content.y, content.w, (content.h - ed_h).max(0.0));
                    let metrics = BlockMetrics::scaled(line_h, ui_scale);
                    let git_branch = tab.git_status.as_ref().map(|g| g.branch.clone());
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let lines_to_history = log.lines_to_history();
                    let running_elapsed = log.running_elapsed();
                    let (cur_abs, banner) = {
                        let term = tab.session.term().lock();
                        let cur_abs = AbsLine(
                            lines_to_history + term.grid().cursor.point.line.0.max(0) as u64,
                        );
                        let banner =
                            detect_banner_lines(&term, log.first_prompt_line(), lines_to_history);
                        (cur_abs, banner)
                    };
                    let restored = log.restored().cloned();
                    tab.blocks.restored_separator = restored.as_ref().map(|r| r.separator);
                    let restored_label = restored.as_ref().map(|r| {
                        crate::restore::prelude::separator_label(
                            r,
                            crate::localtime::cached_offset_secs(),
                        )
                    });
                    tab.blocks.rebuild(
                        log.records(),
                        cur_abs,
                        log.oldest_available_line(),
                        banner,
                        git_branch.as_deref(),
                        metrics,
                        block_area.h,
                    );
                    let highlights = Highlights {
                        restored_before: restored
                            .as_ref()
                            .map(|r| session_ui::grid_line(r.separator, lines_to_history)),
                        ..Highlights::default()
                    };
                    let blocks_ctx = BlocksRenderContext {
                        restored_label: restored_label.as_deref(),
                        area: block_area,
                        records: log.records(),
                        running_elapsed,
                        home: self.home_dir.as_deref(),
                        metrics,
                        scale: ui_scale,
                        theme: &self.settings.theme,
                        hovered: None,
                        copied_widget: None,
                        hovered_block: None,
                        utc_offset_secs: crate::localtime::cached_offset_secs(),
                    };
                    let projected_rows = render_blocks_surfaces(
                        &tab.blocks,
                        &blocks_ctx,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    let snapshot = (!projected_rows.is_empty()).then(|| {
                        let term = tab.session.term().lock();
                        crate::renderer::snapshot_projected_rows(
                            &term,
                            &projected_rows,
                            lines_to_history,
                        )
                    });
                    if let Some(snap) = snapshot.as_ref().filter(|s| !s.is_empty()) {
                        self.ui_draw.finish_layer();
                        renderer.emit_projected_snapshot(snap, &highlights, &mut self.ui_draw);
                    }
                    render_blocks_sticky(
                        &tab.blocks,
                        &blocks_ctx,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    let elapsed_str = running_elapsed.map(format_duration);
                    let last_status = log
                        .records()
                        .iter()
                        .rev()
                        .find(|r| r.state != CommandState::Running)
                        .map(|r| (r.state, r.exit_code, r.duration));
                    drop(log);
                    self.ui_draw.finish_layer();
                    if ed_h > 0.0 {
                        let ed_ctx = EditorRenderContext {
                            area: Rect::new(content.x, content.bottom() - ed_h, content.w, ed_h),
                            profile: Some(&tab.profile),
                            cwd: tab.cwd.as_deref(),
                            home: self.home_dir.as_deref(),
                            git_branch: git_branch.as_deref(),
                            shell: tab.profile.kind(),
                            max_height_lines: max_lines,
                            font_size_px: viewer_font_px.max(10.0),
                            line_height_px: line_h,
                            cell_width_px: cell_metrics.width,
                            scale: ui_scale,
                            theme: &self.settings.theme,
                            command_index: &self.command_index,
                            finished_command: tab.last_finished_cmd_id,
                            completion_provider: &self.suggest,
                            project: tab.project_root.as_deref(),
                            ghost_enabled: false,
                            dimmed_direct: tab.input_mode == InputMode::DirectCommand,
                            running_elapsed: elapsed_str.as_deref(),
                            hovered: None,
                            cursor_visible: false,
                            focused: false,
                            last_status,
                        };
                        render_editor(
                            &mut tab.editor,
                            &ed_ctx,
                            None,
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &mut hits,
                        );
                        self.ui_draw.finish_layer();
                    }
                } else if !native && let Some(tab) = self.tabs.get_mut(id) {
                    if tab.view.is_terminal() {
                        let term = tab.session.term().lock();
                        let lth = tab
                            .session
                            .command_log()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .lines_to_history();
                        let display =
                            term.grid().display_offset().min(term.grid().history_size()) as i64;
                        let rows: Vec<crate::renderer::ProjectedRow> = (0..term.screen_lines())
                            .filter_map(|r| {
                                let abs = i64::try_from(lth).ok()? + r as i64 - display;
                                let abs = u64::try_from(abs).ok()?;
                                let y_px = content.y + padding + r as f32 * line_h;
                                (y_px < content.bottom()).then_some(crate::renderer::ProjectedRow {
                                    abs_line: AbsLine(abs),
                                    x_px: content.x + padding,
                                    y_px,
                                    clip: content.clip_array(),
                                })
                            })
                            .collect();
                        let snap = crate::renderer::snapshot_projected_rows(&term, &rows, lth);
                        drop(term);
                        renderer.emit_projected_snapshot(
                            &snap,
                            &Highlights::default(),
                            &mut self.ui_draw,
                        );
                    } else {
                        let top = tab.view.scroll();
                        let indent = tab.view.text().map_or(
                            crate::files::indent::FileIndent {
                                tab_size: self.settings.config.code_editor.tab_size,
                                insert_spaces: self.settings.config.code_editor.insert_spaces,
                            },
                            |fv| {
                                fv.effective_indent(
                                    self.settings.config.code_editor.tab_size,
                                    self.settings.config.code_editor.insert_spaces,
                                )
                            },
                        );
                        let params = crate::ui::viewer::ViewerParams {
                            details_open: self.media_details,
                            area: content,
                            font_px: viewer_font_px,
                            line_h,
                            top,
                            badge: None,
                            editor_name: &viewer_editor,
                            diff_layout: viewer_diff_layout,
                            hunk_label: None,
                            window: pane_windows.iter().find(|(t, _)| *t == id).map(|(_, w)| *w),
                            focused: false,
                            tab_size: indent.tab_size,
                            insert_spaces: indent.insert_spaces,
                            editor_font_px,
                            editor_line_h,
                            indent_guides: self.settings.config.code_editor.indent_guides,
                            color_swatches: self.settings.config.code_editor.color_swatches,
                            inline_diagnostics: self.settings.config.code_editor.inline_diagnostics,
                            word_wrap: self.settings.config.code_editor.word_wrap,
                            bracket_matching: self.settings.config.code_editor.bracket_matching,
                            code: self.code_colors,
                            markdown: self.settings.config.markdown,
                        };
                        crate::ui::viewer::render_viewer(
                            &mut tab.view,
                            &params,
                            &self.ui_state,
                            &self.settings.theme,
                            ui_scale,
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &mut hits,
                        );
                    }
                }
                let Some(tab) = self.tabs.get(id) else {
                    continue;
                };
                if self.solo.is_some() {
                    // Its title bar names it and the window is its frame.
                    continue;
                }
                let title = pane_titles
                    .iter()
                    .find(|(t, _)| *t == id)
                    .map_or("", |(_, s)| s.as_str());
                let item = PaneItem {
                    id,
                    title,
                    icon: if tab.is_viewer() {
                        if tab.view.diff().is_some() {
                            Icon::GitCompare
                        } else {
                            Icon::FileCode
                        }
                    } else {
                        statusbar::profile_icon(Some(&tab.profile))
                    },
                    brand: if tab.is_viewer() { None } else { tab.brand() },
                    focused: Some(id) == active_id && !self.mosaic.app_focus,
                    can_maximize: pane_ids.len() > 1,
                    maximized: self.mosaic.maximized_groups.contains(&tab.group),
                    bare: tab.is_viewer() || mosaic::header_h() == 0.0,
                    detach: pane_detach.iter().any(|&(d, can)| d == id && can),
                };
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                mosaic::render_frame(&mut p, &self.ui_state, &mut hits, &item, frame, viewport);
                if let Some(drag) = pane_drag.filter(|d| d.id == id) {
                    let to = self.ui_draw.mark();
                    let dx = drag.pos[0] - drag.grab[0] - frame.x;
                    let dy = drag.pos[1] - drag.grab[1] - frame.y;
                    self.ui_draw
                        .lift(from, to, crate::ui::sidebar::DRAG_ALPHA, dx, dy);
                }
            }
            let p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            mosaic::push_gutters(&p, &mut hits, &self.mosaic);
            self.ui_draw.finish_layer();
        }
        if overlay_over_mosaic {
            hits.truncate(hits_before_mosaic);
        }
        let active_tab = self.tabs.active();
        let cwd_path = active_tab.and_then(|t| t.cwd.as_deref());
        let active_profile = if self.bench.is_some() {
            None
        } else {
            active_tab.map(|t| &t.profile)
        };
        let profile_name = active_profile.map_or(APP_NAME, |p| p.name.as_str());
        let bar_title = active_tab.map_or_else(
            || APP_NAME.to_owned(),
            |t| t.display_title(self.home_dir.as_deref()),
        );
        let git_status = active_tab.and_then(|t| t.git_status.as_ref());
        let active_id = self.tabs.active_id();
        let tab_titles: Vec<String> = self
            .tabs
            .tabs()
            .iter()
            .map(|t| t.display_title(self.home_dir.as_deref()))
            .collect();
        let renaming = match &self.prompt {
            Prompt::RenameTab { id, text } => Some((*id, text.as_str())),
            _ => None,
        };
        // The strip lists the sessions; with a file focused, the one it
        // goes under is the current one.
        let current_session = session_windows
            .iter()
            .find(|w| w.active)
            .map_or(active_id, |w| w.owner);
        let tab_items: Vec<TabItem<'_>> = self
            .tabs
            .tabs()
            .iter()
            .zip(tab_titles.iter())
            .filter(|(t, _)| !t.is_viewer())
            .map(|(t, title)| TabItem {
                id: t.id,
                title: title.as_str(),
                icon: tab_icon(t),
                brand: t.brand(),
                activity: shown_activity(t),
                attention: t.attention,
                active: Some(t.id) == current_session,
                renaming: renaming.and_then(|(rid, rtxt)| (rid == t.id).then_some(rtxt)),
                // Every group is in the strip, under its name when
                // there are several.
                group: group_heads
                    .iter()
                    .filter(|_| group_heads.len() > 1)
                    .find(|(first, ..)| *first == t.id)
                    .map(|(_, id, name, _)| topbar::TabGroup {
                        id: *id,
                        name,
                        active: Some(*id) == active_group,
                    }),
            })
            .collect();
        let tab_bar_opacity = self.ui_state.anims.value(
            AnimKey::TabBarOpacity,
            if tabs_visible { 1.0 } else { 0.0 },
            now,
        );
        let topbar_params = TopbarParams {
            title: &bar_title,
            tabs: &tab_items,
            tab_bar_opacity,
            dragging_tab: self.tab_drag.as_ref().filter(|d| d.active).map(|d| d.id),
            drag_x: self
                .tab_drag
                .as_ref()
                .filter(|d| d.active)
                .map(|d| d.x - d.grab),
            now,
            window_buttons,
            menu_open: self.app_menu.is_some(),
            remote_live: remote_name.is_some(),
            menu_tip: &self.nav_tooltips.app_menu,
            update: update_label.as_deref(),
        };
        #[cfg(windows)]
        if let Some(snap) = &self.snap {
            let bar = Rect::new(0.0, 0.0, viewport.w, work_insets.top);
            let max = topbar_params
                .window_buttons
                .map(|_| chrome::window_buttons(bar)[1].1)
                .unwrap_or_default();
            snap.set_button(max);
        }
        if self.solo.is_none() {
            topbar::render_topbar(
                &topbar_params,
                &mut self.tab_bar,
                &mut self.ui_state,
                &self.settings.theme,
                viewport.w,
                work_insets.top,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
        }
        if let Some(kind) = self.solo {
            let tab = self.tabs.active();
            let (icon, brand, back) = match kind {
                detach_ui::DetachKind::Tools => (
                    Icon::Files,
                    None,
                    WidgetId::PanelClose(SidebarSection::Files),
                ),
                detach_ui::DetachKind::Tab(id) => (
                    tab.map_or(Icon::Terminal, tab_icon),
                    tab.filter(|t| !t.is_viewer()).and_then(Tab::brand),
                    WidgetId::Pane(id, crate::ui::mosaic::PanePart::Detach),
                ),
            };
            let bar = Rect::new(0.0, 0.0, viewport.w, work_insets.top);
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::window_bar::render(
                &mut p,
                &self.ui_state,
                &mut hits,
                &crate::ui::window_bar::WindowBar {
                    title: &self.title,
                    icon,
                    brand,
                    focused: self.window_focused,
                    back,
                    buttons: window_buttons,
                },
                bar,
            );
        }
        let tab_cwds: Vec<Option<String>> = self
            .tabs
            .tabs()
            .iter()
            .map(|t| {
                t.cwd
                    .as_deref()
                    .map(|p| statusbar::abbreviate_cwd(p, self.home_dir.as_deref(), 28))
            })
            .collect();
        let sidebar_items: Vec<SidebarTabItem<'_>> = self
            .tabs
            .tabs()
            .iter()
            .zip(tab_titles.iter())
            .zip(tab_cwds.iter())
            .filter(|((t, _), _)| !t.is_viewer())
            .map(|((t, title), cwd_short)| SidebarTabItem {
                id: t.id,
                title: title.as_str(),
                cwd: cwd_short.as_deref(),
                git_branch: t.git_status.as_ref().map(|g| g.branch.as_str()),
                git_dirty: t.git_status.as_ref().is_some_and(|g| g.dirty),
                icon: tab_icon(t),
                brand: t.brand(),
                activity: shown_activity(t),
                attention: t.attention,
                active: Some(t.id) == active_id,
                renaming: renaming.and_then(|(rid, rtxt)| (rid == t.id).then_some(rtxt)),
                group_head: None,
            })
            .filter(|item| {
                // A session shows for its name, or for a file's.
                self.sidebar.matches(item.title, item.cwd, item.git_branch)
                    || session_windows.iter().any(|w| {
                        w.owner == Some(item.id) && self.sidebar.matches(&w.title, None, None)
                    })
            })
            .collect();
        // A header over each group's first row.
        let mut sidebar_items = sidebar_items;
        {
            let mut last = None;
            for item in &mut sidebar_items {
                let group = self.tabs.get(item.id).map(|t| t.group);
                if group != last
                    && let Some(g) = group
                    && let Some((_, _, name, count)) = group_heads.iter().find(|h| h.1 == g)
                {
                    item.group_head = Some(crate::ui::sidebar::GroupHead {
                        id: g,
                        name,
                        count: *count,
                        active: Some(g) == active_group,
                    });
                }
                last = group;
            }
        }
        // Groups left with files only: their headers.
        let window_groups: Vec<crate::ui::sidebar::GroupHead<'_>> = self
            .groups
            .iter()
            .filter(|g| {
                session_windows
                    .iter()
                    .any(|w| w.owner.is_none() && w.group == g.id)
            })
            .map(|g| crate::ui::sidebar::GroupHead {
                id: g.id,
                name: &g.name,
                count: 0,
                active: Some(g.id) == active_group,
            })
            .collect();
        // The tools tabs' shortcuts and the local servers count.
        let tools_tips = [
            Action::ToggleFiles,
            Action::OpenChanges,
            Action::ToggleProjectPanel,
            Action::ToggleApiPanel,
            #[cfg(feature = "sql")]
            Action::ToggleSqlPanel,
            Action::OpenBrowser,
        ]
        .map(|a| {
            self.settings
                .keymap
                .combo_label(a, crate::bindings::Platform::current())
                .unwrap_or_default()
        });
        let tools_servers = self.tabs.active().map_or(0, |t| t.ports.live());
        let new_group_tip = match self
            .settings
            .keymap
            .combo_label(Action::NewGroup, crate::bindings::Platform::current())
        {
            Some(keys) => format!("New group ({keys})"),
            None => "New group".to_owned(),
        };
        // The side panels (v0.16.0): left ones from the window's
        // left edge, right ones from its right edge, each side
        // clipped to its animated width.
        // The tools panel's rectangles belong to its own window
        // while it has one (v0.19.0).
        if self.solo.is_none() {
            self.sidebar.begin_sessions_frame();
        }
        if !tools_away {
            self.sidebar.begin_tools_frame();
        }
        self.panel_rects.clear();
        {
            use crate::ui::dock::DockSide;
            let top = work_insets.top;
            let h = (viewport.h - top).max(0.0);
            let sides = [
                (
                    DockSide::Left,
                    &left_panels,
                    Rect::new(0.0, top, work_insets.left, h),
                ),
                (
                    DockSide::Right,
                    &right_panels,
                    Rect::new(viewport.w - right_panels_px, top, right_panels_px, h),
                ),
            ];
            for (side, panels, clip) in sides {
                let mut edge = match side {
                    DockSide::Left => 0.0,
                    DockSide::Right => viewport.w,
                };
                for &(section, width) in panels.iter() {
                    let w = (width * ui_scale).round();
                    let rect = match side {
                        DockSide::Left => {
                            let r = Rect::new(edge, top, w, h);
                            edge += w;
                            r
                        }
                        DockSide::Right => {
                            edge -= w;
                            Rect::new(edge, top, w, h)
                        }
                    };
                    self.panel_rects.push((section, rect));
                    let scm_ai = ai_ui::ai_button_for(
                        self.ai_generating.is_some(),
                        &self.settings.config.source_control.ai.model,
                        self.ai_key_status.as_ref(),
                    );
                    let scm_busy: Vec<_> =
                        self.scm_pending.iter().map(|p| p.target.clone()).collect();
                    let scm_busy_label = self
                        .scm_pending
                        .iter()
                        .find(|p| {
                            matches!(
                                p.target,
                                crate::ui::scm::ScmTarget::Commit | crate::ui::scm::ScmTarget::Sync
                            )
                        })
                        .map(|p| p.label);
                    let params = SidebarParams {
                        tabs: &sidebar_items,
                        windows: &session_windows,
                        window_groups: &window_groups,
                        section,
                        rect,
                        side,
                        clip,
                        dragging_tab: self
                            .sidebar_tab_drag
                            .as_ref()
                            .filter(|d| d.active)
                            .map(|d| d.id),
                        drag_y: self
                            .sidebar_tab_drag
                            .as_ref()
                            .filter(|d| d.active)
                            .map(|d| d.y - d.grab),
                        search_focused: matches!(self.prompt, Prompt::SidebarSearch)
                            && self.sidebar.section == section,
                        sections: sidebar_sections,
                        scm_focused: matches!(self.prompt, Prompt::ScmList),
                        project_search_focused: matches!(self.prompt, Prompt::ProjectSearch),
                        scm_busy: &scm_busy,
                        scm_busy_label,
                        scm_message_focused: matches!(self.prompt, Prompt::ScmMessage),
                        scm_info: self.repo_info.as_ref(),
                        scm_ai: &scm_ai,
                        changes: match (&self.changes, self.changes_answered) {
                            (_, false) => ScmView::Unknown,
                            (None, true) => ScmView::NotRepo,
                            (Some(changes), true) => ScmView::Repo(changes),
                        },
                        changes_count: self.changes.as_ref().map_or(0, |c| c.files.len()),
                        merged: self.dock.merged,
                        tools: (section == SidebarSection::Files).then_some(self.tools_tab),
                        detached: self.solo == Some(detach_ui::DetachKind::Tools),
                        tools_tips: std::array::from_fn(|i| tools_tips[i].as_str()),
                        search_tip: &self.nav_tooltips.project_search,
                        api_focused: matches!(self.prompt, Prompt::ApiTree),
                        #[cfg(feature = "sql")]
                        sql_focused: matches!(self.prompt, Prompt::SqlTree),
                        servers_count: tools_servers,
                        alerts_count,
                        sessions_tip: &self.nav_tooltips.sessions,
                        new_group_tip: &new_group_tip,
                        now,
                    };
                    let panel_zoom = match params.section {
                        SidebarSection::Sessions => self.settings.config.layout.sessions_zoom,
                        _ => self.settings.config.layout.tools_zoom,
                    };
                    sidebar::render_panel(
                        &params,
                        &mut self.sidebar,
                        &mut self.ui_state,
                        &self.settings.theme,
                        ui_scale * panel_zoom,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                }
            }
        }
        if tools_solo {
            // The window's own border resizes it.
            hits.retain(|h| !matches!(h.id, WidgetId::PanelResize(_)));
        }
        // The status line, under the terminal between the panels.
        let status_rect = Rect::new(
            work_insets.left,
            viewport.h - statusbar_h_px,
            (viewport.w - work_insets.left - work_insets.right).max(0.0),
            statusbar_h_px,
        );
        if self.solo.is_none() {
            statusbar::render_statusbar(
                active_profile,
                profile_name,
                cwd_path,
                self.home_dir.as_deref(),
                git_status,
                self.scm_pending
                    .iter()
                    .find(|p| !p.label.is_empty())
                    .map(|p| {
                        (
                            p.label,
                            self.scm_pending.iter().any(|p| p.network.is_some()),
                        )
                    }),
                self.settings
                    .config
                    .ui
                    .show_app_usage
                    .then_some(self.app_usage)
                    .flatten(),
                self.tabs
                    .active()
                    .and_then(|t| t.session.ssh())
                    .map_or(0, |ssh| ssh.forwards.len()),
                &self.settings.config.layout.status_bar.items,
                &self.settings.theme,
                status_rect,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
                self.ui_state.hovered,
            );
        }
        // The browser panel (docked under the floats) and the
        // floating panels, the front one last (SPEC 14).
        self.browser_layout = Default::default();
        self.explorer_float_rect = Rect::default();
        let browser_docked =
            browser_shown && self.browser.mode == crate::ui::float::PanelMode::Docked;
        let order = if self.float_front == crate::ui::float::PanelKind::Browser {
            [
                crate::ui::float::PanelKind::Explorer,
                crate::ui::float::PanelKind::Browser,
            ]
        } else {
            [
                crate::ui::float::PanelKind::Browser,
                crate::ui::float::PanelKind::Explorer,
            ]
        };
        let draw_order: Vec<(crate::ui::float::PanelKind, Option<Rect>)> = std::iter::once((
            crate::ui::float::PanelKind::Browser,
            (browser_docked && !self.sidebar.tools_body.is_empty())
                .then_some(self.sidebar.tools_body),
        ))
        .chain(order.into_iter().map(|kind| match kind {
            crate::ui::float::PanelKind::Browser => (kind, browser_float_px),
            crate::ui::float::PanelKind::Explorer => (kind, explorer_float_px),
        }))
        .collect();
        for (kind, rect) in draw_order {
            let Some(rect) = rect else {
                continue;
            };
            self.ui_draw.finish_layer();
            match kind {
                crate::ui::float::PanelKind::Browser => {
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    let params = crate::ui::browser_panel::BrowserParams {
                        state: &self.browser,
                        servers: &browser_servers,
                        area: rect,
                        embedded: self.browser.mode == crate::ui::float::PanelMode::Docked,
                    };
                    self.browser_layout = crate::ui::browser_panel::render_browser(
                        &mut p,
                        &params,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                    );
                }
                crate::ui::float::PanelKind::Explorer => {
                    let scm_ai = ai_ui::ai_button_for(
                        self.ai_generating.is_some(),
                        &self.settings.config.source_control.ai.model,
                        self.ai_key_status.as_ref(),
                    );
                    let scm_busy: Vec<_> =
                        self.scm_pending.iter().map(|p| p.target.clone()).collect();
                    let scm_busy_label = self
                        .scm_pending
                        .iter()
                        .find(|p| {
                            matches!(
                                p.target,
                                crate::ui::scm::ScmTarget::Commit | crate::ui::scm::ScmTarget::Sync
                            )
                        })
                        .map(|p| p.label);
                    let params = SidebarParams {
                        tabs: &[],
                        windows: &[],
                        window_groups: &[],
                        section: SidebarSection::Files,
                        rect,
                        side: crate::ui::dock::DockSide::Left,
                        clip: viewport,
                        dragging_tab: None,
                        drag_y: None,
                        search_focused: matches!(self.prompt, Prompt::FloatSearch),
                        sections: &[SidebarSection::Files, SidebarSection::Changes],
                        scm_focused: matches!(self.prompt, Prompt::ScmList),
                        project_search_focused: matches!(self.prompt, Prompt::ProjectSearch),
                        scm_busy: &scm_busy,
                        scm_busy_label,
                        scm_message_focused: matches!(self.prompt, Prompt::ScmMessage),
                        scm_info: self.repo_info.as_ref(),
                        scm_ai: &scm_ai,
                        changes: match (&self.changes, self.changes_answered) {
                            (_, false) => ScmView::Unknown,
                            (None, true) => ScmView::NotRepo,
                            (Some(changes), true) => ScmView::Repo(changes),
                        },
                        changes_count: self.changes.as_ref().map_or(0, |c| c.files.len()),
                        merged: false,
                        tools: None,
                        detached: false,
                        tools_tips: [""; sidebar::TOOLS_TABS],
                        search_tip: &self.nav_tooltips.project_search,
                        api_focused: false,
                        #[cfg(feature = "sql")]
                        sql_focused: false,
                        servers_count: 0,
                        alerts_count: 0,
                        sessions_tip: "",
                        new_group_tip: "",
                        now,
                    };
                    sidebar::render_explorer_float(
                        &params,
                        &mut self.sidebar,
                        &mut self.ui_state,
                        &self.settings.theme,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                        rect,
                        viewport,
                    );
                    self.explorer_float_rect = rect;
                }
            }
            self.ui_draw.finish_layer();
        }
        if let crate::shutdown::ShutdownState::Stopping { busy, .. } = &self.shutdown {
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            Self::draw_shutdown_strip(&mut p, viewport, statusbar_h_px, busy.len());
        }
        if let Some(state) = &mut self.settings_ui {
            // The terminals' place, between the side panels, as the
            // Stats view (v0.19.0): the top bar, the panels and the
            // status line stay in use.
            let settings_area = Rect::new(
                work_insets.left,
                work_insets.top,
                (viewport.w - work_insets.left - work_insets.right).max(0.0),
                (viewport.h - work_insets.top - work_insets.bottom).max(0.0),
            );
            // The SSH page reads `~/.ssh/config` when it shows
            // (SPEC 36).
            if state.page == SettingsPage::Ssh && !state.ssh.requested {
                state.ssh.requested = true;
                crate::ssh::spawn_scan(
                    self.settings.config.ssh.clone(),
                    self.home_dir.clone(),
                    self.proxy.clone(),
                );
            }
            render_settings(
                state,
                &settings_ctx,
                &self.ui_state,
                &self.settings.theme,
                settings_area,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let content = state.content_rect;
            let metrics = ScrollMetrics {
                content: content.h + state.max_scroll,
                view: content.h,
                offset: state.scroll,
            };
            self.scrollbars
                .draw(&mut p, ScrollTarget::Settings, content, metrics, now);
        }
        // The bars of the SSH tabs that are not connected (SPEC 36),
        // away from the cursor so the last message stays readable.
        if self.settings_ui.is_none()
            && !matches!(self.prompt, Prompt::Stats(_) | Prompt::Welcome(_))
        {
            for pane in &self.mosaic.panes {
                let Some(tab) = self.tabs.get(pane.id) else {
                    continue;
                };
                let Some(ssh) = tab.session.ssh().filter(|_| tab.view.is_terminal()) else {
                    continue;
                };
                let Some(bar) = ssh_ui::bar_for(ssh.state(), &ssh.target.host) else {
                    continue;
                };
                let low = {
                    use alacritty_terminal::grid::Dimensions;
                    let term = tab.session.term().lock();
                    term.grid().cursor.point.line.0 as usize * 2 >= term.screen_lines()
                };
                self.ui_draw.finish_layer();
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                ssh_ui::draw_bar(
                    &mut p,
                    &self.ui_state,
                    &mut hits,
                    pane.id,
                    &bar,
                    pane.content,
                    low,
                );
            }
        }
        // The handle under the pointer, over the panels it parts and
        // under every menu and dialog.
        let handle = self.ui_state.pressed.or(self.ui_state.hovered);
        if let Some(id) = handle.filter(|id| id.is_resize_handle())
            && let Some(rect) = hits.iter().rev().find(|h| h.id == id).map(|h| h.rect)
        {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::widgets::resize_handle(&mut p, rect, viewport);
            self.ui_draw.finish_layer();
        }
        if self.solo.is_none() {
            render_toasts(
                &self.toasts,
                &self.ui_state,
                &self.settings.theme,
                Rect::new(
                    0.0,
                    0.0,
                    (viewport.w - work_insets.right).max(1.0),
                    viewport.h,
                ),
                work_insets.bottom,
                ui_scale,
                now,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
        }
        if let Prompt::BrowserMenu(menu) = &mut self.prompt {
            let urls = self
                .tabs
                .active()
                .map(|t| t.ports.urls.clone())
                .unwrap_or_default();
            let from = self.ui_draw.mark();
            crate::ui::browser_menu::render_browser_menu(
                menu,
                &urls,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::ContextMenu(menu) = &mut self.prompt {
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::Forwards(menu) = &mut self.prompt {
            let ssh = self.tabs.get(menu.tab).and_then(|t| t.session.ssh());
            if let Some(ssh) = ssh {
                let stale = ssh_ui::forwards_changed(&self.settings.config, ssh);
                let from = self.ui_draw.mark();
                crate::ui::forwards_menu::render(
                    menu,
                    &ssh.forwards,
                    stale,
                    &self.ui_state,
                    &self.settings.theme,
                    viewport,
                    ui_scale,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &mut hits,
                );
                overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
            }
        }
        if let Prompt::ProfileMenu(menu) = &mut self.prompt {
            let from = self.ui_draw.mark();
            profile_menu::render_profile_menu(
                menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ProfileMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::HistorySearch(state) = &mut self.prompt {
            let from = self.ui_draw.mark();
            let bounds = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (self.editor_area.y - insets.top).max(0.0),
            );
            render_history_search(
                state,
                self.suggest.history(),
                unix_secs(std::time::SystemTime::now()),
                self.editor_area,
                bounds,
                &self.ui_state,
                &self.settings.theme,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            {
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                let row_h = p.s(design::metric_row_compact_h());
                let metrics = row_metrics(
                    state.results_len(),
                    crate::ui::history_search::MAX_VISIBLE_ROWS,
                    state.scroll,
                    row_h,
                );
                self.scrollbars.draw(
                    &mut p,
                    ScrollTarget::HistorySearch,
                    state.rect,
                    metrics,
                    now,
                );
            }
            overlay_drawn = Some((OverlayKind::HistorySearch, from, self.ui_draw.mark()));
        }
        if let Prompt::Stats(state) = &mut self.prompt {
            let from = self.ui_draw.mark();
            let wall = std::time::SystemTime::now();
            let data = StatsData {
                stats: &self.stats,
                ai: self.ai_stats.as_ref(),
                ai_scanning: self.ai_scanning,
                home: self.home_dir.as_deref(),
                now_secs: i64::try_from(unix_secs(wall)).unwrap_or(i64::MAX),
                offset: crate::localtime::local_offset_secs(wall),
            };
            // The terminal's place, between the side panels.
            let stats_area = Rect::new(
                work_insets.left,
                work_insets.top,
                (viewport.w - work_insets.left - work_insets.right).max(0.0),
                (viewport.h - work_insets.top).max(0.0),
            );
            render_stats_panel(
                state,
                &data,
                hovered_widget,
                &self.settings.theme,
                stats_area,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            {
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                let metrics = ScrollMetrics {
                    content: state.body_rect.h + state.max_scroll,
                    view: state.body_rect.h,
                    offset: state.scroll,
                };
                self.scrollbars
                    .draw(&mut p, ScrollTarget::Stats, state.body_rect, metrics, now);
            }
            overlay_drawn = Some((OverlayKind::Stats, from, self.ui_draw.mark()));
        }
        if let Prompt::BranchPicker(picker) = &mut self.prompt {
            crate::ui::scm::branch_picker::render_picker(
                picker,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
        }
        if let Prompt::Palette(palette) = &mut self.prompt {
            let from = self.ui_draw.mark();
            palette::render_palette(
                palette,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            {
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                let row_h = p.s(design::metric_row_h());
                let metrics = row_metrics(
                    palette.filtered.len(),
                    palette::MAX_VISIBLE_ROWS,
                    palette.scroll,
                    row_h,
                );
                self.scrollbars.draw(
                    &mut p,
                    ScrollTarget::Palette,
                    palette.list_rect,
                    metrics,
                    now,
                );
            }
            overlay_drawn = Some((OverlayKind::Palette, from, self.ui_draw.mark()));
        }
        if let Prompt::Welcome(state) = &mut self.prompt {
            let from = self.ui_draw.mark();
            render_welcome(
                state,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::Welcome, from, self.ui_draw.mark()));
        }
        if let Prompt::CloseConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::close_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        // «Sized for iPhone», and the indicator of a window without
        // a title bar.
        if let Some(name) = &remote_name
            && (self.solo.is_some() || phone_sized.is_some())
        {
            self.ui_draw.finish_layer();
            let fallback = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (viewport.h - insets.top - insets.bottom).max(0.0),
            );
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let shown = self.tabs.active().map(|t| t.group);
            let sized = phone_sized
                .and_then(|id| self.tabs.get(id))
                .filter(|t| Some(t.group) == shown);
            if let Some(tab) = sized {
                let area = self
                    .mosaic
                    .panes
                    .iter()
                    .find(|pane| pane.id == tab.id)
                    .map_or(fallback, |pane| pane.content);
                remote_ui::draw_chip(
                    &mut p,
                    &self.ui_state,
                    &mut hits,
                    area,
                    &format!("Sized for {name}"),
                    "Take back",
                    WidgetId::RemoteTakeBack,
                );
            } else if self.solo.is_some() {
                remote_ui::draw_chip(
                    &mut p,
                    &self.ui_state,
                    &mut hits,
                    fallback,
                    name,
                    "Remote",
                    WidgetId::RemoteIndicator,
                );
            }
        }
        if let Prompt::RemoteConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        if let Prompt::KillConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        if let Prompt::ScmConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        if let Prompt::FilesConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        if let Prompt::ApiConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlPassword(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::sql::dialog::draw(&mut p, dialog, &self.ui_state, &mut hits, viewport);
        }
        if let Prompt::SettingsMenu(menu) = &mut self.prompt {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlMenu(menu) = &mut self.prompt {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        let api_dialog = match &mut self.prompt {
            Prompt::ApiDialog(d) => Some(d),
            _ => self.api_dialog_behind.as_mut(),
        };
        if let Some(d) = api_dialog {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::api::environments::draw(
                &mut p,
                &mut d.dialog,
                &self.ui_state,
                &mut hits,
                viewport,
            );
        }
        if let Prompt::ApiMenu(menu) = &mut self.prompt {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::EditorConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, &mut hits, viewport, dialog);
        }
        if let Some(menu) = &mut self.app_menu {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &mut hits,
            );
            overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        self.overlay_motion.frame(
            overlay_drawn,
            &mut self.ui_draw,
            &mut self.ui_state.anims,
            ui_scale,
            now,
        );
        if let Some((zone, hot)) = drop_zone {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let t = *p.tokens();
            let fill = if hot {
                crate::ui::layout::rgba(t.accent_soft, 1.0)
            } else {
                crate::ui::layout::rgba(t.surface, 0.92)
            };
            let line = if hot {
                crate::ui::layout::rgba(t.accent, 1.0)
            } else {
                crate::ui::layout::rgba(t.border, 1.0)
            };
            let radius = p.s(crate::ui::design::radius_lg());
            p.rect(zone, fill, Some(line), radius, viewport);
            let label = p.styled(
                "Drop here to dock",
                crate::ui::design::LABEL_STRONG,
                Some(zone.w),
            );
            let fg = p.fg(1.0);
            p.emit_centered_y(
                &label,
                zone.x + ((zone.w - label.width) * 0.5).floor(),
                zone.y,
                zone.h,
                fg,
                viewport,
            );
        }
        let hover_moved = self.ui_state.set_hits(hits, now);
        crate::ui::render_tooltip(
            &mut self.ui_state,
            &self.settings.theme,
            viewport,
            ui_scale,
            now,
            renderer,
            &mut self.text_cache,
            &mut self.ui_draw,
        );
        if let Some(run) = self.bench.as_ref().and_then(|r| r.files.as_ref()) {
            run.draw_image(&mut self.ui_draw, viewport);
        }
        if let Err(RenderError::OutOfMemory) = renderer.render(&mut self.ui_draw) {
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
