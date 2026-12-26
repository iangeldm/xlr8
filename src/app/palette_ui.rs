//! The palette modal as the app sees it: opening, keys and running what was
//! picked (SPEC 07, SPEC 32).

use super::tabs_ui::SpawnSlot;
use super::*;
use crate::files::ops::{ALREADY_EXISTS, FsOpKind, FsOpOutcome};
use crate::files::worker::{FsRequest, FsWorker};
use crate::input::reach::Reach;
use crate::project::ProjectEvent;
use crate::project::commands::upsert;
use crate::project::files::{FileIndex, QUICK_INDEX, new_entry};
use crate::project::recent::{self, QuickOpenFile};
use crate::ui::palette::{command_entry, file_entry, header_entry};
use crate::ui::palette_form::{Form, FormKind};
use crate::ui::settings::controls::EditOutcome;

impl App {
    /// Opens the quick search modal in `mode`.
    pub(super) fn open_palette(&mut self, mode: PaletteMode) {
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        let entries = self.palette_entries(mode);
        let mut state = PaletteState::new(mode, entries);
        state.root = self.search_root();
        self.prompt = Prompt::Palette(Box::new(state));
        self.palette_entered(mode);
        self.schedule_redraw();
    }

    /// Shows another mode in the open modal.
    fn palette_switch(&mut self, mode: PaletteMode) {
        let entries = self.palette_entries(mode);
        if let Prompt::Palette(p) = &mut self.prompt {
            p.switch(mode, entries);
            self.palette_entered(mode);
            self.schedule_redraw();
        }
    }

    /// Starts what the mode needs: the user's themes, or the file index.
    fn palette_entered(&mut self, mode: PaletteMode) {
        self.request_recents();
        let target = self.run_target().map(|id| {
            let at = self.tabs.index_of(id).unwrap_or_default();
            format!("Terminal {}", at + 1)
        });
        let commands = match mode {
            PaletteMode::Run => self.ranked_commands(),
            _ => Vec::new(),
        };
        if let Prompt::Palette(p) = &mut self.prompt {
            p.target = target;
            p.commands = commands;
        }
        match mode {
            PaletteMode::Actions => {
                self.scan_ssh();
                self.request_themes();
                self.request_palette_commands();
            }
            PaletteMode::Files => self.start_quick_index(),
            PaletteMode::Run
            | PaletteMode::Create { .. }
            | PaletteMode::Form
            | PaletteMode::Utility => {}
        }
    }

    /// The history's one-line commands by frecency in the project.
    fn ranked_commands(&self) -> Vec<String> {
        let root = self.search_root();
        let now = unix_secs(std::time::SystemTime::now());
        let mut ranked: Vec<(f64, &str)> = self
            .suggest
            .history()
            .entries()
            .iter()
            .filter(|e| !e.is_multiline())
            .map(|e| (e.score(now, root.as_deref()), e.command.as_str()))
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        ranked.into_iter().map(|(_, c)| c.to_owned()).collect()
    }

    /// The focused terminal, when its shell is waiting for a command.
    fn run_target(&self) -> Option<TabId> {
        let id = self.search_terminal()?.id;
        self.at_prompt(id).then_some(id)
    }

    /// Runs `command` in the focused terminal, or in a new one at the
    /// project's root when it is busy, has no integration or `new` asks.
    /// The input editor's draft stays.
    pub(super) fn run_command_line(&mut self, command: &str, new: bool) -> Option<TabId> {
        match self.run_target().filter(|_| !new) {
            Some(id) => {
                self.send_command(id, command);
                if self.tabs.active_id() != Some(id) && self.tabs.activate_id(id) {
                    self.on_active_tab_changed();
                }
                Some(id)
            }
            None => {
                let root = self.search_root();
                Some(self.spawn_running(command, root, None))
            }
        }
    }

    /// Types `command` at `id`'s prompt and runs it.
    pub(super) fn send_command(&mut self, id: TabId, command: &str) {
        let vh = self.block_viewport_rect().h;
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let bracketed = tab.session.mode().contains(TermMode::BRACKETED_PASTE);
        let shell = tab.profile.kind();
        let mut bytes = format_for_pty(command, bracketed, shell);
        guard_after_resize(&mut bytes, shell, tab.session.take_resized());
        tab.session.write(&bytes);
        tab.blocks.scroll_to_bottom(vh);
        self.schedule_redraw();
    }

    /// A new terminal in `cwd` that runs `command` as soon as it is up.
    pub(super) fn spawn_running(
        &mut self,
        command: &str,
        cwd: Option<PathBuf>,
        title: Option<String>,
    ) -> TabId {
        let profile = self.default_profile();
        let group = self.current_group();
        let slot = SpawnSlot {
            index: self.group_end(group),
            custom_title: title,
        };
        self.next_spawn_command = Some(command.to_owned());
        self.spawn_tab_at(profile, cwd, slot)
    }

    /// The git root of the focused terminal's folder, else the folder. With
    /// a file window focused, the last focused terminal's.
    pub(super) fn search_root(&self) -> Option<PathBuf> {
        let tab = self.search_terminal()?;
        tab.project_root.clone().or_else(|| tab.cwd.clone())
    }

    pub(super) fn search_terminal(&self) -> Option<&Tab> {
        let terminal = |t: &&Tab| t.view.is_terminal();
        self.active_tab()
            .filter(terminal)
            .or_else(|| {
                self.terminal_mru
                    .iter()
                    .find_map(|&id| self.tabs.get(id).filter(terminal))
            })
            .or_else(|| self.tabs.tabs().iter().find(terminal))
    }

    /// Indexes the project once per opening of the modal.
    fn start_quick_index(&mut self) {
        let opts = self.walk_opts();
        let Prompt::Palette(p) = &mut self.prompt else {
            return;
        };
        let Some(root) = p.root.clone().filter(|_| p.index.is_none()) else {
            return;
        };
        self.quick_generation += 1;
        let generation = QUICK_INDEX | self.quick_generation;
        let worker = FsWorker::spawn(self.proxy.clone());
        worker.request(FsRequest::BuildIndex {
            generation,
            root,
            opts,
        });
        p.index = Some(FileIndex::new(generation, Some(worker)));
    }

    /// `IndexProgress` of the quick search's walk.
    pub(super) fn on_quick_index(
        &mut self,
        generation: u64,
        paths: Vec<String>,
        done: bool,
        truncated: bool,
    ) {
        let Prompt::Palette(p) = &mut self.prompt else {
            return;
        };
        let Some(index) = p.index.as_mut().filter(|i| i.generation == generation) else {
            return;
        };
        index.paths.extend(paths);
        index.done = done;
        index.truncated = truncated;
        // At most every 100 ms while indexing.
        let now = Instant::now();
        let due = index
            .shown_at
            .is_none_or(|at| now.duration_since(at) >= Duration::from_millis(100));
        if done || due {
            index.shown_at = Some(now);
            p.refresh_files();
            self.schedule_redraw();
        }
    }

    fn palette_entries(&self, mode: PaletteMode) -> Vec<PaletteEntry> {
        match mode {
            PaletteMode::Actions => self.action_entries(),
            PaletteMode::Files
            | PaletteMode::Run
            | PaletteMode::Create { .. }
            | PaletteMode::Form
            | PaletteMode::Utility => Vec::new(),
        }
    }

    /// Typed or pasted text: it goes to the field, whatever had the focus.
    pub(super) fn palette_type(&mut self, text: &str) {
        let Prompt::Palette(p) = &mut self.prompt else {
            return;
        };
        if let Some(form) = &mut p.form {
            if text.contains(['\n', '\r']) {
                form.error = Some("A value cannot have line breaks".to_owned());
                self.schedule_redraw();
            } else if let Some(field) = form.fields.get_mut(form.focus) {
                field.edit.insert_str(text);
                form.edited();
                self.schedule_redraw();
            }
            return;
        }
        if p.query.is_empty()
            && !matches!(p.mode, PaletteMode::Create { .. })
            && let Some(mode) = PaletteMode::from_prefix(text)
        {
            self.palette_switch(mode);
            return;
        }
        p.button = None;
        p.query.push_str(text);
        p.refilter();
        self.schedule_redraw();
    }

    /// One of the direct buttons, clicked or with `Enter`.
    pub(super) fn palette_press(&mut self, button: PaletteButton, event_loop: &ActiveEventLoop) {
        match button {
            PaletteButton::NewFile => self.palette_switch(PaletteMode::Create { folder: false }),
            PaletteButton::NewFolder => self.palette_switch(PaletteMode::Create { folder: true }),
            PaletteButton::RunCommand => self.palette_switch(PaletteMode::Run),
            PaletteButton::NewTerminal | PaletteButton::Settings => {
                self.prompt = Prompt::None;
                let action = if button == PaletteButton::NewTerminal {
                    Action::NewTab
                } else {
                    Action::OpenSettings
                };
                self.perform(action, event_loop);
                self.schedule_redraw();
            }
        }
    }

    /// Everything the Actions mode lists.
    fn palette_has_sql_window(&self) -> bool {
        #[cfg(feature = "sql")]
        return self.sql_active().is_some();
        #[cfg(not(feature = "sql"))]
        false
    }

    pub(super) fn action_entries(&self) -> Vec<PaletteEntry> {
        let platform = Platform::current();
        let mut entries = Vec::new();

        // 1. Actions (showing their current formatted shortcut).
        for action in Action::ALL {
            if matches!(action, Action::OpenPalette | Action::QuickOpen) || !action.is_available() {
                continue;
            }
            if action.is_sql_window() && !self.palette_has_sql_window() {
                continue;
            }
            if action == Action::ApiSend && self.api_active().is_none() {
                continue;
            }
            let icon = match action {
                Action::NewTab | Action::NewTabWithProfile => Icon::Plus,
                Action::CloseTab => Icon::Close,
                Action::OpenSearch => Icon::Search,
                Action::ToggleSidebar => Icon::PanelLeft,
                Action::ToggleFiles | Action::FilesNewFile | Action::FilesNewFolder => Icon::Folder,
                Action::OpenBrowser => Icon::Globe,
                Action::OpenInEditor
                | Action::EditorSave
                | Action::EditorSaveAll
                | Action::EditorCloseTab
                | Action::EditorFindReplace
                | Action::EditorToggleComment
                | Action::EditorFold
                | Action::EditorUnfold
                | Action::EditorFoldAll
                | Action::EditorUnfoldAll
                | Action::EditorWordWrap
                | Action::EditorNextProblem
                | Action::EditorPrevProblem
                | Action::EditorToggleProblems
                | Action::EditorFormat
                | Action::EditorRunLinter
                | Action::EditorTriggerCompletion
                | Action::EditorEditColor
                | Action::ViewerZoomFit
                | Action::ViewerZoomActual
                | Action::ViewerTogglePreview
                | Action::ViewerToggleDetails => Icon::FileCode,
                Action::OpenChanges
                | Action::GitCommit
                | Action::GitCheckout
                | Action::GitSync
                | Action::GitFetch
                | Action::GitGenerateMessage
                | Action::GitOutput => Icon::GitBranch,
                Action::ClearSavedSession => Icon::History,
                Action::Copy | Action::CopyOrInterrupt => Icon::Copy,
                Action::Paste | Action::PasteOrLiteral => Icon::Copy,
                _ => Icon::Terminal,
            };
            let title = match action {
                Action::PauseHistory if self.suggest.history().is_paused() => "Resume history",
                _ => action.label(),
            };
            let icon = match action {
                Action::OpenStats
                | Action::PauseHistory
                | Action::ClearHistory
                | Action::ResetStats => Icon::Chart,
                Action::HistorySearch => Icon::Search,
                Action::OpenSettings => Icon::Settings,
                Action::OpenExtensions => Icon::Blocks,
                _ => icon,
            };
            entries.push(PaletteEntry {
                kind: PaletteKind::Action(action),
                category: "Action",
                title: title.to_owned(),
                detail: None,
                shortcut: self.settings.keymap.combo_label(action, platform),
                icon,
            });
        }

        for (what, title) in [
            (api_ui::PaletteApi::NewEndpoint, "API: New Endpoint"),
            (api_ui::PaletteApi::Import, "API: Import\u{2026}"),
            (api_ui::PaletteApi::Environment, "API: Change Environment"),
        ] {
            entries.push(PaletteEntry {
                kind: PaletteKind::Api(what),
                category: "Action",
                title: title.to_owned(),
                detail: None,
                shortcut: None,
                icon: Icon::Send,
            });
        }
        #[cfg(feature = "sql")]
        for (what, title) in [
            (super::PaletteSql::NewQuery, "SQL: New Query"),
            (super::PaletteSql::NewConnection, "SQL: New Connection"),
            (super::PaletteSql::Cancel, "SQL: Cancel"),
        ] {
            if what == super::PaletteSql::Cancel && !self.palette_has_sql_window() {
                continue;
            }
            entries.push(PaletteEntry {
                kind: PaletteKind::Sql(what),
                category: "Action",
                title: title.to_owned(),
                detail: None,
                shortcut: None,
                icon: Icon::Database,
            });
        }
        entries.push(PaletteEntry {
            kind: PaletteKind::SettingsPage(SettingsPage::Themes),
            category: "Action",
            title: "Theme gallery".to_owned(),
            detail: None,
            shortcut: None,
            icon: Icon::Settings,
        });
        for command in crate::ui::palette::GitCommand::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Git(command),
                category: "Action",
                title: command.title().to_owned(),
                detail: None,
                shortcut: None,
                icon: Icon::GitBranch,
            });
        }
        for command in FilesCommand::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Files(command),
                category: "Action",
                title: command.title().to_owned(),
                detail: None,
                shortcut: match command {
                    // Fixed key of the diff view (not in `keybindings`).
                    FilesCommand::ToggleDiffLayout => Some(bindings::format_combo_label(
                        (bindings::KeyId::Char('v'), bindings::ModMask::ALT),
                        platform,
                    )),
                    _ => None,
                },
                icon: match command {
                    FilesCommand::OpenFolderInEditor => Icon::FileCode,
                    FilesCommand::RevealCurrentFolder => Icon::FolderOpen,
                    FilesCommand::ToggleDiffLayout => Icon::GitBranch,
                    FilesCommand::ManageSnippets => Icon::FileCode,
                    FilesCommand::RestartLanguageServer => Icon::RotateCw,
                    FilesCommand::StopAllLanguageServers => Icon::Close,
                    FilesCommand::GoToDefinition => Icon::FileCode,
                    FilesCommand::QuickFix => Icon::Check,
                },
            });
        }
        entries.push(PaletteEntry {
            kind: PaletteKind::OpenPort,
            category: "Action",
            title: "Open Port or URL in Browser…".to_owned(),
            detail: None,
            shortcut: None,
            icon: Icon::Globe,
        });
        for command in crate::ui::palette::BrowserCommand::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Browser(command),
                category: "Action",
                title: command.title().to_owned(),
                detail: None,
                shortcut: None,
                icon: command.icon(),
            });
        }
        for kind in crate::utilities::UtilityKind::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Utility(kind),
                category: "Utility",
                title: kind.title().to_owned(),
                detail: None,
                shortcut: None,
                icon: Icon::FileCode,
            });
        }
        entries.push(PaletteEntry {
            kind: PaletteKind::ShowWelcome,
            category: "Action",
            title: "Show welcome".to_owned(),
            detail: None,
            shortcut: None,
            icon: Icon::Info,
        });

        entries.push(PaletteEntry {
            kind: PaletteKind::ClearRecents,
            category: "Action",
            title: "Clear Recent Items".to_owned(),
            detail: None,
            shortcut: None,
            icon: Icon::Trash,
        });
        for page in SettingsPage::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::SettingsPage(page),
                category: "Action",
                title: format!("Settings: {}", page.title()),
                detail: None,
                shortcut: None,
                icon: Icon::Settings,
            });
        }

        // 2. Open tabs.
        let active_id = self.tabs.active_id();
        for (i, tab) in self.tabs.tabs().iter().enumerate() {
            entries.push(PaletteEntry {
                kind: PaletteKind::Tab(tab.id),
                category: "Tab",
                title: format!("{}: {}", i + 1, tab.display_title()),
                detail: None,
                shortcut: (Some(tab.id) == active_id).then(|| "Active".to_owned()),
                icon: statusbar::profile_icon(Some(&tab.profile)),
            });
        }

        // 3. Visible shell profiles, then the SSH ones.
        let (ssh, local): (Vec<_>, Vec<_>) = self
            .visible_profiles()
            .into_iter()
            .partition(|p| p.ssh.is_some());
        for profile in local {
            let icon = statusbar::profile_icon(Some(&profile));
            entries.push(PaletteEntry {
                kind: PaletteKind::Profile(profile.name.clone()),
                category: "Profile",
                title: format!("New Tab: {}", profile.name),
                detail: None,
                shortcut: None,
                icon,
            });
        }

        entries.extend(ssh.into_iter().map(crate::ui::palette::ssh_entry));

        // 4. Themes: the bundled ones now; the user's `themes/*.json`
        // arrive from `project-io`, which reads the folder.
        for name in theme::list_available(None) {
            entries.push(self.theme_entry(name));
        }
        entries.retain(|e| {
            e.kind
                .extension()
                .is_none_or(|extension| self.extension_on(extension))
        });
        entries
    }

    fn theme_entry(&self, name: String) -> PaletteEntry {
        let active = name.eq_ignore_ascii_case(&self.settings.theme.name);
        PaletteEntry {
            kind: PaletteKind::Theme(name.clone()),
            category: "Theme",
            title: name,
            detail: None,
            shortcut: active.then(|| "Active".to_owned()),
            icon: Icon::Settings,
        }
    }

    pub(super) fn recent_path(&self) -> Option<PathBuf> {
        // The benches never write the user's recent items.
        let data_dir = self.data_dir.as_deref().filter(|_| self.bench.is_none());
        data_dir.map(recent::path)
    }

    fn request_recents(&self) {
        let Some(path) = self.recent_path() else {
            // Nothing is remembered; the open terminals still show.
            let proxy = self.proxy.clone();
            let event = ProjectEvent::Recents(Box::default());
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
            return;
        };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let file = recent::load(&path).file;
            let event = ProjectEvent::Recents(Box::new(file));
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    /// Changes `quick-open.json` on `project-io`.
    pub(super) fn record_recent(&self, change: impl FnOnce(&mut QuickOpenFile) + Send + 'static) {
        if let Some(path) = self.recent_path() {
            self.project_io
                .submit(move || recent::update(&path, change));
        }
    }

    /// A file opened from anywhere counts, when it is in the focused
    /// terminal's project.
    pub(super) fn record_recent_file(&self, path: &Path) {
        let Some(root) = self.search_root() else {
            return;
        };
        let Some(file) = relative_slashes(path, &root) else {
            return;
        };
        self.record_recent(move |f| f.add_file(&root, &file));
    }

    /// The groups of the current mode (SPEC 32 A.5), empty ones left out.
    fn show_recents(&mut self, file: &QuickOpenFile) {
        let Prompt::Palette(p) = &self.prompt else {
            return;
        };
        let files: Vec<String> = p
            .root
            .as_deref()
            .and_then(|root| file.project(root))
            .map(|p| p.files.clone())
            .unwrap_or_default();
        let recent_files = || {
            files
                .iter()
                .take(RECENT_ROWS)
                .map(|f| file_entry(f))
                .collect()
        };
        let actions = || {
            let all = self.action_entries();
            file.actions
                .iter()
                .filter_map(|name| Action::from_name(name))
                .filter_map(|action| {
                    all.iter()
                        .find(|e| e.kind == PaletteKind::Action(action))
                        .cloned()
                })
                .take(RECENT_ROWS)
                .collect::<Vec<_>>()
        };
        let commands = || {
            self.recent_commands(p.root.as_deref())
                .into_iter()
                .map(command_entry)
                .collect::<Vec<_>>()
        };
        let groups: Vec<(&str, Vec<PaletteEntry>)> = match p.mode {
            PaletteMode::Files => vec![
                ("Recent Files", recent_files()),
                ("Recent Commands", commands()),
                ("Terminals", self.terminal_entries()),
                ("Recent Actions", actions()),
            ],
            PaletteMode::Actions => vec![
                ("Recent Actions", actions()),
                ("Recent Files", recent_files()),
                ("Recent Commands", commands()),
                ("Terminals", self.terminal_entries()),
            ],
            PaletteMode::Run => vec![("Recent Commands", commands())],
            PaletteMode::Create { .. } | PaletteMode::Form | PaletteMode::Utility => Vec::new(),
        };
        let mut rows = Vec::new();
        for (title, group) in groups {
            if !group.is_empty() {
                rows.push(header_entry(title));
                rows.extend(group);
            }
        }
        if p.mode == PaletteMode::Actions && !rows.is_empty() {
            rows.push(header_entry("All Actions"));
        }
        if let Prompt::Palette(p) = &mut self.prompt {
            p.set_recents(rows, files);
            self.schedule_redraw();
        }
    }

    /// The history's newest commands, the project's first.
    fn recent_commands(&self, root: Option<&Path>) -> Vec<&str> {
        let history = self.suggest.history();
        let mut here: Vec<(u64, &str)> = history
            .entries()
            .iter()
            .filter(|e| !e.is_multiline())
            .filter_map(|e| {
                let used = e.projects.iter().find(|p| Some(p.root.as_path()) == root)?;
                Some((used.last_used, e.command.as_str()))
            })
            .collect();
        here.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut out: Vec<&str> = here.into_iter().map(|(_, c)| c).take(RECENT_ROWS).collect();
        for command in history.by_recency() {
            if out.len() == RECENT_ROWS {
                break;
            }
            if !command.contains('\n') && !out.contains(&command) {
                out.push(command);
            }
        }
        out
    }

    /// The open terminals, the last focused first.
    fn terminal_entries(&self) -> Vec<PaletteEntry> {
        let mut tabs: Vec<&Tab> = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| t.view.is_terminal())
            .collect();
        tabs.sort_by_key(|t| {
            self.terminal_mru
                .iter()
                .position(|&id| id == t.id)
                .unwrap_or(usize::MAX)
        });
        tabs.into_iter()
            .take(RECENT_ROWS)
            .map(|tab| PaletteEntry {
                kind: PaletteKind::Tab(tab.id),
                category: "",
                title: tab.display_title(),
                detail: None,
                shortcut: None,
                icon: statusbar::profile_icon(Some(&tab.profile)),
            })
            .collect()
    }

    /// Lists the user's themes on `project-io`.
    fn request_themes(&self) {
        let Some(dir) = self.themes_dir.clone() else {
            return;
        };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let names = theme::list_available(Some(&dir));
            let event = ProjectEvent::Themes(names);
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_project_event(&mut self, event: ProjectEvent) {
        match event {
            ProjectEvent::Recents(file) => self.show_recents(&file),
            ProjectEvent::Tasks { generation, tasks } => self.on_tasks(generation, *tasks),
            ProjectEvent::Ports { generation, result } => self.on_ports(generation, result),
            ProjectEvent::Env { generation, view } => self.on_env(generation, *view),
            ProjectEvent::ApiEnv { repo, keys } => self.on_api_env(repo, keys),
            ProjectEvent::EnvRun { line, root, values } => self.on_env_run(&line, root, values),
            ProjectEvent::EnvValue {
                generation,
                file,
                key,
                value,
                copy,
            } => self.on_env_value(generation, &file, key, value, copy),
            ProjectEvent::Alerts { generation, found } => self.on_alerts(generation, found),
            ProjectEvent::EnvSaved { key, result } => self.on_env_saved(&key, result),
            ProjectEvent::Killed {
                generation,
                pid,
                result,
            } => self.on_killed(generation, pid, result),
            ProjectEvent::Commands {
                generation,
                list,
                error,
                approved,
            } => self.on_commands(generation, *list, error, approved),
            ProjectEvent::PaletteCommands {
                root,
                list,
                approved,
                tasks,
            } => {
                if let Prompt::Palette(p) = &mut self.prompt
                    && p.mode == PaletteMode::Actions
                    && p.root.as_ref() == Some(&root)
                {
                    let tasks = tasks.groups.into_iter().flat_map(|g| g.tasks).collect();
                    p.set_saved(*list, approved, tasks);
                    self.schedule_redraw();
                }
            }
            ProjectEvent::Utility { generation, result } => {
                self.on_utility(generation, result);
            }
            ProjectEvent::Themes(names) => {
                let new: Vec<PaletteEntry> = match &self.prompt {
                    Prompt::Palette(p) if p.mode == PaletteMode::Actions => names
                        .into_iter()
                        .filter(|name| !p.has_theme(name))
                        .map(|name| self.theme_entry(name))
                        .collect(),
                    _ => return,
                };
                if let Prompt::Palette(p) = &mut self.prompt
                    && !new.is_empty()
                {
                    p.extend(new);
                    self.schedule_redraw();
                }
            }
        }
    }

    /// Creates what was typed under the project's root; a refused path
    /// keeps the modal open with the reason under the field.
    fn palette_create(&mut self, typed: &str, folder: bool) {
        let Prompt::Palette(p) = &mut self.prompt else {
            return;
        };
        let Some(root) = p.root.clone() else {
            return;
        };
        match new_entry(typed, folder) {
            Ok((rel, folder)) => {
                self.prompt = Prompt::None;
                let path = root.join(rel);
                let request = QUICK_INDEX | self.next_files_op_id();
                self.quick_create = Some((request, path.clone()));
                self.send_fs_request(if folder {
                    FsRequest::CreateDir { request, path }
                } else {
                    FsRequest::CreateFile { request, path }
                });
            }
            Err(reason) => p.error = Some(reason),
        }
        self.schedule_redraw();
    }

    /// `FsOpDone` of the modal's creation: a file that already exists is
    /// opened as it is.
    pub(super) fn on_quick_create(&mut self, kind: FsOpKind, result: &Result<FsOpOutcome, String>) {
        let Some((_, path)) = self.quick_create.take() else {
            return;
        };
        if kind == FsOpKind::CreateFile
            && result
                .as_ref()
                .is_err_and(|e| e.starts_with(ALREADY_EXISTS))
        {
            self.open_file(path);
        }
    }

    /// Runs the selected row and closes the modal.
    pub(super) fn palette_run(&mut self, event_loop: &ActiveEventLoop, new_terminal: bool) {
        if let Prompt::Palette(p) = &self.prompt {
            let create = match (p.mode, p.selected_entry().map(|e| &e.kind)) {
                (PaletteMode::Create { folder }, _) => Some((p.query.clone(), folder)),
                (_, Some(PaletteKind::Create(typed))) => Some((typed.clone(), false)),
                _ => None,
            };
            if let Some((typed, folder)) = create {
                self.palette_create(&typed, folder);
                return;
            }
        }
        let Prompt::Palette(p) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        match p.selected_entry().map(|e| e.kind.clone()) {
            Some(PaletteKind::Task(i)) => {
                if let Some(task) = p.tasks.get(i) {
                    self.activate_task(task.clone());
                }
            }
            Some(PaletteKind::Command(i)) => {
                if let Some((scope, command)) = p.saved.commands.get(i).cloned() {
                    let approved = p.approved.get(&command.id).copied();
                    self.run_saved(scope, command, approved, new_terminal);
                }
            }
            Some(PaletteKind::Run(command)) => {
                self.run_typed(&command, new_terminal);
            }
            Some(PaletteKind::Utility(kind)) => self.open_utility(kind),
            Some(PaletteKind::File(file)) => {
                if let Some(root) = p.root {
                    let path = root.join(&file);
                    // A recent file that is gone leaves the list.
                    let gone = path.clone();
                    self.record_recent(move |f| {
                        if !gone.exists() {
                            f.remove_file(&root, &file);
                        }
                    });
                    self.open_file(path);
                }
            }
            Some(PaletteKind::Action(action)) => {
                self.record_recent(move |f| f.add_action(action.name()));
                self.perform(action, event_loop);
            }
            Some(kind) => self.execute_palette_kind(kind, event_loop),
            None => {}
        }
        self.schedule_redraw();
    }

    /// Executes an item selected from the command palette.
    pub(super) fn execute_palette_kind(&mut self, kind: PaletteKind, event_loop: &ActiveEventLoop) {
        match kind {
            PaletteKind::Action(action) => {
                self.perform(action, event_loop);
            }
            // `palette_run` opens files: it needs the modal's root.
            PaletteKind::File(_)
            | PaletteKind::Header
            | PaletteKind::Create(_)
            | PaletteKind::Command(_)
            | PaletteKind::Task(_) => {}
            PaletteKind::Run(_) => {}
            PaletteKind::ClearRecents => {
                self.record_recent(QuickOpenFile::clear_recents);
            }
            PaletteKind::Api(what) => self.api_palette(what),
            #[cfg(feature = "sql")]
            PaletteKind::Sql(what) => self.sql_palette(what),
            PaletteKind::Utility(kind) => self.open_utility(kind),
            PaletteKind::Tab(id) => {
                if self.tabs.activate_id(id) {
                    self.on_active_tab_changed();
                }
            }
            PaletteKind::Profile(name) => {
                if let Some(profile) = self
                    .visible_profiles()
                    .into_iter()
                    .find(|p| p.name.eq_ignore_ascii_case(&name))
                {
                    self.spawn_tab(profile);
                }
            }
            PaletteKind::Ssh(profile) => {
                if profile.command.as_os_str().is_empty() {
                    self.no_ssh_notice();
                } else {
                    self.spawn_tab(*profile);
                }
            }
            PaletteKind::Theme(name) => {
                let mut warnings = Vec::new();
                let mut resolved = theme::resolve(&name, self.themes_dir.as_deref(), &mut warnings);
                self.settings.config.appearance.apply(&mut resolved);
                for w in &warnings {
                    log::warn!("theme: {w}");
                }
                self.settings.theme = resolved;
                self.refresh_code_colors();
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_theme(&self.settings.theme);
                }
                self.renderers_changed();
                self.schedule_redraw();
            }
            PaletteKind::SettingsPage(page) => self.open_settings(page),
            PaletteKind::ShowWelcome => self.open_welcome(),
            PaletteKind::Files(FilesCommand::OpenFolderInEditor) => self.open_cwd_in_editor(),
            PaletteKind::Files(FilesCommand::RevealCurrentFolder) => self.reveal_cwd(),
            PaletteKind::Files(FilesCommand::ToggleDiffLayout) => self.toggle_diff_layout(),
            PaletteKind::Files(FilesCommand::ManageSnippets) => {
                self.open_settings(SettingsPage::Files);
            }
            PaletteKind::Files(FilesCommand::RestartLanguageServer) => {
                self.lsp_restart_active_server();
            }
            PaletteKind::Files(FilesCommand::StopAllLanguageServers) => {
                self.lsp_stop_all_servers();
            }
            PaletteKind::Files(FilesCommand::GoToDefinition) => {
                self.lsp_request_definition_at_cursor();
            }
            PaletteKind::Files(FilesCommand::QuickFix) => {
                self.lsp_request_code_actions_at_cursor();
            }
            PaletteKind::OpenPort => {
                if self.browser_embedded() {
                    self.browser_focus_url();
                } else {
                    self.open_browser_menu(true);
                }
            }
            PaletteKind::Browser(command) => self.browser_command(command),
            PaletteKind::Git(command) => self.git_command(command),
        }
    }

    /// First `Enter` on `Clear history` / `Reset statistics`: the row asks
    /// for confirmation and the palette stays open (returns `true`). The
    /// second `Enter` on the same row runs it.
    pub(super) fn palette_needs_confirm(&mut self) -> bool {
        let entries = self.suggest.history().len();
        let Prompt::Palette(p) = &mut self.prompt else {
            return false;
        };
        let text = match p.selected_entry().map(|e| &e.kind) {
            Some(PaletteKind::Action(Action::ClearHistory)) => {
                format!("Confirm: clear {entries} entries?")
            }
            Some(PaletteKind::Action(Action::ResetStats)) => {
                "Confirm: reset statistics?".to_owned()
            }
            _ => return false,
        };
        if p.confirming_selected() {
            return false;
        }
        p.ask_confirm(text);
        self.schedule_redraw();
        true
    }

    /// Opens the modal on a form.
    pub(super) fn open_form(&mut self, form: Form) {
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        let mut state = PaletteState::new(PaletteMode::Form, Vec::new());
        state.form = Some(form);
        self.prompt = Prompt::Palette(Box::new(state));
        self.schedule_redraw();
    }

    /// Keys of the form: `Tab` and the arrows move between fields, `Enter`
    /// submits, `Esc` closes, the rest edits the field.
    fn form_key(&mut self, event: &KeyEvent, mods: Mods) {
        let Prompt::Palette(p) = &mut self.prompt else {
            return;
        };
        let Some(form) = &mut p.form else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::Tab) => form.move_focus(mods.shift()),
            Key::Named(NamedKey::ArrowDown) => form.move_focus(false),
            Key::Named(NamedKey::ArrowUp) => form.move_focus(true),
            Key::Named(NamedKey::Space) if form.press_part(form.focus) => {}
            key => {
                // The switch has no text: the value's keys still submit.
                if form.focus >= form.fields.len() {
                    form.focus = 0;
                }
                let Some(field) = form.fields.get_mut(form.focus) else {
                    return;
                };
                match field.edit.handle_key(key, event.text.as_deref(), mods) {
                    EditOutcome::Submit => {
                        self.form_submit();
                        return;
                    }
                    EditOutcome::Cancel => self.prompt = Prompt::None,
                    EditOutcome::Changed => form.edited(),
                    _ => {}
                }
            }
        }
        self.schedule_redraw();
    }

    fn form_submit(&mut self) {
        let Prompt::Palette(p) = &mut self.prompt else {
            return;
        };
        let Some(form) = &mut p.form else {
            return;
        };
        match &form.kind {
            FormKind::Command { scope, .. } => {
                let scope = *scope;
                match form.saved_command() {
                    Ok(command) => {
                        self.prompt = Prompt::None;
                        self.change_commands(move |store| {
                            store.update(scope, |list| upsert(list, command))
                        });
                    }
                    Err(reason) => form.error = Some(reason.to_owned()),
                }
            }
            FormKind::Task { task, .. } => {
                let task = task.clone();
                let line = form.preview.clone().unwrap_or_default();
                self.prompt = Prompt::None;
                match task {
                    Some(key) => self.launch_task(key, &line),
                    None => {
                        self.run_command_line(&line, false);
                    }
                }
            }
            FormKind::Env {
                file, key, quote, ..
            } => {
                let text = form.fields.first().map_or("", |f| f.edit.text.as_str());
                if text.trim().is_empty() {
                    form.error = Some("Paste or type the value".to_owned());
                } else {
                    let (file, key, quote) = (file.clone(), key.clone(), *quote);
                    let value = crate::project::env::pasted(&key, text);
                    self.prompt = Prompt::None;
                    self.save_env_value(file, key, value, quote);
                }
            }
            FormKind::Run { .. } => {
                let form = form.clone();
                self.prompt = Prompt::None;
                self.run_form(&form);
            }
        }
        self.schedule_redraw();
    }

    /// Keys while the command palette modal is open.
    pub(super) fn palette_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        let bound = self.settings.keymap.lookup(&base, mods);
        if matches!(&self.prompt, Prompt::Palette(p) if p.utility.is_some()) {
            self.utility_key(event, mods, bound);
            return;
        }
        if matches!(&self.prompt, Prompt::Palette(p) if p.form.is_some()) {
            if matches!(bound, Some(Action::Paste | Action::PasteOrLiteral)) {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            } else {
                self.form_key(event, mods);
            }
            return;
        }
        // The shortcut of the current mode closes; another one switches.
        if let Some(mode) = bound.and_then(palette_mode_of) {
            if let Prompt::Palette(p) = &mut self.prompt {
                if p.mode == mode {
                    self.prompt = Prompt::None;
                } else {
                    p.opened = mode;
                    self.palette_switch(mode);
                }
                self.schedule_redraw();
            }
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Tab) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.cycle_focus(mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(key @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
                if let Prompt::Palette(p) = &mut self.prompt
                    && p.move_button(*key == NamedKey::ArrowRight)
                {
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.button = None;
                    p.move_up();
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.button = None;
                    p.move_down();
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::Enter) => {
                if let Prompt::Palette(p) = &self.prompt
                    && let Some(&button) = p.button.and_then(|i| PaletteButton::ALL.get(i))
                {
                    self.palette_press(button, event_loop);
                    return;
                }
                if self.palette_needs_confirm() {
                    return;
                }
                let new = if cfg!(target_os = "macos") {
                    mods.super_key()
                } else {
                    mods.ctrl()
                };
                self.palette_run(event_loop, new);
            }
            Key::Named(NamedKey::Backspace) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.button = None;
                    if Reach::of(mods).pop(&mut p.query) {
                        p.refilter();
                    } else if p.mode != p.opened {
                        let mode = p.opened;
                        self.palette_switch(mode);
                    }
                    self.schedule_redraw();
                }
            }
            _ if matches!(bound, Some(Action::Paste | Action::PasteOrLiteral)) => {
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
                    self.palette_type(s);
                }
            }
        }
    }
}

/// Rows of each recent group.
const RECENT_ROWS: usize = 5;

/// `path` under `root`, with `/` separators.
fn relative_slashes(path: &Path, root: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The mode a palette shortcut opens.
fn palette_mode_of(action: Action) -> Option<PaletteMode> {
    match action {
        Action::OpenPalette => Some(PaletteMode::Actions),
        Action::QuickOpen => Some(PaletteMode::Files),
        _ => None,
    }
}
