//! The extensions in the app (SPEC 42): which ones are on, and the update of
//! the ones in use.

use std::time::{Duration, Instant};

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::{App, NavTooltips, Prompt, run_in_background};
use crate::bindings::{Action, Keymap, Platform};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::config::patch::ConfigPatch;
use crate::config::{Config, Settings};
use crate::event::UserEvent;
use crate::extensions::migrate::{self, Startup, Step};
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::input::Mods;
use crate::lsp::extensions::EXTENSIONS;
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::extensions::{ExtensionsPanelState, Focus, States, Tools, settings_page};
use crate::ui::settings::controls::EditOutcome;
use crate::ui::settings::worker::{SettingsJob, write_patches};
use crate::ui::sidebar::{SidebarSection, ToolsTab};
use crate::ui::state::WidgetId;
use crate::ui::toast::ToastKind;
use crate::ui::widgets::ButtonKind;

/// How long a change of the view takes to be in `config.json`.
const SAVED_WITHIN: Duration = Duration::from_secs(1);

/// The question before turning off one with work open.
pub(super) struct ExtensionConfirm {
    pub dialog: ConfirmDialog<ExtensionId>,
    /// The button that `Enter` presses.
    pub focus: u8,
    /// The view under it.
    panel: Box<ExtensionsPanelState>,
}

const CANCEL: u8 = 0;
const TURN_OFF: u8 = 1;

impl Prompt {
    /// The Extensions view, also under its question.
    pub(super) fn extensions_panel(&self) -> Option<&ExtensionsPanelState> {
        match self {
            Prompt::Extensions(panel) => Some(panel),
            Prompt::ExtensionConfirm(confirm) => Some(&confirm.panel),
            _ => None,
        }
    }

    pub(super) fn extensions_panel_mut(&mut self) -> Option<&mut ExtensionsPanelState> {
        match self {
            Prompt::Extensions(panel) => Some(panel),
            Prompt::ExtensionConfirm(confirm) => Some(&mut confirm.panel),
            _ => None,
        }
    }
}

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
    pub(super) fn reload_extensions(&mut self, settings: &Settings, changed_at: Instant) {
        // A bench keeps the ones it started with.
        if self.bench.is_some() {
            return;
        }
        match self.extensions_step {
            Step::Settled | Step::Mark => {
                let saving = self
                    .extensions_set_at
                    .is_some_and(|at| changed_at < at + SAVED_WITHIN);
                if !saving {
                    self.follow_extensions(settings.config.extensions.on());
                }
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

    /// Opens the view, or closes it.
    pub(super) fn toggle_extensions_view(&mut self) {
        if matches!(self.prompt, Prompt::Extensions(_)) {
            self.prompt = Prompt::None;
        } else if self.close_settings() {
            self.show_extensions_view(ExtensionsPanelState::default());
        }
        self.schedule_redraw();
    }

    /// Opens the view on `id`.
    pub(super) fn open_extensions_view(&mut self, id: ExtensionId) {
        if self.close_settings() {
            self.show_extensions_view(ExtensionsPanelState::on(id));
        }
        self.schedule_redraw();
    }

    fn show_extensions_view(&mut self, state: ExtensionsPanelState) {
        // It takes the terminals' place.
        self.completion = None;
        self.prompt = Prompt::Extensions(Box::new(state));
        self.refresh_extensions_status();
    }

    /// Installs, repairs or removes the tool at `index`, as its button says.
    fn press_extension_tool(&mut self, index: u8) {
        let index = usize::from(index);
        if let (Some(tool), Some((_, kind))) = (EXTENSIONS.get(index), self.tools.button(index)) {
            self.run_extension_job(tool.id, kind != ButtonKind::Danger);
        }
    }

    pub(super) fn extensions_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        let shortcut = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods);
        if shortcut == Some(Action::OpenExtensions) {
            return self.toggle_extensions_view();
        }
        let states = self.extension_states();
        let line = (40.0 * self.effective_ui_scale()).round();
        let Prompt::Extensions(state) = &mut self.prompt else {
            return;
        };
        let searching = state.focus == Focus::Search;
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                if !state.clear_search() {
                    self.prompt = Prompt::None;
                }
            }
            Key::Named(NamedKey::ArrowDown) => state.step(1),
            Key::Named(NamedKey::ArrowUp) => state.step(-1),
            Key::Named(NamedKey::PageDown) => {
                let [x, y] = [state.detail_rect.x, state.detail_rect.y];
                state.wheel(x, y, state.detail_rect.h - line);
            }
            Key::Named(NamedKey::PageUp) => {
                let [x, y] = [state.detail_rect.x, state.detail_rect.y];
                state.wheel(x, y, line - state.detail_rect.h);
            }
            Key::Named(NamedKey::Tab) => {
                state.step_focus(if mods.shift() { -1 } else { 1 }, states, &self.tools);
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) if !searching => {
                let (focus, shown) = (state.focus, state.shown());
                match (focus, shown) {
                    (Focus::Switch, Some(id)) => self.press_extension_switch(id),
                    (Focus::OffNow, Some(id)) => self.ask_extension_off(id),
                    (Focus::Settings, Some(id)) => self.open_extension_settings(id),
                    (Focus::Refresh, _) => self.refresh_extensions_status(),
                    (Focus::Tool(index), _) => self.press_extension_tool(index),
                    _ => {}
                }
            }
            _ if searching && matches!(shortcut, Some(Action::Paste | Action::PasteOrLiteral)) => {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            }
            key if searching => {
                let text = event.text.as_ref().map(|t| t.as_str());
                if state.search.handle_key(key, text, mods) == EditOutcome::Changed {
                    state.search_changed();
                }
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    /// A press at `x`, `y`, on `hit`; `false` outside the view.
    pub(super) fn extensions_press(&mut self, x: f32, y: f32, hit: Option<WidgetId>) -> bool {
        let Prompt::Extensions(state) = &mut self.prompt else {
            return false;
        };
        if !state.rect.contains(x, y) {
            return false;
        }
        state.focus_visible = false;
        match hit {
            Some(WidgetId::ExtensionsSearch) => state.focus = Focus::Search,
            Some(WidgetId::ExtensionRow(id)) => state.select(id),
            Some(WidgetId::ExtensionSwitch(id)) => {
                state.select(id);
                self.press_extension_switch(id);
            }
            Some(WidgetId::ExtensionDetailSwitch) => {
                state.focus = Focus::Switch;
                if let Some(id) = state.shown() {
                    self.press_extension_switch(id);
                }
            }
            Some(WidgetId::ExtensionSettings) => {
                if let Some(id) = state.shown() {
                    self.open_extension_settings(id);
                }
            }
            Some(WidgetId::ExtensionOffNow) => {
                if let Some(id) = state.shown() {
                    self.ask_extension_off(id);
                }
            }
            Some(WidgetId::ExtensionTool(index)) => self.press_extension_tool(index),
            Some(WidgetId::ExtensionToolsRefresh) => self.refresh_extensions_status(),
            Some(WidgetId::ExtensionsClose) => self.prompt = Prompt::None,
            _ => {}
        }
        self.schedule_redraw();
        true
    }

    pub(super) fn extension_states(&self) -> States {
        States {
            on: self.extensions,
            turning_off: self.extensions_ending,
            installing: installing(&self.tools),
        }
    }

    fn press_extension_switch(&mut self, id: ExtensionId) {
        if self.tools.busy(id) {
            return;
        }
        // One that is turning off stays.
        if self.extension_on(id) && !self.extensions_ending.contains(id) {
            self.ask_extension_off(id);
        } else {
            self.set_extension(id, true);
        }
    }

    /// Turns `id` off; with work open, asks first.
    fn ask_extension_off(&mut self, id: ExtensionId) {
        let work = self.extension_work(id);
        if work.is_empty() {
            self.turn_extension_off(id);
        } else {
            self.confirm_extension_off(id, &work);
        }
    }

    fn confirm_extension_off(&mut self, id: ExtensionId, work: &[String]) {
        let Prompt::Extensions(panel) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        self.prompt = Prompt::ExtensionConfirm(Box::new(ExtensionConfirm {
            dialog: ConfirmDialog {
                title: format!("Turn off {}?", id.spec().name),
                message: Some(work.join("\n")),
                warning: None,
                buttons: vec![
                    DialogButton::new("Cancel", ButtonKind::Secondary),
                    DialogButton::new("Turn off", ButtonKind::Danger),
                ],
                cancel: CANCEL,
                dont_ask: None,
                purpose: id,
            },
            focus: CANCEL,
            panel,
        }));
        self.schedule_redraw();
    }

    pub(super) fn extension_confirm_button(&mut self, button: u8) {
        if button != CANCEL && button != TURN_OFF {
            return;
        }
        match std::mem::replace(&mut self.prompt, Prompt::None) {
            Prompt::ExtensionConfirm(confirm) => {
                self.prompt = Prompt::Extensions(confirm.panel);
                if button == TURN_OFF {
                    self.turn_extension_off(confirm.dialog.purpose);
                }
            }
            other => self.prompt = other,
        }
        self.schedule_redraw();
    }

    pub(super) fn extension_confirm_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let Prompt::ExtensionConfirm(confirm) = &mut self.prompt else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::Tab | NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                confirm.focus = if confirm.focus == CANCEL {
                    TURN_OFF
                } else {
                    CANCEL
                };
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                let button = confirm.focus;
                self.extension_confirm_button(button);
            }
            Key::Named(NamedKey::Escape) => self.extension_confirm_button(CANCEL),
            _ => {}
        }
        self.schedule_redraw();
    }

    /// Closes what `id` has open and turns it off; if it cannot, it stays on
    /// and says why.
    fn turn_extension_off(&mut self, id: ExtensionId) {
        match self.extension_release(id) {
            Ok(()) => self.set_extension(id, false),
            Err(err) => self.extension_kept_on(id, &err),
        }
    }

    fn extension_kept_on(&mut self, id: ExtensionId, err: &str) {
        let name = id.spec().name;
        self.push_toast(ToastKind::Error, format!("{name} is still on: {err}"));
    }

    /// What turning `id` off closes, one line each.
    fn extension_work(&self, _id: ExtensionId) -> Vec<String> {
        Vec::new()
    }

    /// Closes everything of `id` and frees it. `Err`: something of it could
    /// not be saved, so nothing was closed.
    fn extension_release(&mut self, id: ExtensionId) -> Result<(), String> {
        match id {
            ExtensionId::LanguageServers => self.lsp_release(),
            ExtensionId::Linters => self.linters_release(),
            ExtensionId::AiCommit => self.ai_release(),
            _ => {}
        }
        Ok(())
    }

    /// `config.json` changed outside the view and says `wanted`: with work
    /// open, an extension waits for it to end.
    fn follow_extensions(&mut self, wanted: ExtensionSet) {
        let mut on = self.extensions.with(wanted);
        for &id in ExtensionId::ALL {
            if wanted.contains(id) || !self.extension_on(id) {
                self.extensions_ending.set(id, false);
            } else if self.extensions_ending.contains(id) {
                // Told already.
            } else if self.extension_work(id).is_empty() {
                match self.extension_release(id) {
                    Ok(()) => on.set(id, false),
                    Err(err) => self.extension_kept_on(id, &err),
                }
            } else {
                self.extensions_ending.set(id, true);
                self.push_toast(ToastKind::Info, ending_text(id));
            }
        }
        self.apply_extensions(on);
        self.schedule_redraw();
    }

    /// Before the loop waits: the ones whose work ended turn off. Whatever
    /// ends it wakes the loop, so nothing else has to.
    pub(super) fn settle_extensions(&mut self) {
        if self.extensions_ending == ExtensionSet::default() {
            return;
        }
        let mut on = self.extensions;
        for &id in ExtensionId::ALL {
            if self.extensions_ending.contains(id) && self.extension_work(id).is_empty() {
                self.extensions_ending.set(id, false);
                match self.extension_release(id) {
                    Ok(()) => on.set(id, false),
                    Err(err) => self.extension_kept_on(id, &err),
                }
            }
        }
        self.apply_extensions(on);
    }

    fn open_extension_settings(&mut self, id: ExtensionId) {
        if let Some(page) = settings_page(id).filter(|_| self.extension_on(id)) {
            self.open_settings(page);
        }
    }

    /// Turns `id` on or off and saves it.
    pub(super) fn set_extension(&mut self, id: ExtensionId, on: bool) {
        let mut set = self.extensions;
        set.set(id, on);
        self.extensions_ending.set(id, false);
        self.extensions_set_at = Some(Instant::now());
        if id == ExtensionId::LanguageServers && on && !self.settings.config.code_editor.lsp.enabled
        {
            // Turning it on would do nothing.
            self.settings.config.code_editor.lsp.enabled = true;
            let path = ["code_editor", "lsp", "enabled"]
                .map(str::to_owned)
                .to_vec();
            let patch = ConfigPatch::for_value(path, true.into());
            self.send_settings_job(SettingsJob::Patch(patch));
        }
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
        let before = std::mem::replace(&mut self.extensions, on);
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
            // Its page shows where the key comes from.
            self.ai_ask_key_status();
        }
        self.lsp_offer_to_turn_on();
        let servers = ExtensionId::LanguageServers;
        if on.contains(servers) && !before.contains(servers) {
            self.lsp_reopen_open_tabs();
        }
        // They list what was on when they opened.
        self.app_menu = None;
        if matches!(self.prompt, Prompt::Palette(_) | Prompt::ContextMenu(_)) {
            self.prompt = Prompt::None;
        }
        self.schedule_redraw();
    }
}

/// The ones whose tools are being installed or removed.
pub(super) fn installing(tools: &Tools) -> ExtensionSet {
    let ids = ExtensionId::ALL.iter().copied();
    ids.filter(|&id| tools.busy(id)).collect()
}

/// What the user can do to let `id` turn off.
fn ending_text(id: ExtensionId) -> String {
    let what = match id {
        ExtensionId::Browser => "you close its page",
        ExtensionId::Remote => "you stop it",
        ExtensionId::Ssh => "you close its tabs",
        _ => "you close its windows",
    };
    format!("{} turns off when {what}", id.spec().name)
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
    use serde_json::json;

    use super::super::test_app::TestApp;
    use super::*;
    use crate::bindings::parse_combo;
    use crate::extensions::threads;
    use crate::lsp::strip::StripAction;
    use crate::ui::palette::PaletteKind;

    fn all_but(id: ExtensionId) -> ExtensionSet {
        let mut on = ExtensionSet::all();
        on.set(id, false);
        on
    }

    fn saved(test: &TestApp, id: ExtensionId) -> bool {
        let (settings, _) = crate::config::load(&test.paths()).expect("config");
        settings.config.extensions.on().contains(id)
    }

    #[test]
    fn turning_off_with_work_open_asks_first() {
        let all = ExtensionId::ALL;
        let Some(test) = TestApp::start(all, json!({})) else {
            return;
        };
        let ask = |app: &mut App| {
            app.confirm_extension_off(ExtensionId::Api, &["1 request window".to_owned()]);
            let Prompt::ExtensionConfirm(confirm) = &app.prompt else {
                panic!("no question");
            };
            assert_eq!(confirm.dialog.title, "Turn off API Client?");
            assert_eq!(confirm.focus, CANCEL);
        };
        test.run(move |app, _| {
            app.toggle_extensions_view();
            ask(app);
            app.extension_confirm_button(CANCEL);
            assert!(app.extension_on(ExtensionId::Api));
            assert!(matches!(app.prompt, Prompt::Extensions(_)));
        });
        assert!(saved(&test, ExtensionId::Api));
        test.run(move |app, _| {
            ask(app);
            app.extension_confirm_button(TURN_OFF);
            assert!(!app.extension_on(ExtensionId::Api));
            assert!(matches!(app.prompt, Prompt::Extensions(_)));
        });
        let paths = test.paths();
        test.until("config.json", move |_| {
            crate::config::load(&paths).is_ok_and(|(s, _)| {
                let on = s.config.extensions.on();
                !on.contains(ExtensionId::Api) && on.contains(ExtensionId::Ssh)
            })
        });
    }

    #[test]
    fn turning_off_from_outside_the_view() {
        let Some(test) = TestApp::start(&[ExtensionId::Api, ExtensionId::Ssh], json!({})) else {
            return;
        };
        // Nothing open: at once.
        test.reload(json!({}), &[ExtensionId::Api, ExtensionId::Utilities]);
        test.run(|app, _| {
            assert!(!app.extension_on(ExtensionId::Ssh));
            assert!(app.extension_on(ExtensionId::Utilities));
            // One that waits for its work, and is wanted again.
            app.extensions_ending.set(ExtensionId::Api, true);
        });
        test.reload(json!({}), &[ExtensionId::Api]);
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Api));
            assert_eq!(app.extensions_ending, ExtensionSet::default());
            // Its work ended.
            app.extensions_ending.set(ExtensionId::Api, true);
            app.settle_extensions();
            assert!(!app.extension_on(ExtensionId::Api));
            // The switch, and the file with what was there before it.
            app.set_extension(ExtensionId::Api, true);
        });
        test.reload(json!({}), &[]);
        test.run(|app, _| assert!(app.extension_on(ExtensionId::Api)));
    }

    #[test]
    fn ai_release_ends_its_thread_and_keeps_the_message() {
        use crate::ai::models::{CACHE_FILE, CACHE_VERSION, ModelCache, write_cache};
        use crate::ai::worker::{AiJob, AiReply};
        let Some(test) = TestApp::start(&[ExtensionId::AiCommit], json!({})) else {
            return;
        };
        // The model list from the cache: a job without the network.
        let now = crate::history::unix_secs(std::time::SystemTime::now());
        let cache = ModelCache {
            version: CACHE_VERSION,
            fetched_at: now as i64,
            models: Vec::new(),
        };
        write_cache(&test.paths().data_dir.join(CACHE_FILE), &cache).expect("cache");
        let repo = test.dir.join("home");
        test.run(move |app, _| {
            app.ai_send(AiJob::Models { force: false });
            assert_eq!(threads::live(ExtensionId::AiCommit), 1);
            let draft = app.sidebar.scm.drafts.entry(repo.clone()).or_default();
            draft.show_streaming("half an answer");
            app.ai_generating = Some(super::super::ai_ui::Generating {
                repo: repo.clone(),
                previous: "what I wrote".to_owned(),
                text: "half an answer".to_owned(),
            });
            app.ask_extension_off(ExtensionId::AiCommit);
            assert!(!app.extension_on(ExtensionId::AiCommit));
            assert!(app.ai_worker.is_none());
            assert_eq!(app.sidebar.scm.drafts[&repo].text(), "what I wrote");
            // An answer that was on its way.
            app.on_ai_reply(AiReply::Delta("late".to_owned()));
            assert_eq!(app.sidebar.scm.drafts[&repo].text(), "what I wrote");
            app.ai_ask_key_status();
            assert!(app.ai_worker.is_none(), "it is not started again");
        });
        test.until("ai-worker to end", |_| {
            threads::live(ExtensionId::AiCommit) == 0
        });
    }

    fn first_file(app: &mut App) -> Option<&mut crate::ui::viewer::FileView> {
        let mut tabs = app.tabs.tabs_mut().iter_mut();
        tabs.find_map(|t| t.view.file_views_mut().first_mut())
    }

    #[test]
    fn linters_off_while_a_file_waits_for_its_format() {
        // A formatter that takes longer than the test.
        let (command, args) = if cfg!(windows) {
            ("ping", json!(["-n", "30", "127.0.0.1"]))
        } else {
            ("sleep", json!(["30"]))
        };
        let config = json!({"code_editor": {
            "format_on_save": true,
            "formatters": {"txt": {"command": command, "args": args}},
        }});
        let Some(test) = TestApp::start(&[ExtensionId::Linters], config) else {
            return;
        };
        let file = test.dir.join("home").join("note.txt");
        std::fs::write(&file, "old").expect("file");
        let view = first_file;
        let path = file.clone();
        test.run(move |app, _| app.open_file(path));
        test.until("the file", move |app| {
            view(app).is_some_and(|v| v.is_editable() && v.doc_id.is_some())
        });
        test.run(move |app, _| {
            let buffer = view(app).and_then(|v| v.buffer.as_mut()).expect("a buffer");
            buffer.insert_text("new ");
            app.editor_save_active();
            assert!(view(app).expect("a file").format_then_save);
        });
        test.until("the formatter", |_| {
            threads::live(ExtensionId::Linters) >= 2
        });
        test.run(move |app, _| {
            view(app).expect("a file").cli_diagnostics_stale = true;
            app.ask_extension_off(ExtensionId::Linters);
            assert!(!app.extension_on(ExtensionId::Linters));
            let view = view(app).expect("a file");
            assert!(!view.formatting && !view.format_then_save);
            assert!(view.cli_diagnostics.is_empty() && !view.cli_diagnostics_stale);
        });
        let saved = file.clone();
        test.until("the save", move |_| {
            std::fs::read_to_string(&saved).is_ok_and(|t| t.trim_end() == "new old")
        });
        test.until("its threads", |_| threads::live(ExtensionId::Linters) == 0);
        // Off, a save does not format nor lint.
        test.run(move |app, _| {
            let buffer = view(app).and_then(|v| v.buffer.as_mut()).expect("a buffer");
            buffer.insert_text("very ");
            app.editor_save_active();
            assert!(!view(app).expect("a file").formatting);
            app.editor_run_linter();
            assert!(!view(app).expect("a file").cli_linting);
        });
        test.until("the second save", move |_| {
            std::fs::read_to_string(&file).is_ok_and(|t| t.trim_end() == "new very old")
        });
        assert_eq!(test.run(|_, _| threads::live(ExtensionId::Linters)), 0);
    }

    fn strip_action(app: &mut App) -> Option<StripAction> {
        first_file(app)?.lsp_strip.as_ref()?.action
    }

    fn open_code(test: &TestApp) {
        let file = test.dir.join("home").join("main.ts");
        std::fs::write(&file, "let a = 1;\n").expect("file");
        test.run(move |app, _| app.open_file(file));
        test.until("the file", |app| {
            first_file(app).is_some_and(|v| v.is_editable())
        });
    }

    #[test]
    fn lsp_off_offers_it_until_it_is_dismissed() {
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        open_code(&test);
        test.run(|app, _| {
            assert_eq!(strip_action(app), Some(StripAction::TurnOn));
            assert!(app.lsp_manager.is_none());
            app.lsp_dismiss_strip();
            assert_eq!(strip_action(app), None);
        });
        let state = test.paths().state_file();
        test.until("state.json", move |_| {
            crate::app_state::AppState::load(&state).lsp_hint_dismissed
        });
        test.restart(&[]);
        open_code(&test);
        test.run(|app, _| assert_eq!(strip_action(app), None));
    }

    #[test]
    fn lsp_turns_on_from_the_strip_and_ends_its_servers() {
        // A server that runs and says nothing.
        let (command, args) = if cfg!(windows) {
            ("ping", json!(["-n", "30", "127.0.0.1"]))
        } else {
            ("sleep", json!(["30"]))
        };
        let config = json!({"code_editor": {"lsp": {
            "enabled": false,
            "servers": {"typescript": {"command": command, "args": args}},
        }}});
        let Some(test) = TestApp::start(&[], config) else {
            return;
        };
        open_code(&test);
        test.run(|app, _| {
            app.lsp_press_strip();
            assert!(app.extension_on(ExtensionId::LanguageServers));
            assert!(app.lsp_enabled());
            assert_eq!(strip_action(app), None);
            assert!(app.lsp_manager.is_some(), "the open file is in a server");
        });
        // The manager, and the two threads of the server.
        let live = || threads::live(ExtensionId::LanguageServers);
        test.until("the server", move |_| live() >= 3);
        let paths = test.paths();
        test.until("config.json", move |_| {
            crate::config::load(&paths).is_ok_and(|(s, _)| {
                let servers = s.config.extensions.on();
                s.config.code_editor.lsp.enabled && servers.contains(ExtensionId::LanguageServers)
            })
        });
        test.run(|app, _| {
            // Not while something of it is being installed.
            app.tools.running.insert(EXTENSIONS[0].id);
            app.press_extension_switch(ExtensionId::LanguageServers);
            assert!(app.extension_on(ExtensionId::LanguageServers));
            app.tools.running.clear();
            app.press_extension_switch(ExtensionId::LanguageServers);
            assert!(!app.extension_on(ExtensionId::LanguageServers));
            assert!(app.lsp_manager.is_none() && app.lsp_statuses.is_empty());
            let view = first_file(app).expect("a file");
            assert!(view.lsp_status.is_none() && !view.lsp_starting);
            assert_eq!(strip_action(app), Some(StripAction::TurnOn));
        });
        // Its reader ends with the output of the process.
        test.until("its threads", move |_| live() == 0);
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
