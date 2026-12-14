//! Desktop notifications (SPEC 14): `OSC 9`, `OSC 777;notify` and long
//! commands, shown through `notify-rust` on the `notify-worker` thread when
//! their tab is not visible.
//!
//! The UI thread decides (visibility, rate limit) and only sends the text;
//! the call itself blocks on Linux (D-Bus), so it never runs there.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use crate::event::TabId;

/// At most one desktop notification per tab in this time; the others only
/// leave the badge.
pub const MIN_INTERVAL: Duration = Duration::from_secs(2);
/// Longest command shown in a long command's title, in characters.
const MAX_COMMAND_CHARS: usize = 60;

/// "Visible" = the active tab of a focused window: nothing to notify.
pub fn visible(active_tab: bool, window_focused: bool) -> bool {
    active_tab && window_focused
}

/// One notification per tab every [`MIN_INTERVAL`].
#[derive(Debug, Default)]
pub struct RateLimit {
    last: HashMap<TabId, Instant>,
}

impl RateLimit {
    /// Whether `tab` may show a notification at `now` (and records it).
    pub fn allow(&mut self, tab: TabId, now: Instant) -> bool {
        match self.last.get(&tab) {
            Some(&at) if now.duration_since(at) < MIN_INTERVAL => false,
            _ => {
                self.last.insert(tab, now);
                true
            }
        }
    }

    pub fn forget(&mut self, tab: TabId) {
        self.last.remove(&tab);
    }
}

/// `✓ <command>` or `✗ <command> · exit N` (the command cut to 60
/// characters).
pub fn long_command_title(command: Option<&str>, ok: bool, exit_code: Option<i32>) -> String {
    let command = command
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .unwrap_or("command");
    let mut short: String = command
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_COMMAND_CHARS)
        .collect();
    if command.chars().count() > MAX_COMMAND_CHARS {
        short.push('…');
    }
    if ok {
        format!("✓ {short}")
    } else {
        match exit_code {
            Some(code) => format!("✗ {short} · exit {code}"),
            None => format!("✗ {short}"),
        }
    }
}

/// A notification for the worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
}

/// Handle to the `notify-worker` thread.
pub struct NotifyWorker {
    tx: Sender<Notification>,
}

impl NotifyWorker {
    pub fn spawn() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Notification>();
        std::thread::Builder::new()
            .name("notify-worker".into())
            .spawn(move || {
                // A failure (notifications off, no notification server) is
                // logged once; the badge and the attention request remain.
                let mut failed = false;
                for note in rx {
                    if let Err(err) = show(&note)
                        && !failed
                    {
                        log::warn!("notifications: cannot show a desktop notification: {err}");
                        failed = true;
                    }
                }
            })?;
        Ok(Self { tx })
    }

    pub fn send(&self, note: Notification) {
        let _ = self.tx.send(note);
    }
}

fn show(note: &Notification) -> Result<(), notify_rust::error::Error> {
    notify_rust::Notification::new()
        .summary(&note.title)
        .body(&note.body)
        .appname("xlr8")
        .show()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_rule() {
        assert!(visible(true, true));
        assert!(!visible(true, false), "minimized or in the background");
        assert!(!visible(false, true), "another tab");
        assert!(!visible(false, false));
    }

    #[test]
    fn one_notification_per_tab_every_two_seconds() {
        let t0 = Instant::now();
        let mut limit = RateLimit::default();
        assert!(limit.allow(TabId(1), t0));
        assert!(!limit.allow(TabId(1), t0 + Duration::from_millis(1_999)));
        assert!(limit.allow(TabId(2), t0), "per tab");
        assert!(limit.allow(TabId(1), t0 + MIN_INTERVAL));
        limit.forget(TabId(2));
        assert!(limit.allow(TabId(2), t0 + Duration::from_millis(1)));
    }

    #[test]
    fn long_command_titles() {
        assert_eq!(
            long_command_title(Some("sleep 12"), true, Some(0)),
            "✓ sleep 12"
        );
        assert_eq!(
            long_command_title(Some("cargo test"), false, Some(101)),
            "✗ cargo test · exit 101"
        );
        assert_eq!(long_command_title(None, false, None), "✗ command");
        let long = "x".repeat(80);
        let title = long_command_title(Some(&long), true, Some(0));
        assert_eq!(title.chars().count(), 2 + MAX_COMMAND_CHARS + 1);
        assert!(title.ends_with('…'));
    }
}
