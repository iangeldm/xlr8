//! The app side of the desktop notifications (SPEC 14): what a tab asks
//! for (`OSC 9`, `OSC 777;notify`) or a long command that finished, when the
//! tab is not visible: a desktop notification (at most one per tab every
//! 2 s), the taskbar/Dock attention request and a badge on the tab.

use std::time::Instant;

use winit::window::UserAttentionType;

use super::App;
use crate::blocks::render::format_duration;
use crate::event::TabId;
use crate::history::FinishedCommand;
use crate::notifications::{self, Notification, NotifyWorker};
use crate::shell::record::CommandState;

impl App {
    /// `UserEvent::Notify`: `OSC 9` or `OSC 777;notify` from `tab`.
    pub(super) fn on_osc_notify(&mut self, tab: TabId, title: Option<String>, body: String) {
        let config = self.settings.config.notifications;
        if !config.enabled || !config.osc {
            return;
        }
        let title = title.unwrap_or_else(|| format!("xlr8 · {}", self.tab_title(tab)));
        self.notify(tab, title, body);
    }

    /// Commands of `tab` that just finished: the ones that ran at least
    /// `notifications.long_command_secs` notify.
    pub(super) fn notify_long_commands(&mut self, tab: TabId, finished: &[FinishedCommand]) {
        let config = self.settings.config.notifications;
        if !config.enabled || config.long_command_secs == 0 || self.bench.is_some() {
            return;
        }
        let min = std::time::Duration::from_secs(config.long_command_secs.into());
        for command in finished {
            let Some(duration) = command.duration.filter(|d| *d >= min) else {
                continue;
            };
            let ok = command.state == CommandState::Succeeded;
            let title = notifications::long_command_title(
                command.command.as_deref(),
                ok,
                command.exit_code,
            );
            let body = format!("{} · {}", format_duration(duration), self.tab_title(tab));
            self.notify(tab, title, body);
        }
    }

    fn tab_title(&self, tab: TabId) -> String {
        self.tabs
            .get(tab)
            .map_or_else(String::new, |t| t.display_title())
    }

    fn notify(&mut self, tab: TabId, title: String, body: String) {
        let active = self.tabs.active_id() == Some(tab);
        if notifications::visible(active, self.window_focused) {
            return;
        }
        let Some(entry) = self.tabs.get_mut(tab) else {
            return;
        };
        entry.attention = true;
        if let Some(window) = &self.window {
            window.request_user_attention(Some(UserAttentionType::Informational));
        }
        if self.notify_limit.allow(tab, Instant::now()) {
            if self.notify_worker.is_none() {
                match NotifyWorker::spawn() {
                    Ok(worker) => self.notify_worker = Some(worker),
                    Err(err) => log::warn!("notifications: cannot start notify-worker: {err}"),
                }
            }
            if let Some(worker) = &self.notify_worker {
                worker.send(Notification { title, body });
            }
        }
        self.schedule_redraw();
    }

    /// The active tab of a focused window is visible: its badge goes.
    pub(super) fn clear_attention(&mut self) {
        if !self.window_focused {
            return;
        }
        if let Some(tab) = self.tabs.active_mut()
            && tab.attention
        {
            tab.attention = false;
            self.schedule_redraw();
        }
    }
}
