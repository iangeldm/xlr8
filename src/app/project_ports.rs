//! The Ports section (SPEC 32): when it scans and what its rows do. The only
//! timer of the Project tab lives here.

use std::time::Duration;

use super::*;
use crate::project::ports::{self, ListeningPort, Terminals};
use crate::project::{PortsState, ProjectEvent, ProjectState};
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::project::{PanelAction, PanelRow, RowButton, RowKey, Section, SectionView, Tone};
use crate::ui::widgets::ButtonKind;

/// Between scans while the section is on screen.
const SCAN_EVERY: Duration = Duration::from_secs(3);
/// How long `SIGTERM` gets before `Force kill` is offered.
const TERM_WAIT: Duration = Duration::from_secs(3);
/// Buttons of the confirmation: `0` is the default.
const KILL_CANCEL: u8 = 0;
const KILL_CONFIRM: u8 = 1;

/// Scans started, for `--bench project`.
static SCANS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) fn scans_made() -> usize {
    SCANS.load(std::sync::atomic::Ordering::Relaxed)
}

/// What `Kill process` asks to confirm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KillAsk {
    pid: u32,
    started: u64,
    force: bool,
}

impl App {
    /// The section is open in a window that can be seen.
    fn ports_shown(&self) -> bool {
        self.project.is_some()
            && self.sidebar.project.is_open(Section::Ports)
            && self
                .window
                .as_ref()
                .is_some_and(|w| w.is_minimized() != Some(true) && w.is_visible() != Some(false))
    }

    /// Scans when one is due; returns when to come back. With the section
    /// out of sight there is no timer at all.
    pub(super) fn tick_ports(&mut self, now: Instant) -> Option<Instant> {
        if !self.ports_shown() {
            // The next time it shows, it scans at once.
            if let Some(state) = &mut self.project {
                state.ports.next_at = None;
            }
            return None;
        }
        let state = self.project.as_ref()?;
        if state.ports.scanning {
            // The answer wakes the loop.
            return None;
        }
        match state.ports.next_at {
            Some(at) if now < at => Some(at),
            _ => {
                self.scan_ports();
                None
            }
        }
    }

    pub(super) fn terminals(&self) -> Terminals {
        let mut out = Terminals::default();
        for tab in self.tabs.tabs() {
            if let Some(pid) = tab.session.shell_pid() {
                out.shells.push((tab.id, pid));
            }
            out.detected
                .extend(tab.ports.urls.iter().map(|u| (tab.id, u.port)));
        }
        out
    }

    /// Starts a scan on `project-io`; never two at once.
    pub(super) fn scan_ports(&mut self) {
        let terminals = self.terminals();
        let Some(state) = &mut self.project else {
            return;
        };
        if state.ports.scanning {
            return;
        }
        state.ports.scanning = true;
        SCANS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (generation, show_all) = (state.generation, state.ports.show_all);
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let result = ports::scan().map(|s| ports::rows(&s, &terminals, show_all));
            let event = ProjectEvent::Ports { generation, result };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    /// A scan's answer. One that changes nothing draws nothing.
    pub(super) fn on_ports(&mut self, generation: u64, result: Result<Vec<ListeningPort>, String>) {
        let Some(state) = self.project.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        state.ports.scanning = false;
        state.ports.next_at = Some(Instant::now() + SCAN_EVERY);
        let (list, error) = match result {
            Ok(list) => (list, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        // Waiting on a process to end changes what its row offers.
        let same = state.ports.loaded
            && state.ports.list == list
            && state.ports.error == error
            && state.ports.asked.is_empty();
        state
            .ports
            .asked
            .retain(|pid, _| list.iter().any(|p| p.pid == Some(*pid)));
        state.ports.loaded = true;
        state.ports.list = list;
        state.ports.error = error;
        if !same {
            self.project_refresh_rows();
        }
    }

    pub(super) fn port_action(&mut self, index: usize, action: PanelAction) {
        let Some(state) = &self.project else {
            return;
        };
        let Some(port) = state.ports.list.get(index).cloned() else {
            return;
        };
        match action {
            PanelAction::Activate | PanelAction::OpenBrowser => {
                let printed = port.tab.and_then(|id| self.tabs.get(id)).and_then(|t| {
                    t.ports
                        .urls
                        .iter()
                        .find(|u| u.port == port.port)
                        .map(|u| u.url.clone())
                });
                let url = printed.unwrap_or_else(|| format!("http://localhost:{}", port.port));
                self.open_url_in_panel(url);
            }
            PanelAction::ShowTerminal => {
                if let Some(id) = port.tab
                    && self.tabs.activate_id(id)
                {
                    self.on_active_tab_changed();
                }
            }
            PanelAction::Kill | PanelAction::ForceKill => {
                self.confirm_kill(&port, action == PanelAction::ForceKill);
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    fn confirm_kill(&mut self, port: &ListeningPort, force: bool) {
        let (Some(pid), Some(started)) = (port.pid, port.started) else {
            return;
        };
        let terminal = port.tab.and_then(|id| self.tabs.index_of(id)).map_or_else(
            || "not started by xlr8".to_owned(),
            |at| format!("Terminal {}", at + 1),
        );
        let verb = if force { "Force kill" } else { "Kill" };
        self.prompt = Prompt::KillConfirm(Box::new(ConfirmDialog {
            title: format!("{verb} {}?", port.process),
            message: Some(format!(
                "PID {pid} \u{b7} port {} \u{b7} {terminal}",
                port.port
            )),
            warning: Some("Only this process is ended, not the ones it started.".to_owned()),
            buttons: vec![
                DialogButton::new("Cancel", ButtonKind::Secondary),
                DialogButton::new(verb, ButtonKind::Danger),
            ],
            cancel: KILL_CANCEL,
            dont_ask: None,
            purpose: KillAsk {
                pid,
                started,
                force,
            },
        }));
        self.schedule_redraw();
    }

    /// A button of the confirmation.
    pub(super) fn kill_confirm_button(&mut self, button: u8) {
        let Prompt::KillConfirm(dialog) = &self.prompt else {
            return;
        };
        let ask = dialog.purpose;
        if button != KILL_CONFIRM && button != KILL_CANCEL {
            return;
        }
        self.prompt = Prompt::None;
        self.schedule_redraw();
        if button != KILL_CONFIRM {
            return;
        }
        let Some(state) = &mut self.project else {
            return;
        };
        state.ports.failed = None;
        let generation = state.generation;
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let result = ports::kill(ask.pid, ask.started, ask.force);
            let event = ProjectEvent::Killed {
                generation,
                pid: ask.pid,
                result,
            };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_killed(&mut self, generation: u64, pid: u32, result: Result<(), String>) {
        let Some(state) = self.project.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        match result {
            Ok(()) => {
                state.ports.asked.insert(pid, Instant::now());
                state.ports.next_at = None;
            }
            Err(error) => {
                if error == ports::PID_REUSED {
                    state.ports.next_at = None;
                    self.push_toast(ToastKind::Warning, error.clone());
                }
                if let Some(state) = &mut self.project {
                    state.ports.failed = Some((pid, error));
                }
            }
        }
        self.project_refresh_rows();
    }

    /// The header's buttons of the section.
    pub(super) fn ports_header(&mut self, action: PanelAction) {
        match action {
            PanelAction::ShowAll => {
                if let Some(state) = &mut self.project {
                    state.ports.show_all = !state.ports.show_all;
                    state.ports.next_at = None;
                }
                self.project_refresh_rows();
            }
            PanelAction::Refresh => self.scan_ports(),
            _ => {}
        }
    }

    pub(super) fn ports_view(&self, state: &ProjectState) -> SectionView {
        let PortsState {
            list,
            show_all,
            loaded,
            error,
            asked,
            failed,
            ..
        } = &state.ports;
        let button = |action, icon, tip| RowButton { action, icon, tip };
        let mut rows: Vec<PanelRow> = list
            .iter()
            .enumerate()
            .map(|(i, port)| {
                let mut detail = port.process.clone();
                if let Some(pid) = port.pid {
                    detail.push_str(&format!(" \u{b7} PID {pid}"));
                }
                detail.push_str(&format!(" \u{b7} {}", port.address));
                if let Some(at) = port.tab.and_then(|id| self.tabs.index_of(id)) {
                    detail.push_str(&format!(" \u{b7} Terminal {}", at + 1));
                }
                let mut buttons = vec![button(
                    PanelAction::OpenBrowser,
                    Icon::ExternalLink,
                    "Open in browser",
                )];
                if port.tab.is_some() {
                    buttons.push(button(
                        PanelAction::ShowTerminal,
                        Icon::Terminal,
                        "Show terminal",
                    ));
                }
                let mut tone = Tone::Muted;
                let killable = port.started.is_some()
                    && port
                        .pid
                        .is_some_and(|pid| !ports::protected(pid, &port.process));
                if killable {
                    let slow = cfg!(unix)
                        && port
                            .pid
                            .and_then(|pid| asked.get(&pid))
                            .is_some_and(|at| at.elapsed() >= TERM_WAIT);
                    buttons.push(if slow {
                        button(PanelAction::ForceKill, Icon::Error, "Force kill")
                    } else {
                        button(PanelAction::Kill, Icon::Trash, "Kill process")
                    });
                }
                if let Some((pid, why)) = failed
                    && port.pid == Some(*pid)
                {
                    detail = why.clone();
                    tone = Tone::Bad;
                }
                PanelRow {
                    key: RowKey::Port(i),
                    title: port.port.to_string(),
                    detail,
                    tone,
                    buttons,
                    ..PanelRow::default()
                }
            })
            .collect();
        if let Some(error) = error {
            rows.push(PanelRow::note(error.clone()));
        } else if !loaded {
            rows.push(PanelRow::note("Looking for ports\u{2026}"));
        } else if rows.is_empty() {
            rows.push(PanelRow::note(if *show_all {
                "Nothing is listening"
            } else {
                "No ports from xlr8's terminals"
            }));
        }
        let eye = if *show_all {
            button(
                PanelAction::ShowAll,
                Icon::Check,
                "Showing all: show only xlr8's",
            )
        } else {
            button(PanelAction::ShowAll, Icon::Eye, "Show all")
        };
        SectionView {
            section: Section::Ports,
            badge: (!list.is_empty()).then(|| list.len().to_string()),
            buttons: vec![
                eye,
                button(PanelAction::Refresh, Icon::RotateCcw, "Refresh"),
            ],
            rows,
        }
    }
}
