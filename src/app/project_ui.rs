//! The Project tab as the app sees it (SPEC 32): when its state exists, and
//! what its rows do.

use std::collections::BTreeMap;

use super::*;
use crate::api::vars::Resolver;
use crate::project::commands::{
    CommandList, CommandScope, SavedCommand, Store, duplicate, reorder,
};
use crate::project::recent;
use crate::project::{ProjectEvent, ProjectState, stable_hash};
use crate::ui::palette_form::{Form, FormKind, variables};
use crate::ui::project::{
    PanelAction, PanelRow, ProjectHit, RowButton, RowKey, Section, SectionView, Tone,
};
use crate::ui::sidebar::ToolsTab;

impl App {
    /// Whether the tab is on screen (never in a window of its own).
    fn project_wanted(&self) -> bool {
        wanted(self.tools_visible(), self.tools_tab, self.tools_detached())
    }

    /// Creates the state when the tab shows, drops it when it goes, and
    /// loads again when the focused terminal is in another folder. Cheap:
    /// it runs before every wait of the event loop.
    pub(super) fn sync_project(&mut self) {
        if !self.project_wanted() {
            if self.project.take().is_some() {
                self.sidebar.project.sections = Vec::new();
                self.sidebar.project.first = 0;
            }
            return;
        }
        let Some(tab) = self.search_terminal() else {
            return;
        };
        let Some(cwd) = tab.cwd.as_ref() else {
            return;
        };
        let root = tab.project_root.as_ref().unwrap_or(cwd);
        if self
            .project
            .as_ref()
            .is_some_and(|s| s.cwd == *cwd && s.root == *root)
        {
            return;
        }
        let (root, cwd) = (root.clone(), cwd.clone());
        self.project_generation += 1;
        self.project = Some(Box::new(ProjectState {
            root,
            cwd,
            generation: self.project_generation,
            commands: CommandList::default(),
            approved: BTreeMap::new(),
            deleting: None,
        }));
        self.sidebar.project.first = 0;
        self.project_refresh_rows();
        self.change_commands(|_| Ok(()));
    }

    /// Changes the saved commands on `project-io` and lists them again.
    pub(super) fn change_commands(
        &self,
        change: impl FnOnce(&Store) -> Result<(), String> + Send + 'static,
    ) {
        let (root, generation) = match &self.project {
            Some(state) => (state.root.clone(), state.generation),
            // Saved from the modal with the tab closed.
            None => (self.search_root().unwrap_or_default(), 0),
        };
        let Some(data_dir) = self.data_dir.clone() else {
            return;
        };
        let recents = self.recent_path();
        let store = Store { data_dir, root };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let error = change(&store).err();
            let event = ProjectEvent::Commands {
                generation,
                list: Box::new(store.load()),
                error,
                approved: approved(recents.as_deref(), &store.root),
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_commands(
        &mut self,
        generation: u64,
        list: CommandList,
        error: Option<String>,
        approved: BTreeMap<String, u64>,
    ) {
        if let Some(error) = error {
            self.push_toast(ToastKind::Error, error);
        }
        let Some(state) = self.project.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        let new: Vec<String> = list
            .warnings
            .iter()
            .filter(|w| !state.commands.warnings.contains(w))
            .cloned()
            .collect();
        state.commands = list;
        state.approved = approved;
        state.deleting = None;
        for warning in new {
            self.push_toast(ToastKind::Warning, warning);
        }
        self.project_refresh_rows();
    }

    /// Rebuilds the rows from the state and redraws.
    pub(super) fn project_refresh_rows(&mut self) {
        let Some(state) = &self.project else {
            return;
        };
        self.sidebar.project.sections = Section::ALL
            .into_iter()
            .map(|section| match section {
                Section::Commands => commands_view(state),
                _ => SectionView {
                    section,
                    badge: None,
                    buttons: Vec::new(),
                    rows: vec![PanelRow::note("Nothing here yet")],
                },
            })
            .collect();
        self.schedule_redraw();
    }

    pub(super) fn project_click(&mut self, hit: ProjectHit) {
        let Some(row) = hit.row else {
            if hit.action.is_none() {
                self.sidebar.project.toggle(hit.section);
                self.mark_session_dirty();
                self.schedule_redraw();
            }
            return;
        };
        let key = self.row_key(hit.section, row);
        let action = hit.action.unwrap_or(PanelAction::Activate);
        match key {
            RowKey::Scope(scope) => match action {
                PanelAction::Add => self.open_form(Form::command(scope, None)),
                PanelAction::ToRepository => self.change_commands(Store::move_to_repo),
                PanelAction::ToLocal => self.change_commands(Store::copy_to_local),
                _ => {}
            },
            RowKey::Command(i) => self.command_action(i, action),
            RowKey::None => {}
        }
    }

    fn row_key(&self, section: Section, row: usize) -> RowKey {
        self.sidebar
            .project
            .sections
            .iter()
            .find(|v| v.section == section)
            .and_then(|v| v.rows.get(row))
            .map_or(RowKey::None, |r| r.key)
    }

    fn command_action(&mut self, i: usize, action: PanelAction) {
        let Some(state) = &mut self.project else {
            return;
        };
        let Some((scope, command)) = state.commands.commands.get(i).cloned() else {
            return;
        };
        let armed = state.deleting.take() == Some((scope, command.id.clone()));
        match action {
            PanelAction::Activate => {
                let new = self.modifiers.state().control_key();
                let approved = state.approved.get(&command.id).copied();
                self.run_saved(scope, command, approved, new);
            }
            PanelAction::Edit => self.open_form(Form::command(scope, Some(&command))),
            PanelAction::Duplicate => self.change_commands(move |store| {
                store.update(scope, |list| duplicate(list, &command.id))
            }),
            PanelAction::Delete if armed => self.change_commands(move |store| {
                store.update(scope, |list| list.retain(|c| c.id != command.id))
            }),
            PanelAction::Delete => state.deleting = Some((scope, command.id)),
            _ => {}
        }
        self.project_refresh_rows();
    }

    /// The saved commands for the Actions mode; the list does not wait.
    pub(super) fn request_palette_commands(&self) {
        let (Some(root), Some(data_dir)) = (self.search_root(), self.data_dir.clone()) else {
            return;
        };
        let recents = self.recent_path();
        let store = Store { data_dir, root };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let event = ProjectEvent::PaletteCommands {
                list: Box::new(store.load()),
                approved: approved(recents.as_deref(), &store.root),
                root: store.root,
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    /// Runs a saved command: through the form when it has variables or comes
    /// from the repository and was never approved as it is now.
    pub(super) fn run_saved(
        &mut self,
        scope: CommandScope,
        command: SavedCommand,
        approved: Option<u64>,
        new_terminal: bool,
    ) {
        let approve = scope == CommandScope::Repo
            && approved != Some(stable_hash(command.command.as_bytes()));
        let port = self.latest_port();
        if variables(&command.command).is_empty() && !approve {
            let line = Resolver::from_values(BTreeMap::new(), port).resolve(&command.command);
            self.run_command_line(&line, new_terminal);
            return;
        }
        let values = &self.command_values;
        let last = |name: &str| values.get(&(command.id.clone(), name.to_owned())).cloned();
        let form = Form::run(command.clone(), last, new_terminal, approve, port);
        self.open_form(form);
    }

    /// `{{$port}}`: the latest server seen in the focused terminal.
    fn latest_port(&self) -> Option<u16> {
        let tab = self.search_terminal()?;
        tab.ports
            .urls
            .iter()
            .rev()
            .find(|u| u.state == crate::ports::PortState::Listening)
            .map(|u| u.port)
    }

    /// `Enter` on the form of a command about to run.
    pub(super) fn run_form(&mut self, form: &Form) {
        let FormKind::Run {
            command,
            new_terminal,
            approve,
            ..
        } = &form.kind
        else {
            return;
        };
        for (name, value) in form.values() {
            self.command_values
                .insert((command.id.clone(), name), value);
        }
        if *approve && let Some(root) = self.search_root() {
            let (id, hash) = (command.id.clone(), stable_hash(command.command.as_bytes()));
            if let Some(state) = &mut self.project {
                state.approved.insert(id.clone(), hash);
            }
            self.record_recent(move |f| {
                f.project_mut(&root).approved.insert(id, hash);
            });
        }
        if let Some(line) = &form.preview {
            self.run_command_line(line, *new_terminal);
        }
    }

    /// A press on a command row may become a drag to reorder it.
    pub(super) fn project_drag_start(&mut self, hit: ProjectHit) {
        let command = hit
            .row
            .is_some_and(|row| matches!(self.row_key(hit.section, row), RowKey::Command(_)));
        self.sidebar.project.drag = (command && hit.action.is_none()).then_some(hit);
    }

    /// Released on another command of the same group: it moves there. `true`
    /// when it did, so the release is not a click.
    pub(super) fn project_drag_finish(&mut self, at: [f32; 2]) -> bool {
        let Some(from) = self.sidebar.project.drag.take() else {
            return false;
        };
        let under = self.ui_state.hit_test(at[0], at[1]).map(|h| h.id);
        let Some(WidgetId::Project(onto)) = under else {
            return false;
        };
        let command = |hit: ProjectHit| match hit.row.map(|r| self.row_key(hit.section, r)) {
            Some(RowKey::Command(i)) => self.project.as_ref()?.commands.commands.get(i),
            _ => None,
        };
        let (Some((scope, moved)), Some((other, target))) = (command(from), command(onto)) else {
            return false;
        };
        if scope != other || moved.id == target.id {
            return false;
        }
        let (scope, moved, target) = (*scope, moved.id.clone(), target.id.clone());
        self.change_commands(move |store| {
            store.update(scope, |list| reorder(list, &moved, &target))
        });
        true
    }

    /// The wheel over the list; `false` elsewhere.
    pub(super) fn project_wheel(&mut self, rows: i32, x: f32, y: f32) -> bool {
        if self.project.is_none() || !self.sidebar.project.list.contains(x, y) {
            return false;
        }
        if self.sidebar.project.scroll_by(rows) {
            self.schedule_redraw();
        }
        true
    }
}

fn commands_view(state: &ProjectState) -> SectionView {
    let list = &state.commands;
    let button = |action, icon, tip| RowButton { action, icon, tip };
    let mut rows = Vec::new();
    for scope in CommandScope::ALL {
        let commands: Vec<(usize, &SavedCommand)> = list
            .commands
            .iter()
            .enumerate()
            .filter(|(_, (s, _))| *s == scope)
            .map(|(i, (_, c))| (i, c))
            .collect();
        // The repository's group only when its file has something.
        if scope == CommandScope::Repo && commands.is_empty() {
            continue;
        }
        let writable = !list.read_only.contains(&scope);
        let mut group = PanelRow::group(scope.title());
        group.key = RowKey::Scope(scope);
        if scope == CommandScope::Local && writable && !commands.is_empty() {
            group.buttons.push(button(
                PanelAction::ToRepository,
                Icon::Upload,
                "Move to repository",
            ));
        }
        if scope == CommandScope::Repo {
            group.buttons.push(button(
                PanelAction::ToLocal,
                Icon::Download,
                "Copy to local",
            ));
        }
        if writable {
            group
                .buttons
                .push(button(PanelAction::Add, Icon::Plus, "New command"));
        }
        rows.push(group);
        for (i, command) in commands {
            let armed = state
                .deleting
                .as_ref()
                .is_some_and(|(s, id)| *s == scope && *id == command.id);
            let detail = if armed {
                "Click delete again to remove it".to_owned()
            } else if command.description.is_empty() {
                command.command.clone()
            } else {
                command.description.clone()
            };
            let mut row = PanelRow {
                key: RowKey::Command(i),
                title: command.name.clone(),
                detail,
                tone: if armed { Tone::Warn } else { Tone::Muted },
                ..PanelRow::default()
            };
            if scope == CommandScope::Repo {
                row.title.push_str("  \u{b7} repo");
            }
            if writable {
                row.buttons = vec![
                    button(PanelAction::Edit, Icon::Pencil, "Edit"),
                    button(PanelAction::Duplicate, Icon::Copy, "Duplicate"),
                    button(PanelAction::Delete, Icon::Trash, "Delete"),
                ];
            }
            rows.push(row);
        }
    }
    SectionView {
        section: Section::Commands,
        badge: (!list.commands.is_empty()).then(|| list.commands.len().to_string()),
        buttons: Vec::new(),
        rows,
    }
}

/// The repository commands approved for `root`, read on `project-io`.
fn approved(recents: Option<&Path>, root: &Path) -> BTreeMap<String, u64> {
    recents
        .map(|path| recent::load(path).file)
        .and_then(|file| file.project(root).map(|p| p.approved.clone()))
        .unwrap_or_default()
}

/// Whether the Project tab's state must exist.
fn wanted(tools_visible: bool, tab: ToolsTab, detached: bool) -> bool {
    tools_visible && tab == ToolsTab::Project && !detached
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_exists_only_with_the_tab_on_screen() {
        assert!(wanted(true, ToolsTab::Project, false));
        assert!(!wanted(false, ToolsTab::Project, false), "panel closed");
        assert!(!wanted(true, ToolsTab::Files, false), "another tab");
        assert!(!wanted(true, ToolsTab::Project, true), "own window");
    }
}
