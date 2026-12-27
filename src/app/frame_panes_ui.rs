//! Draws the windows: files, blocks, grids and the mosaic they form.

use super::frame_ui::{Frame, FrameData, OverlaySpan, Panes};
use crate::ui::mosaic;
use crate::ui::state::HitRegion;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::TermMode;

use crate::blocks::render::{
    BlocksRenderContext, format_duration, render_blocks_sticky, render_blocks_surfaces,
};
use crate::blocks::{BlockMetrics, InputMode, abs_line_to_grid_line, detect_banner_lines};
use crate::editor::render::{EditorRenderContext, render_editor};
use crate::event::TabId;
use crate::renderer::{Highlights, ProjectedRow};
use crate::shell::record::{AbsLine, CommandState};
use crate::ui::anim::{self, AnimKey};
use crate::ui::completion_popup::render_completion_popup;
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::motion::OverlayKind;
use crate::ui::scrollbars::{ScrollTarget, row_metrics};
use crate::ui::widgets::{Painter, ScrollMetrics};
use crate::ui::{design, statusbar};

use super::{App, Prompt, mosaic_ui, remote_ui, session_ui};

impl App {
    /// The focused window shows a file, a diff, an image…
    pub(super) fn draw_viewer(
        &mut self,
        f: &Frame,
        data: &FrameData,
        panes: &Panes,
        hits: &mut Vec<HitRegion>,
    ) {
        let Frame {
            now,
            ui_scale,
            cell_metrics,
            viewport,
            insets,
            editor_h_px,
            viewer_font_px,
            editor_font_px,
            editor_line_h,
            viewer_top,
            viewer_badge,
            viewer_diff_layout,
            ..
        } = *f;
        let FrameData {
            viewer_editor,
            viewer_hunk,
            ..
        } = data;
        let Panes { focused_window, .. } = panes;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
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
                    extensions: self.extensions,
                    details_open: self.media_details,
                    area,
                    font_px: viewer_font_px,
                    line_h: cell_metrics.height,
                    top: viewer_top,
                    badge: viewer_badge,
                    editor_name: viewer_editor,
                    diff_layout: viewer_diff_layout,
                    hunk_label: viewer_hunk.clone(),
                    window: *focused_window,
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
                    hits,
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
    }

    /// The focused terminal while a phone sizes it.
    pub(super) fn draw_phone(&mut self, f: &Frame) {
        let Frame {
            ui_scale,
            viewport,
            insets,
            editor_h_px,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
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
    }

    /// The focused terminal as blocks, with its input editor.
    pub(super) fn draw_blocks(
        &mut self,
        f: &Frame,
        hits: &mut Vec<HitRegion>,
        overlay_drawn: &mut Option<OverlaySpan>,
    ) {
        let Frame {
            now,
            ui_scale,
            win_scale,
            cell_metrics,
            viewport,
            insets,
            editor_h_px,
            mode,
            hovered_widget,
            copied_widget,
            ..
        } = *f;
        // The other frames that draw it again are the ones that change it.
        let dragging = self.gutter_drag.is_some();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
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
                let banner = detect_banner_lines(&term, log.first_prompt_line(), lines_to_history);
                (cur_abs, banner)
            };
            let restored = log.restored().cloned();
            tab.blocks.restored_separator = restored.as_ref().map(|r| r.separator);
            let restored_label = restored.as_ref().map(|r| {
                crate::restore::prelude::separator_label(r, crate::localtime::cached_offset_secs())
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
                hits,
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
                                let last =
                                    AbsLine(first.0.saturating_add(entry.visible_line_count - 1));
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
                let snapshot = if projected_rows.is_empty() {
                    None
                } else {
                    self.ui_draw.finish_layer();
                    renderer.repeat_or_snapshot(
                        &mut tab.drawn_rows,
                        dragging && highlights == Highlights::default(),
                        &term,
                        &projected_rows,
                        lines_to_history,
                        &mut self.ui_draw,
                    )
                };
                if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
                    renderer.update_grid(&mut term, &highlights);
                } else {
                    term.reset_damage();
                }
                (highlights, snapshot)
            };
            // Pass 2 (lock-free): shape, rasterize & upload projected rows.
            if let Some(snap) = snapshot {
                let drawn = &mut tab.drawn_rows;
                renderer.emit_rows(snap, &highlights, drawn, dragging, &mut self.ui_draw);
            }
            // Pass 3 (lock-free): sticky header.
            render_blocks_sticky(
                &tab.blocks,
                &blocks_ctx,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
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
                        hits,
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
                hits,
            );
            self.ui_draw.finish_layer();
        }
        self.draw_completion(f, hits, overlay_drawn);
    }

    /// The suggestions of the focused terminal's input editor.
    fn draw_completion(
        &mut self,
        f: &Frame,
        hits: &mut Vec<HitRegion>,
        overlay_drawn: &mut Option<OverlaySpan>,
    ) {
        let Frame {
            now,
            ui_scale,
            viewport,
            insets,
            editor_h_px,
            mode,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let Some(tab) = self.tabs.active() else {
            return;
        };
        // The popup lives only with the editor of its tab.
        if mode != InputMode::Editor || self.completion.as_ref().is_some_and(|p| p.tab != tab.id) {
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
                hits,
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
                self.scrollbars
                    .draw(&mut p, ScrollTarget::Completion, popup.rect, metrics, now);
            }
            *overlay_drawn = Some((OverlayKind::Completion, from, self.ui_draw.mark()));
        }
    }

    /// The focused terminal as a plain grid.
    pub(super) fn draw_grid(&mut self, f: &Frame, hits: &mut Vec<HitRegion>) {
        let Frame {
            now,
            ui_scale,
            viewport,
            insets,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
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
            restored_before: restored_line.filter(|_| !term.mode().contains(TermMode::ALT_SCREEN)),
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
        let slide =
            self.settings.config.ui.smooth_cursor && !term.mode().contains(TermMode::ALT_SCREEN);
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
                hits,
                area,
                &self.nav_tooltips.scroll_bottom,
            );
        }
    }

    /// What the window `id` shows when the native pipeline does not draw it.
    fn draw_pane_content(
        &mut self,
        f: &Frame,
        data: &FrameData,
        panes: &Panes,
        id: TabId,
        content: Rect,
        hits: &mut Vec<HitRegion>,
    ) {
        let Frame {
            ui_scale,
            cell_metrics,
            viewer_font_px,
            editor_font_px,
            editor_line_h,
            viewer_diff_layout,
            phone_sized,
            ..
        } = *f;
        let FrameData { viewer_editor, .. } = data;
        let Panes { pane_windows, .. } = panes;
        // The other frames that draw it again are the ones that change it.
        let dragging = self.gutter_drag.is_some();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let line_h = cell_metrics.height;
        let padding = renderer.padding();
        let blocks_mode = self.tabs.get(id).is_some_and(|t| {
            t.view.is_terminal()
                && matches!(t.input_mode, InputMode::Editor | InputMode::DirectCommand)
        });
        if phone_sized == Some(id)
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
            renderer.emit_projected_snapshot(&snap, &Highlights::default(), &mut self.ui_draw);
        } else if blocks_mode && let Some(tab) = self.tabs.get_mut(id) {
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
                let cur_abs =
                    AbsLine(lines_to_history + term.grid().cursor.point.line.0.max(0) as u64);
                let banner = detect_banner_lines(&term, log.first_prompt_line(), lines_to_history);
                (cur_abs, banner)
            };
            let restored = log.restored().cloned();
            tab.blocks.restored_separator = restored.as_ref().map(|r| r.separator);
            let restored_label = restored.as_ref().map(|r| {
                crate::restore::prelude::separator_label(r, crate::localtime::cached_offset_secs())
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
                hits,
            );
            if !projected_rows.is_empty() {
                self.ui_draw.finish_layer();
                let (drawn, out) = (&mut tab.drawn_rows, &mut self.ui_draw);
                let snapshot = renderer.repeat_or_snapshot(
                    drawn,
                    dragging && highlights == Highlights::default(),
                    &tab.session.term().lock(),
                    &projected_rows,
                    lines_to_history,
                    out,
                );
                if let Some(snap) = snapshot {
                    renderer.emit_rows(snap, &highlights, drawn, dragging, out);
                }
            }
            render_blocks_sticky(
                &tab.blocks,
                &blocks_ctx,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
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
                    last_status,
                };
                render_editor(
                    &mut tab.editor,
                    &ed_ctx,
                    None,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    hits,
                );
                self.ui_draw.finish_layer();
            }
        } else if let Some(tab) = self.tabs.get_mut(id) {
            if tab.view.is_terminal() {
                let term = tab.session.term().lock();
                let lth = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .lines_to_history();
                let display = term.grid().display_offset().min(term.grid().history_size()) as i64;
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
                let (drawn, out) = (&mut tab.drawn_rows, &mut self.ui_draw);
                let snapshot = renderer.repeat_or_snapshot(drawn, dragging, &term, &rows, lth, out);
                drop(term);
                if let Some(snap) = snapshot {
                    renderer.emit_rows(snap, &Highlights::default(), drawn, dragging, out);
                }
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
                    extensions: self.extensions,
                    details_open: self.media_details,
                    area: content,
                    font_px: viewer_font_px,
                    line_h,
                    top,
                    badge: None,
                    editor_name: viewer_editor,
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
                    hits,
                );
            }
        }
    }

    /// A window of the mosaic: its content, its frame and its header.
    fn draw_pane_window(
        &mut self,
        f: &Frame,
        data: &FrameData,
        panes: &Panes,
        pane: &mosaic::PaneRect,
        border: f32,
        hits: &mut Vec<HitRegion>,
    ) {
        let Frame {
            now,
            ui_scale,
            viewport,
            pane_drag,
            drag_active,
            ..
        } = *f;
        let Panes {
            pane_ids,
            pane_detach,
            pane_titles,
            ..
        } = panes;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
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
        if !native {
            self.draw_pane_content(f, data, panes, id, content, hits);
        }
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        if self.solo.is_some() {
            // Its title bar names it and the window is its frame.
            return;
        }
        let title = pane_titles
            .iter()
            .find(|(t, _)| *t == id)
            .map_or("", |(_, s)| s.as_str());
        let item = mosaic::PaneItem {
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
        mosaic::render_frame(&mut p, &self.ui_state, hits, &item, frame, viewport);
        if let Some(drag) = pane_drag.filter(|d| d.id == id) {
            let to = self.ui_draw.mark();
            let dx = drag.pos[0] - drag.grab[0] - frame.x;
            let dy = drag.pos[1] - drag.grab[1] - frame.y;
            self.ui_draw
                .lift(from, to, crate::ui::sidebar::DRAG_ALPHA, dx, dy);
        }
    }

    /// The windows of the group, and the gutters between them.
    pub(super) fn draw_mosaic(
        &mut self,
        f: &Frame,
        data: &FrameData,
        panes: &Panes,
        hits: &mut Vec<HitRegion>,
    ) {
        let Frame {
            ui_scale,
            work_insets,
            pane_drag,
            ..
        } = *f;
        let Panes {
            pane_ids,
            pane_group,
            pane_members,
            pane_active,
            pane_headers,
            ..
        } = panes;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        // The mosaic (v0.17.0): each window's card, the content of
        // the windows the native pipeline does not draw (all of them
        // while one is dragged), the gutters, and the dragged window
        // over the rest, faded under the pointer.
        // Under the settings, Stats or Extensions nothing of the mosaic
        // takes the pointer: no gutter hover, no window headers.
        let overlay_over_mosaic = self.settings_ui.is_some()
            || matches!(self.prompt, Prompt::Stats(_))
            || self.prompt.extensions_panel().is_some();
        let hits_before_mosaic = hits.len();
        {
            let [w, h] = renderer.surface_size();
            let eff = ui_scale;
            let area = Self::mosaic_area(work_insets, w, h, eff, self.solo.is_some());
            let gap = Self::pane_gap(eff, self.solo.is_some());
            let border = Self::pane_border(eff, self.solo.is_some());
            let windows = mosaic::GroupWindows {
                id: *pane_group,
                members: pane_members,
                active: *pane_active,
                min: Self::split_min(eff),
            };
            let targets = mosaic::layout(
                &mut self.mosaic,
                &windows,
                area,
                pane_ids,
                gap,
                pane_headers,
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
            let dragged = pane_drag.map(|d| d.id);
            let mut order: Vec<&mosaic::PaneRect> =
                targets.iter().filter(|p| Some(p.id) != dragged).collect();
            order.extend(targets.iter().filter(|p| Some(p.id) == dragged));
            for pane in order {
                self.draw_pane_window(f, data, panes, pane, border, hits);
            }
            let Some(renderer) = &mut self.renderer else {
                return;
            };
            let p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            mosaic::push_gutters(&p, hits, &self.mosaic);
            self.ui_draw.finish_layer();
        }
        if overlay_over_mosaic {
            hits.truncate(hits_before_mosaic);
        }
    }
}
