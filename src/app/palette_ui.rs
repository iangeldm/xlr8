//! The palette modal as the app sees it: opening, keys and running what was
//! picked (SPEC 07, SPEC 32).

use super::*;
use crate::project::ProjectEvent;

impl App {
    /// Opens the centered command palette modal over actions, open tabs,
    /// profiles, and themes.
    pub(super) fn open_palette(&mut self) {
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        let platform = Platform::current();
        let mut entries = Vec::new();

        // 1. Actions (showing their current formatted shortcut).
        for action in Action::ALL {
            if action == Action::OpenPalette {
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
                | Action::EditorNextProblem
                | Action::EditorPrevProblem
                | Action::EditorToggleProblems
                | Action::EditorFormat
                | Action::EditorRunLinter
                | Action::EditorTriggerCompletion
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
                _ => icon,
            };
            entries.push(PaletteEntry {
                kind: PaletteKind::Action(action),
                category: "Action",
                title: title.to_owned(),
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
                shortcut: None,
                icon: Icon::Send,
            });
        }
        entries.push(PaletteEntry {
            kind: PaletteKind::SettingsPage(SettingsPage::Themes),
            category: "Action",
            title: "Theme gallery".to_owned(),
            shortcut: None,
            icon: Icon::Settings,
        });
        for command in crate::ui::palette::GitCommand::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Git(command),
                category: "Action",
                title: command.title().to_owned(),
                shortcut: None,
                icon: Icon::GitBranch,
            });
        }
        for command in FilesCommand::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Files(command),
                category: "Action",
                title: command.title().to_owned(),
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
            shortcut: None,
            icon: Icon::Globe,
        });
        for command in crate::ui::palette::BrowserCommand::ALL {
            entries.push(PaletteEntry {
                kind: PaletteKind::Browser(command),
                category: "Action",
                title: command.title().to_owned(),
                shortcut: None,
                icon: command.icon(),
            });
        }
        entries.push(PaletteEntry {
            kind: PaletteKind::ShowWelcome,
            category: "Action",
            title: "Show welcome".to_owned(),
            shortcut: None,
            icon: Icon::Info,
        });

        // 2. Open tabs.
        let active_id = self.tabs.active_id();
        for (i, tab) in self.tabs.tabs().iter().enumerate() {
            entries.push(PaletteEntry {
                kind: PaletteKind::Tab(tab.id),
                category: "Tab",
                title: format!("{}: {}", i + 1, tab.display_title(self.home_dir.as_deref())),
                shortcut: (Some(tab.id) == active_id).then(|| "Active".to_owned()),
                icon: statusbar::profile_icon(Some(&tab.profile)),
            });
        }

        // 3. Visible shell profiles.
        for profile in self.visible_profiles() {
            let icon = statusbar::profile_icon(Some(&profile));
            entries.push(PaletteEntry {
                kind: PaletteKind::Profile(profile.name.clone()),
                category: "Profile",
                title: format!("New Tab: {}", profile.name),
                shortcut: None,
                icon,
            });
        }

        // 4. Themes: the bundled ones now; the user's `themes/*.json`
        // arrive from `project-io`, which reads the folder.
        for name in theme::list_available(None) {
            entries.push(self.theme_entry(name));
        }

        self.prompt = Prompt::Palette(PaletteState::new(entries));
        self.request_themes();
        self.schedule_redraw();
    }

    fn theme_entry(&self, name: String) -> PaletteEntry {
        let active = name.eq_ignore_ascii_case(&self.settings.theme.name);
        PaletteEntry {
            kind: PaletteKind::Theme(name.clone()),
            category: "Theme",
            title: name,
            shortcut: active.then(|| "Active".to_owned()),
            icon: Icon::Settings,
        }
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
            ProjectEvent::Themes(names) => {
                let new: Vec<PaletteEntry> = match &self.prompt {
                    Prompt::Palette(p) => names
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

    /// Executes an item selected from the command palette.
    pub(super) fn execute_palette_kind(&mut self, kind: PaletteKind, event_loop: &ActiveEventLoop) {
        match kind {
            PaletteKind::Action(action) => {
                self.perform(action, event_loop);
            }
            PaletteKind::Api(what) => self.api_palette(what),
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

    /// Keys while the command palette modal is open.
    pub(super) fn palette_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.move_up();
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.move_down();
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::Enter) => {
                if self.palette_needs_confirm() {
                    return;
                }
                let kind =
                    if let Prompt::Palette(p) = std::mem::replace(&mut self.prompt, Prompt::None) {
                        p.selected_entry().map(|e| e.kind.clone())
                    } else {
                        None
                    };
                if let Some(kind) = kind {
                    self.execute_palette_kind(kind, event_loop);
                }
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    p.query.pop();
                    p.refilter();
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
                    && let Prompt::Palette(p) = &mut self.prompt
                {
                    p.query.push_str(s);
                    p.refilter();
                    self.schedule_redraw();
                }
            }
        }
    }
}
