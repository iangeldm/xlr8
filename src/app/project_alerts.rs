//! When the project's alerts are checked and what their rows do (v1.10.0).
//! Nothing runs while nothing changes: a check follows a new folder, a change
//! git or the file watcher saw, and the window getting the focus back.

use super::*;
use crate::project::ProjectEvent;
use crate::project::alerts::{self, Alert, Fix, Level};
use crate::project::env;
use crate::ui::project::{PanelAction, PanelRow, RowButton, RowKey, Section, SectionView, Tone};

/// From a change to its check, so a burst is checked once.
const SETTLE: Duration = Duration::from_secs(2);
/// Between two checks.
const APART: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
pub(super) struct AlertsState {
    /// The project checked: its root and the terminal's folder.
    project: Option<(PathBuf, PathBuf)>,
    generation: u64,
    found: Vec<Alert>,
    /// The first check answered.
    loaded: bool,
    due: Option<Instant>,
    last: Option<Instant>,
}

impl App {
    /// Starts the check that is due; returns when the next one is.
    pub(super) fn tick_alerts(&mut self, now: Instant) -> Option<Instant> {
        if !self.settings.config.project.alerts || self.bench.is_some() {
            self.alerts = AlertsState::default();
            return None;
        }
        let tab = self.search_terminal()?;
        let cwd = tab.cwd.as_ref()?;
        let root = tab.project_root.as_ref().unwrap_or(cwd);
        let same = self
            .alerts
            .project
            .as_ref()
            .is_some_and(|(r, c)| r == root && c == cwd);
        if !same {
            self.alerts = AlertsState {
                project: Some((root.clone(), cwd.clone())),
                generation: self.alerts.generation + 1,
                due: Some(now + SETTLE),
                ..AlertsState::default()
            };
        }
        let due = self.alerts.due?;
        if now < due {
            return Some(due);
        }
        self.alerts.due = None;
        self.alerts.last = Some(now);
        self.alerts.generation += 1;
        let (root, cwd) = self.alerts.project.clone()?;
        let generation = self.alerts.generation;
        let recents = self.recent_path();
        let proxy = self.proxy.clone();
        self.alerts_io.submit(move || {
            let chosen = env::chosen(recents.as_deref(), &root);
            let event = ProjectEvent::Alerts {
                generation,
                found: alerts::check(&cwd, &root, chosen.as_deref()),
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
        None
    }

    /// Something of the project changed: it is checked again soon.
    pub(super) fn alerts_changed(&mut self) {
        let now = Instant::now();
        if self.alerts.project.is_some() && self.alerts.due.is_none() {
            let rested = self.alerts.last.map_or(now, |last| last + APART);
            self.alerts.due = Some(rested.max(now + SETTLE));
        }
    }

    pub(super) fn on_alerts(&mut self, generation: u64, found: Vec<Alert>) {
        if generation != self.alerts.generation {
            return;
        }
        let changed = !self.alerts.loaded || self.alerts.found != found;
        self.alerts.loaded = true;
        self.alerts.found = found;
        if changed {
            self.project_refresh_rows();
            self.schedule_redraw();
        }
    }

    /// The alerts of the open files' code, then the project's.
    fn all_alerts(&self) -> Vec<Alert> {
        let root = self.alerts.project.as_ref().map(|(root, _)| root);
        let mut out: Vec<Alert> = Vec::new();
        for tab in self.tabs.tabs() {
            let Some(editor) = tab.view.editor() else {
                continue;
            };
            for file in &editor.tabs {
                let (errors, _) = file.diagnostic_counts();
                let inside = root.is_some_and(|root| file.path.starts_with(root));
                if errors == 0 || !inside || out.iter().any(|a| a.path.as_ref() == Some(&file.path))
                {
                    continue;
                }
                let s = if errors == 1 { "" } else { "s" };
                out.push(Alert {
                    level: Level::Error,
                    title: format!("{errors} error{s} in {}", file.file_name()),
                    detail: "Code".to_owned(),
                    path: Some(file.path.clone()),
                    fix: None,
                });
            }
        }
        out.extend(self.alerts.found.iter().cloned());
        out.sort_by_key(|a| a.level);
        out
    }

    /// The number on the Project icon.
    pub(super) fn alerts_count(&self) -> usize {
        if self.settings.config.project.alerts {
            self.all_alerts().len()
        } else {
            0
        }
    }

    pub(super) fn alerts_view(&self) -> SectionView {
        let found = self.all_alerts();
        let mut rows: Vec<PanelRow> = found
            .iter()
            .enumerate()
            .map(|(i, alert)| PanelRow {
                key: RowKey::Alert(i),
                title: alert.title.clone(),
                detail: alert.detail.clone(),
                tone: Tone::Muted,
                icon: Some(match alert.level {
                    Level::Error => (Icon::AlertCircle, Tone::Bad),
                    Level::Warning => (Icon::Warning, Tone::Warn),
                }),
                buttons: match &alert.fix {
                    Some(Fix::Ignore(_)) => vec![RowButton {
                        action: PanelAction::Fix,
                        icon: Icon::Plus,
                        tip: "Add to .gitignore",
                    }],
                    Some(Fix::Copy(_)) => vec![RowButton {
                        action: PanelAction::Fix,
                        icon: Icon::Copy,
                        tip: "Copy the command that fixes it",
                    }],
                    None => Vec::new(),
                },
                ..PanelRow::default()
            })
            .collect();
        if rows.is_empty() {
            let (text, icon) = if !self.settings.config.project.alerts {
                ("Turned off in Settings", None)
            } else if self.alerts.loaded {
                ("Everything looks good", Some((Icon::Check, Tone::Good)))
            } else {
                ("Checking\u{2026}", None)
            };
            rows.push(PanelRow {
                icon,
                ..PanelRow::note(text)
            });
        }
        SectionView {
            section: Section::Alerts,
            badge: (!found.is_empty()).then(|| found.len().to_string()),
            buttons: Vec::new(),
            rows,
        }
    }

    pub(super) fn alert_action(&mut self, index: usize, action: PanelAction) {
        let Some(alert) = self.all_alerts().into_iter().nth(index) else {
            return;
        };
        match (action, alert.fix) {
            (PanelAction::Fix, Some(Fix::Copy(command))) => {
                self.push_toast(ToastKind::Info, format!("Copied {command}"));
                self.clipboard.store(ClipboardKind::Clipboard, command);
            }
            (PanelAction::Fix, Some(Fix::Ignore(line))) => {
                let Some((root, _)) = self.alerts.project.clone() else {
                    return;
                };
                match alerts::ignore(&root, &line) {
                    Ok(()) => {
                        self.push_toast(ToastKind::Info, format!("Added {line} to .gitignore"))
                    }
                    Err(error) => self.push_toast(ToastKind::Error, error),
                }
                self.alerts.due = Some(Instant::now());
            }
            _ => {
                if let Some(path) = alert.path {
                    self.open_file(path);
                }
            }
        }
    }
}
