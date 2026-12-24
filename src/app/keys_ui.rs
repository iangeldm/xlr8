//! The keyboard: who gets a key first, the input editor and the fields of
//! the window.

use std::time::Instant;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::TermMode;
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use crate::bindings::Action;
use crate::blocks::{BlockMetrics, InputMode};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::editor::{
    CompletionItem, CompletionProvider, EditorSnapshot, QuoteOptions, format_for_pty,
    guard_after_resize, session_history, should_submit,
};
use crate::event::TabId;
use crate::history::unix_secs;
use crate::input::reach::Reach;
use crate::input::{Mods, is_modifier_key, key_to_bytes};
use crate::renderer::{BarStyle, OverlayBar};
use crate::search::{SearchState, scroll_delta};
use crate::shell::record::AbsLine;
use crate::suggest::context::analyze as analyze_token;
use crate::suggest::providers::common_insertion;
use crate::suggest::{ghost_next_word, navigation_history};
use crate::tabs::Tab;
use crate::ui::completion_popup::CompletionPopup;
use crate::ui::history_search::HistorySearchState;
use crate::ui::sidebar::SidebarSection;
use crate::ui::statusbar;

use super::{App, PENDING_TAB_TIMEOUT, PendingTab, Prompt, ssh_ui};

/// A handler of a key; `true` takes it.
pub(super) type KeyStage = fn(&mut App, &KeyEvent, &ActiveEventLoop) -> bool;

/// Who gets a key first. The order is behavior: a test fixes it.
pub(super) const KEY_ORDER: &[(&str, KeyStage)] = &[
    ("closing", App::key_closing),
    ("question", App::key_question),
    ("files_drag", App::key_files_drag),
    ("app_menu", App::key_app_menu),
    ("panels", App::key_panels),
    ("settings", App::key_settings),
    ("prompt", App::key_prompt),
    ("tools_window", App::key_tools_window),
    ("quick_open", App::key_quick_open),
    ("focused", App::key_focused),
];

/// Whether `command` runs a program that uses `Ctrl+B` itself.
pub(super) fn uses_ctrl_b(command: &str) -> bool {
    const PROGRAMS: [&str; 8] = ["tmux", "byobu", "vim", "nvim", "vi", "less", "man", "more"];
    command
        .split_whitespace()
        // `FOO=1 sudo vim x`: the program after assignments and `sudo`.
        .find(|word| !word.contains('=') && *word != "sudo")
        .and_then(|word| word.rsplit(['/', '\\']).next())
        .map(|name| name.trim_end_matches(".exe"))
        .is_some_and(|name| PROGRAMS.contains(&name))
}

/// What a key in the search bar asks for.
#[derive(Debug, Clone, Copy)]
pub(super) enum SearchStep {
    /// The query or its options changed: search again from the bottom.
    Query,
    Older,
    Newer,
}

/// The search bar: `Find: <query>  [Aa] [.*]`. An option in brackets is
/// on; off, it shows without them. A bad regex turns the bar red; a query
/// without matches says so.
pub(super) fn search_bar(state: &SearchState) -> OverlayBar {
    let option = |on: bool, label: &str| {
        if on {
            format!("[{label}]")
        } else {
            format!(" {label} ")
        }
    };
    let mut text = format!(
        "Find: {}  {} {}",
        state.query,
        option(state.case_sensitive, "Aa"),
        option(state.regex, ".*")
    );
    if !state.error && !state.query.is_empty() && state.current.is_none() {
        text.push_str("  No matches");
    }
    OverlayBar {
        text,
        style: if state.error {
            BarStyle::Error
        } else {
            BarStyle::Normal
        },
    }
}

impl App {
    /// Keyboard input: shortcuts first, then routed to the built-in input
    /// editor in [`InputMode::Editor`] or directly to the PTY otherwise.
    pub(super) fn handle_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        Self::run_stages(KEY_ORDER, |stage| stage(self, event, event_loop));
    }

    /// Closing (SPEC 14): nothing goes to the shells any more.
    pub(super) fn key_closing(&mut self, _: &KeyEvent, _: &ActiveEventLoop) -> bool {
        !self.shutdown.is_running()
    }

    /// A question on screen takes every key.
    pub(super) fn key_question(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if matches!(self.prompt, Prompt::CloseConfirm(_)) {
            self.close_dialog_key(event, event_loop);
            return true;
        }
        if matches!(self.prompt, Prompt::ScmConfirm(_)) {
            self.scm_confirm_key(event);
            return true;
        }
        if matches!(self.prompt, Prompt::KillConfirm(_)) {
            // `Enter` and `Esc` press the first button: Cancel.
            if event.state == ElementState::Pressed
                && matches!(
                    event.logical_key,
                    Key::Named(NamedKey::Enter | NamedKey::Escape)
                )
            {
                self.kill_confirm_button(0);
            }
            return true;
        }
        if matches!(self.prompt, Prompt::RemoteConfirm(_)) {
            // `Enter` and `Esc` press the first button: Deny, or Close.
            if event.state == ElementState::Pressed
                && matches!(
                    event.logical_key,
                    Key::Named(NamedKey::Enter | NamedKey::Escape)
                )
            {
                self.remote_confirm_button(0, event_loop);
            }
            return true;
        }
        if matches!(self.prompt, Prompt::FilesConfirm(_)) {
            self.files_confirm_key(event);
            return true;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlConfirm(_)) {
            self.sql_confirm_key(event);
            return true;
        }
        if matches!(self.prompt, Prompt::ApiConfirm(_)) {
            self.api_confirm_key(event);
            return true;
        }
        if matches!(self.prompt, Prompt::EditorConfirm(_)) {
            self.editor_confirm_key(event);
            return true;
        }
        false
    }

    /// `Esc` drops what is being dragged in Files.
    pub(super) fn key_files_drag(&mut self, event: &KeyEvent, _: &ActiveEventLoop) -> bool {
        if event.state == ElementState::Pressed
            && event.logical_key == Key::Named(NamedKey::Escape)
            && self.sidebar.files.drag.as_ref().is_some_and(|d| d.active)
        {
            self.sidebar.files.drag = None;
            self.schedule_redraw();
            return true;
        }
        false
    }

    /// The application menu.
    pub(super) fn key_app_menu(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if let Some(renderer) = &mut self.renderer {
            renderer.note_activity(Instant::now());
        }
        if self.app_menu.is_some() {
            self.app_menu_key(event, event_loop);
            return true;
        }
        false
    }

    /// The panels' shortcuts, and a rename in Files.
    pub(super) fn key_panels(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        self.panel_shortcut(event, event_loop) || self.files_rename_key(event)
    }

    /// The settings screen.
    pub(super) fn key_settings(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if self.settings_ui.is_some() {
            self.settings_key(event, event_loop);
            return true;
        }
        false
    }

    /// The field or menu that has the keyboard.
    pub(super) fn key_prompt(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if !matches!(self.prompt, Prompt::None) {
            self.prompt_key(event, event_loop);
            return true;
        }
        false
    }

    /// The tools panel's own window (v0.19.0).
    pub(super) fn key_tools_window(
        &mut self,
        event: &KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        // The tools panel's own window (v0.19.0): only shortcuts; no key
        // reaches the main window's terminal from there.
        if self.solo_tools() {
            let mods = Mods::from_winit(&self.modifiers);
            if event.state == ElementState::Pressed
                && let Some(action) = self
                    .settings
                    .keymap
                    .lookup(&event.key_without_modifiers(), mods)
            {
                self.perform(action, event_loop);
            }
            return true;
        }
        false
    }

    /// `quick_open` wins everywhere (SPEC 32).
    pub(super) fn key_quick_open(
        &mut self,
        event: &KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        // `quick_open` wins everywhere, also over the viewer's keys
        // (SPEC 32).
        let bound = self.bound_action(event);
        if bound == Some(Action::QuickOpen) {
            if event.state == ElementState::Pressed {
                self.perform(Action::QuickOpen, event_loop);
            }
            return true;
        }
        false
    }

    /// What has the focus: a file, the input editor or the program.
    pub(super) fn key_focused(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        // The file viewer's own keys come before the keymap; the rest of
        // its keys never reach the terminal.
        let viewer = self.viewer_active();
        if viewer && self.viewer_key(event) {
            return true;
        }
        let mode = self.sync_active_input_mode();
        let mods = Mods::from_winit(&self.modifiers);
        if let Some(action) = self.bound_action(event) {
            let consumed = if event.state == ElementState::Released {
                // A shortcut's release is swallowed with it, unless the
                // press went to the PTY.
                action != Action::CopyOrInterrupt
                    && !(action == Action::ApiSend && self.api_active().is_none())
                    && !(action == Action::HistorySearch && mode != InputMode::Editor)
            } else {
                self.perform(action, event_loop)
            };
            if consumed {
                return true;
            }
        }
        // The app has the focus (a press between the windows): keys go to
        // no terminal.
        if viewer || self.keyboard_to_app() {
            return true;
        }
        // Nothing runs behind a disconnected SSH tab: `Enter` reconnects
        // (SPEC 36).
        if let Some(id) = self
            .tabs
            .active()
            .filter(|t| ssh_ui::is_down(&t.session))
            .map(|t| t.id)
        {
            if event.state == ElementState::Pressed
                && event.logical_key == Key::Named(NamedKey::Enter)
            {
                self.ssh_reconnect(id, false);
            }
            return true;
        }
        if mode == InputMode::Editor {
            if event.state == ElementState::Pressed {
                self.handle_editor_key(event, mods);
            }
            return true;
        }
        let Some(tab) = self.tabs.active() else {
            return true;
        };
        let session = &tab.session;
        // `Esc` ends a selection made with the keys; the program does not get
        // it.
        if event.state == ElementState::Pressed
            && event.logical_key == Key::Named(NamedKey::Escape)
            && self.key_selection.take().is_some_and(|s| s.tab == tab.id)
            && session.term().lock().selection.take().is_some()
        {
            self.schedule_redraw();
            return true;
        }
        let Some(mut bytes) = key_to_bytes(event, &self.modifiers, &session.keyboard_mode()) else {
            return true;
        };
        // At an integrated prompt (classic view), the first key after a
        // resize gets the same guard as an editor command.
        if event.state == ElementState::Pressed && !is_modifier_key(&event.logical_key) {
            let at_prompt = {
                let log = session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                log.is_integrated() && log.current().is_none()
            };
            if at_prompt {
                guard_after_resize(&mut bytes, tab.profile.kind(), session.take_resized());
            }
        }
        session.write(&bytes);
        // A real key press (not a release, not a bare modifier sent in
        // win32/kitty mode) returns to the bottom and clears the selection,
        // so Ctrl+C on a forgotten selection interrupts instead of copying.
        if event.state == ElementState::Pressed && !is_modifier_key(&event.logical_key) {
            self.key_selection = None;
            if session.term().lock().selection.take().is_some() {
                self.schedule_redraw();
            }
            self.scroll_viewport(Scroll::Bottom);
        }
        false
    }

    /// The shortcuts that open and close the side panels work wherever the
    /// keyboard is (v1.10.0): a search field, the commit message, the settings,
    /// a file. Returns whether the key was one of them.
    pub(super) fn panel_shortcut(
        &mut self,
        event: &KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        // A dialog, or a shortcut being recorded, takes every key.
        let busy = match &self.prompt {
            Prompt::PasteConfirm(_)
            | Prompt::Palette(_)
            | Prompt::HistorySearch(_)
            | Prompt::Welcome(_)
            | Prompt::BranchPicker(_)
            | Prompt::ApiDialog(_) => true,
            #[cfg(feature = "sql")]
            Prompt::SqlPassword(_) => true,
            _ => self
                .settings_ui
                .as_ref()
                .is_some_and(|s| s.capture.is_some()),
        };
        if busy {
            return false;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let Some(action) = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods)
            .filter(|action| action.is_panel())
        else {
            return false;
        };
        if action == Action::ToggleSidebar && self.program_keeps_ctrl_b() {
            return false;
        }
        // Held down, it toggles once.
        if event.state == ElementState::Pressed && !event.repeat {
            self.perform(action, event_loop);
        }
        true
    }

    /// Whether the focused terminal runs a program whose own commands start
    /// with `Ctrl+B`: tmux and the pagers and editors of the vi family. Any
    /// other full-screen program leaves it to the Sessions panel.
    pub(super) fn program_keeps_ctrl_b(&self) -> bool {
        if self.settings_ui.is_some() || !matches!(self.prompt, Prompt::None) {
            return false;
        }
        let Some(tab) = self.tabs.active().filter(|t| !t.is_viewer()) else {
            return false;
        };
        if !tab.session.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        tab.running_command.as_deref().is_some_and(uses_ctrl_b)
    }

    /// Routes a key press to the active tab's [`InputEditor`] in
    /// `InputMode::Editor`. With the completion popup open, its keys come
    /// first and any other edit refilters it.
    pub(super) fn handle_editor_key(&mut self, event: &KeyEvent, mods: Mods) {
        if self.completion.is_some() && self.completion_key(event, mods) {
            return;
        }
        self.handle_editor_key_inner(event, mods);
        if self.completion.is_some() {
            self.refresh_completion();
        }
    }

    /// Keys of the open completion popup: `Tab`/`↓` next, `Shift+Tab`/`↑`
    /// previous, `Enter` accepts without running, `Esc` closes. Returns
    /// whether the key was used.
    pub(super) fn completion_key(&mut self, event: &KeyEvent, mods: Mods) -> bool {
        let Some(popup) = &mut self.completion else {
            return false;
        };
        match &event.logical_key {
            Key::Named(NamedKey::Tab) if mods.shift() => popup.prev(),
            Key::Named(NamedKey::Tab) | Key::Named(NamedKey::ArrowDown) => popup.next(),
            Key::Named(NamedKey::ArrowUp) => popup.prev(),
            Key::Named(NamedKey::Enter) => {
                let item = popup.selected_item().cloned();
                self.completion = None;
                if let Some(item) = item {
                    self.apply_completion(&item);
                }
            }
            Key::Named(NamedKey::Escape) => self.completion = None,
            _ => return false,
        }
        self.schedule_redraw();
        true
    }

    /// Snapshot of `tab`'s editor for the suggestion engine.
    pub(super) fn editor_snapshot(tab: &Tab) -> EditorSnapshot {
        tab.editor.snapshot(
            tab.cwd.clone(),
            tab.project_root.clone(),
            tab.profile.kind(),
        )
    }

    /// `Tab` in the editor, zsh style: one candidate is inserted; several
    /// insert their common prefix (when it lengthens the token) and open the
    /// popup; if the cache missed and a background listing was requested,
    /// remembers a [`PendingTab`] so `UserEvent::SuggestCacheUpdated` finishes
    /// the completion automatically without a second `Tab` press.
    pub(super) fn tab_complete(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let tab_id = tab.id;
        let mut snapshot = Self::editor_snapshot(tab);
        let (mut items, requested_missing) = self.suggest.completions_status(&snapshot);
        if items.is_empty() && requested_missing {
            self.pending_tab = Some(PendingTab {
                tab_id,
                text: snapshot.text,
                cursor_byte: snapshot.cursor_byte,
                requested_at: Instant::now(),
            });
            return;
        }
        self.pending_tab = None;
        if items.len() > 1
            && let Some((range, prefix)) = common_insertion(&items)
            && let Some(current) = snapshot.text.get(range.clone())
            && prefix.len() > current.len()
        {
            if let Some(tab) = self.tabs.active_mut() {
                tab.editor.replace_range(range, &prefix);
                snapshot = Self::editor_snapshot(tab);
            }
            items = self.suggest.completions_status(&snapshot).0;
        }
        match items.len() {
            0 => {}
            1 => self.apply_completion(&items[0]),
            _ => {
                let token_start = analyze_token(&snapshot.text, snapshot.cursor_byte)
                    .map_or(snapshot.cursor_byte, |c| c.replace.start);
                self.completion = Some(CompletionPopup::new(tab_id, items, token_start));
            }
        }
        self.schedule_redraw();
    }

    /// Resolves a [`PendingTab`] when `UserEvent::SuggestCacheUpdated` arrives,
    /// discarding it if the editor, cursor, active tab or timeout changed.
    pub(super) fn resolve_pending_tab(&mut self) {
        let Some(pending) = self.pending_tab.take() else {
            return;
        };
        if pending.requested_at.elapsed() > PENDING_TAB_TIMEOUT {
            return;
        }
        let matches = self.tabs.active().is_some_and(|tab| {
            tab.id == pending.tab_id
                && tab.editor.text() == pending.text
                && tab.editor.cursor() == pending.cursor_byte
        });
        if !matches {
            return;
        }
        self.tab_complete();
    }

    /// Replaces the candidate's range of the active editor with its text.
    pub(super) fn apply_completion(&mut self, item: &CompletionItem) {
        if let Some(tab) = self.tabs.active_mut() {
            tab.editor
                .replace_range(item.replace.clone(), &item.insert_text);
            self.schedule_redraw();
        }
    }

    /// Recomputes the open popup's candidates for the current text: closes
    /// it when the cursor went before the token, the tab changed or nothing
    /// matches any more.
    pub(super) fn refresh_completion(&mut self) {
        let Some(popup) = &self.completion else {
            return;
        };
        let items = match self.tabs.active() {
            Some(tab)
                if tab.id == popup.tab
                    && tab.input_mode == InputMode::Editor
                    && tab.editor.cursor() >= popup.token_start =>
            {
                self.suggest.completions(&Self::editor_snapshot(tab))
            }
            _ => Vec::new(),
        };
        if items.is_empty() {
            self.completion = None;
        } else if let Some(popup) = &mut self.completion {
            popup.set_items(items);
        }
        self.schedule_redraw();
    }

    pub(super) fn handle_editor_key_inner(&mut self, event: &KeyEvent, mods: Mods) {
        if !matches!(event.logical_key, Key::Named(NamedKey::Tab)) {
            self.pending_tab = None;
        }
        let is_mac = cfg!(target_os = "macos");
        let cmd_mod = if is_mac {
            mods.super_key() && !mods.ctrl() && !mods.alt()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let word_mod = if is_mac {
            mods.alt() && !mods.ctrl() && !mods.super_key()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let base = event.key_without_modifiers();

        // Standard editor shortcuts (Ctrl+A/X/V/Z/Y on Win/Linux, Cmd+A/X/V/Z on macOS).
        if cmd_mod && let Key::Character(c) = &base {
            match c.to_ascii_lowercase().as_str() {
                "a" => {
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.select_all();
                        self.schedule_redraw();
                    }
                    return;
                }
                "x" => {
                    if let Some(text) = self.tabs.active_mut().and_then(|t| t.editor.cut()) {
                        self.clipboard.store(ClipboardKind::Clipboard, text);
                        self.schedule_redraw();
                    }
                    return;
                }
                "v" => {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::InputEditor);
                    return;
                }
                "z" => {
                    if let Some(tab) = self.tabs.active_mut() {
                        let changed = if mods.shift() {
                            tab.editor.redo()
                        } else {
                            tab.editor.undo()
                        };
                        if changed {
                            self.schedule_redraw();
                        }
                    }
                    return;
                }
                "y" if !is_mac => {
                    if let Some(tab) = self.tabs.active_mut()
                        && tab.editor.redo()
                    {
                        self.schedule_redraw();
                    }
                    return;
                }
                _ => {}
            }
        }

        let submit_on_enter = self.settings.config.editor.submit_on_enter;
        let auto_close_quotes = self.settings.config.editor.auto_close_quotes;
        let quotes = |tab: &Tab| QuoteOptions {
            enabled: auto_close_quotes,
            shell: tab.profile.kind(),
        };
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                if should_submit(submit_on_enter, mods.shift()) {
                    self.submit_editor_command();
                } else if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.insert_newline();
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::Backspace) => {
                if let Some(tab) = self.tabs.active_mut() {
                    let changed = match Reach::of(mods) {
                        Reach::Char => tab.editor.backspace_with(quotes(tab)),
                        reach => tab.editor.erase_back(reach),
                    };
                    if changed {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::Delete) => {
                if let Some(tab) = self.tabs.active_mut() {
                    let changed = match Reach::of(mods) {
                        Reach::Char => tab.editor.delete_forward_with(quotes(tab)),
                        reach => tab.editor.erase_forward(reach),
                    };
                    if changed {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.go_left(Reach::of_arrow(mods), mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                // With ghost text visible, `→` accepts it all and
                // `Ctrl+→` (`Option+→` on macOS) its next word.
                if !mods.shift()
                    && let Some(ghost) = self.active_ghost()
                {
                    let accept = if word_mod {
                        ghost_next_word(&ghost)
                    } else {
                        &ghost
                    };
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.accept_ghost(accept, &ghost);
                        self.schedule_redraw();
                    }
                    return;
                }
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.go_right(Reach::of_arrow(mods), mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Some(tab) = self.tabs.active_mut() {
                    // Built once per walk: session commands, then the
                    // persistent history by most recent use.
                    if !tab.editor.is_navigating_history() {
                        let session = {
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            session_history(
                                log.records().iter().filter_map(|r| r.command.as_deref()),
                            )
                        };
                        tab.history_nav =
                            navigation_history(&session, self.suggest.history().by_recency());
                    }
                    let history = std::mem::take(&mut tab.history_nav);
                    let moved = tab.editor.move_up_or_history(mods.shift(), &history);
                    tab.history_nav = history;
                    if moved {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Some(tab) = self.tabs.active_mut() {
                    // Built once per walk: session commands, then the
                    // persistent history by most recent use.
                    if !tab.editor.is_navigating_history() {
                        let session = {
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            session_history(
                                log.records().iter().filter_map(|r| r.command.as_deref()),
                            )
                        };
                        tab.history_nav =
                            navigation_history(&session, self.suggest.history().by_recency());
                    }
                    let history = std::mem::take(&mut tab.history_nav);
                    let moved = tab.editor.move_down_or_history(mods.shift(), &history);
                    tab.history_nav = history;
                    if moved {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::Home) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.move_home(mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::End) => {
                if !mods.shift()
                    && !word_mod
                    && let Some(ghost) = self.active_ghost()
                {
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.accept_ghost(&ghost, &ghost);
                        self.schedule_redraw();
                    }
                    return;
                }
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.move_end(mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::Escape) => {
                if let Some(tab) = self.tabs.active_mut() {
                    if tab.editor.has_selection() {
                        tab.editor.clear_selection();
                        self.schedule_redraw();
                    } else if tab.blocks.selected.take().is_some() {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::Tab) if !mods.shift() => self.tab_complete(),
            _ => {
                // Printable text (allow AltGr on Windows/Linux, ignore Ctrl+key / Cmd+key).
                let text = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                if let Some(text) = text
                    && (!mods.ctrl() || mods.alt())
                    && !mods.super_key()
                    && let Some(tab) = self.tabs.active_mut()
                {
                    tab.editor.type_text(text, quotes(tab));
                    if text.contains('/') || text.contains('\\') || text.contains(' ') {
                        let snapshot = Self::editor_snapshot(tab);
                        self.suggest.prefetch_path(&snapshot);
                    }
                    self.schedule_redraw();
                }
            }
        }
    }

    /// Submits the current editor text to the active tab's PTY, clears the
    /// editor, and scrolls the block viewport to the bottom.
    pub(super) fn submit_editor_command(&mut self) {
        let vh = self.block_viewport_rect().h;
        self.completion = None;
        self.pending_tab = None;
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let text = tab.editor.text().to_owned();
        // A leading space keeps the command out of the history even when the
        // shell strips it from `OSC 633;E` (`HISTCONTROL=ignorespace`).
        if text.starts_with([' ', '\t']) {
            let next = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .next_id();
            tab.private_cmd_id = Some(next);
        }
        let bracketed = tab.session.mode().contains(TermMode::BRACKETED_PASTE);
        let shell = tab.profile.kind();
        let mut bytes = format_for_pty(&text, bracketed, shell);
        guard_after_resize(&mut bytes, shell, tab.session.take_resized());
        tab.session.write(&bytes);
        tab.editor.clear();
        tab.blocks.scroll_to_bottom(vh);
        self.schedule_redraw();
    }

    /// The shortcut of `event`. A `Ctrl+Alt` one that types a character is
    /// `AltGr` on that keyboard and no shortcut (SPEC 35).
    pub(super) fn bound_action(&self, event: &KeyEvent) -> Option<Action> {
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        if crate::bindings::types_text(&event.logical_key, &base, mods) {
            return None;
        }
        self.settings.keymap.lookup(&base, mods)
    }

    /// Shows or hides the overlay row.
    pub(super) fn show_bar(&mut self, bar: Option<OverlayBar>) {
        if let Some(renderer) = &mut self.renderer {
            renderer.set_bar(bar);
        }
        self.schedule_redraw();
    }

    /// Keys while a prompt owns the keyboard: nothing reaches the PTY.
    pub(super) fn prompt_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        if matches!(self.prompt, Prompt::Search) {
            self.search_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.rename_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::SidebarSearch | Prompt::FloatSearch) {
            self.sidebar_search_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::BrowserUrl) {
            self.browser_url_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ApiTree) {
            self.api_tree_key(event);
            if let Some(action) = self.api_pending_action.take() {
                self.perform(action, event_loop);
            }
            return;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlTree) {
            self.sql_tree_key(event);
            return;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlMenu(_)) {
            self.sql_menu_key(event);
            return;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlPassword(_)) {
            self.sql_password_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ApiMenu(_)) {
            self.api_menu_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ApiDialog(_)) {
            self.api_dialog_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ProjectSearch) {
            self.project_search_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::FilesTree) {
            self.files_tree_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::FilesInlineEdit) {
            self.files_inline_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ScmList) {
            self.scm_list_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::ScmMessage) {
            self.scm_message_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::BranchPicker(_)) {
            self.branch_picker_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Palette(_)) {
            self.palette_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::HistorySearch(_)) {
            self.history_search_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Stats(_)) {
            self.stats_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Welcome(_)) {
            if matches!(
                event.logical_key,
                Key::Named(NamedKey::Escape | NamedKey::Enter)
            ) {
                self.dismiss_welcome();
            }
            return;
        }
        if matches!(self.prompt, Prompt::ContextMenu(_)) {
            self.context_menu_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Forwards(_)) {
            if event.logical_key == Key::Named(NamedKey::Escape) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return;
        }
        if matches!(self.prompt, Prompt::BrowserMenu(_)) {
            self.browser_menu_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ProfileMenu(_)) {
            match &event.logical_key {
                Key::Named(NamedKey::ArrowUp) => {
                    if let Prompt::ProfileMenu(menu) = &mut self.prompt {
                        menu.move_up();
                        self.schedule_redraw();
                    }
                }
                Key::Named(NamedKey::ArrowDown) => {
                    if let Prompt::ProfileMenu(menu) = &mut self.prompt {
                        menu.move_down();
                        self.schedule_redraw();
                    }
                }
                Key::Named(NamedKey::Enter) => {
                    if let Prompt::ProfileMenu(menu) =
                        std::mem::replace(&mut self.prompt, Prompt::None)
                    {
                        let selected = menu.selected;
                        self.pick_profile(menu, selected);
                    }
                    self.schedule_redraw();
                }
                Key::Named(NamedKey::Escape) => {
                    self.prompt = Prompt::None;
                    self.schedule_redraw();
                }
                _ => {}
            }
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                if let Prompt::PasteConfirm(text) =
                    std::mem::replace(&mut self.prompt, Prompt::None)
                {
                    self.show_bar(None);
                    self.paste(&text);
                }
            }
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.show_bar(None);
            }
            _ => {}
        }
    }

    /// Opens the `Ctrl+R` search with the editor text as its query.
    pub(super) fn open_history_search(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        self.completion = None;
        let state = HistorySearchState::new(
            tab.id,
            tab.editor.text().to_owned(),
            self.suggest.history(),
            unix_secs(std::time::SystemTime::now()),
        );
        self.prompt = Prompt::HistorySearch(Box::new(state));
        self.schedule_redraw();
    }

    /// Keys of the `Ctrl+R` search: `↑`/`↓` (and `Ctrl+R`) move, `Enter`
    /// inserts the command in the editor without running it, `Esc` closes
    /// and restores the draft, the rest edits the query.
    pub(super) fn history_search_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        let now = unix_secs(std::time::SystemTime::now());
        let Prompt::HistorySearch(state) = &mut self.prompt else {
            return;
        };
        let history = self.suggest.history();
        match &event.logical_key {
            Key::Named(NamedKey::ArrowDown) => state.next(),
            Key::Named(NamedKey::ArrowUp) => state.prev(),
            Key::Named(NamedKey::Backspace) => state.backspace(Reach::of(mods), history, now),
            Key::Named(NamedKey::Enter) => {
                let command = state.selected_command(history).map(str::to_owned);
                let tab_id = state.tab;
                self.prompt = Prompt::None;
                if let Some(command) = command {
                    self.set_editor_text(tab_id, &command);
                }
            }
            Key::Named(NamedKey::Escape) => {
                let (tab_id, draft) = (state.tab, state.draft.clone());
                self.prompt = Prompt::None;
                self.set_editor_text(tab_id, &draft);
            }
            _ => {
                let base = event.key_without_modifiers();
                if mods.ctrl()
                    && !mods.alt()
                    && matches!(&base, Key::Character(c) if c.eq_ignore_ascii_case("r"))
                {
                    state.next();
                } else if let Some(text) = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                    && (!mods.ctrl() || mods.alt())
                    && !mods.super_key()
                {
                    state.push_str(text, history, now);
                }
            }
        }
        self.schedule_redraw();
    }

    /// Replaces the whole text of `tab_id`'s editor (cursor at the end),
    /// without running it.
    pub(super) fn set_editor_text(&mut self, tab_id: TabId, text: &str) {
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            let len = tab.editor.text().len();
            tab.editor.replace_range(0..len, text);
        }
        self.schedule_redraw();
    }

    /// Keys of the statistics panel: `Esc` closes, arrows and page keys
    /// scroll.
    pub(super) fn stats_key(&mut self, event: &KeyEvent) {
        let line = (40.0 * self.effective_ui_scale()).round();
        let shift = self.modifiers.state().shift_key();
        let Prompt::Stats(state) = &mut self.prompt else {
            return;
        };
        let page = (state.modal_rect.h * 0.8).max(line);
        let moved = match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                true
            }
            Key::Named(NamedKey::ArrowDown) => state.scroll_by(line),
            Key::Named(NamedKey::ArrowUp) => state.scroll_by(-line),
            Key::Named(NamedKey::PageDown) => state.scroll_by(page),
            Key::Named(NamedKey::PageUp) => state.scroll_by(-page),
            Key::Named(NamedKey::Home) => state.scroll_by(-state.max_scroll),
            Key::Named(NamedKey::End) => state.scroll_by(state.max_scroll),
            // Tab and Shift+Tab move between the sections, ← and → between
            // the tabs of AI.
            Key::Named(NamedKey::Tab) => {
                state.step_page(if shift { -1 } else { 1 });
                true
            }
            Key::Named(NamedKey::ArrowLeft) => state.step_tab(-1),
            Key::Named(NamedKey::ArrowRight) => state.step_tab(1),
            _ => false,
        };
        if moved {
            self.schedule_redraw();
        }
    }

    /// Keys in the sidebar's search field: text filters the sessions,
    /// `Enter` opens the first match, `Esc` clears the field and leaves it.
    pub(super) fn sidebar_search_key(&mut self, event: &KeyEvent) {
        let section = self.search_section();
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        match &event.logical_key {
            Key::Named(NamedKey::Enter) if section == SidebarSection::Files => {
                // The selected (or first) result opens.
                if let Some(i) = self.sidebar.files.hit_cursor {
                    self.files_hit_click(i);
                }
            }
            Key::Named(NamedKey::ArrowDown) if section == SidebarSection::Files => {
                // `↓` moves the keyboard to the tree or the results.
                self.prompt = Prompt::FilesTree;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Enter | NamedKey::ArrowDown)
                if section == SidebarSection::Changes =>
            {
                // The keyboard moves to the Source Control list.
                self.prompt = Prompt::ScmList;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Enter) => {
                let home = self.home_dir.clone();
                let first = self
                    .tabs
                    .tabs()
                    .iter()
                    .filter(|t| !t.is_viewer())
                    .find(|t| {
                        let title = t.display_title(home.as_deref());
                        let cwd = t
                            .cwd
                            .as_deref()
                            .map(|p| statusbar::abbreviate_cwd(p, home.as_deref(), 28));
                        self.sidebar.matches(
                            &title,
                            cwd.as_deref(),
                            t.git_status.as_ref().map(|g| g.branch.as_str()),
                        )
                    })
                    .map(|t| t.id);
                self.sidebar.filter.clear();
                self.prompt = Prompt::None;
                if let Some(id) = first
                    && self.tabs.activate_id(id)
                {
                    self.on_active_tab_changed();
                }
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Escape) => {
                self.sidebar.filter_mut_for(section).clear();
                self.prompt = Prompt::None;
                self.files_filter_changed();
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                Reach::of(mods).pop(self.sidebar.filter_mut_for(section));
                self.files_filter_changed();
                self.schedule_redraw();
            }
            _ if matches!(
                self.settings.keymap.lookup(&base, mods),
                Some(Action::Paste | Action::PasteOrLiteral)
            ) =>
            {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            }
            _ => {
                let input = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                if let Some(s) = input
                    && (!mods.ctrl() || mods.alt())
                {
                    self.sidebar.filter_mut_for(section).push_str(s);
                    self.files_filter_changed();
                    self.schedule_redraw();
                }
            }
        }
    }

    /// The section the focused search field filters (SPEC 14): the
    /// floating explorer's, or Sessions in the sidebar while Files and
    /// Changes float.
    pub(super) fn search_section(&self) -> SidebarSection {
        match self.prompt {
            Prompt::FloatSearch => self.sidebar.section,
            _ if self.explorer_mode == crate::ui::float::PanelMode::Floating => {
                SidebarSection::Sessions
            }
            _ => self.sidebar.section,
        }
    }

    /// Keys while renaming a tab inline (`Enter` commits, `Esc` cancels,
    /// empty string restores automatic title).
    pub(super) fn rename_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.commit_rename_tab(),
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                if let Prompt::RenameTab { text, .. } = &mut self.prompt {
                    Reach::of(mods).pop(text);
                    self.schedule_redraw();
                }
            }
            _ if matches!(
                self.settings.keymap.lookup(&base, mods),
                Some(Action::Paste | Action::PasteOrLiteral)
            ) =>
            {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            }
            _ => {
                let input = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                if let Some(s) = input
                    && (!mods.ctrl() || mods.alt())
                    && let Prompt::RenameTab { text, .. } = &mut self.prompt
                {
                    text.push_str(s);
                    self.schedule_redraw();
                }
            }
        }
    }

    /// Keys in the search bar: text edits the query (searched again from
    /// the bottom), Enter/Shift+Enter go to the older/newer match, Alt+C and
    /// Alt+R toggle case and regex, paste appends the clipboard's first
    /// line, Esc closes the bar and leaves the viewport where it is.
    pub(super) fn search_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        if !matches!(self.prompt, Prompt::Search) {
            return;
        }
        // Alt+C / Alt+R by the unmodified key: on macOS Option composes
        // another character.
        let base = event.key_without_modifiers();
        let alt_toggle = |c: &str| {
            mods.alt()
                && !mods.ctrl()
                && matches!(&base, Key::Character(k) if k.eq_ignore_ascii_case(c))
        };
        let is_paste = matches!(
            self.settings.keymap.lookup(&base, mods),
            Some(Action::Paste | Action::PasteOrLiteral)
        );
        if matches!(&event.logical_key, Key::Named(NamedKey::Escape)) {
            self.prompt = Prompt::None;
            self.show_bar(None);
            return;
        }
        if is_paste {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            return;
        }
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let state = &mut tab.search;
        let step = match &event.logical_key {
            Key::Named(NamedKey::Enter) if mods.shift() => SearchStep::Newer,
            Key::Named(NamedKey::Enter) => SearchStep::Older,
            Key::Named(NamedKey::Backspace) => {
                Reach::of(mods).pop(&mut state.query);
                SearchStep::Query
            }
            _ if alt_toggle("c") => {
                state.case_sensitive = !state.case_sensitive;
                SearchStep::Query
            }
            _ if alt_toggle("r") => {
                state.regex = !state.regex;
                SearchStep::Query
            }
            _ => {
                // Text, but not Ctrl+key (AltGr text is fine).
                let text = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                match text {
                    Some(text) if !mods.ctrl() || mods.alt() => {
                        state.query.push_str(text);
                        SearchStep::Query
                    }
                    _ => return,
                }
            }
        };
        self.run_search(step);
    }

    /// Searches after a query change or moves to the next match, scrolls
    /// the match into view and refreshes the bar.
    pub(super) fn run_search(&mut self, step: SearchStep) {
        if !matches!(self.prompt, Prompt::Search) {
            return;
        }
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let term = tab.session.term().lock();
        match step {
            SearchStep::Query => tab.search.update(&term),
            SearchStep::Older => tab.search.next_older(&term),
            SearchStep::Newer => tab.search.next_newer(&term),
        }
        // The last row is under the bar.
        let visible_rows = term.screen_lines().saturating_sub(1);
        let delta = tab.search.current.as_ref().map_or(0, |m| {
            scroll_delta(m, term.grid().display_offset(), visible_rows)
        });
        let bar = search_bar(&tab.search);
        let current_match_line = tab.search.current.as_ref().map(|m| m.start().line.0);
        drop(term);
        if self.blocks_view_active() {
            if let Some(match_line) = current_match_line {
                let area = self.block_viewport_rect();
                let ui_scale = self.effective_ui_scale();
                let cell_h = self.renderer.as_ref().map_or(20.0, |r| r.cell().height);
                let metrics = BlockMetrics::scaled(cell_h, ui_scale);
                if let Some(tab) = self.tabs.active_mut() {
                    let lines_to_history = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .lines_to_history();
                    let target_abs =
                        AbsLine((lines_to_history as i64 + i64::from(match_line)).max(0) as u64);
                    if let Some(entry) = tab.blocks.entries.iter().find(|e| {
                        e.first_visible_line.is_some_and(|first| {
                            target_abs.0 >= first.0
                                && target_abs.0 < first.0.saturating_add(e.visible_line_count)
                        })
                    }) {
                        let first = entry.first_visible_line.unwrap_or(target_abs);
                        let row_y = entry.output_y_start(metrics)
                            + (target_abs.0 - first.0) as f32 * metrics.cell_height_px;
                        tab.blocks.scroll_y = (row_y - area.h * 0.5).max(0.0);
                        tab.blocks.pinned_to_bottom = false;
                        tab.blocks.clamp_scroll(area.h);
                    }
                }
            }
        } else if delta != 0 {
            self.scroll_viewport(Scroll::Delta(delta));
        }
        self.show_bar(Some(bar));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first handler that takes an event wins: its place is behavior
    /// (SPEC 41).
    #[test]
    fn the_keyboard_keeps_its_order() {
        assert_eq!(
            KEY_ORDER.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            [
                "closing",
                "question",
                "files_drag",
                "app_menu",
                "panels",
                "settings",
                "prompt",
                "tools_window",
                "quick_open",
                "focused",
            ]
        );
    }

    #[test]
    fn search_bar_text() {
        let mut state = SearchState::default();
        assert_eq!(search_bar(&state).text, "Find:    Aa   .* ");
        state.query = "foo".into();
        state.case_sensitive = true;
        let bar = search_bar(&state);
        assert_eq!(bar.text, "Find: foo  [Aa]  .*   No matches");
        assert_eq!(bar.style, BarStyle::Normal);
        state.error = true;
        let bar = search_bar(&state);
        assert!(!bar.text.contains("No matches"));
        assert_eq!(bar.style, BarStyle::Error);
    }

    #[test]
    fn only_tmux_and_the_vi_family_keep_ctrl_b() {
        for keeps in [
            "tmux",
            "tmux attach -t 0",
            "sudo vim /etc/hosts",
            "EDITOR=x nvim a",
            "/usr/bin/less log",
            r"C:\tools\nvim.exe a",
        ] {
            assert!(uses_ctrl_b(keeps), "{keeps}");
        }
        for free in ["claude", "npx vim-thing", "lazygit", "htop", ""] {
            assert!(!uses_ctrl_b(free), "{free}");
        }
    }
}
