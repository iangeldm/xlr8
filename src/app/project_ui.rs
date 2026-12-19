//! The Project tab as the app sees it (SPEC 32): when its state exists, and
//! what its rows do.

use super::*;
use crate::project::commands::{
    CommandList, CommandScope, SavedCommand, Store, duplicate, reorder,
};
use crate::project::{ProjectEvent, ProjectState};
use crate::ui::palette_form::Form;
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
        let store = Store { data_dir, root };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let error = change(&store).err();
            let event = ProjectEvent::Commands {
                generation,
                list: Box::new(store.load()),
                error,
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_commands(
        &mut self,
        generation: u64,
        list: CommandList,
        error: Option<String>,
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
                self.run_command_line(&command.command, new);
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
