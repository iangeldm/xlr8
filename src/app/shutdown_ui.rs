//! The app side of the safe close (SPEC 14): closing the window stops the
//! busy tabs with Ctrl+C (then kills what is left), saves the session one
//! last time and exits. The window stays up meanwhile, with a
//! `Stopping N processes…` strip; a second close kills at once.

use std::time::Instant;

use alacritty_terminal::term::TermMode;
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use super::{App, Prompt};
use crate::blocks::InputMode;
use crate::config::ConfirmClose;
use crate::config::patch::ConfigPatch;
use crate::event::TabId;
use crate::restore::store::StoreRequest;
use crate::session::TermSession;
use crate::shutdown::{self, Busy, SAVE_WAIT, ShutdownState, Step, TabProbe};
use crate::tabs::Tab;
use crate::ui::close_dialog::{self, CloseDialog, CloseTarget};
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::worker::SettingsJob;
use crate::ui::widgets::Painter;

impl App {
    /// The window's close button, `Alt+F4` or the system's close: the first
    /// one starts the safe close, the next one ends it at once.
    pub(super) fn request_close(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        match &self.shutdown {
            ShutdownState::Running => self.confirm_window_close(now, event_loop),
            ShutdownState::Stopping { busy, .. } => {
                log::info!("close: second close, killing what is still running");
                let busy = busy.clone();
                self.kill_tabs(&busy);
                self.finish_stopping(now, event_loop);
            }
            ShutdownState::Saving { .. } => event_loop.exit(),
        }
    }

    fn begin_shutdown(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let mut busy = Vec::new();
        for tab in self.tabs.tabs() {
            match shutdown::busy(&probe(tab)) {
                Busy::No => {}
                Busy::Yes | Busy::Unknown => {
                    tab.session.interrupt();
                    busy.push(tab.id);
                    if let Some(id) = running_record(tab) {
                        self.closing_records.insert((tab.id, id));
                    }
                }
            }
        }
        if busy.is_empty() {
            self.finish_stopping(now, event_loop);
            return;
        }
        log::info!("close: stopping {} tabs with Ctrl+C", busy.len());
        self.shutdown = ShutdownState::Stopping {
            started: now,
            busy,
            second_ctrl_c_sent: false,
        };
        self.schedule_redraw();
    }

    /// Advances the close (called before the event loop sleeps); returns
    /// when to wake for its next deadline.
    pub(super) fn shutdown_tick(
        &mut self,
        now: Instant,
        event_loop: &ActiveEventLoop,
    ) -> Option<Instant> {
        match self.shutdown.clone() {
            ShutdownState::Running => None,
            ShutdownState::Saving { since } => {
                let until = since + SAVE_WAIT;
                if now >= until {
                    log::warn!("close: the final save did not answer in time; exiting");
                    event_loop.exit();
                    return None;
                }
                Some(until)
            }
            ShutdownState::Stopping {
                started,
                busy,
                second_ctrl_c_sent,
            } => {
                let timeout = std::time::Duration::from_millis(
                    self.settings.config.session.close_timeout_ms.into(),
                );
                let mut second = second_ctrl_c_sent;
                let mut busy: Vec<TabId> = busy
                    .into_iter()
                    .filter(|id| {
                        self.tabs
                            .get(*id)
                            .is_some_and(|tab| !shutdown::stopped(&probe(tab), second))
                    })
                    .collect();
                if !busy.is_empty() {
                    match shutdown::step(started, second, timeout, now) {
                        Step::SecondCtrlC => {
                            for id in &busy {
                                if let Some(tab) = self.tabs.get(*id) {
                                    tab.session.interrupt();
                                }
                            }
                            second = true;
                            // Tabs that cannot tell count as stopped now.
                            busy.retain(|id| {
                                self.tabs
                                    .get(*id)
                                    .is_some_and(|tab| !shutdown::stopped(&probe(tab), true))
                            });
                        }
                        Step::Kill => {
                            log::info!("close: killing {} tabs after the timeout", busy.len());
                            self.kill_tabs(&busy);
                            busy.clear();
                        }
                        Step::Wait(_) => {}
                    }
                }
                if busy.is_empty() {
                    self.finish_stopping(now, event_loop);
                    return self.shutdown_tick(now, event_loop);
                }
                let changed = matches!(&self.shutdown, ShutdownState::Stopping { busy: b, .. } if b.len() != busy.len());
                self.shutdown = ShutdownState::Stopping {
                    started,
                    busy,
                    second_ctrl_c_sent: second,
                };
                if changed {
                    self.schedule_redraw();
                }
                match shutdown::step(started, second, timeout, now) {
                    Step::Wait(at) => Some(at),
                    _ => Some(now),
                }
            }
        }
    }

    /// Every busy tab stopped (or was killed): the final save, then exit
    /// when it answers (or after [`SAVE_WAIT`]).
    pub(super) fn finish_stopping(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(store) = &self.session_store else {
            event_loop.exit();
            return;
        };
        if let Some(meta) = self.session_meta(true) {
            store.send(StoreRequest::Meta(Box::new(meta)));
        }
        store.send(StoreRequest::Final);
        self.session_meta_dirty = false;
        self.shutdown = ShutdownState::Saving { since: now };
        self.schedule_redraw();
    }

    /// `UserEvent::SessionSaved`.
    pub(super) fn on_session_saved(&mut self, event_loop: &ActiveEventLoop) {
        if matches!(self.shutdown, ShutdownState::Saving { .. }) {
            event_loop.exit();
        }
    }

    fn kill_tabs(&mut self, ids: &[TabId]) {
        for id in ids {
            if let Some(tab) = self.tabs.get_mut(*id) {
                tab.session.close_pty();
            }
        }
    }

    /// The `Stopping N processes…` strip above the status bar.
    pub(super) fn draw_shutdown_strip(p: &mut Painter, viewport: Rect, statusbar_h: f32, n: usize) {
        let t = *p.tokens();
        let h = statusbar_h;
        let strip = Rect::new(0.0, viewport.h - statusbar_h - h, viewport.w, h);
        p.rect(strip, rgba(t.warning, 1.0), None, 0.0, viewport);
        let label = p.styled(
            &shutdown::stopping_label(n),
            crate::ui::design::LABEL,
            Some(strip.w),
        );
        let x = strip.x + p.s(crate::ui::design::SPACE[4]);
        p.emit_centered_y(
            &label,
            x,
            strip.y,
            strip.h,
            rgba(p.theme.background, 1.0),
            viewport,
        );
    }
}

/// What closing needs to know about `tab`.
fn probe(tab: &Tab) -> TabProbe {
    probe_session(&tab.session)
}

/// The id of the record running in `tab`, if any.
fn running_record(tab: &Tab) -> Option<u64> {
    tab.session
        .command_log()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .current()
        .map(|r| r.id)
}

impl App {
    /// The busy tabs, for the close dialog.
    fn busy_tabs(&self) -> usize {
        self.tabs
            .tabs()
            .iter()
            .filter(|tab| shutdown::busy(&probe_session(&tab.session)) != Busy::No)
            .count()
    }

    /// A closed tab's session: killed at once when idle, else stopped in the
    /// background (Ctrl+C, a second one, kill at the timeout).
    pub(super) fn close_session(&mut self, mut session: TermSession) {
        if shutdown::busy(&probe_session(&session)) == Busy::No {
            session.kill();
            return;
        }
        session.interrupt();
        self.background_close.push(session, Instant::now());
    }

    /// Advances the background closes; returns when to come back.
    pub(super) fn background_close_tick(&mut self, now: Instant) -> Option<Instant> {
        if self.background_close.len() == 0 {
            return None;
        }
        let timeout =
            std::time::Duration::from_millis(self.settings.config.session.close_timeout_ms.into());
        self.background_close.tick(
            now,
            timeout,
            |session, second| shutdown::stopped(&probe_session(session), second),
            TermSession::interrupt,
            TermSession::close_pty,
        )
    }

    /// The close button of a tab, `close_tab` or `Ctrl+W`: asks first when
    /// an editor pane has unsaved edits or when `session.confirm_close` says
    /// so and a terminal tab is busy.
    pub(super) fn request_close_tab(&mut self, id: TabId, event_loop: &ActiveEventLoop) {
        if self.pane_has_dirty_editor_tabs(id) {
            self.confirm_close_editor_pane(id);
            return;
        }
        // An open transaction is rolled back only if the user says so.
        #[cfg(feature = "sql")]
        if self.sql_confirm_close(id) {
            return;
        }
        let busy = self
            .tabs
            .get(id)
            .is_some_and(|tab| shutdown::busy(&probe_session(&tab.session)) != Busy::No);
        let ask = busy && self.settings.config.session.confirm_close != ConfirmClose::Never;
        if ask {
            self.prompt = Prompt::CloseConfirm(CloseDialog {
                target: CloseTarget::Tab(id),
                busy: 1,
                dont_ask: false,
            });
            self.schedule_redraw();
        } else {
            self.close_tab(id, event_loop);
        }
    }

    /// The window's close when nothing runs yet: asks about unsaved editor
    /// files first, then `session.confirm_close` for busy terminals.
    fn confirm_window_close(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        if matches!(self.prompt, Prompt::EditorConfirm(_)) {
            // Closing again while the dirty-save dialog is up discards and closes.
            self.prompt = Prompt::None;
            self.discard_dirty_on_close = true;
        } else if !self.discard_dirty_on_close && self.has_dirty_editor_tabs() {
            self.confirm_close_window_dirty();
            return;
        }
        if matches!(
            &self.prompt,
            Prompt::CloseConfirm(CloseDialog {
                target: CloseTarget::Window,
                ..
            })
        ) {
            // Closing again with the dialog up: close.
            self.prompt = Prompt::None;
            self.begin_shutdown(now, event_loop);
            return;
        }
        let busy = self.busy_tabs();
        let ask = match self.settings.config.session.confirm_close {
            ConfirmClose::Never => false,
            ConfirmClose::Running => busy > 0,
            ConfirmClose::Always => true,
        };
        if ask {
            self.prompt = Prompt::CloseConfirm(CloseDialog {
                target: CloseTarget::Window,
                busy,
                dont_ask: false,
            });
            self.schedule_redraw();
        } else {
            self.begin_shutdown(now, event_loop);
        }
    }

    pub(super) fn close_dialog_button(&mut self, button: u8, event_loop: &ActiveEventLoop) {
        match button {
            close_dialog::CLOSE => self.close_dialog_confirm(event_loop),
            close_dialog::CANCEL => {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            close_dialog::DONT_ASK => {
                if let Prompt::CloseConfirm(dialog) = &mut self.prompt {
                    dialog.dont_ask = !dialog.dont_ask;
                }
                self.schedule_redraw();
            }
            _ => {}
        }
    }

    /// `Enter` closes, `Esc` cancels, `Space` toggles `Don't ask again`.
    pub(super) fn close_dialog_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                self.close_dialog_button(close_dialog::CLOSE, event_loop)
            }
            Key::Named(NamedKey::Escape) => {
                self.close_dialog_button(close_dialog::CANCEL, event_loop)
            }
            Key::Named(NamedKey::Space) => {
                self.close_dialog_button(close_dialog::DONT_ASK, event_loop)
            }
            _ => {}
        }
    }

    fn close_dialog_confirm(&mut self, event_loop: &ActiveEventLoop) {
        let Prompt::CloseConfirm(dialog) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        if dialog.dont_ask {
            // Stays explicit in config.json.
            let patch = ConfigPatch::Set {
                path: crate::config::patch::parse_path("session.confirm_close"),
                value: serde_json::Value::String("never".to_owned()),
            };
            match &self.settings_worker {
                Some(worker) => worker.send(SettingsJob::Patch(patch)),
                None => log::warn!("close: no config directory; `Don't ask again` not saved"),
            }
        }
        match dialog.target {
            CloseTarget::Window => self.begin_shutdown(Instant::now(), event_loop),
            CloseTarget::Tab(id) => self.close_tab(id, event_loop),
        }
        self.schedule_redraw();
    }

    /// «Rerun» on a restored interrupted block: its command goes to the
    /// input editor of the active tab, not run, with the focus. `false`
    /// for any other block (they re-run as before).
    pub(super) fn rerun_restored(&mut self, record: u64) -> bool {
        let Some(tab) = self.tabs.active() else {
            return false;
        };
        let command = {
            let log = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match log.records().iter().find(|r| r.id == record) {
                Some(r) if r.origin.is_restored() => r.command.clone(),
                _ => return false,
            }
        };
        let Some(command) = command else {
            return true;
        };
        let id = tab.id;
        if !matches!(self.prompt, Prompt::None) {
            self.prompt = Prompt::None;
        }
        if self.sync_active_input_mode() == InputMode::Editor {
            self.set_editor_text(id, &command);
        } else if let Some(tab) = self.tabs.get(id) {
            // No input editor: the text on the shell's line, not run.
            tab.session.write(command.as_bytes());
        }
        self.schedule_redraw();
        true
    }
}

/// Whether nothing runs in the shell of `session`.
pub(super) fn is_idle(session: &TermSession) -> bool {
    shutdown::busy(&probe_session(session)) == Busy::No
}

/// Whether something is known to run in it.
pub(super) fn runs_something(session: &TermSession) -> bool {
    shutdown::busy(&probe_session(session)) == Busy::Yes
}

/// Whether what ran in it ended, after one or two Ctrl+C.
pub(super) fn has_stopped(session: &TermSession, second_ctrl_c_sent: bool) -> bool {
    shutdown::stopped(&probe_session(session), second_ctrl_c_sent)
}

/// What closing needs to know about a session.
fn probe_session(session: &TermSession) -> TabProbe {
    let mode = *session.term().lock().mode();
    let (integrated, running_record) = {
        let log = session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (log.is_integrated(), log.current().is_some())
    };
    TabProbe {
        integrated,
        running_record,
        direct_tui: mode.intersects(
            TermMode::ALT_SCREEN | TermMode::MOUSE_MODE | TermMode::KITTY_KEYBOARD_PROTOCOL,
        ),
        alt_screen: mode.contains(TermMode::ALT_SCREEN),
        foreground_busy: session.foreground_busy(),
        exited: session.has_exited(),
    }
}
