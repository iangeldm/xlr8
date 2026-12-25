//! UI-side coordination for the lazy multi-language LSP client (SPEC 26).
//!
//! Never blocks the UI thread: only forwards lightweight commands to
//! `lsp-manager` and applies incoming [`LspEvent`] updates to editor views.

use std::path::{Path, PathBuf};

use crate::extensions::ExtensionId;
use crate::lsp::actions::AskKind;
use crate::lsp::extensions::EndedJob;
use crate::lsp::manager::{LspCommand, LspEvent, LspManager};
use crate::lsp::protocol::{LspLanguage, ServerKey, ServerState};
use crate::lsp::registry::BUILTIN_PROFILES;
use crate::lsp::strip::{LspStrip, StripAction, extension_for, turn_on_strip};
use crate::ui::toast::ToastKind;

use super::App;

impl App {
    /// Whether files are opened in language servers.
    pub(super) fn lsp_enabled(&self) -> bool {
        self.extension_on(ExtensionId::LanguageServers)
            && self.settings.config.code_editor.lsp.enabled
    }

    /// Language Servers turned off: the servers end, and nothing they said
    /// stays.
    pub(super) fn lsp_release(&mut self) {
        // It waits for its thread.
        if let Some(manager) = self.lsp_manager.take() {
            super::run_in_background("lsp-end", move || drop(manager));
        }
        self.lsp_statuses.clear();
        self.lsp_hover_due = None;
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.text_views_mut() {
                view.forget_server();
            }
        }
        self.project_refresh_rows();
    }

    /// The files whose language has a server offer Language Servers while it
    /// is off, until that is dismissed.
    pub(super) fn lsp_offer_to_turn_on(&mut self) {
        let off = !self.extension_on(ExtensionId::LanguageServers);
        let offer = off && !self.app_state.lsp_hint_dismissed;
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                let offered = |s: &LspStrip| s.action == Some(StripAction::TurnOn);
                if offer && view.is_editable() {
                    view.lsp_strip = turn_on_strip(&view.path);
                } else if view.lsp_strip.as_ref().is_some_and(offered) {
                    view.lsp_strip = None;
                }
            }
        }
    }

    /// Fast extension-only check (zero disk I/O) for whether `path` could be
    /// served by any enabled built-in or user-configured LSP server.
    pub(super) fn lsp_is_file_supported(&self, path: &Path) -> bool {
        if !self.lsp_enabled() {
            return false;
        }
        let cfg = &self.settings.config.code_editor.lsp;
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let ext_lower = ext.to_ascii_lowercase();
        for profile in BUILTIN_PROFILES {
            if profile.extensions.contains(&ext_lower.as_str()) {
                return !cfg.servers.get(profile.id).is_some_and(|s| s.disabled);
            }
        }
        cfg.servers.values().any(|s| {
            !s.disabled
                && s.command.as_deref().is_some_and(|c| !c.trim().is_empty())
                && s.extensions
                    .iter()
                    .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext_lower))
        })
    }

    /// Lazily starts `lsp-manager` if LSP is enabled; returns `None` when disabled.
    pub(super) fn lsp_ensure_manager(&mut self) -> Option<&LspManager> {
        if !self.lsp_enabled() {
            return None;
        }
        if self.lsp_manager.is_none() {
            let mgr = LspManager::spawn(
                self.settings.config.code_editor.lsp.clone(),
                self.proxy.clone(),
            );
            self.lsp_manager = Some(mgr);
        }
        self.lsp_manager.as_ref()
    }

    /// Allocates a new monotonic request ID for interactive LSP requests.
    pub(super) fn lsp_alloc_request_id(&mut self) -> u64 {
        let id = self.lsp_next_request_id;
        self.lsp_next_request_id = self.lsp_next_request_id.wrapping_add(1).max(1);
        id
    }

    /// True if the file is within the configured LSP size/line budget.
    pub(super) fn lsp_within_size_budget(&self, text: &str, line_count: usize) -> bool {
        let max_bytes = usize::try_from(self.settings.config.code_editor.lsp.max_file_size_kb)
            .unwrap_or(1024)
            .saturating_mul(1024);
        text.len() <= max_bytes && line_count <= crate::bench::SPEC26_MAX_LSP_FILE_LINES
    }

    /// Notifies `lsp-manager` that a file was opened (spawning the manager
    /// lazily only if the file matches an enabled LSP profile and size budget).
    pub(super) fn lsp_notify_did_open(
        &mut self,
        path: PathBuf,
        version: u64,
        text: String,
        line_count: usize,
    ) {
        if !self.lsp_is_file_supported(&path) || !self.lsp_within_size_budget(&text, line_count) {
            return;
        }
        if let Some(mgr) = self.lsp_ensure_manager() {
            mgr.send(LspCommand::DidOpen {
                path: path.clone(),
                version,
                text,
            });
            self.lsp_label_view_of(&path);
        }
    }

    /// Its server may be running already, and then says nothing new.
    pub(super) fn lsp_label_view_of(&mut self, path: &std::path::Path) {
        let known = self.lsp_statuses.iter().find(|(key, _)| {
            crate::lsp::utf16::path_starts_with_root(path, &key.root)
                && file_matches_language(path, key.language)
        });
        if let Some((key, (name, state))) = known.map(|(k, s)| (k.clone(), s.clone())) {
            self.refresh_lsp_footer_labels(&key, &name, &state);
        }
    }

    /// Notifies `lsp-manager` that a file tab was closed.
    pub(super) fn lsp_notify_did_close(&mut self, path: PathBuf) {
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::DidClose { path });
        }
    }

    /// Sends incremental `didChange` deltas (with optional full-text fallback)
    /// to `lsp-manager` if it is running and the file fits the size budget.
    pub(super) fn lsp_notify_did_change(
        &mut self,
        path: PathBuf,
        version: u64,
        changes: Vec<crate::lsp::protocol::TextDocumentContentChangeEvent>,
        line_count: usize,
    ) {
        if changes.is_empty() || line_count > crate::bench::SPEC26_MAX_LSP_FILE_LINES {
            return;
        }
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::DidChange {
                path,
                version,
                changes,
                full_text_fallback: None,
            });
        }
    }

    /// Notifies `lsp-manager` that a file was saved to disk.
    pub(super) fn lsp_notify_did_save(&mut self, path: PathBuf) {
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::DidSave { path, text: None });
        }
    }

    /// Forwards the files `DirWatcher` saw change as
    /// `workspace/didChangeWatchedFiles` when at least one LSP server is active.
    pub(super) fn lsp_notify_watched_files_changed(
        &mut self,
        events: Vec<(PathBuf, crate::lsp::protocol::FileChangeType)>,
    ) {
        let Some(ref mgr) = self.lsp_manager else {
            return;
        };
        if self.lsp_statuses.is_empty() || events.is_empty() {
            return;
        }
        mgr.send(LspCommand::WatchedFilesChanged { events });
    }

    /// True when at least one LSP server for `lang` is currently `Ready`.
    pub(super) fn lsp_is_language_ready(&self, lang: LspLanguage) -> bool {
        self.lsp_statuses
            .iter()
            .any(|(k, (_, st))| k.language == lang && *st == ServerState::Ready)
    }

    /// Re-sends `DidOpen` for all currently loaded code tabs after an extension
    /// is installed or LSP is re-enabled so servers start immediately without
    /// reopening files.
    pub(super) fn lsp_reopen_open_tabs(&mut self) {
        if !self.lsp_enabled() {
            return;
        }
        let mut to_open: Vec<(PathBuf, u64, String, usize)> = Vec::new();
        for tab in self.tabs.tabs() {
            for view in tab.view.file_views() {
                if let Some(buf) = view.buffer.as_ref()
                    && self.lsp_is_file_supported(&view.path)
                    && !to_open.iter().any(|(path, ..)| *path == view.path)
                {
                    let text = buf.lines.join("\n");
                    let line_count = buf.line_count();
                    if self.lsp_within_size_budget(&text, line_count) {
                        to_open.push((view.path.clone(), buf.version, text, line_count));
                    }
                }
            }
        }
        if to_open.is_empty() {
            return;
        }
        if let Some(mgr) = self.lsp_ensure_manager() {
            mgr.send(LspCommand::ClearCache);
            for (path, version, text, _) in to_open {
                mgr.send(LspCommand::DidOpen {
                    path,
                    version,
                    text,
                });
            }
        }
    }

    /// Palette command: `Editor: Restart Language Server`.
    pub(super) fn lsp_restart_active_server(&mut self) {
        let active = self.active_file_view().map(|v| {
            let doc = v
                .buffer
                .as_ref()
                .map(|b| (b.version, b.lines.join("\n"), b.line_count()));
            (v.path.clone(), doc)
        });
        let Some((path, doc)) = active else {
            self.push_toast(
                ToastKind::Info,
                "Open a code file to restart its language server.".to_owned(),
            );
            return;
        };
        let reopen_doc = doc.filter(|(_, text, line_count)| {
            self.lsp_is_file_supported(&path) && self.lsp_within_size_budget(text, *line_count)
        });
        if let Some(mgr) = self.lsp_ensure_manager() {
            mgr.send(LspCommand::ClearCache);
            mgr.send(LspCommand::RestartServer { path: path.clone() });
            if let Some((version, text, _)) = reopen_doc {
                mgr.send(LspCommand::DidOpen {
                    path,
                    version,
                    text,
                });
            }
            self.push_toast(
                ToastKind::Info,
                "Restarting language server\u{2026}".to_owned(),
            );
        } else {
            self.push_toast(
                ToastKind::Info,
                "Language servers (LSP) are disabled in Settings.".to_owned(),
            );
        }
    }

    /// Palette command: `Editor: Stop All Language Servers`.
    pub(super) fn lsp_stop_all_servers(&mut self) {
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::StopAll);
        }
        self.lsp_statuses.clear();
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                view.forget_server();
            }
        }
        self.push_toast(ToastKind::Info, "Stopped all language servers.".to_owned());
        self.schedule_redraw();
    }

    /// Requests semantic completions for `spot` from `lsp-manager` (cancelling
    /// any stale in-flight request for the active file first).
    pub(super) fn lsp_request_completion(
        &mut self,
        trigger_char: Option<String>,
        spot: crate::files::complete::CompletionSpot,
        whole_word: bool,
    ) {
        let req_data = self.active_file_view().and_then(|v| {
            let buf = v.buffer.as_ref()?;
            let line = spot.line;
            let utf16 = crate::lsp::utf16::byte_col_to_utf16(buf.line(line), spot.end);
            let prev_id = v.lsp_completion.as_ref().map(|c| c.request_id);
            Some((
                v.path.clone(),
                buf.version,
                crate::lsp::protocol::LspPosition {
                    line: line as u32,
                    character: utf16,
                },
                prev_id,
            ))
        });
        let Some((path, doc_version, pos, prev_id)) = req_data else {
            return;
        };
        if !self.lsp_is_file_supported(&path) {
            return;
        }
        if self.lsp_manager.is_none() {
            self.lsp_reopen_open_tabs();
        }
        let req_id = self.lsp_alloc_request_id();
        if let Some(ref mgr) = self.lsp_manager {
            if let Some(old_id) = prev_id {
                mgr.send(LspCommand::CancelRequest {
                    path: path.clone(),
                    request_id: old_id,
                });
            }
            mgr.send(LspCommand::Completion {
                path: path.clone(),
                request_id: req_id,
                pos,
                trigger_char,
            });
            if let Some(view) = self.active_file_view_mut()
                && view.path == path
                && let Some(buf) = view.buffer.as_ref()
            {
                view.lsp_asks
                    .add(AskKind::Completion, req_id, doc_version, buf.cursor);
                view.lsp_completion = Some(crate::lsp::completion::LspCompletionSession {
                    request_id: req_id,
                    line: spot.line,
                    prefix_start_byte: spot.start,
                    whole_word_end: whole_word.then_some(spot.end),
                    is_incomplete: true,
                    items: Vec::new(),
                    import_fixes: Vec::new(),
                });
            }
        }
    }

    /// Lazily resolves documentation / `additionalTextEdits` for the currently
    /// focused completion item when its `resolve_payload` is present.
    pub(super) fn lsp_resolve_selected_completion(&mut self) {
        let request_id = self.lsp_alloc_request_id();
        if let Some(view) = self.active_file_view_mut()
            && let Some(payload) = view.selected_to_resolve(request_id)
        {
            let path = view.path.clone();
            self.lsp_resolve_completion(path, request_id, payload);
        }
    }

    pub(super) fn lsp_resolve_completion(
        &self,
        path: PathBuf,
        request_id: u64,
        payload: serde_json::Value,
    ) {
        if let Some(mgr) = &self.lsp_manager {
            mgr.send(LspCommand::CompletionResolve {
                path,
                request_id,
                payload,
            });
        }
    }

    /// `Ctrl+Space` on a word with a problem: asks for its Quick Fixes too, for
    /// the ones that import it.
    pub(super) fn lsp_request_import_fixes(&mut self) {
        let Some((path, range)) = self.active_file_view().and_then(|v| {
            let spot = v.word_has_problem()?;
            let text = v.line_str(spot.line);
            let at = |byte| crate::lsp::protocol::LspPosition {
                line: spot.line as u32,
                character: crate::lsp::utf16::byte_col_to_utf16(text, byte),
            };
            let (start, end) = (at(spot.start), at(spot.end));
            Some((
                v.path.clone(),
                crate::lsp::protocol::LspRange { start, end },
            ))
        }) else {
            return;
        };
        let request_id = self.lsp_alloc_request_id();
        if let Some(mgr) = &self.lsp_manager {
            mgr.send(LspCommand::CodeAction {
                path,
                request_id,
                range,
            });
            self.lsp_asked(AskKind::ImportFixes, request_id);
        }
    }

    /// Requests LSP hover information at the current editor cursor (`Ctrl+Shift+I`).
    pub(super) fn lsp_request_hover_at_cursor(&mut self) {
        let target = self.active_file_view().and_then(|v| {
            let buf = v.buffer.as_ref()?;
            Some((v.path.clone(), buf.cursor.line, buf.cursor.byte_col))
        });
        if let Some((path, line, byte_col)) = target {
            self.lsp_request_hover_at(path, line, byte_col, AskKind::Hover);
        }
    }

    /// Notes a request the active view made to its language server.
    fn lsp_asked(&mut self, kind: AskKind, request_id: u64) {
        if let Some(view) = self.active_file_view_mut() {
            view.lsp_asked(kind, request_id);
        }
        // "Loading types…" may have to show.
        self.schedule_redraw();
    }

    /// Requests LSP hover information at a specific `(path, line, byte_col)` (mouse hover or cursor).
    pub(super) fn lsp_request_hover_at(
        &mut self,
        path: PathBuf,
        line: usize,
        byte_col: usize,
        kind: AskKind,
    ) {
        if !self.settings.config.code_editor.lsp.hover {
            return;
        }
        let target = self.active_file_view().and_then(|v| {
            if !crate::lsp::utf16::paths_equal(&v.path, &path) {
                return None;
            }
            let buf = v.buffer.as_ref()?;
            let clamped_line = line.min(buf.line_count().saturating_sub(1));
            let line_str = buf.line(clamped_line);
            let clamped_col = byte_col.min(line_str.len());
            let utf16 = crate::lsp::utf16::byte_col_to_utf16(line_str, clamped_col);
            Some((
                v.path.clone(),
                clamped_line,
                clamped_col,
                crate::lsp::protocol::LspPosition {
                    line: clamped_line as u32,
                    character: utf16,
                },
            ))
        });
        let Some((path, line, byte_col, pos)) = target else {
            return;
        };
        let req_id = self.lsp_alloc_request_id();
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::Hover {
                path,
                request_id: req_id,
                pos,
                line,
                byte_col,
            });
            self.lsp_asked(kind, req_id);
        }
    }

    /// The file of the focused editor and its cursor, as the servers count.
    fn lsp_cursor_position(&self) -> Option<(PathBuf, crate::lsp::protocol::LspPosition)> {
        self.active_file_view().and_then(|v| {
            let buf = v.buffer.as_ref()?;
            let line = buf.cursor.line;
            let utf16 = crate::lsp::utf16::byte_col_to_utf16(buf.line(line), buf.cursor.byte_col);
            Some((
                v.path.clone(),
                crate::lsp::protocol::LspPosition {
                    line: line as u32,
                    character: utf16,
                },
            ))
        })
    }

    /// Requests `textDocument/definition` at the current cursor (`F12` / `Ctrl+Click`).
    pub(super) fn lsp_request_definition_at_cursor(&mut self) {
        let Some((path, pos)) = self.lsp_cursor_position() else {
            return;
        };
        let req_id = self.lsp_alloc_request_id();
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::Definition {
                path,
                request_id: req_id,
                pos,
            });
            self.lsp_asked(AskKind::Definition, req_id);
        }
    }

    /// Navigates back to the previous location on the jump stack (`Alt+←`).
    pub(super) fn lsp_navigate_back(&mut self) -> bool {
        let Some(prev) = self.lsp_nav_stack.pop() else {
            return false;
        };
        // The diff it left is still open.
        let diff = prev.tab.filter(|&tab| {
            let diff = self.tabs.get(tab).and_then(|t| t.view.diff());
            diff.and_then(|diff| diff.live_editor())
                .is_some_and(|editor| editor.path == prev.path)
        });
        if let Some(tab) = diff {
            self.focus_pane(tab);
            self.edit_diff(Some(prev.line));
        }
        self.lsp_jump_to_location(prev.path, prev.line, prev.byte_col as u32, true);
        true
    }

    /// Jumps to `(path, line, col)` — either directly in an open tab or by
    /// opening `path` and applying the jump when it finishes loading.
    pub(super) fn lsp_jump_to_location(
        &mut self,
        path: PathBuf,
        line: usize,
        col: u32,
        col_is_byte: bool,
    ) {
        let same_tab = self.active_file_view().is_some_and(|v| v.path == path);
        if same_tab {
            if let Some(tab) = self.active_tab_mut() {
                tab.view.reveal_line(line);
            }
            if let Some(view) = self.active_file_view_mut() {
                if let Some(buf) = view.buffer.as_mut() {
                    let target_line = line.min(buf.line_count().saturating_sub(1));
                    let byte_col = if col_is_byte {
                        (col as usize).min(buf.line(target_line).len())
                    } else {
                        crate::lsp::utf16::utf16_to_byte_col(buf.line(target_line), col)
                    };
                    buf.cursor = crate::files::code_buffer::CursorPos::new(target_line, byte_col);
                    buf.anchor = None;
                    buf.preferred_col = None;
                }
                view.go_to_line(line + 1);
            }
            self.schedule_redraw();
            return;
        }
        self.lsp_pending_jump = Some((path.clone(), line, col));
        self.open_file(path);
    }

    /// The colors only the server knows, for the swatches (SPEC 40).
    pub(super) fn lsp_request_colors(&mut self, path: PathBuf, doc_version: u64) {
        if self.lsp_manager.is_none() {
            return;
        }
        let request_id = self.lsp_alloc_request_id();
        if let Some(mgr) = &self.lsp_manager {
            mgr.send(LspCommand::Colors {
                path,
                request_id,
                doc_version,
            });
        }
    }

    /// Asks how to write the server's color of the open palette (SPEC 40).
    pub(super) fn lsp_request_color_texts(&mut self) {
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        let Some((range, rgba)) = view.take_color_ask() else {
            return;
        };
        let path = view.path.clone();
        let request_id = self.lsp_alloc_request_id();
        if let Some(mgr) = &self.lsp_manager {
            mgr.send(LspCommand::ColorTexts {
                path,
                request_id,
                range,
                rgba,
            });
        }
    }

    /// Requests `textDocument/signatureHelp` when typing `(` or `,` (SPEC 26).
    pub(super) fn lsp_request_signature_help(&mut self, trigger_char: Option<String>) {
        if !self.settings.config.code_editor.lsp.signature_help {
            return;
        }
        let Some((path, pos)) = self.lsp_cursor_position() else {
            return;
        };
        let req_id = self.lsp_alloc_request_id();
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::SignatureHelp {
                path,
                request_id: req_id,
                pos,
                trigger_char,
            });
            self.lsp_asked(AskKind::Signature, req_id);
        }
    }

    /// Requests on-demand `textDocument/codeAction` at the cursor (`Ctrl+.`, SPEC 26).
    pub(super) fn lsp_request_code_actions_at_cursor(&mut self) {
        let target = self.active_file_view().and_then(|v| {
            let buf = v.buffer.as_ref()?;
            let pos =
                |at: crate::files::code_buffer::CursorPos| crate::lsp::protocol::LspPosition {
                    line: at.line as u32,
                    character: crate::lsp::utf16::byte_col_to_utf16(buf.line(at.line), at.byte_col),
                };
            let (start, end) = buf.selection().unwrap_or((buf.cursor, buf.cursor));
            Some((
                v.path.clone(),
                crate::lsp::protocol::LspRange {
                    start: pos(start),
                    end: pos(end),
                },
            ))
        });
        let Some((path, range)) = target else {
            return;
        };
        let req_id = self.lsp_alloc_request_id();
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(LspCommand::CodeAction {
                path,
                request_id: req_id,
                range,
            });
            self.lsp_asked(AskKind::CodeActions, req_id);
        } else {
            self.push_toast(
                ToastKind::Info,
                "No active language server for Quick Fixes.".to_owned(),
            );
        }
    }

    /// Applies the currently selected Quick Fix action in a single atomic Undo step.
    pub(super) fn lsp_apply_selected_code_action(&mut self) {
        let edited = if let Some(view) = self.active_file_view_mut() {
            let popup = view.lsp_code_actions.take();
            if let (Some(popup), Some(buf)) = (popup, view.buffer.as_mut())
                && let Some(action) = popup.selected_action()
            {
                crate::lsp::completion::apply_lsp_text_edits_atomic(buf, &action.edits)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(line) = edited {
            self.note_active_buffer_edited(line);
        } else {
            self.schedule_redraw();
        }
    }

    /// Re-scans installed optional extensions off the UI thread (SPEC 26).
    pub(super) fn refresh_extensions_status(&self) {
        let proxy = self.proxy.clone();
        super::run_in_background("ext-scan", move || {
            let statuses: Vec<crate::lsp::extensions::ExtensionStatus> =
                crate::lsp::extensions::detect_all_statuses()
                    .into_iter()
                    .map(|(_, s)| s)
                    .collect();
            let _ = proxy.send_event(crate::event::UserEvent::ExtensionsUpdated {
                statuses,
                toast: None,
                ended: None,
            });
        });
    }

    /// Installs (`install == true`) or uninstalls (`install == false`) an optional
    /// LSP server or linter off the UI thread, then refreshes all statuses.
    pub(super) fn run_extension_job(&mut self, id: &'static str, install: bool) {
        // Its extension waits for it.
        if !self.tools.running.insert(id) {
            return;
        }
        if install {
            self.lsp_installs
                .insert(id, crate::lsp::strip::InstallState::Running);
            self.lsp_refresh_strips();
        }
        let proxy = self.proxy.clone();
        let started = super::run_in_background(&format!("ext-{id}"), move || {
            let missing = crate::lsp::extensions::EXTENSIONS
                .iter()
                .find(|e| install && e.id == id)
                .and_then(crate::lsp::extensions::missing_tool);
            let res = if let Some(tool) = missing {
                Err(format!("{tool} was not found in PATH."))
            } else if install {
                crate::lsp::extensions::install_extension(id)
            } else {
                crate::lsp::extensions::uninstall_extension(id)
            };
            let toast = match res {
                Ok(msg) => Some((msg, false)),
                Err(err) => Some((err, true)),
            };
            let statuses: Vec<crate::lsp::extensions::ExtensionStatus> =
                crate::lsp::extensions::detect_all_statuses()
                    .into_iter()
                    .map(|(_, s)| s)
                    .collect();
            let _ = proxy.send_event(crate::event::UserEvent::ExtensionsUpdated {
                statuses,
                toast,
                ended: Some(EndedJob {
                    id,
                    install,
                    missing,
                }),
            });
        });
        if !started {
            self.tools.running.remove(id);
            if install {
                self.lsp_install_ended(id, None);
            }
        }
        self.schedule_redraw();
    }

    /// An install ended: well, badly, or not started for lack of a tool.
    pub(super) fn lsp_install_ended(&mut self, id: &'static str, missing: Option<&'static str>) {
        match missing {
            Some(tool) => {
                self.lsp_installs
                    .insert(id, crate::lsp::strip::InstallState::NoTool(tool));
            }
            None => {
                self.lsp_installs.remove(id);
            }
        }
        self.lsp_refresh_strips();
    }

    /// The button of the strip of the active file (SPEC 40).
    pub(super) fn lsp_press_strip(&mut self) {
        let Some((language, action)) = self
            .active_file_view()
            .and_then(|v| v.lsp_strip.as_ref())
            .and_then(|s| Some((s.language, s.action?)))
        else {
            return;
        };
        match action {
            StripAction::Install | StripAction::Repair => {
                if let Some(ext) = extension_for(language) {
                    self.run_extension_job(ext.id, true);
                }
            }
            StripAction::Settings => {
                self.open_extensions_view(ExtensionId::LanguageServers);
            }
            StripAction::TurnOn => self.set_extension(ExtensionId::LanguageServers, true),
        }
    }

    /// **Dismiss**: not again in this run for that language. The offer of
    /// Language Servers, never again.
    pub(super) fn lsp_dismiss_strip(&mut self) {
        if !self.extension_on(ExtensionId::LanguageServers) {
            self.app_state.lsp_hint_dismissed = true;
            if let Some(path) = &self.state_file {
                self.app_state.save_in_background(path.clone());
            }
            self.lsp_offer_to_turn_on();
            return self.schedule_redraw();
        }
        let language = self
            .active_file_view()
            .and_then(|v| v.lsp_strip.as_ref())
            .map(|s| s.language);
        if let Some(language) = language {
            self.lsp_dismissed.insert(language);
            self.lsp_refresh_strips();
        }
    }

    /// Updates the label and strip of every open file.
    pub(super) fn lsp_refresh_strips(&mut self) {
        for (key, (name, state)) in self.lsp_statuses.clone() {
            self.refresh_lsp_footer_labels(&key, &name, &state);
        }
        self.schedule_redraw();
    }

    /// Handles an incoming [`LspEvent`] from `lsp-manager` on the UI thread.
    pub(super) fn on_lsp_event(&mut self, event: LspEvent) {
        // Said before it was turned off.
        if !self.extension_on(ExtensionId::LanguageServers) {
            return;
        }
        match event {
            LspEvent::ServerStatus {
                key,
                server_name,
                state,
                ..
            } => {
                self.lsp_statuses
                    .insert(key.clone(), (server_name.clone(), state.clone()));
                self.refresh_lsp_footer_labels(&key, &server_name, &state);
                if state == ServerState::Ready {
                    let tabs = self.tabs.tabs_mut();
                    for view in tabs.iter_mut().flat_map(|t| t.view.text_views_mut()) {
                        view.ask_server_colors();
                    }
                }
                self.schedule_redraw();
            }
            LspEvent::Diagnostics {
                path,
                server_name,
                diagnostics,
                ..
            } => {
                let mut updated = false;
                for tab in self.tabs.tabs_mut() {
                    for view in tab.view.file_views_mut() {
                        if crate::lsp::utf16::paths_equal(&view.path, &path) {
                            let converted = crate::lsp::diagnostics::convert_lsp_diagnostics(
                                &diagnostics,
                                &server_name,
                                |line| view.line_str(line),
                            );
                            // Servers repeat them after every pass.
                            if view.lsp_diagnostics == converted {
                                continue;
                            }
                            let cli = std::mem::take(&mut view.cli_diagnostics);
                            view.cli_diagnostics =
                                crate::lsp::diagnostics::deduplicate_cli_against_lsp(
                                    cli, &converted,
                                );
                            view.lsp_diagnostics = converted;
                            updated = true;
                        }
                    }
                }
                if updated {
                    self.schedule_redraw();
                }
            }
            LspEvent::Completion {
                path,
                request_id,
                is_incomplete,
                mut items,
            } => {
                let snippet_index = self.snippet_index.clone();
                let words_on = self.settings.config.code_editor.word_completions;
                let mut resolve_focused = false;
                if let Some(view) = self.active_file_view_mut()
                    && crate::lsp::utf16::paths_equal(&view.path, &path)
                    && view.lsp_answered(request_id)
                    && let Some(buf) = view.buffer.as_ref()
                {
                    let line = buf.cursor.line;
                    crate::files::complete::mark_local_sources(&mut items, &view.path);
                    let asked = view.lsp_completion.take();
                    let had_items = asked.as_ref().is_some_and(|s| !s.items.is_empty());
                    let whole_word_end = asked.as_ref().and_then(|s| s.whole_word_end);
                    let start = view
                        .completion_spot(whole_word_end.is_some())
                        .map_or(buf.cursor.byte_col, |spot| spot.start);
                    let prefix_start_byte = crate::lsp::completion::word_start_for_server(
                        &items,
                        line,
                        buf.line(line),
                        start,
                    );
                    view.lsp_completion = Some(crate::lsp::completion::LspCompletionSession {
                        request_id,
                        line,
                        prefix_start_byte,
                        whole_word_end,
                        is_incomplete,
                        items,
                        import_fixes: asked.map_or_else(Vec::new, |s| s.import_fixes),
                    });
                    let opts = crate::ui::viewer::suggest::SuggestOptions {
                        snippets: &snippet_index,
                        words: words_on,
                        asked: whole_word_end.is_some(),
                    };
                    view.suggest_with_server(&opts, had_items);
                    resolve_focused = true;
                    self.schedule_redraw();
                }
                if resolve_focused {
                    self.lsp_resolve_selected_completion();
                }
            }
            LspEvent::CompletionResolved {
                path,
                request_id,
                entry,
            } => {
                let opts = self.editor_options();
                if let Some(view) = self.active_file_view_mut()
                    && crate::lsp::utf16::paths_equal(&view.path, &path)
                {
                    let accepted = view.completion_resolved(request_id, *entry, opts);
                    self.note_accepted(accepted);
                }
            }
            LspEvent::Hover {
                path,
                request_id,
                line,
                byte_col,
                info,
            } => {
                if let Some(view) = self.active_file_view_mut()
                    && crate::lsp::utf16::paths_equal(&view.path, &path)
                    && view.lsp_answered(request_id)
                {
                    view.lsp_hover = info.and_then(|h| {
                        let (code_lines, doc_lines) =
                            crate::lsp::nav::parse_hover_sections(&h.contents);
                        if code_lines.is_empty() && doc_lines.is_empty() {
                            None
                        } else {
                            Some(crate::lsp::nav::HoverState {
                                line,
                                byte_col,
                                code_lines,
                                doc_lines,
                            })
                        }
                    });
                    self.schedule_redraw();
                }
            }
            LspEvent::Definition {
                path,
                request_id,
                locations,
            } => {
                let from = self.active_file_view_mut().and_then(|v| {
                    let applies = crate::lsp::utf16::paths_equal(&v.path, &path)
                        && v.lsp_answered(request_id);
                    let cursor = v.buffer.as_ref()?.cursor;
                    applies.then(|| (v.path.clone(), cursor))
                });
                if let Some((path, cursor)) = from
                    && let Some(first) = locations.first()
                    && let Some(target_path) = crate::lsp::utf16::file_uri_to_path(&first.uri)
                {
                    self.lsp_nav_stack.push(crate::lsp::nav::NavLocation {
                        tab: self.tabs.active_id(),
                        path,
                        line: cursor.line,
                        byte_col: cursor.byte_col,
                    });
                    self.lsp_jump_to_location(
                        target_path,
                        first.range.start.line as usize,
                        first.range.start.character,
                        false,
                    );
                }
            }
            LspEvent::SignatureHelp {
                path,
                request_id,
                info,
            } => {
                if let Some(view) = self.active_file_view_mut()
                    && crate::lsp::utf16::paths_equal(&view.path, &path)
                    && view.lsp_answered(request_id)
                    && let Some(buf) = view.buffer.as_ref()
                {
                    view.lsp_signature = info.map(|s| {
                        let (label, active_param) = crate::lsp::actions::format_signature(&s);
                        crate::lsp::actions::SignatureState {
                            line: buf.cursor.line,
                            byte_col: buf.cursor.byte_col,
                            doc_version: buf.version,
                            label,
                            active_param,
                        }
                    });
                    self.schedule_redraw();
                }
            }
            LspEvent::Colors {
                path,
                doc_version,
                colors,
            } => {
                let mut changed = false;
                let tabs = self.tabs.tabs_mut();
                for view in tabs.iter_mut().flat_map(|t| t.view.text_views_mut()) {
                    if crate::lsp::utf16::paths_equal(&view.path, &path)
                        && view
                            .buffer
                            .as_ref()
                            .is_some_and(|b| b.version == doc_version)
                    {
                        changed |= view.set_server_colors(&colors);
                    }
                }
                if changed {
                    self.schedule_redraw();
                }
            }
            LspEvent::ColorTexts { path, texts } => {
                let changed = self
                    .active_file_view_mut()
                    .filter(|view| crate::lsp::utf16::paths_equal(&view.path, &path))
                    .and_then(|view| view.set_color_texts(texts));
                self.after_color(changed);
            }
            LspEvent::CodeActions {
                path,
                request_id,
                actions,
            } => {
                if self
                    .active_file_view()
                    .is_some_and(|v| v.lsp_asks.kind(request_id) == Some(AskKind::ImportFixes))
                {
                    let snippets = self.snippet_index.clone();
                    let words = self.settings.config.code_editor.word_completions;
                    if let Some(view) = self.active_file_view_mut()
                        && view.lsp_answered(request_id)
                    {
                        let opts = crate::ui::viewer::suggest::SuggestOptions {
                            snippets: &snippets,
                            words,
                            asked: true,
                        };
                        view.add_import_fixes(&actions, &opts);
                        self.schedule_redraw();
                    }
                } else if let Some(view) = self.active_file_view_mut()
                    && crate::lsp::utf16::paths_equal(&view.path, &path)
                    && view.lsp_answered(request_id)
                    && let Some(buf) = view.buffer.as_ref()
                {
                    if actions.is_empty() {
                        view.lsp_code_actions = None;
                        self.push_toast(
                            ToastKind::Info,
                            "No quick fixes available here.".to_owned(),
                        );
                    } else {
                        view.lsp_code_actions = Some(crate::lsp::actions::CodeActionPopup {
                            line: buf.cursor.line,
                            byte_col: buf.cursor.byte_col,
                            actions,
                            selected: 0,
                        });
                        self.schedule_redraw();
                    }
                }
            }
        }
    }

    fn refresh_lsp_footer_labels(
        &mut self,
        key: &ServerKey,
        server_name: &str,
        state: &ServerState,
    ) {
        let label = match state {
            ServerState::Starting => Some(format!("LSP: {server_name} (starting\u{2026})")),
            ServerState::Ready => Some(format!("LSP: {server_name}")),
            ServerState::Unavailable { .. } => Some(format!("LSP: {server_name} (missing)")),
            ServerState::NeedsRepair => Some(format!("LSP: {server_name} (needs repair)")),
            ServerState::Failed(_) => Some(format!("LSP: {server_name} (failed)")),
        };
        let install = crate::lsp::strip::extension_for(key.language)
            .and_then(|ext| self.lsp_installs.get(ext.id).copied());
        let dismissed = self.lsp_dismissed.contains(&key.language) || !self.lsp_enabled();
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                if crate::lsp::utf16::path_starts_with_root(&view.path, &key.root)
                    && file_matches_language(&view.path, key.language)
                {
                    view.lsp_status = label.clone();
                    view.lsp_starting = *state == ServerState::Starting;
                    let ext = view.path.extension().unwrap_or_default();
                    view.lsp_strip = crate::lsp::strip::strip_for(
                        key.language,
                        &ext.to_string_lossy().to_ascii_lowercase(),
                        state,
                        install,
                        dismissed,
                    );
                }
            }
        }
    }
}

fn file_matches_language(path: &Path, lang: LspLanguage) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if let Some(profile) = BUILTIN_PROFILES.iter().find(|p| p.language == lang) {
        return profile.extensions.contains(&ext.as_str());
    }
    matches!(lang, LspLanguage::Custom(_))
}
