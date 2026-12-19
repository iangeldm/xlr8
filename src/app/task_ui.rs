//! Running the project's tasks (SPEC 32): a terminal per task, `Stop`,
//! `Restart` and the row's menu.

use std::time::Duration;

use super::files_ui::{FileMenu, FileMenuAction, MenuReturnFocus};
use super::tabs_ui::SpawnSlot;
use super::*;
use crate::project::run::{TaskRun, TaskStatus, in_folder, status};
use crate::project::tasks::{Task, TaskKey};
use crate::shutdown::SECOND_CTRL_C_AFTER;
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::palette_form::Form;

impl App {
    /// The terminal of a task, while it is open.
    pub(super) fn task_tab(&self, key: &TaskKey) -> Option<TabId> {
        self.tabs
            .tabs()
            .iter()
            .find(|t| t.task.as_ref().is_some_and(|run| run.key == *key))
            .map(|t| t.id)
    }

    /// The state of a task's terminal.
    pub(super) fn task_status(&self, id: TabId) -> Option<(TaskStatus, bool)> {
        let tab = self.tabs.get(id)?;
        let run = tab.task.as_ref()?;
        let log = tab
            .session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some((status(run, &log), run.stuck))
    }

    fn show_tab(&mut self, id: TabId) {
        if self.tabs.active_id() != Some(id) && self.tabs.activate_id(id) {
            self.on_active_tab_changed();
        }
        self.schedule_redraw();
    }

    /// One click on a task: through the form when a recipe needs values.
    pub(super) fn activate_task(&mut self, task: Task) {
        if task.params.is_empty() {
            self.launch_task(task.key, &task.command);
        } else {
            self.open_form(Form::task(&task));
        }
    }

    /// Runs `command` in the task's own terminal, reusing it.
    pub(super) fn launch_task(&mut self, key: TaskKey, command: &str) {
        let Some(id) = self.task_tab(&key) else {
            self.open_task_terminal(key, command, None);
            return;
        };
        let running = self
            .task_status(id)
            .is_some_and(|(s, _)| s == TaskStatus::Running);
        if running {
            self.show_tab(id);
        } else if self.at_prompt(id) {
            self.retype_task(id, command);
            self.show_tab(id);
        } else {
            // Without integration, or busy with something else: a new
            // terminal in the same place.
            let slot = self.tabs.index_of(id);
            self.pending_closes.push(id);
            self.open_task_terminal(key, command, slot);
        }
        self.project_refresh_rows();
    }

    fn open_task_terminal(&mut self, key: TaskKey, command: &str, at: Option<usize>) {
        let profile = self.default_profile();
        let group = self.current_group();
        let slot = SpawnSlot {
            index: at.unwrap_or_else(|| self.group_end(group)),
            custom_title: Some(key.name.clone()),
        };
        self.next_spawn_command = Some(command.to_owned());
        let folder = key.folder.clone();
        let id = self.spawn_tab_at(profile, Some(folder), slot);
        self.pending_tasks
            .insert(id, TaskRun::new(key, command.to_owned(), 0));
    }

    /// Types the task's command at its own prompt again.
    fn retype_task(&mut self, id: TabId, command: &str) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let next = tab
            .session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .next_id();
        let Some(run) = &mut tab.task else {
            return;
        };
        **run = TaskRun::new(run.key.clone(), command.to_owned(), next);
        self.send_command(id, command);
    }

    /// The stop sequence of closing (`Ctrl+C`, then another).
    pub(super) fn stop_task(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let Some(run) = &mut tab.task else {
            return;
        };
        run.stopped = true;
        run.stuck = false;
        run.stopping = Some((Instant::now(), false));
        tab.session.interrupt();
        self.project_refresh_rows();
    }

    /// Stops and runs again in the same terminal; without integration the
    /// terminal is closed and another takes its place.
    pub(super) fn restart_task(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let Some(run) = tab.task.as_deref() else {
            return;
        };
        let (key, command) = (run.key.clone(), run.command.clone());
        match self.task_status(id) {
            Some((TaskStatus::Running, _)) => {
                self.stop_task(id);
                if let Some(run) = self.tabs.get_mut(id).and_then(|t| t.task.as_mut()) {
                    run.restart = true;
                }
            }
            Some((TaskStatus::Started | TaskStatus::Stopped, _)) if !self.at_prompt(id) => {
                let slot = self.tabs.index_of(id);
                self.pending_closes.push(id);
                self.open_task_terminal(key, &command, slot);
            }
            _ => self.launch_task(key, &command),
        }
    }

    /// A command started or ended in `id`: the row changes, a stop is over
    /// and a restart types again.
    pub(super) fn on_task_log(&mut self, id: TabId) {
        // A finished command may have changed the `.env` the client lists.
        if self.api.is_some()
            && self.search_terminal().is_some_and(|t| t.id == id)
            && self
                .tabs
                .get(id)
                .is_some_and(|t| t.running_command.is_none())
        {
            self.refresh_api_env();
        }
        // A finished command may have changed the project's files.
        if self.project.is_some() && self.search_terminal().is_some_and(|t| t.id == id) {
            let idle = self.tabs.get(id).is_some_and(|t| {
                t.session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .current()
                    .is_none()
            });
            if idle {
                self.load_tasks();
                self.load_env();
                if let Some(state) = &mut self.project {
                    state.ports.next_at = None;
                }
            }
        }
        let Some((state, _)) = self.task_status(id) else {
            return;
        };
        if state != TaskStatus::Running
            && let Some(run) = self.tabs.get_mut(id).and_then(|t| t.task.as_mut())
        {
            run.stopping = None;
            run.stuck = false;
            if run.restart {
                let command = run.command.clone();
                self.retype_task(id, &command);
            }
        }
        self.project_refresh_rows();
    }

    /// Sends the second `Ctrl+C` and gives up at `session.close_timeout_ms`;
    /// returns when to come back.
    pub(super) fn tick_tasks(&mut self, now: Instant) -> Option<Instant> {
        let timeout = Duration::from_millis(self.settings.config.session.close_timeout_ms.into());
        let ids: Vec<TabId> = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| t.task.as_ref().is_some_and(|r| r.stopping.is_some()))
            .map(|t| t.id)
            .collect();
        let mut next: Option<Instant> = None;
        let mut changed = false;
        for id in ids {
            let Some(tab) = self.tabs.get_mut(id) else {
                continue;
            };
            let Some(run) = &mut tab.task else {
                continue;
            };
            let Some((since, second)) = run.stopping else {
                continue;
            };
            let (second_at, give_up) = (since + SECOND_CTRL_C_AFTER, since + timeout);
            if now >= give_up {
                let running = {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    status(run, &log) == TaskStatus::Running
                };
                run.stopping = None;
                run.stuck = running;
                run.restart = false;
                changed = true;
                continue;
            }
            let at = if !second && now >= second_at {
                // Only to a command still running: at a prompt it would
                // clear what is typed there.
                let running = {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    !log.is_integrated() || log.current().is_some()
                };
                if running {
                    tab.session.interrupt();
                }
                run.stopping = Some((since, true));
                give_up
            } else if second {
                give_up
            } else {
                second_at
            };
            next = Some(next.map_or(at, |n| n.min(at)));
        }
        if changed {
            self.project_refresh_rows();
        }
        next
    }

    /// The row menu of a task: run it where the focus is.
    pub(super) fn open_task_menu(&mut self, index: usize, anchor: Rect) {
        let enabled = self.search_terminal().is_some_and(|t| self.at_prompt(t.id));
        let mut here = MenuItem::new(
            "Run in focused terminal",
            Some(Icon::Terminal),
            FileMenuAction::TaskHere(index),
        );
        here.enabled = enabled;
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(vec![here], anchor),
            relative: String::new(),
            path: PathBuf::new(),
            is_dir: true,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: None,
            editors: Vec::new(),
            tab: None,
            link: None,
        });
    }

    pub(super) fn run_task_here(&mut self, index: usize) {
        let Some(task) = self.project_task(index) else {
            return;
        };
        let Some(tab) = self.search_terminal() else {
            return;
        };
        let (id, shell) = (tab.id, tab.profile.kind());
        let line = if tab.cwd.as_deref() == Some(task.key.folder.as_path()) {
            task.command
        } else {
            in_folder(shell, &task.key.folder, &task.command)
        };
        if !self.at_prompt(id) {
            return;
        }
        if task.params.is_empty() {
            self.send_command(id, &line);
            self.show_tab(id);
        } else {
            self.open_form(Form::task_here(&line, &task.params));
        }
    }
}
