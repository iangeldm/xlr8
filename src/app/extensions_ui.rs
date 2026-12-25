//! The extensions in the app (SPEC 42): which ones are on, and the update of
//! the ones in use.

use super::{App, run_in_background};
use crate::config::Settings;
use crate::event::UserEvent;
use crate::extensions::migrate::{self, Startup, Step};
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::ui::settings::worker::write_patches;
use crate::ui::toast::ToastKind;

/// What `ext-migrate` answers.
#[derive(Debug)]
pub enum ExtensionsEvent {
    /// The keyring and `PATH`: extensions to turn on too.
    Found(ExtensionSet),
    /// `config.json` has the result, or why not.
    Written(Result<(), String>),
    /// The files again, once `config.json` parses.
    Decided(Startup),
}

impl App {
    /// Whether `id` is on: the only question the rest of the app asks.
    #[allow(dead_code)]
    pub(super) fn extension_on(&self, id: ExtensionId) -> bool {
        self.extensions.contains(id)
    }

    /// After the first frame of an update: what is slow to ask.
    pub(super) fn finish_extensions_update(&self) {
        let Step::Upgrade(left) = self.extensions_step else {
            return;
        };
        let proxy = self.proxy.clone();
        run_in_background("ext-migrate", move || {
            let event = ExtensionsEvent::Found(left.finish());
            let _ = proxy.send_event(UserEvent::Extensions(event));
        });
    }

    pub(super) fn on_extensions_event(&mut self, event: ExtensionsEvent) {
        match event {
            ExtensionsEvent::Found(more) => {
                self.apply_extensions(self.extensions.with(more));
                self.write_extensions_update();
            }
            ExtensionsEvent::Written(Ok(())) => {
                self.extensions_step = Step::Settled;
                self.mark_extensions_migrated();
            }
            // Not marked: the next start does it again.
            ExtensionsEvent::Written(Err(err)) => self.push_toast(
                ToastKind::Error,
                format!("The extensions in use were not saved: {err}"),
            ),
            ExtensionsEvent::Decided(start) => {
                self.apply_extensions(start.on);
                self.extensions_step = start.step;
                match &self.extensions_step {
                    Step::Mark => self.mark_extensions_migrated(),
                    Step::Upgrade(_) => self.finish_extensions_update(),
                    Step::Settled | Step::Broken => {}
                }
            }
        }
    }

    /// Writes the section off the UI thread; `state.json` is marked once it
    /// is there.
    fn write_extensions_update(&self) {
        let Some(paths) = self.paths.clone() else {
            return;
        };
        let patches = migrate::patches(self.extensions);
        let proxy = self.proxy.clone();
        run_in_background("ext-migrate", move || {
            let event = ExtensionsEvent::Written(write_patches(&paths, &patches));
            let _ = proxy.send_event(UserEvent::Extensions(event));
        });
    }

    fn mark_extensions_migrated(&mut self) {
        self.app_state.extensions_migrated = true;
        if let Some(path) = &self.state_file {
            self.app_state.save_in_background(path.clone());
        }
    }

    /// `config.json` was read again.
    pub(super) fn reload_extensions(&mut self, settings: &Settings) {
        // A bench keeps the ones it started with.
        if self.bench.is_some() {
            return;
        }
        match self.extensions_step {
            Step::Settled | Step::Mark => {
                self.apply_extensions(settings.config.extensions.on());
            }
            // The file does not have the section yet.
            Step::Upgrade(_) => {}
            // It parses now: decide what the start could not.
            Step::Broken => {
                let Some(paths) = self.paths.clone() else {
                    return;
                };
                let migrated = self.app_state.extensions_migrated;
                let home = self.home_dir.clone();
                let proxy = self.proxy.clone();
                run_in_background("ext-migrate", move || {
                    let start = migrate::begin(&paths, migrated, home.as_deref());
                    let event = ExtensionsEvent::Decided(start);
                    let _ = proxy.send_event(UserEvent::Extensions(event));
                });
            }
        }
    }

    fn apply_extensions(&mut self, on: ExtensionSet) {
        self.extensions = on;
    }
}
