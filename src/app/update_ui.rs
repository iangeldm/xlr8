//! The update button, its confirmation and the restart (v1.7.1).

use winit::event_loop::ActiveEventLoop;

use super::remote_ui::RemoteAsk;
use super::{App, Prompt, open_link};
use crate::event::UserEvent;
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::toast::ToastKind;
use crate::ui::widgets::ButtonKind;
use crate::update::{self, Release, UpdateEvent};

const LATER: u8 = 0;
const UPDATE: u8 = 1;

#[derive(Debug, Default)]
pub(super) struct UpdateState {
    release: Option<Release>,
    downloading: bool,
    /// The user asked for a check that has not answered yet.
    checking: bool,
}

impl App {
    /// After the first frame; never while measuring.
    pub(super) fn start_update_check(&mut self) {
        if self.bench.is_some() || !self.settings.config.updates.check {
            return;
        }
        let proxy = self.proxy.clone();
        update::spawn_checker(move |event| {
            let _ = proxy.send_event(UserEvent::Update(event));
        });
    }

    /// The title bar's button, if there is something newer.
    pub(super) fn update_label(&self) -> Option<String> {
        let release = self.update.release.as_ref()?;
        Some(if self.update.downloading {
            "Downloading update\u{2026}".to_owned()
        } else {
            format!("New update v{}", release.version)
        })
    }

    /// «Check for Updates» of the app's menu: works with `updates.check` off.
    pub(super) fn check_for_updates(&mut self) {
        if self.update.release.is_some() {
            self.ask_to_update();
            return;
        }
        if self.update.checking {
            return;
        }
        let proxy = self.proxy.clone();
        self.update.checking = update::spawn_check(move |event| {
            let _ = proxy.send_event(UserEvent::Update(event));
        });
    }

    pub(super) fn ask_to_update(&mut self) {
        if self.update.downloading {
            return;
        }
        let Some(release) = &self.update.release else {
            return;
        };
        // Nothing to install here (macOS, a package, a build from source).
        if release.asset.is_none() {
            open_link(&release.page);
            return;
        }
        self.prompt = Prompt::RemoteConfirm(Box::new(ConfirmDialog {
            title: format!("Update to xlr8 v{}?", release.version),
            message: Some(
                "It is downloaded, checked and installed, then xlr8 restarts.".to_owned(),
            ),
            warning: Some("Programs running in your terminals will be stopped.".to_owned()),
            buttons: vec![
                DialogButton::new("Later", ButtonKind::Secondary),
                DialogButton::new("Update and restart", ButtonKind::Primary),
            ],
            cancel: LATER,
            dont_ask: None,
            purpose: RemoteAsk::Update,
        }));
        self.schedule_redraw();
    }

    pub(super) fn answer_update(&mut self, button: u8, _event_loop: &ActiveEventLoop) {
        if button > UPDATE {
            return;
        }
        self.prompt = Prompt::None;
        if button == UPDATE
            && let Some(release) = self.update.release.clone()
        {
            let dir = self
                .data_dir
                .clone()
                .unwrap_or_else(std::env::temp_dir)
                .join("update");
            self.update.downloading = true;
            let proxy = self.proxy.clone();
            update::spawn_download(release, dir, move |event| {
                let _ = proxy.send_event(UserEvent::Update(event));
            });
        }
        self.schedule_redraw();
    }

    pub(super) fn on_update_event(&mut self, event: UpdateEvent, event_loop: &ActiveEventLoop) {
        match event {
            UpdateEvent::Available(release) => self.update.release = Some(*release),
            UpdateEvent::Checked(release) => {
                self.update.checking = false;
                match release {
                    Some(release) => {
                        self.update.release = Some(*release);
                        // Whatever was opened meanwhile stays; the title
                        // bar's button is there.
                        if matches!(self.prompt, Prompt::None) {
                            self.ask_to_update();
                        }
                    }
                    None => self.push_toast(
                        ToastKind::Info,
                        format!("xlr8 v{} is up to date", env!("CARGO_PKG_VERSION")),
                    ),
                }
            }
            UpdateEvent::Ready(mut installer) => match installer.spawn() {
                // The script waits for this process: close as usual, which
                // saves the session.
                Ok(_) => {
                    // Kept open by the user: the button works again.
                    self.update.downloading = false;
                    self.request_close(event_loop);
                }
                Err(err) => {
                    self.update.downloading = false;
                    self.push_toast(ToastKind::Error, format!("Cannot install: {err}"));
                }
            },
            UpdateEvent::Failed(why) => {
                self.update.downloading = false;
                self.update.checking = false;
                self.push_toast(ToastKind::Error, why);
            }
        }
        self.schedule_redraw();
    }
}
