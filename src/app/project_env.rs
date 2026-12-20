//! The Environment section (SPEC 32). The interface only holds keys; a value
//! is asked to `project-io` to be shown or copied, and dropped when hidden.

use super::files_ui::{FileMenu, FileMenuAction, MenuReturnFocus};
use super::tabs_ui::SpawnSlot;
use super::*;
use crate::project::env::{self, EnvKeyState, EnvView, Secret};
use crate::project::env_ref;
use crate::project::{ProjectEvent, ProjectState};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::palette_form::Form;
use crate::ui::project::{PanelAction, PanelRow, RowButton, RowKey, Section, SectionView, Tone};

impl App {
    /// Reads the keys again on `project-io`.
    pub(super) fn load_env(&self) {
        let Some(state) = &self.project else {
            return;
        };
        let (cwd, root, generation) = (state.cwd.clone(), state.root.clone(), state.generation);
        let recents = self.recent_path();
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let chosen = env::chosen(recents.as_deref(), &root);
            let event = ProjectEvent::Env {
                generation,
                view: Box::new(env::view(&cwd, &root, chosen.as_deref())),
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_env(&mut self, generation: u64, view: EnvView) {
        let Some(state) = self
            .project
            .as_mut()
            .filter(|s| s.generation == generation && s.env.as_ref() != Some(&view))
        else {
            return;
        };
        // Another file: what was shown is hidden again.
        if state.env.as_ref().and_then(|v| v.file.as_ref()) != view.file.as_ref() {
            state.revealed = None;
        }
        state.env = Some(view);
        self.project_refresh_rows();
    }

    /// Asks for one value, to show it or to copy it.
    fn request_value(&self, key: String, copy: bool) {
        let Some(state) = &self.project else {
            return;
        };
        let Some(file) = state.env.as_ref().and_then(|v| v.file.clone()) else {
            return;
        };
        let generation = state.generation;
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let value = env::read(&file)
                .ok()
                .and_then(|pairs| pairs.into_iter().find(|p| p.key == key))
                .map(|p| p.value);
            let event = ProjectEvent::EnvValue {
                generation,
                file,
                key,
                value,
                copy,
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_env_value(
        &mut self,
        generation: u64,
        file: &Path,
        key: String,
        value: Option<Secret>,
        copy: bool,
    ) {
        let shown = self.sidebar.project.is_open(Section::Environment);
        let Some(state) = self.project.as_mut().filter(|s| {
            s.generation == generation
                && s.env.as_ref().and_then(|v| v.file.as_deref()) == Some(file)
        }) else {
            return;
        };
        let Some(value) = value else {
            return;
        };
        if copy {
            self.clipboard.store(ClipboardKind::Clipboard, value.0);
            self.push_toast(ToastKind::Info, format!("Copied the value of {key}"));
        } else if shown {
            state.revealed = Some((key, value));
            self.project_refresh_rows();
        }
    }

    /// Writes a value typed in the form, on `project-io`.
    pub(super) fn save_env_value(&self, file: PathBuf, key: String, value: Secret, quote: bool) {
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let result = env::set(&file, &key, &value, quote);
            let event = ProjectEvent::EnvSaved { key, result };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_env_saved(&mut self, key: &str, result: Result<(), String>) {
        match result {
            Ok(()) => self.push_toast(ToastKind::Info, format!("Added {key}")),
            Err(error) => self.push_toast(ToastKind::Error, error),
        }
        self.load_env();
        self.refresh_api_env();
        self.alerts_changed();
    }

    pub(super) fn env_action(&mut self, index: usize, action: PanelAction) {
        let Some(state) = &mut self.project else {
            return;
        };
        let Some(key) = state
            .env
            .as_ref()
            .and_then(|v| v.entries.get(index))
            .map(|e| e.key.clone())
        else {
            return;
        };
        match action {
            PanelAction::Reveal => {
                if state.revealed.as_ref().is_some_and(|(k, _)| *k == key) {
                    state.revealed = None;
                    self.project_refresh_rows();
                } else {
                    self.request_value(key, false);
                }
            }
            PanelAction::CopyValue => self.request_value(key, true),
            PanelAction::Add | PanelAction::Activate => {
                let Some(view) = state.env.as_ref() else {
                    return;
                };
                let unset = matches!(
                    view.entries.get(index).map(|e| e.state),
                    Some(EnvKeyState::Missing | EnvKeyState::Empty)
                );
                let Some(file) = view.file.clone() else {
                    return;
                };
                if unset {
                    let quote = self.settings.config.project.env_quotes;
                    self.open_form(Form::env(file, &key, quote));
                } else {
                    self.env_action(index, PanelAction::Reveal);
                }
            }
            _ => {}
        }
    }

    /// The file selector and `Open file`.
    pub(super) fn env_header(&mut self, action: PanelAction) {
        let Some(view) = self.project.as_ref().and_then(|s| s.env.as_ref()) else {
            return;
        };
        match action {
            PanelAction::OpenFile => {
                if let Some(file) = view.file.clone() {
                    self.open_file(file);
                }
            }
            PanelAction::Menu => {
                let Some(root) = self.project.as_ref().map(|s| s.root.clone()) else {
                    return;
                };
                let items = view
                    .files
                    .iter()
                    .enumerate()
                    .map(|(i, file)| {
                        let label = file.strip_prefix(&root).unwrap_or(file).display();
                        let icon = (Some(file) == view.file.as_ref()).then_some(Icon::Check);
                        MenuItem::new(label.to_string(), icon, FileMenuAction::EnvFile(i))
                    })
                    .collect();
                let at = self.pointer.position;
                let anchor = Rect::new(at.x as f32, at.y as f32, 0.0, 0.0);
                self.show_context_menu(FileMenu {
                    menu: ContextMenu::new(items, anchor),
                    relative: String::new(),
                    path: PathBuf::new(),
                    is_dir: false,
                    change: None,
                    return_focus: MenuReturnFocus::None,
                    line: None,
                    editors: Vec::new(),
                    tab: None,
                    link: None,
                });
            }
            _ => {}
        }
    }

    /// Another `.env` picked: remembered for the project.
    pub(super) fn choose_env_file(&mut self, index: usize) {
        let Some(state) = &mut self.project else {
            return;
        };
        let Some(file) = state.env.as_ref().and_then(|v| v.files.get(index)).cloned() else {
            return;
        };
        state.revealed = None;
        let root = state.root.clone();
        let relative = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        self.record_recent(move |f| f.project_mut(&root).env_file = Some(relative));
        // After the write: jobs run in order.
        self.load_env();
        self.refresh_api_env();
    }

    /// Runs `line`, which holds the shell's references to `keys`, in a new
    /// terminal whose environment has those values and no others. The `.env`
    /// is read now, on `project-io`.
    pub(super) fn run_with_env(&self, line: String, keys: Vec<String>) {
        let Some(root) = self.search_root() else {
            return;
        };
        let cwd = self
            .search_terminal()
            .and_then(|t| t.cwd.clone())
            .unwrap_or_else(|| root.clone());
        let recents = self.recent_path();
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let event = ProjectEvent::EnvRun {
                line,
                values: env::values(&cwd, &root, recents.as_deref(), &keys),
                root,
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_env_run(
        &mut self,
        line: &str,
        root: PathBuf,
        values: Result<Vec<(String, Secret)>, String>,
    ) {
        let values = match values {
            Ok(values) => values,
            Err(error) => {
                self.push_toast(ToastKind::Error, error);
                return;
            }
        };
        let profile = self.default_profile();
        let mut launch = self.launch_in(&profile, Some(root));
        if env_ref::is_wsl(&profile) {
            let keys: Vec<String> = values.iter().map(|(k, _)| k.clone()).collect();
            let current = std::env::var("WSLENV").ok();
            launch
                .command
                .env("WSLENV", env_ref::wslenv(current.as_deref(), &keys));
        }
        for (key, value) in values {
            launch.command.env(key, value.0);
        }
        let group = self.current_group();
        let slot = SpawnSlot {
            index: self.group_end(group),
            custom_title: None,
        };
        self.next_spawn_command = Some(line.to_owned());
        self.spawn_launch_at(profile, launch, slot);
    }

    pub(super) fn env_view(&self, state: &ProjectState) -> SectionView {
        let button = |action, icon, tip| RowButton { action, icon, tip };
        let mut rows = Vec::new();
        let mut buttons = Vec::new();
        let mut badge = None;
        let view = state.env.as_ref();
        if let Some(view) = view
            && let Some(file) = &view.file
        {
            let name = file.strip_prefix(&state.root).unwrap_or(file).display();
            let mut group = name.to_string();
            if let Some(template) = &view.template {
                group.push_str(&format!("  \u{b7} compared with {template}"));
            }
            rows.push(PanelRow::group(group));
            if view.files.len() > 1 {
                buttons.push(button(PanelAction::Menu, Icon::ChevronDown, "Choose file"));
            }
            buttons.push(button(PanelAction::OpenFile, Icon::FileText, "Open file"));
            let missing = view
                .entries
                .iter()
                .filter(|e| e.state == EnvKeyState::Missing)
                .count();
            if missing > 0 {
                badge = Some(format!("{missing} missing"));
            }
            for (i, entry) in view.entries.iter().enumerate() {
                let revealed = state.revealed.as_ref().filter(|(key, _)| *key == entry.key);
                let hidden = "\u{2022}\u{2022}\u{2022}\u{2022}";
                let shown = revealed.map_or_else(
                    || hidden.to_owned(),
                    |(_, value)| value.0.replace('\n', "\\n"),
                );
                let (detail, tone) = match entry.state {
                    EnvKeyState::Missing => ("Missing".to_owned(), Tone::Bad),
                    EnvKeyState::Empty => ("Empty".to_owned(), Tone::Warn),
                    EnvKeyState::NotExpanded => (format!("{shown}  Not expanded"), Tone::Warn),
                    EnvKeyState::NotInExample => (format!("{shown}  Not in example"), Tone::Warn),
                    EnvKeyState::Set => (shown, Tone::Muted),
                };
                let has_value = !matches!(entry.state, EnvKeyState::Missing | EnvKeyState::Empty);
                rows.push(PanelRow {
                    key: RowKey::Env(i),
                    title: entry.key.clone(),
                    detail,
                    tone,
                    buttons: if has_value {
                        vec![
                            button(
                                PanelAction::Reveal,
                                Icon::Eye,
                                if revealed.is_some() { "Hide" } else { "Show" },
                            ),
                            button(PanelAction::CopyValue, Icon::Copy, "Copy value"),
                        ]
                    } else {
                        vec![button(PanelAction::Add, Icon::Plus, "Add value")]
                    },
                    ..PanelRow::default()
                });
            }
            if let Some(error) = &view.error {
                rows.push(PanelRow::note(error.clone()));
            }
        } else if view.is_some() {
            rows.push(PanelRow::note("No .env file in this folder"));
        } else {
            rows.push(PanelRow::note("Reading\u{2026}"));
        }
        SectionView {
            section: Section::Environment,
            badge,
            buttons,
            rows,
        }
    }
}
