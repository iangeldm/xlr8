//! Shells: profiles (detected and from `config.json`), integration marks,
//! command records and the [`SessionNotifier`] through which a terminal
//! session reports to whoever owns it.

pub mod detect;
pub mod integration;
#[cfg(test)]
mod live_tests;
pub mod marks;
pub mod profiles;
#[allow(dead_code)] // Used when files are dropped on a terminal, next step.
pub mod quote;
pub mod record;
pub mod tracker;

use std::sync::mpsc;

use winit::event_loop::EventLoopProxy;

use crate::event::UserEvent;

/// Receives the events of a terminal session's background threads. The app
/// uses the winit [`EventLoopProxy`]; tests use an `mpsc::Sender`, so they
/// can run real shells over a PTY without a window.
pub trait SessionNotifier: Send + Clone + 'static {
    /// Delivers `event`. `false` means nobody is listening any more.
    fn notify(&self, event: UserEvent) -> bool;
}

impl SessionNotifier for EventLoopProxy<UserEvent> {
    fn notify(&self, event: UserEvent) -> bool {
        self.send_event(event).is_ok()
    }
}

impl SessionNotifier for mpsc::Sender<UserEvent> {
    fn notify(&self, event: UserEvent) -> bool {
        self.send(event).is_ok()
    }
}
