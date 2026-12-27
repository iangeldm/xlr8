//! What a shortcut does: `perform`, with the selection, paste, zoom and scroll
//! it needs.

use std::time::Instant;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::TermMode;
use winit::event_loop::ActiveEventLoop;

use crate::bindings::Action;
use crate::blocks::InputMode;
use crate::clipboard::{ClipboardKind, PASTE_THREAD_BYTES, PasteTarget, line_count, paste_bytes};
use crate::history::stats::Stats;
use crate::history::store::StoreEvent;
use crate::key_select::{KeySelection, SelectStep};
use crate::renderer::{BarStyle, OverlayBar};
use crate::search::SearchState;
use crate::ui::anim::AnimKey;
use crate::ui::palette::PaletteMode;
use crate::ui::settings::fields::SettingsPage;
use crate::ui::sidebar::SidebarSection;
use crate::ui::state::WidgetId;
use crate::ui::stats::StatsPanelState;
use crate::ui::surface::Surface;
use crate::ui::toast::ToastKind;

use super::{App, Prompt, search_bar};

/// What has the keyboard when a shortcut arrives.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ShortcutFocus {
    /// There is an active tab.
    pub(super) tab: bool,
    /// The input editor has the keyboard.
    pub(super) editor: bool,
    /// The active tab shows its blocks.
    pub(super) blocks: bool,
    /// The program uses the alternate screen (less, vim).
    pub(super) alt_screen: bool,
    /// An endpoint window of the API client.
    pub(super) endpoint: bool,
}

/// Whether xlr8 takes `action`; if not, its key goes to the program.
/// `CopyOrInterrupt` also needs a selection: [`App::perform`] decides.
pub(super) fn takes_shortcut(action: Action, focus: &ShortcutFocus) -> bool {
    match action {
        // The alternate screen has no scrollback.
        Action::ScrollPageUp
        | Action::ScrollPageDown
        | Action::ScrollTop
        | Action::ScrollBottom => focus.blocks || !focus.alt_screen,
        // Only an endpoint window sends.
        Action::ApiSend => focus.endpoint,
        Action::SqlRun | Action::SqlRunAll | Action::ToggleSqlPanel => cfg!(feature = "sql"),
        // Only at the input editor: elsewhere Ctrl+L belongs to the shell.
        Action::ClearScreen => focus.editor,
        Action::ClearBlocks => focus.tab,
        Action::PrevBlock | Action::NextBlock => focus.blocks,
        // Only the input editor has a history search; elsewhere (classic
        // mode, TUIs, a running command) `Ctrl+R` goes to the program.
        Action::HistorySearch => focus.editor,
        _ => true,
    }
}

/// Lines a scroll shortcut moves, up positive.
pub(super) fn scroll_lines(action: Action, rows: i32, history: i32) -> i32 {
    match action {
        Action::ScrollPageUp => rows,
        Action::ScrollPageDown => -rows,
        Action::ScrollTop => history,
        _ => -history,
    }
}

impl App {
    /// Scrolls the viewport; if it moved, redraws (the scrollbar shows on
    /// its own when the offset changes).
    pub(super) fn scroll_viewport(&mut self, scroll: Scroll) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let key = AnimKey::SmoothScroll(tab.id.0);
        let moved = tab.session.scroll(scroll);
        // A direct scroll ends a smooth one where it is.
        self.ui_state.anims.remove(key);
        if moved {
            self.schedule_redraw_of(Surface::Pane);
        }
    }

    /// Zooms the terminal font by `delta` points for this session (not
    /// saved; `Ctrl+0` resets it).
    pub(super) fn zoom(&mut self, delta: f32) {
        let base = self.settings.config.font.size;
        let (min, max) = crate::config::FONT_SIZE_RANGE;
        let zoom = (self.font_zoom + delta).clamp(min - base, max - base);
        if (zoom - self.font_zoom).abs() < f32::EPSILON {
            return;
        }
        self.font_zoom = zoom;
        self.renderers_changed();
        let params = self.font_params();
        let padding = self.settings.config.padding;
        let resized = self
            .renderer
            .as_mut()
            .is_some_and(|r| r.set_font(&params, padding));
        self.text_cache.clear();
        if resized && let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
            self.resize_session(size);
        }
        self.schedule_redraw();
    }

    /// Smooth scroll key of the active tab (grid or blocks).
    pub(super) fn smooth_key(&self) -> Option<AnimKey> {
        self.tabs.active().map(|t| AnimKey::SmoothScroll(t.id.0))
    }

    /// Smoothly scrolls the grid by `lines` (positive: into the history),
    /// retargeting a scroll in progress (SPEC 12, `ui.smooth_scroll`).
    pub(super) fn smooth_grid_scroll(&mut self, lines: i32) {
        let (Some(key), Some(tab)) = (self.smooth_key(), self.tabs.active_mut()) else {
            return;
        };
        let (anims, seen) = (&mut self.ui_state.anims, &mut tab.scroll_seen);
        tab.session.with_grid(|term, lth| {
            crate::smooth::start_grid(term, anims, key, lines, lth, seen, Instant::now());
        });
        self.schedule_redraw_of(Surface::Pane);
    }

    /// Smoothly moves the blocks view from `from` to `to` pixels.
    pub(super) fn smooth_blocks_scroll(&mut self, from: f32, to: f32) {
        let Some(key) = self.smooth_key() else {
            return;
        };
        if let Some(tab) = self.tabs.active_mut() {
            let anims = &mut self.ui_state.anims;
            crate::smooth::slide_blocks(&mut tab.blocks, anims, key, from, to, Instant::now());
        }
        self.schedule_redraw_of(Surface::Pane);
    }

    /// Runs `op` on the active tab's blocks view; with smooth scrolling the
    /// view slides from where it was to where `op` left it.
    pub(super) fn scroll_blocks_with(
        &mut self,
        op: impl FnOnce(&mut crate::blocks::BlockViewport, f32),
    ) {
        let vh = self.block_viewport_rect().h;
        let smooth = self.settings.config.ui.smooth_scroll;
        let Some(key) = self.smooth_key() else {
            return;
        };
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let from = tab.blocks.scroll_y;
        op(&mut tab.blocks, vh);
        let to = tab.blocks.scroll_y;
        if smooth && (to - from).abs() >= 0.5 {
            self.smooth_blocks_scroll(from, to);
        } else {
            self.ui_state.anims.remove(key);
            self.schedule_redraw();
        }
    }

    /// The selected text, if anything is selected.
    pub(super) fn selection_text(&self) -> Option<String> {
        let session = self.active_session()?;
        let term = session.term().lock();
        term.selection_to_string().filter(|text| !text.is_empty())
    }

    /// Copies the selected text to the clipboard; `clear` also removes the
    /// selection. Returns whether there was a selection to copy.
    pub(super) fn copy_selection(&mut self, clear: bool) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        let mut term = session.term().lock();
        let Some(text) = term.selection_to_string().filter(|text| !text.is_empty()) else {
            return false;
        };
        if clear {
            term.selection = None;
        }
        drop(term);
        self.clipboard.store(ClipboardKind::Clipboard, text);
        if clear {
            self.schedule_redraw();
        }
        true
    }

    /// A `select_*` shortcut. The input editor has its own selection, and an
    /// open file takes no key of the terminal.
    pub(super) fn extend_selection(&mut self, how: SelectStep) -> bool {
        if self.viewer_active() || self.keyboard_to_app() {
            return true;
        }
        if self.active_input_mode() == InputMode::Editor {
            return false;
        }
        let blocks = self.blocks_view_active();
        let Some(tab) = self.tabs.active() else {
            return true;
        };
        let mut term = tab.session.term().lock();
        let selected = KeySelection::extend(self.key_selection, tab.id, &mut term, how);
        let scroll = selected.scroll_to_show(&term);
        drop(term);
        self.key_selection = Some(selected);
        if scroll != 0 && !blocks {
            self.scroll_viewport(Scroll::Delta(scroll));
        }
        self.schedule_redraw();
        true
    }

    /// Pastes `text`, first asking in the overlay row when it has several
    /// lines and the app has no bracketed paste (each line would run).
    pub(super) fn request_paste(&mut self, text: String) {
        let Some(session) = self.active_session() else {
            return;
        };
        let bracketed = session.mode().contains(TermMode::BRACKETED_PASTE);
        let lines = line_count(&text);
        if self.settings.config.behavior.paste_warn_multiline && !bracketed && lines > 1 {
            self.prompt = Prompt::PasteConfirm(text);
            self.show_bar(Some(OverlayBar {
                text: format!("Paste {lines} lines? Enter: paste · Esc: cancel"),
                style: BarStyle::Normal,
            }));
            return;
        }
        self.paste(&text);
    }

    /// Writes pasted text to the PTY (bracketed if the app asked for it),
    /// returns to the bottom and clears the selection.
    pub(super) fn paste(&mut self, text: &str) {
        let Some(session) = self.active_session() else {
            return;
        };
        let bracketed = session.mode().contains(TermMode::BRACKETED_PASTE);
        let bytes = paste_bytes(text, bracketed);
        if bytes.len() > PASTE_THREAD_BYTES {
            session.write_in_background(bytes);
        } else {
            session.write(&bytes);
        }
        if session.term().lock().selection.take().is_some() {
            self.schedule_redraw();
        }
        self.scroll_viewport(Scroll::Bottom);
    }

    /// What has the keyboard, for [`takes_shortcut`].
    pub(super) fn shortcut_focus(&self) -> ShortcutFocus {
        ShortcutFocus {
            tab: self.tabs.active().is_some(),
            editor: self.active_input_mode() == InputMode::Editor,
            blocks: self.blocks_view_active(),
            alt_screen: self
                .active_session()
                .is_some_and(|s| s.mode().contains(TermMode::ALT_SCREEN)),
            endpoint: self.api_active().is_some(),
        }
    }

    /// Runs a shortcut. Returns `false` when the key should go to the PTY
    /// after all.
    pub(super) fn perform(&mut self, action: Action, event_loop: &ActiveEventLoop) -> bool {
        if !action.enabled(self.extensions) || !takes_shortcut(action, &self.shortcut_focus()) {
            return false;
        }
        match action {
            // Ctrl+C copies and clears a selection; without one it is ^C (or clears editor).
            Action::CopyOrInterrupt => self.copy_or_interrupt(),
            Action::Copy => {
                if self.active_input_mode() == InputMode::Editor
                    && let Some(text) = self.tabs.active().and_then(|t| t.editor.copy())
                {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    return true;
                }
                self.copy_selection(false);
                true
            }
            Action::ScrollPageUp
            | Action::ScrollPageDown
            | Action::ScrollTop
            | Action::ScrollBottom => self.perform_scroll(action),
            Action::Paste => {
                let target = if self.active_input_mode() == InputMode::Editor {
                    PasteTarget::InputEditor
                } else {
                    PasteTarget::Pty
                };
                self.clipboard.load(ClipboardKind::Clipboard, target);
                true
            }
            Action::PasteOrLiteral => {
                let target = if self.active_input_mode() == InputMode::Editor {
                    PasteTarget::InputEditor
                } else {
                    PasteTarget::PtyOrLiteral
                };
                self.clipboard.load(ClipboardKind::Clipboard, target);
                true
            }
            Action::SelectWordLeft
            | Action::SelectWordRight
            | Action::SelectRowUp
            | Action::SelectRowDown
            | Action::SelectRowStart
            | Action::SelectRowEnd
            | Action::SelectScreenTop
            | Action::SelectScreenBottom => action
                .extends()
                .is_none_or(|how| self.extend_selection(how)),
            Action::OpenSearch => {
                let Some(tab) = self.tabs.active_mut() else {
                    return true;
                };
                tab.search = SearchState::default();
                let bar = search_bar(&tab.search);
                self.prompt = Prompt::Search;
                self.show_bar(Some(bar));
                true
            }
            Action::NewTab => {
                let profile = self.profile_for_new_tab();
                self.spawn_tab(profile);
                true
            }
            Action::CloseTab => {
                // The app focused: the last opened window; else the focused.
                let target = if self.mosaic.app_focus {
                    self.last_opened_pane()
                } else {
                    self.tabs.active_id()
                };
                if let Some(id) = target {
                    self.request_close_tab(id, event_loop);
                }
                true
            }
            Action::ReopenClosedTab => {
                self.reopen_closed_tab();
                true
            }
            Action::NewGroup => {
                self.open_new_group();
                true
            }
            Action::ToggleMaximizePane => {
                if self.solo.is_none()
                    && let Some(id) = self.tabs.active_id()
                {
                    self.toggle_maximize(id);
                }
                true
            }
            Action::TogglePanel => {
                self.toggle_tools_panel();
                true
            }
            Action::NextTab => {
                if self.tabs.next_tab() {
                    self.on_active_tab_changed();
                }
                true
            }
            Action::PrevTab => {
                if self.tabs.prev_tab() {
                    self.on_active_tab_changed();
                }
                true
            }
            Action::SelectTab1
            | Action::SelectTab2
            | Action::SelectTab3
            | Action::SelectTab4
            | Action::SelectTab5
            | Action::SelectTab6
            | Action::SelectTab7
            | Action::SelectTab8
            | Action::SelectTab9 => {
                if let Some(slot) = action.select_tab_index()
                    && self.tabs.select_shortcut_slot(slot)
                {
                    self.on_active_tab_changed();
                }
                true
            }
            Action::OpenSettings => {
                self.open_settings(SettingsPage::Appearance);
                true
            }
            Action::FindInProject => {
                self.find_in_project();
                true
            }
            Action::SplitRight => {
                self.split_window(crate::ui::split::SplitAxis::Horizontal);
                true
            }
            Action::SplitDown => {
                self.split_window(crate::ui::split::SplitAxis::Vertical);
                true
            }
            Action::ResetLayout => {
                self.reset_layout();
                true
            }
            Action::ToggleFiles => {
                self.toggle_files();
                true
            }
            Action::OpenChanges => {
                self.open_changes();
                true
            }
            Action::GitCommit
            | Action::GitCheckout
            | Action::GitSync
            | Action::GitFetch
            | Action::GitGenerateMessage
            | Action::GitOutput => {
                self.git_action(action);
                true
            }
            Action::EditorSave
            | Action::EditorSaveAll
            | Action::EditorCloseTab
            | Action::EditorFindReplace
            | Action::EditorToggleComment
            | Action::EditorFold
            | Action::EditorUnfold
            | Action::EditorWordWrap
            | Action::EditorFoldAll
            | Action::EditorUnfoldAll
            | Action::ViewerZoomFit
            | Action::ViewerZoomActual
            | Action::ViewerTogglePreview
            | Action::ViewerToggleDetails
            | Action::EditorNextProblem
            | Action::EditorPrevProblem
            | Action::EditorToggleProblems
            | Action::EditorRunLinter
            | Action::EditorFormat
            | Action::EditorEditColor
            | Action::EditorTriggerCompletion
            | Action::FilesNewFile
            | Action::FilesNewFolder => self.perform_in_editor(action),
            Action::ClearSavedSession => {
                self.clear_saved_session();
                true
            }
            Action::RemoteStop => {
                if self.settings.config.remote.enabled {
                    self.set_remote_enabled(false);
                }
                true
            }
            Action::OpenInEditor => {
                match self.viewer_editor_request() {
                    Some(request) => self.open_in_editor(request),
                    None => self.open_cwd_in_editor(),
                }
                true
            }
            Action::ApiSend => {
                if let Some(tab) = self.api_active() {
                    self.api_send(tab);
                }
                true
            }
            Action::SqlRun | Action::SqlRunAll | Action::ToggleSqlPanel => {
                #[cfg(feature = "sql")]
                self.sql_perform(action);
                true
            }
            Action::ToggleApiPanel => {
                if self.tools_visible() && self.tools_tab == crate::ui::sidebar::ToolsTab::Api {
                    self.close_panel(SidebarSection::Files);
                } else {
                    self.api_open_panel();
                }
                true
            }
            Action::OpenBrowser => {
                self.toggle_browser_panel();
                true
            }
            Action::RenameTab => {
                if let Some(id) = self.tabs.active_id() {
                    self.start_rename_tab(id);
                }
                true
            }
            Action::ToggleSidebar => {
                self.toggle_sidebar();
                true
            }
            Action::ZoomIn => {
                self.zoom(1.0);
                true
            }
            Action::ZoomOut => {
                self.zoom(-1.0);
                true
            }
            Action::ZoomReset => {
                self.zoom(-self.font_zoom);
                true
            }
            Action::ClearScreen | Action::ClearBlocks => self.perform_in_blocks(action),
            Action::NewTabWithProfile => {
                let anchor = self.ui_state.rect_of(WidgetId::NewTabMenu);
                self.open_profile_menu(anchor);
                true
            }
            Action::AppMenu => {
                self.toggle_app_menu();
                true
            }
            Action::OpenPalette => {
                self.open_palette(PaletteMode::Actions);
                true
            }
            Action::ToggleProjectPanel => {
                self.toggle_tools(crate::ui::sidebar::ToolsTab::Project);
                true
            }
            Action::QuickOpen => {
                self.open_palette(PaletteMode::Files);
                true
            }
            Action::PrevBlock => {
                self.scroll_blocks_with(|blocks, vh| {
                    blocks.select_prev(vh);
                });
                true
            }
            Action::NextBlock => {
                self.scroll_blocks_with(|blocks, vh| {
                    blocks.select_next(vh);
                });
                true
            }
            Action::HistorySearch => {
                self.open_history_search();
                true
            }
            Action::OpenExtensions => {
                self.toggle_extensions_view();
                true
            }
            Action::OpenStats
            | Action::PauseHistory
            | Action::ClearHistory
            | Action::ResetStats => self.perform_in_history(action),
        }
    }

    /// The shortcuts of the history and the statistics.
    fn perform_in_history(&mut self, action: Action) -> bool {
        match action {
            Action::OpenStats => {
                // Both take the terminals' place: one at a time.
                if !self.close_settings() {
                    return true;
                }
                self.completion = None;
                self.start_ai_scan();
                self.prompt = Prompt::Stats(StatsPanelState::default());
                self.schedule_redraw();
                true
            }
            Action::PauseHistory => {
                let paused = !self.suggest.history().is_paused();
                if paused {
                    // Time used until now still counts.
                    self.flush_active_time();
                }
                self.suggest.history_mut().set_paused(paused);
                self.active_timer.discard();
                let text = if paused {
                    "History paused until you resume it or restart xlr8"
                } else {
                    "History resumed"
                };
                self.push_toast(ToastKind::Info, text.to_owned());
                true
            }
            Action::ClearHistory => {
                let removed = self.suggest.history().len();
                self.suggest.history_mut().clear();
                if let Some(store) = &self.history_store {
                    store.send(StoreEvent::ClearHistory);
                }
                for tab in self.tabs.tabs_mut() {
                    tab.history_nav.clear();
                }
                self.reset_history_search();
                self.push_toast(
                    ToastKind::Info,
                    format!("History cleared ({removed} entries)"),
                );
                true
            }
            Action::ResetStats => {
                self.stats = Stats::default();
                if let Some(store) = &self.history_store {
                    store.send(StoreEvent::ResetStats);
                }
                self.push_toast(ToastKind::Info, "Statistics reset".to_owned());
                true
            }
            _ => false,
        }
    }

    /// The shortcuts that clear the blocks.
    fn perform_in_blocks(&mut self, action: Action) -> bool {
        match action {
            Action::ClearScreen => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.blocks.clear_view();
                    self.schedule_redraw();
                }
                true
            }
            Action::ClearBlocks => {
                let Some(tab) = self.tabs.active_mut() else {
                    return true;
                };
                let last = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .records()
                    .back()
                    .map_or(0, |r| r.id);
                tab.blocks.clear_all(last);
                self.schedule_redraw();
                true
            }
            _ => false,
        }
    }

    /// The shortcuts of the code editor, the viewer and Files.
    fn perform_in_editor(&mut self, action: Action) -> bool {
        match action {
            Action::EditorSave => {
                self.editor_save_active();
                true
            }
            Action::EditorSaveAll => {
                self.editor_save_all();
                true
            }
            Action::EditorCloseTab => {
                self.editor_close_active_tab();
                true
            }
            Action::EditorFindReplace => {
                self.open_viewer_replace();
                true
            }
            Action::EditorToggleComment => {
                self.editor_toggle_comment();
                true
            }
            Action::EditorFold => {
                self.editor_fold();
                true
            }
            Action::EditorUnfold => {
                self.editor_unfold();
                true
            }
            Action::EditorWordWrap => {
                self.editor_toggle_word_wrap();
                true
            }
            Action::EditorFoldAll => {
                self.editor_fold_all();
                true
            }
            Action::EditorUnfoldAll => {
                self.editor_unfold_all();
                true
            }
            // With an image focused its own keys handle them; from the
            // palette they do the same.
            Action::ViewerZoomFit => self.media_zoom(crate::ui::viewer::media::Zoom::Fit),
            Action::ViewerZoomActual => {
                self.media_zoom(crate::ui::viewer::media::Zoom::Factor(1.0))
            }
            Action::ViewerTogglePreview => {
                self.env_toggle_values()
                    || self.media_toggle_source()
                    || self.markdown_toggle_preview()
                    || self.html_toggle_preview()
            }
            Action::ViewerToggleDetails => self.media_toggle_details(),
            Action::EditorNextProblem => {
                self.editor_jump_problem(true);
                true
            }
            Action::EditorPrevProblem => {
                self.editor_jump_problem(false);
                true
            }
            Action::EditorToggleProblems => {
                self.editor_toggle_problems();
                true
            }
            Action::EditorRunLinter => {
                self.editor_run_linter();
                true
            }
            Action::EditorFormat => {
                self.editor_format_active();
                true
            }
            Action::EditorEditColor => {
                self.editor_edit_color();
                true
            }
            Action::EditorTriggerCompletion => {
                self.editor_refresh_completion(false);
                true
            }
            Action::FilesNewFile => {
                self.files_palette_new_entry(false);
                true
            }
            Action::FilesNewFolder => {
                self.files_palette_new_entry(true);
                true
            }
            _ => false,
        }
    }

    /// `Ctrl+C`: copies and clears a selection; without one it clears the input
    /// editor, or goes to the program as `^C`.
    fn copy_or_interrupt(&mut self) -> bool {
        if self.active_input_mode() == InputMode::Editor {
            if let Some(text) = self.tabs.active().and_then(|t| t.editor.copy()) {
                self.clipboard.store(ClipboardKind::Clipboard, text);
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.clear_selection();
                }
                self.schedule_redraw();
                return true;
            }
            if self.copy_selection(true) {
                return true;
            }
            if let Some(tab) = self.tabs.active_mut()
                && !tab.editor.is_empty()
            {
                tab.editor.clear();
                self.schedule_redraw();
                return true;
            }
        }
        self.copy_selection(true)
    }

    /// The scroll shortcuts.
    fn perform_scroll(&mut self, action: Action) -> bool {
        if self.blocks_view_active() {
            self.scroll_blocks_with(|blocks, vh| match action {
                Action::ScrollPageUp => blocks.scroll_by(-vh * 0.85, vh),
                Action::ScrollPageDown => blocks.scroll_by(vh * 0.85, vh),
                Action::ScrollTop => blocks.scroll_to_top(),
                _ => blocks.scroll_to_bottom(vh),
            });
            return true;
        }
        let Some(session) = self.active_session() else {
            return true;
        };
        if self.settings.config.ui.smooth_scroll {
            let (rows, history) = {
                let term = session.term().lock();
                (
                    term.screen_lines() as i32,
                    i32::try_from(term.grid().history_size()).unwrap_or(i32::MAX),
                )
            };
            self.smooth_grid_scroll(scroll_lines(action, rows, history));
            return true;
        }
        let scroll = match action {
            Action::ScrollPageUp => Scroll::PageUp,
            Action::ScrollPageDown => Scroll::PageDown,
            Action::ScrollTop => Scroll::Top,
            _ => Scroll::Bottom,
        };
        self.scroll_viewport(scroll);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_goes_to_the_program_when_xlr8_has_no_use_for_it() {
        let shell = ShortcutFocus {
            tab: true,
            ..ShortcutFocus::default()
        };
        let vim = ShortcutFocus {
            alt_screen: true,
            ..shell
        };
        let editor = ShortcutFocus {
            editor: true,
            blocks: true,
            ..shell
        };
        for scroll in [
            Action::ScrollPageUp,
            Action::ScrollPageDown,
            Action::ScrollTop,
            Action::ScrollBottom,
        ] {
            assert!(takes_shortcut(scroll, &shell));
            assert!(takes_shortcut(scroll, &editor));
            assert!(!takes_shortcut(scroll, &vim), "{scroll:?}");
        }
        for action in [
            Action::ClearScreen,
            Action::PrevBlock,
            Action::NextBlock,
            Action::HistorySearch,
        ] {
            assert!(takes_shortcut(action, &editor));
            assert!(!takes_shortcut(action, &shell), "{action:?}");
        }
        assert!(takes_shortcut(Action::ClearBlocks, &shell));
        assert!(!takes_shortcut(
            Action::ClearBlocks,
            &ShortcutFocus::default()
        ));
        assert!(!takes_shortcut(Action::ApiSend, &editor));
        assert!(takes_shortcut(
            Action::ApiSend,
            &ShortcutFocus {
                endpoint: true,
                ..shell
            }
        ));
        assert_eq!(
            takes_shortcut(Action::SqlRun, &shell),
            cfg!(feature = "sql")
        );
        for action in [Action::Copy, Action::Paste, Action::NewTab, Action::ZoomIn] {
            assert!(takes_shortcut(action, &vim));
        }
    }

    #[test]
    fn scroll_shortcuts_move_a_page_or_all_the_history() {
        assert_eq!(scroll_lines(Action::ScrollPageUp, 24, 900), 24);
        assert_eq!(scroll_lines(Action::ScrollPageDown, 24, 900), -24);
        assert_eq!(scroll_lines(Action::ScrollTop, 24, 900), 900);
        assert_eq!(scroll_lines(Action::ScrollBottom, 24, 900), -900);
    }
}
