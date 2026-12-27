//! What xlr8's own threads answer: output, git, files, jobs.

use std::path::{Path, PathBuf};
use std::time::Instant;

use winit::event_loop::ActiveEventLoop;

use crate::clipboard::PasteTarget;
use crate::config::code_theme::CodeTheme;
use crate::config::{ConfigWarning, Settings};
use crate::event::{TabId, UserEvent};
use crate::git::GitStatus;
use crate::history::stats::Stats;
use crate::history::store::StoreEvent;
use crate::history::{FinishedCommand, History, collect_finished};
use crate::lsp::extensions::{EndedJob, ExtensionStatus};
use crate::renderer::has_damage;
use crate::session::TermSession;
use crate::shell::profiles::Profile;
use crate::shell::record::CommandState;
use crate::tabs::{Tab, TabActivity};
use crate::ui::settings::worker::SettingsJob;
use crate::ui::surface::Surface;
use crate::ui::toast::ToastKind;

use super::settings_ui::notice_text;
use super::{App, Prompt, SearchStep, log_command_log};

/// Whether `event` changes what the saved session holds.
pub(super) fn changes_session(event: &UserEvent) -> bool {
    matches!(
        event,
        UserEvent::CommandLogChanged(_)
            | UserEvent::Title(..)
            | UserEvent::ResetTitle(_)
            | UserEvent::TabSpawned { .. }
            | UserEvent::SettingsReloaded { .. }
    )
}

/// Whether `event` may change what the detached windows show: titles, git,
/// highlights. Not the frequent events that only touch the main window.
pub(super) fn may_change_detached(event: &UserEvent) -> bool {
    match event {
        UserEvent::PtyOutput(_) | UserEvent::AppUsageUpdated(_) => false,
        UserEvent::Remote(event) => !event.is_query(),
        _ => true,
    }
}

impl App {
    /// Records finished commands in the history and statistics and mirrors
    /// them to the store.
    pub(super) fn record_finished(&mut self, cmds: Vec<FinishedCommand>) {
        if cmds.is_empty() || !self.recording_history() {
            return;
        }
        for cmd in cmds {
            self.suggest.history_mut().record(&cmd);
            self.stats.record(&cmd);
            if !self.history_loaded {
                self.preload_records.push(cmd.clone());
            }
            if let Some(store) = &self.history_store {
                store.send(StoreEvent::Record(cmd));
            }
        }
        self.reset_history_search();
    }

    /// An event of xlr8's own threads.
    pub(super) fn handle_user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        // Output of a tab with a window of its own, and a paste for one,
        // are handled in that window (v0.19.0).
        if let Some(index) = self.detached_route(&event) {
            self.in_detached(index, |app| app.handle_user_event(event_loop, event));
            return;
        }
        if self.solo.is_none() && may_change_detached(&event) {
            self.redraw_detached();
        }
        if changes_session(&event) {
            self.mark_session_dirty();
        }
        match event {
            UserEvent::PtyOutput(tab_id) => self.on_pty_output(tab_id),
            UserEvent::AiUsageReady(stats) => {
                self.ai_stats = Some(*stats);
                self.ai_scanning = false;
                if matches!(self.prompt, Prompt::Stats(_)) {
                    self.schedule_redraw();
                }
            }
            UserEvent::CommandLogChanged(tab_id) => self.on_command_log(tab_id),
            UserEvent::SshConfigLoaded(scan) => self.on_ssh_config(scan),
            UserEvent::SshStateChanged => self.schedule_redraw(),
            UserEvent::SshForwardFailed { id, failure } => {
                if let Some(ssh) = self.tabs.get_mut(id).and_then(|t| t.session.ssh_mut()) {
                    ssh.forward_failed(failure);
                    self.schedule_redraw();
                }
            }
            UserEvent::SshTestDone(profile, result) => self.on_ssh_test(profile, result),
            UserEvent::SshSecretsChecked(status) => self.on_ssh_secrets(status),
            UserEvent::SshKeyPicked { profile, path } => self.on_ssh_key(&profile, path),
            UserEvent::SshPasswordRejected => self.push_toast(
                ToastKind::Warning,
                "Saved password was rejected · Update in Settings".to_owned(),
            ),
            // In `--bench` the dump command may exit while its last bytes
            // are still being read; the sentinel title marks the real end.
            UserEvent::PtyExited(_tab_id) if self.bench.is_some() => {
                log::info!("bench: dump command exited, waiting for the sentinel");
            }
            UserEvent::PtyExited(tab_id)
                if self
                    .tabs
                    .get(tab_id)
                    .is_some_and(|t| t.session.ssh().is_some()) =>
            {
                self.on_ssh_exit(tab_id, event_loop);
            }
            UserEvent::PtyExited(tab_id) => self.close_tab(tab_id, event_loop),
            UserEvent::SshReconnected { id, session } => self.on_ssh_reconnected(id, session),
            UserEvent::BenchDone if self.bench.is_some() => {
                // `--bench remote` dumps three times before it ends.
                if !self.bench_remote_dump_done() {
                    self.finish_bench(event_loop);
                }
            }
            UserEvent::BenchDone => log::debug!("bench sentinel title outside --bench"),
            UserEvent::Title(tab_id, title) => self.on_osc_title(tab_id, title),
            UserEvent::ResetTitle(tab_id) => self.on_osc_title_reset(tab_id),
            UserEvent::Bell(tab_id) => self.on_bell(tab_id),
            #[cfg(feature = "sql")]
            UserEvent::Sql(event) => self.on_sql_event(*event),
            UserEvent::Paste(target, text) => self.on_paste(target, text),
            // OSC 52 copy from the app (write-only: reads are ignored).
            UserEvent::ClipboardStore(_tab_id, kind, text) => self.clipboard.store(kind, text),
            UserEvent::SettingsReloaded {
                settings,
                warnings,
                changed_at,
            } => self.on_settings_reloaded(settings, warnings, changed_at),
            UserEvent::Extensions(event) => self.on_extensions_event(event),
            UserEvent::HistoryLoaded {
                history,
                stats,
                warnings,
            } => self.on_history_loaded(*history, *stats, warnings),
            UserEvent::CodeThemesChanged => {
                if let Some(worker) = &self.settings_worker {
                    worker.send(SettingsJob::LoadCodeThemes);
                }
            }
            UserEvent::CodeThemesLoaded { themes, warnings } => {
                self.on_code_themes(themes, warnings)
            }
            UserEvent::SettingsError(err) => {
                log::warn!("config: {err}; keeping the previous settings");
                self.push_toast(ToastKind::Error, err);
            }
            UserEvent::GitStatusUpdated {
                generation,
                cwd,
                status,
                refs,
            } => self.on_git_status(generation, cwd, status, refs),
            UserEvent::ProjectRootResolved { cwd, root } => self.on_project_root(cwd, root),
            UserEvent::GitRefsUpdated { root, refs } => self.suggest.set_git_refs(root, refs),
            event @ (UserEvent::BundleInspected { .. }
            | UserEvent::ThemesLoaded { .. }
            | UserEvent::SettingsValidated { .. }
            | UserEvent::ConfigTextLoaded { .. }
            | UserEvent::SettingsJobDone { .. }) => self.on_settings_answer(event),
            UserEvent::DirListed {
                generation,
                node,
                entries,
                truncated,
            } => self.on_dir_listed(generation, node, entries, truncated),
            UserEvent::ScmDone { id, repo, result } => self.on_scm_done(id, &repo, result),
            UserEvent::ScmCloneFolder { url, dir } => self.scm_clone_into(url, dir),
            UserEvent::Ai(reply) => self.on_ai_reply(reply),
            UserEvent::RepoInfoUpdated {
                generation,
                root,
                info,
            } => self.on_repo_info_updated(generation, &root, info),
            UserEvent::ChangesUpdated {
                generation,
                root,
                changes,
            } => self.on_changes_updated(generation, root, changes),
            UserEvent::FsChanged { dirs, files } => self.on_fs_changed(&dirs, files),
            UserEvent::FsOpDone {
                request,
                kind,
                result,
            } => self.on_fs_op_done(request, kind, result),
            UserEvent::AppUsageUpdated(usage) => self.on_app_usage(usage),
            UserEvent::Toast { kind, message } => self.push_toast(kind, message),
            UserEvent::EditorsDetected(editors) => self.on_editors_detected(editors),
            UserEvent::Api(event) => {
                self.on_api_event(*event);
                self.api_after_load();
            }
            UserEvent::FileLoaded { request, result } => self.on_file_loaded(request, result),
            UserEvent::Highlighted {
                doc,
                version,
                lines,
                plain,
            } => self.on_highlighted(doc, version, lines, plain),
            UserEvent::FoldRangesReady {
                doc,
                version,
                ranges,
            } => self.on_fold_ranges_ready(doc, version, ranges),
            UserEvent::CssVariablesReady {
                doc,
                version,
                variables,
            } => self.on_css_variables_ready(doc, version, &variables),
            UserEvent::LocalDiagnosticsReady {
                doc,
                version,
                diagnostics,
            } => self.on_local_diagnostics_ready(doc, version, diagnostics),
            UserEvent::Lsp(ev) => self.on_lsp_event(*ev),
            UserEvent::ExtensionsUpdated {
                statuses,
                toast,
                ended,
            } => self.on_extensions(statuses, toast, ended),
            UserEvent::CliDiagnosticsReady {
                request,
                doc,
                tool,
                diagnostics,
                error,
            } => self.on_cli_diagnostics_ready(request, doc, tool, diagnostics, error),
            UserEvent::DocumentFormatted {
                request,
                doc,
                version,
                tool,
                result,
            } => self.on_document_formatted(request, doc, version, tool, result),
            UserEvent::FileSaved {
                request,
                path,
                version,
                mtime,
                error,
            } => self.on_file_saved(request, path, version, mtime, error),
            UserEvent::SearchDone { request, matches } => self.on_search_done(request, matches),
            UserEvent::DiffReady {
                request,
                version,
                result,
                media,
            } => self.on_diff_ready(request, version, result, media),
            UserEvent::MediaOpened {
                doc,
                details,
                content,
            } => self.on_media_opened(doc, details, content),
            UserEvent::MediaFailed { doc, error } => self.on_media_failed(doc, error),
            UserEvent::MarkdownParsed { doc, document } => self.on_markdown_parsed(doc, document),
            UserEvent::SnippetHighlighted { key, lines } => {
                self.on_snippet_highlighted(key, lines);
            }
            UserEvent::MarkdownImageReady { key, result } => {
                self.on_markdown_image_ready(key, result);
            }
            UserEvent::MermaidRendered { hash, result } => {
                self.on_mermaid_rendered(hash, result);
            }
            UserEvent::CopiedImage {
                width,
                height,
                pixels,
            } => self.clipboard.store_image(width, height, pixels),
            UserEvent::SvgRasterized {
                doc,
                request,
                image,
                size,
            } => self.on_svg_rasterized(doc, request, image, size),
            UserEvent::PdfPageRendered {
                doc,
                request,
                page,
                image,
                thumbnail,
            } => self.on_pdf_page(doc, request, page, thumbnail, image),
            UserEvent::PdfTextReady { doc, page, runs } => self.on_pdf_text(doc, page, runs),
            UserEvent::IndexProgress {
                generation,
                paths,
                done,
                truncated,
            } => {
                if generation & crate::project::files::QUICK_INDEX != 0 {
                    self.on_quick_index(generation, paths, done, truncated);
                } else {
                    self.on_index_progress(generation, paths, done, truncated);
                }
            }
            #[cfg(target_os = "macos")]
            UserEvent::QuitRequested => self.request_close(event_loop),
            // The editor repaints its command with the answer.
            UserEvent::CommandPathChecked => self.schedule_redraw(),
            // Listings arrived: resolve a pending Tab press or refilter an open popup.
            UserEvent::SuggestCacheUpdated { path } => {
                if self.pending_tab.is_some() {
                    self.resolve_pending_tab();
                } else if self.completion.is_some() {
                    self.refresh_completion();
                }
                self.bench_perf_on_cache_updated(&path);
            }
            UserEvent::TabSpawned {
                id,
                profile,
                session,
                initial_cwd,
            } => self.on_tab_spawned(id, profile, session, initial_cwd),
            UserEvent::Remote(event) => self.on_remote_event(*event),
            UserEvent::Update(event) => self.on_update_event(event, event_loop),
            UserEvent::Project(event) => self.on_project_event(*event),
            UserEvent::ProjectSearch(event) => self.on_search_event(*event),
            UserEvent::SessionSaved => self.on_session_saved(event_loop),
            UserEvent::BrowserOpenFailed(message) => self.push_toast(ToastKind::Error, message),
            UserEvent::Browser(view, event) => {
                if self.browser.is_current(view) {
                    self.on_browser_event(event);
                }
            }
            UserEvent::Notify { tab, title, body } => self.on_osc_notify(tab, title, body),
            UserEvent::PortDetected { tab, url, port } => self.on_port_detected(tab, url, port),
            UserEvent::PortProbed {
                tab,
                port,
                listening,
            } => self.on_port_probed(tab, port, listening),
            UserEvent::SessionCleared => self.push_toast(
                ToastKind::Info,
                "Saved session cleared. The current tabs are saved again on the next change."
                    .to_owned(),
            ),
            UserEvent::TabSpawnFailed {
                id,
                profile_name,
                error,
            } => {
                self.pending_tasks.remove(&id);
                self.restored_tab_failed(id);
                self.take_remote_spawn(id);
                self.replacement_failed(id, &profile_name);
                log::error!("failed to spawn tab ({profile_name}): {error}");
                self.push_toast(
                    ToastKind::Error,
                    format!("Could not start {profile_name}: {error}"),
                );
            }
        }
    }

    /// Output of `tab_id`: a frame if its window shows it.
    fn on_pty_output(&mut self, tab_id: TabId) {
        let is_active = self.tabs.active_id() == Some(tab_id);
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        tab.session.ack_output();
        if is_active {
            if let Some(renderer) = &mut self.renderer {
                renderer.note_activity(Instant::now());
            }
            // Output that changed nothing visible costs no frame;
            // under the opaque settings screen nothing is visible
            // (the damage stays for the frame after it closes).
            if self.settings_ui.is_none() && has_damage(&mut tab.session.term().lock()) {
                // `--bench typing`, classic phase: the echo is in.
                if let Some((_, shown)) = self
                    .bench
                    .as_mut()
                    .and_then(|r| r.typing.as_mut())
                    .and_then(|t| t.pending.as_mut())
                {
                    *shown = true;
                }
                self.schedule_redraw_of(Surface::Pane);
            }
        } else {
            // A window of the mosaic that is not focused shows its
            // screen: redrawn (v0.17.0).
            if self.settings_ui.is_none() && self.visible_panes().contains(&tab_id) {
                self.schedule_redraw_of(self.window_of(tab_id));
            }
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            // Background tabs never trigger grid redraws. In classic mode
            // (without shell integration), mark Running on first output.
            let integrated = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_integrated();
            if !integrated
                && self
                    .tabs
                    .set_background_activity(tab_id, TabActivity::Running)
            {
                self.schedule_redraw();
            }
        }
    }

    /// A command of `tab_id` started or ended, or its folder changed.
    fn on_command_log(&mut self, tab_id: TabId) {
        self.on_task_log(tab_id);
        let is_active = self.tabs.active_id() == Some(tab_id);
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        tab.session.ack_command_log();
        log_command_log(&tab.session);
        let cwd = tab.session.cwd();
        let (running, running_cmd, finished, newly_finished) = {
            let log = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (mut newly_finished, last) = collect_finished(
                log.records(),
                tab.last_recorded_cmd_id,
                tab.private_cmd_id,
                tab.project_root.as_deref(),
            );
            tab.last_recorded_cmd_id = last;
            // A folder of the host is not a folder here (SPEC 36).
            if tab.session.ssh().is_some() {
                for finished in &mut newly_finished {
                    finished.cwd = None;
                }
            }
            if tab.private_cmd_id.is_some_and(|id| id <= last) {
                tab.private_cmd_id = None;
            }
            let running = log
                .records()
                .back()
                .is_some_and(|r| r.state == CommandState::Running);
            let running_cmd = log
                .records()
                .back()
                .filter(|r| r.state == CommandState::Running)
                .and_then(|r| r.command.clone());
            // Restored records (SPEC 14) finished in an earlier run.
            let finished = log
                .records()
                .iter()
                .rev()
                .find(|r| r.finished_at.is_some() && !r.origin.is_restored())
                .map(|r| (r.id, r.exit_code == Some(0)));
            (running, running_cmd, finished, newly_finished)
        };
        let remote_title = tab.session.ssh().and_then(|ssh| {
            let cwd = tab.session.remote_cwd()?;
            let host = if cwd.host.is_empty() {
                &ssh.target.host
            } else {
                &cwd.host
            };
            Some(crate::tabs::remote_title(host, &cwd.path))
        });
        let title_changed = tab.running_command != running_cmd || tab.remote_title != remote_title;
        tab.running_command = running_cmd;
        tab.remote_title = remote_title;
        let cwd_changed = cwd.is_some() && cwd != tab.cwd;
        if cwd_changed {
            tab.cwd = cwd.clone();
            // New cwd (`OSC 7`): known project root right away,
            // otherwise resolved by the suggest worker.
            if let Some(cwd) = &cwd {
                match self.suggest.project_root_of(cwd) {
                    Some(root) => tab.project_root = root.map(Path::to_path_buf),
                    None => tab.project_root = None,
                }
                self.suggest.preload(cwd);
            }
        }
        let finished_id = finished.map(|(id, _)| id);
        let cmd_finished = finished_id.is_some() && finished_id != tab.last_finished_cmd_id;
        if cmd_finished {
            tab.last_finished_cmd_id = finished_id;
        }
        // A stopped server leaves the Browser list (SPEC 14).
        let recheck = cmd_finished && !tab.ports.urls.is_empty();
        let mut chrome_changed = is_active || cwd_changed || title_changed;
        if title_changed && is_active {
            self.sync_window_title();
        }
        if !is_active {
            if let Some((_, ok)) = finished.filter(|_| cmd_finished) {
                chrome_changed |= self
                    .tabs
                    .set_background_activity(tab_id, TabActivity::Finished { ok });
            } else if running {
                chrome_changed |= self
                    .tabs
                    .set_background_activity(tab_id, TabActivity::Running);
            }
        }
        if let Some(cwd) = cwd
            && (cwd_changed || cmd_finished)
        {
            self.request_git_for(cwd, cmd_finished);
        }
        self.notify_long_commands(tab_id, &newly_finished);
        self.record_finished(newly_finished);
        if recheck {
            self.recheck_ports(tab_id);
        }
        if is_active && cwd_changed {
            self.sync_files_root(false);
        }
        if chrome_changed {
            self.schedule_redraw();
        }
    }

    /// The program of `tab_id` sets its title.
    fn on_osc_title(&mut self, tab_id: TabId, title: String) {
        let is_active = self.tabs.active_id() == Some(tab_id);
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        let normalized = (!title.trim().is_empty()).then_some(title);
        if tab.osc_title == normalized {
            return;
        }
        tab.osc_title = normalized;
        if is_active {
            self.sync_window_title();
        }
        self.schedule_redraw();
    }

    /// The program of `tab_id` gives its title back.
    fn on_osc_title_reset(&mut self, tab_id: TabId) {
        let is_active = self.tabs.active_id() == Some(tab_id);
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        if tab.osc_title.is_none() {
            return;
        }
        tab.osc_title = None;
        if is_active {
            self.sync_window_title();
        }
        self.schedule_redraw();
    }

    /// The bell of `tab_id`.
    fn on_bell(&mut self, tab_id: TabId) {
        let is_active = self.tabs.active_id() == Some(tab_id);
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        // A bell during the flash restarts it.
        tab.bell.show(Instant::now());
        if is_active {
            self.schedule_redraw();
        }
    }

    /// What the settings screen asked its worker for.
    fn on_settings_answer(&mut self, event: UserEvent) {
        match event {
            UserEvent::BundleInspected { path, preview } => match preview {
                Ok(preview) => {
                    if let Some(state) = &mut self.settings_ui {
                        state.import_preview = Some((path, preview));
                        self.schedule_redraw();
                    }
                }
                Err(err) => self.push_toast(ToastKind::Error, format!("Cannot import: {err}")),
            },
            UserEvent::ThemesLoaded { cards, warnings } => {
                if let Some(state) = &mut self.settings_ui {
                    state.themes = Some(cards);
                    state.theme_warnings = warnings;
                    self.schedule_redraw();
                }
            }
            UserEvent::SettingsValidated { seq, diagnostics } => {
                if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut())
                    && json.validated(seq, diagnostics)
                {
                    self.schedule_redraw();
                }
            }
            UserEvent::ConfigTextLoaded { text } => match text {
                Ok(text) => {
                    if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut()) {
                        json.disk_text_arrived(text, Instant::now());
                        self.schedule_redraw();
                    }
                }
                Err(err) => {
                    self.push_toast(ToastKind::Error, format!("Cannot read config.json: {err}"))
                }
            },
            UserEvent::SettingsJobDone { message, error } => {
                let kind = if error {
                    ToastKind::Error
                } else {
                    ToastKind::Info
                };
                self.push_toast(kind, message);
            }
            _ => {}
        }
    }

    /// The clipboard's text arrived for `target`.
    fn on_paste(&mut self, target: PasteTarget, text: String) {
        match target {
            PasteTarget::Pty => self.request_paste(text),
            // Ctrl+V with no text in the clipboard: `^V` for the program.
            PasteTarget::PtyOrLiteral if text.is_empty() => {
                if let Some(session) = self.active_session() {
                    session.write(&[0x16]);
                }
            }
            PasteTarget::PtyOrLiteral => self.request_paste(text),
            PasteTarget::ScmMessage => self.scm_message_paste(&text),
            PasteTarget::CodeEditor => self.editor_paste(&text),
            PasteTarget::ApiField => self.api_paste(&text),
            #[cfg(feature = "sql")]
            PasteTarget::SqlField => self.sql_paste(&text),
            PasteTarget::ViewerSearch => self.viewer_search_paste(&text),
            PasteTarget::SettingsField => {
                if let Some(state) = &mut self.settings_ui {
                    let outcome = state.paste_edit(&text);
                    self.run_settings_side_effects(outcome);
                }
            }
            PasteTarget::SettingsJson => {
                if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut()) {
                    json.paste(&text, Instant::now());
                    self.schedule_redraw();
                }
            }
            PasteTarget::InputEditor => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.paste(&text);
                    self.schedule_redraw();
                }
            }
            PasteTarget::UtilityInput => self.utility_paste(&text),
            PasteTarget::SearchQuery => self.paste_in_prompt(text),
        }
    }

    /// Pastes in the field that has the keyboard: its first line, but in a form
    /// of the palette.
    fn paste_in_prompt(&mut self, text: String) {
        let first_line = text.lines().next().unwrap_or_default();
        match &mut self.prompt {
            Prompt::Search => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.search.query.push_str(first_line);
                    self.run_search(SearchStep::Query);
                }
            }
            Prompt::RenameTab { text: buf, .. } => {
                buf.push_str(first_line);
                self.schedule_redraw();
            }
            Prompt::SidebarSearch | Prompt::FloatSearch => {
                let section = self.search_section();
                self.sidebar.filter_mut_for(section).push_str(first_line);
                self.files_filter_changed();
                self.schedule_redraw();
            }
            Prompt::BrowserUrl => {
                let line = first_line.to_owned();
                self.browser_url_paste(&line);
            }
            Prompt::ProjectSearch => self.project_search_paste(first_line),
            Prompt::Extensions(state) => {
                state.search.insert_str(first_line);
                state.search_changed();
                self.schedule_redraw();
            }
            Prompt::FilesInlineEdit => {
                self.files_inline_paste(first_line);
            }
            Prompt::Palette(p) if p.form.is_some() => {
                self.palette_type(text.trim_end_matches(['\n', '\r']));
            }
            Prompt::Palette(_) => self.palette_type(first_line),
            _ => {}
        }
    }

    /// `config.json` or a theme changed on disk.
    fn on_settings_reloaded(
        &mut self,
        mut settings: Box<Settings>,
        warnings: Vec<ConfigWarning>,
        changed_at: Instant,
    ) {
        for warning in &warnings {
            log::warn!("config: {warning}");
        }
        // A new auto-fetch interval starts its clock again.
        if settings.config.source_control.auto_fetch_minutes
            != self.settings.config.source_control.auto_fetch_minutes
        {
            self.auto_fetch.reset();
        }
        if settings.config.code_editor.theme != self.settings.config.code_editor.theme
            && let Some(worker) = &self.settings_worker
        {
            worker.send(SettingsJob::LoadCodeThemes);
        }
        self.reload_extensions(&mut settings, changed_at);
        settings.config.remote.enabled &= !self.remote_held(settings.config.remote.enabled);
        // What is on may differ from the file.
        settings.keymap = super::extensions_ui::keymap_of(&settings.config, self.extensions);
        if self.apply_settings(*settings, changed_at)
            && let Some(text) = notice_text(&warnings)
        {
            self.push_toast(ToastKind::Warning, text);
        }
        self.on_editor_lint_config_changed();
        if let Some(state) = &mut self.settings_ui {
            state.set_values(serde_json::to_value(&self.settings.config).unwrap_or_default());
            // A theme file may have changed: refresh the gallery.
            if let Some(worker) = &self.settings_worker {
                worker.send(SettingsJob::LoadThemes);
                // And config.json may differ from the editor's copy.
                if state.json.is_some() {
                    worker.send(SettingsJob::LoadConfigText);
                }
            }
            self.schedule_redraw();
        }
    }

    /// The history and the statistics are read.
    fn on_history_loaded(&mut self, history: History, stats: Stats, warnings: Vec<String>) {
        let paused = self.suggest.history().is_paused();
        *self.suggest.history_mut() = history;
        self.suggest.history_mut().set_paused(paused);
        self.stats = stats;
        // Commands recorded before the load were already sent to the
        // store (which applies them after loading): replay them here.
        if !self.history_loaded {
            self.history_loaded = true;
            for cmd in std::mem::take(&mut self.preload_records) {
                self.suggest.history_mut().record(&cmd);
                self.stats.record(&cmd);
            }
        }
        self.reset_history_search();
        for warning in warnings {
            self.push_toast(ToastKind::Warning, warning);
        }
    }

    /// The code themes are read.
    fn on_code_themes(&mut self, themes: Vec<CodeTheme>, warnings: Vec<ConfigWarning>) {
        for warning in &warnings {
            log::warn!("code theme: {warning}");
        }
        if let Some(text) = notice_text(&warnings) {
            self.push_toast(ToastKind::Warning, text);
        }
        if let Some(state) = &mut self.settings_ui {
            state.code_themes = Some(themes.clone());
        }
        self.code_themes = themes;
        self.refresh_code_colors();
        self.schedule_redraw();
    }

    /// The git status of `cwd` arrived.
    fn on_git_status(
        &mut self,
        generation: u64,
        cwd: PathBuf,
        status: Option<GitStatus>,
        refs: Option<Vec<String>>,
    ) {
        self.bench_scm_answer(super::bench_scm::GitAnswer::Status);
        if generation >= self.git_generation {
            self.git_generation = generation;
        }
        if self.tabs.update_git_status_for_cwd(&cwd, status) {
            self.schedule_redraw();
        }
        if let Some(refs) = refs
            && let Some(Some(root)) = self.suggest.project_root_of(&cwd)
        {
            let root = root.to_path_buf();
            self.suggest.set_git_refs(root, refs);
        }
    }

    /// The project that `cwd` belongs to.
    fn on_project_root(&mut self, cwd: PathBuf, root: Option<PathBuf>) {
        self.files_repo_root_resolved(&cwd, root.as_ref());
        for tab in self.tabs.tabs_mut() {
            if tab.cwd.as_deref() == Some(cwd.as_path()) {
                tab.project_root.clone_from(&root);
            }
        }
        if let Some(root) = &root
            && self.bench.is_none()
        {
            self.git_worker.request_refs(root.clone());
        }
        self.suggest.set_project_root(cwd, root);
    }

    /// A language server was installed, removed or checked.
    fn on_extensions(
        &mut self,
        statuses: Vec<ExtensionStatus>,
        toast: Option<(String, bool)>,
        ended: Option<EndedJob>,
    ) {
        if let Some(job) = ended {
            self.tools.running.remove(job.id);
            if job.install {
                self.lsp_install_ended(job.id, job.missing);
            }
        }
        self.tools.statuses = statuses;
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(crate::lsp::manager::LspCommand::ClearCache);
        }
        // If an extension was just installed, immediately start LSP for already-open tabs!
        if let Some((msg, is_err)) = toast {
            if !is_err && msg.starts_with("Installed ") {
                self.lsp_reopen_open_tabs();
            }
            self.push_toast(
                if is_err {
                    ToastKind::Warning
                } else {
                    ToastKind::Info
                },
                msg,
            );
        }
        self.schedule_redraw();
    }

    /// The shell of a new tab runs: it goes to its group.
    fn on_tab_spawned(
        &mut self,
        id: TabId,
        profile: Profile,
        mut session: Box<TermSession>,
        initial_cwd: Option<PathBuf>,
    ) {
        if let Some((_, windows)) = self.closes_after_spawn.take_if(|(tab, _)| *tab == id) {
            self.pending_force_closes.extend(windows);
        }
        let size = self.current_term_size();
        session.resize(size);
        // SSH turned off while it was starting.
        self.ssh_stop_late(&mut session);
        let mut tab = Tab::new(id, *session, profile, initial_cwd);
        // Asked from the phone: no change of focus or view (SPEC 29).
        if self.take_remote_spawn(id) {
            tab.group = self.spawn_groups.remove(&id).unwrap_or(tab.group);
            let index = self.group_end(tab.group);
            self.tabs.insert_at(index, tab);
            self.tidy_groups();
            self.relayout();
            self.schedule_redraw();
            return;
        }
        // «Run in Terminal»: the command, typed ahead of the prompt.
        if let Some(command) = self.spawn_commands.remove(&id) {
            tab.session.write(format!("{command}\r").as_bytes());
        }
        tab.task = self.pending_tasks.remove(&id).map(Box::new);
        tab.group = match self.spawn_groups.remove(&id) {
            Some(group) => group,
            None => self.current_group(),
        };
        self.mosaic.app_focus = false;
        let Some(tab) = self.place_spawned(tab) else {
            self.relayout();
            return;
        };
        if let Some(pending) = self.take_pending_restore(id) {
            self.place_restored_tab(tab, &pending);
            self.schedule_redraw();
        } else {
            // After the last window of its group.
            let index = self.group_end(tab.group);
            self.tabs.insert_at(index, tab);
            self.tabs.activate_id(id);
            self.on_active_tab_changed();
        }
        self.tidy_groups();
        self.relayout();
        self.bench_perf_on_tab_spawned(Instant::now());
    }

    /// The CPU and the memory xlr8 uses, for the status line.
    fn on_app_usage(&mut self, usage: crate::usage::AppUsage) {
        if self.settings.config.ui.show_app_usage {
            let changed = self.app_usage.is_none_or(|prev| !prev.same_display(&usage));
            self.app_usage = Some(usage);
            if changed && self.settings_ui.is_none() {
                let alone = self.redraw_at.is_none();
                self.schedule_redraw_of(Surface::StatusBar);
                self.usage_frame = alone;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::TabId;

    #[test]
    fn only_some_events_save_the_session_or_redraw_the_detached_windows() {
        let id = TabId(1);
        let title = UserEvent::Title(id, "x".to_owned());
        assert!(changes_session(&title) && may_change_detached(&title));
        assert!(changes_session(&UserEvent::CommandLogChanged(id)));
        assert!(changes_session(&UserEvent::ResetTitle(id)));
        let output = UserEvent::PtyOutput(id);
        assert!(!changes_session(&output) && !may_change_detached(&output));
        let bell = UserEvent::Bell(id);
        assert!(!changes_session(&bell) && may_change_detached(&bell));
    }
}
