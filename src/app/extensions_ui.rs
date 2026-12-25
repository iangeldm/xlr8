//! The extensions in the app (SPEC 42): which ones are on, and the update of
//! the ones in use.

use super::{App, NavTooltips, run_in_background};
use crate::bindings::{Keymap, Platform};
use crate::config::{Config, Settings};
use crate::event::UserEvent;
use crate::extensions::migrate::{self, Startup, Step};
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::ui::settings::worker::{SettingsJob, write_patches};
use crate::ui::sidebar::{SidebarSection, ToolsTab};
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

    /// Turns `id` on or off and saves it.
    #[allow(dead_code)]
    pub(super) fn set_extension(&mut self, id: ExtensionId, on: bool) {
        let mut set = self.extensions;
        set.set(id, on);
        self.apply_extensions(set);
        // An update that was not written yet: the whole section, as a part
        // of it would turn the others off.
        let patches = match self.extensions_step {
            Step::Settled | Step::Mark => vec![migrate::patch(id, on)],
            Step::Upgrade(_) | Step::Broken => migrate::patches(set),
        };
        for patch in patches {
            self.send_settings_job(SettingsJob::Patch(patch));
        }
    }

    /// `on` are the extensions from now on: what depends on them is built
    /// again.
    fn apply_extensions(&mut self, on: ExtensionSet) {
        if self.extensions == on {
            return;
        }
        self.extensions = on;
        self.settings.keymap = keymap_of(&self.settings.config, on);
        self.nav_tooltips = NavTooltips::build(&self.settings.keymap);
        if self
            .tools_tab
            .extension()
            .is_some_and(|id| !on.contains(id))
        {
            self.tools_tab = ToolsTab::Files;
            self.sidebar.section = SidebarSection::Files;
            self.sync_files_root(false);
        }
        if let Some(state) = &mut self.settings_ui {
            state.set_extensions(on);
        }
        // The menu lists what was on when it opened.
        self.app_menu = None;
        self.schedule_redraw();
    }
}

/// The shortcuts of `config` with the extensions of `on`; its warnings were
/// already told when the file was read.
pub(super) fn keymap_of(config: &Config, on: ExtensionSet) -> Keymap {
    Keymap::from_config(
        &config.keybindings,
        Platform::current(),
        on,
        &mut Vec::new(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{Action, parse_combo};
    use crate::ui::palette::PaletteKind;

    fn all_but(id: ExtensionId) -> ExtensionSet {
        let mut on = ExtensionSet::all();
        on.set(id, false);
        on
    }

    #[test]
    fn hidden_when_off_nothing_of_it_has_a_shortcut_nor_a_tab() {
        let config = Config::default();
        for &id in ExtensionId::ALL {
            let keymap = keymap_of(&config, all_but(id));
            for action in Action::ALL {
                if action.extension() == Some(id) {
                    assert_eq!(keymap.combo_of(action), None, "{}", action.name());
                }
            }
            assert!(ToolsTab::shown(all_but(id)).all(|t| t.extension() != Some(id)));
        }
        let core = [ToolsTab::Files, ToolsTab::Changes, ToolsTab::Project];
        let none: Vec<ToolsTab> = ToolsTab::shown(ExtensionSet::default()).collect();
        assert_eq!(none, core);
        // On again: where it was.
        if cfg!(feature = "browser") {
            let all: Vec<ToolsTab> = ToolsTab::shown(ExtensionSet::all()).collect();
            assert_eq!(all, ToolsTab::ALL);
        }
    }

    #[test]
    fn hidden_when_off_its_combination_is_free_and_comes_back() {
        let mut config = Config::default();
        config.keybindings.all.insert(
            Action::ToggleApiPanel.name().to_owned(),
            Some("ctrl+alt+j".to_owned()),
        );
        let combo = parse_combo("ctrl+alt+j").expect("a combination");
        let off = keymap_of(&config, all_but(ExtensionId::Api));
        assert_eq!(off.action_for(combo), None, "it goes to the terminal");
        let on = keymap_of(&config, ExtensionSet::all());
        assert_eq!(on.action_for(combo), Some(Action::ToggleApiPanel));
        // Another action can use it meanwhile.
        config.keybindings.all.insert(
            Action::NewTab.name().to_owned(),
            Some("ctrl+alt+j".to_owned()),
        );
        let off = keymap_of(&config, all_but(ExtensionId::Api));
        assert_eq!(off.action_for(combo), Some(Action::NewTab));
    }

    #[test]
    fn hidden_when_off_the_palette_knows_whose_each_row_is() {
        use crate::ui::palette::{BrowserCommand, FilesCommand};
        let of = |kind: PaletteKind| kind.extension();
        assert_eq!(of(PaletteKind::OpenPort), Some(ExtensionId::Browser));
        assert_eq!(
            of(PaletteKind::Browser(BrowserCommand::Reload)),
            Some(ExtensionId::Browser)
        );
        assert_eq!(
            of(PaletteKind::Browser(BrowserCommand::FloatExplorer)),
            None
        );
        assert_eq!(
            of(PaletteKind::Files(FilesCommand::GoToDefinition)),
            Some(ExtensionId::LanguageServers)
        );
        assert_eq!(of(PaletteKind::Files(FilesCommand::ManageSnippets)), None);
        assert_eq!(
            of(PaletteKind::Action(Action::GitGenerateMessage)),
            Some(ExtensionId::AiCommit)
        );
        for kind in crate::utilities::UtilityKind::ALL {
            assert_eq!(of(PaletteKind::Utility(kind)), Some(ExtensionId::Utilities));
        }
    }
}
