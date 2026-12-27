//! The extensions in the app (SPEC 42): which ones are on, and the update of
//! the ones in use.

use std::time::{Duration, Instant};

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::{App, NavTooltips, Prompt, run_in_background};
use crate::bench::BenchKind;
use crate::bindings::{Action, Keymap, Platform};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::config::patch::ConfigPatch;
use crate::config::{Config, Settings};
use crate::event::{TabId, UserEvent};
use crate::extensions::migrate::{self, Startup, Step};
use crate::extensions::usage::{self, Known, Usage};
use crate::extensions::{ExtensionId, ExtensionSet, memory, threads};
use crate::input::Mods;
use crate::lsp::extensions::EXTENSIONS;
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::extensions::{ExtensionsPanelState, Focus, States, Tools, settings_page};
use crate::ui::settings::controls::EditOutcome;
use crate::ui::settings::worker::{SettingsJob, write_patches};
use crate::ui::sidebar::{SidebarSection, ToolsTab};
use crate::ui::state::WidgetId;
use crate::ui::toast::{ToastAction, ToastKind};
use crate::ui::viewer::TabView;
use crate::ui::widgets::ButtonKind;

/// How long a change of the view takes to be in `config.json`.
const SAVED_WITHIN: Duration = Duration::from_secs(1);

/// How often the view measures.
const USAGE_EVERY: Duration = Duration::from_secs(2);

/// What the extensions use, while the view shows it.
#[derive(Default)]
pub(super) struct UsageWatch {
    pub last: Option<Usage>,
    measuring: bool,
    at: Option<Instant>,
}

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

/// How closing what an extension has open went.
pub(super) enum Release {
    Done,
    /// [`App::extension_released`] will say it.
    Later,
}

/// What `ext-migrate` answers.
#[derive(Debug)]
pub enum ExtensionsEvent {
    /// The keyring and `PATH`: extensions to turn on too.
    Found(ExtensionSet),
    /// What each one uses.
    Measured(Box<Usage>),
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

    /// Whether a bench that is not about the extensions runs: they start no
    /// process and ask nothing then.
    pub(super) fn bench_without_extensions(&self) -> bool {
        let bench = self.bench.as_ref();
        bench.is_some_and(|run| run.kind != BenchKind::Extensions)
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
            ExtensionsEvent::Measured(usage) => self.on_extensions_usage(*usage),
            ExtensionsEvent::Written(Ok(())) => {
                self.extensions_step = Step::Settled;
                self.mark_extensions_migrated();
                // Only here, so only after the update.
                self.toasts.push_with_action(
                    ToastKind::Info,
                    "Choose what xlr8 loads in Extensions".to_owned(),
                    Some(ToastAction::OpenExtensions),
                    Instant::now(),
                );
                self.schedule_redraw();
            }
            // Not marked: the next start does it again.
            ExtensionsEvent::Written(Err(err)) => self.push_toast(
                ToastKind::Error,
                format!("The extensions in use were not saved: {err}"),
            ),
            ExtensionsEvent::Decided(start) => {
                self.extensions_step = start.step;
                // All were on until now, so any may have work open.
                self.follow_extensions(start.on, ExtensionSet::all());
                match &self.extensions_step {
                    Step::Mark => self.mark_extensions_migrated(),
                    Step::Upgrade(_) => self.finish_extensions_update(),
                    Step::Settled | Step::Broken => {}
                }
            }
        }
    }

    /// Measures what the extensions use every [`USAGE_EVERY`], only while the
    /// view is on screen; returns when to come back.
    pub(super) fn extensions_usage_tick(&mut self, now: Instant) -> Option<Instant> {
        let minimized = self.window.as_ref().and_then(|w| w.is_minimized());
        if self.prompt.extensions_panel().is_none() || minimized == Some(true) {
            self.extensions_usage.last = None;
            self.extensions_usage.at = None;
            return None;
        }
        if self.extensions_usage.measuring {
            return None;
        }
        if let Some(at) = self.extensions_usage.at.filter(|at| now < *at) {
            return Some(at);
        }
        let known = self.extensions_known();
        let proxy = self.proxy.clone();
        let spawned = threads::spawn_plain("ext-usage", move || {
            let usage = Box::new(usage::measure(known));
            let event = ExtensionsEvent::Measured(usage);
            let _ = proxy.send_event(UserEvent::Extensions(event));
        });
        let at = now + USAGE_EVERY;
        self.extensions_usage.at = Some(at);
        match spawned {
            Ok(_) => {
                self.extensions_usage.measuring = true;
                None
            }
            Err(err) => {
                log::warn!("cannot start ext-usage: {err}");
                Some(at)
            }
        }
    }

    fn on_extensions_usage(&mut self, usage: Usage) {
        self.extensions_usage.measuring = false;
        let shown = self.prompt.extensions_panel().is_some();
        if shown && self.extensions_usage.last.as_ref() != Some(&usage) {
            self.extensions_usage.last = Some(usage);
            self.schedule_redraw();
        }
    }

    /// Opens the view where it was left; it does nothing if it is open.
    pub(super) fn ensure_extensions_view(&mut self) {
        if self.prompt.extensions_panel().is_none() {
            self.toggle_extensions_view();
        }
    }

    /// The part of the usage that is in the windows and the panels.
    pub(super) fn extensions_known(&self) -> Known {
        let mut known = Known {
            // Behind its closed panel it still has its processes.
            page_open: self.browser.open || self.web.is_some(),
            ..Known::default()
        };
        let remote = self.remote.as_ref().is_some_and(|r| r.client.is_some());
        known.connections[ExtensionId::Remote as usize] = u32::from(remote);
        for tab in self.tabs.tabs() {
            if let Some(ssh) = tab.session.ssh()
                && !super::ssh_ui::is_down(&tab.session)
            {
                let pid = tab.session.shell_pid();
                known
                    .processes
                    .extend(pid.map(|pid| (ExtensionId::Ssh, pid)));
                let open = ssh.state() == crate::ssh::session::SshState::Open;
                known.connections[ExtensionId::Ssh as usize] += u32::from(open);
            }
            match &tab.view {
                TabView::Api(window) => {
                    if let crate::ui::api::window::Run::Done(response) = &window.run {
                        let bytes = response.raw.len() + response.text.len();
                        known.data_bytes[ExtensionId::Api as usize] += bytes as u64;
                    }
                }
                #[cfg(feature = "sql")]
                TabView::Sql(window) => {
                    let bytes = window.result.as_ref().map_or(0, |r| r.memory_bytes());
                    known.data_bytes[ExtensionId::Sql as usize] += bytes as u64;
                }
                _ => {}
            }
        }
        #[cfg(feature = "sql")]
        {
            known.connections[ExtensionId::Sql as usize] = self.sql_open_connections();
        }
        known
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
    pub(super) fn reload_extensions(&mut self, settings: &mut Settings, changed_at: Instant) {
        // A bench keeps the ones it started with.
        if self.bench.is_some() {
            return;
        }
        let wanted = settings.config.extensions.on();
        let before = std::mem::replace(&mut self.extensions_in_file, wanted);
        match self.extensions_step {
            Step::Settled | Step::Mark => {
                // Only what changed there: the file may not have what the view
                // turned on, if it could not be written.
                let ids = ExtensionId::ALL.iter().copied();
                let changed = ids.filter(|&id| {
                    let set_at = self.extensions_set_at[id as usize];
                    let saving = set_at.is_some_and(|at| changed_at < at + SAVED_WITHIN);
                    wanted.contains(id) != before.contains(id) && !saving
                });
                let changed = changed.collect();
                let remote = self.extension_on(ExtensionId::Remote);
                self.follow_extensions(wanted, changed);
                // These settings are applied next, access included.
                if !remote
                    && self.extension_on(ExtensionId::Remote)
                    && settings.config.remote.enabled
                {
                    self.settings.config.remote.enabled = true;
                    self.remote_keep_closed();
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
            turning_off: self.extensions_ending.with(self.extensions_stopping),
            installing: installing(&self.tools),
            stopping: self.extensions_stopping,
        }
    }

    fn press_extension_switch(&mut self, id: ExtensionId) {
        if self.tools.busy(id) || self.extensions_stopping.contains(id) {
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
    pub(super) fn turn_extension_off(&mut self, id: ExtensionId) {
        self.extensions_unsaved.set(id, true);
        self.end_extension(id);
    }

    fn end_extension(&mut self, id: ExtensionId) {
        match self.extension_release(id) {
            Release::Done => {
                self.extensions_stopping.set(id, false);
                self.extensions_ending.set(id, false);
                if self.extensions_unsaved.contains(id) {
                    self.extensions_unsaved.set(id, false);
                    self.set_extension(id, false);
                } else {
                    let mut on = self.extensions;
                    on.set(id, false);
                    self.apply_extensions(on);
                }
                memory::give_back_after(id);
            }
            Release::Later => self.extensions_stopping.set(id, true),
        }
        self.schedule_redraw();
    }

    /// `id` closed what it had open, or could not.
    pub(super) fn extension_released(&mut self, id: ExtensionId, result: Result<(), String>) {
        // Turned on again meanwhile.
        if !self.extensions_stopping.contains(id) {
            return;
        }
        match result {
            // Something may have changed since it was asked.
            Ok(()) => self.end_extension(id),
            Err(err) => {
                self.keep_extension(id);
                let name = id.spec().name;
                self.push_toast(ToastKind::Error, format!("{name} is still on: {err}"));
            }
        }
    }

    /// Whatever was turning `id` off stops.
    fn keep_extension(&mut self, id: ExtensionId) {
        self.extensions_ending.set(id, false);
        self.extensions_stopping.set(id, false);
        self.extensions_unsaved.set(id, false);
    }

    /// Closes the windows that `whose` picks. xlr8 ends with its last one: a
    /// terminal opens first if there is nothing else.
    pub(super) fn close_windows_of(&mut self, whose: fn(&TabView) -> bool) {
        let tabs = self.tabs.tabs().iter();
        let windows: Vec<_> = tabs.filter(|t| whose(&t.view)).map(|t| t.id).collect();
        if windows.is_empty() {
            return;
        }
        // Another extension may be closing its own right now.
        let going = |id| windows.contains(id) || self.pending_force_closes.contains(id);
        if !self.tabs.tabs().iter().all(|t| going(&t.id)) {
            self.pending_force_closes.extend(windows);
        } else {
            let profile = self.default_profile();
            let terminal = self.spawn_tab(profile);
            self.closes_after_spawn = Some((terminal, windows));
        }
    }

    /// The terminal `id` that was to take the place of some windows did not
    /// start: the system's own shell instead, once.
    pub(super) fn replacement_failed(&mut self, id: TabId, profile: &str) {
        let Some((_, windows)) = self.closes_after_spawn.take_if(|(tab, _)| *tab == id) else {
            return;
        };
        let shell = crate::shell::profiles::system_shell();
        if shell.name != profile {
            let terminal = self.spawn_tab(shell);
            self.closes_after_spawn = Some((terminal, windows));
        }
    }

    /// What turning `id` off closes, one line each.
    fn extension_work(&self, id: ExtensionId) -> Vec<String> {
        match id {
            ExtensionId::Api => self.api_work(),
            #[cfg(feature = "sql")]
            ExtensionId::Sql => self.sql_work(),
            ExtensionId::Browser => self.browser_work(),
            ExtensionId::Remote => self.remote_work(),
            ExtensionId::Ssh => self.ssh_work(),
            _ => Vec::new(),
        }
    }

    /// Closes everything of `id` and frees it.
    fn extension_release(&mut self, id: ExtensionId) -> Release {
        match id {
            ExtensionId::Api => return self.api_off(),
            #[cfg(feature = "sql")]
            ExtensionId::Sql => self.sql_off(),
            ExtensionId::Browser => self.browser_release(),
            ExtensionId::Remote => self.remote_off(),
            ExtensionId::Ssh => return self.ssh_off(),
            ExtensionId::LanguageServers => self.lsp_release(),
            ExtensionId::Linters => self.linters_release(),
            ExtensionId::AiCommit => self.ai_release(),
            _ => {}
        }
        Release::Done
    }

    /// `config.json` changed those of `changed` outside the view and says
    /// `wanted`: with work open, an extension waits for it to end.
    fn follow_extensions(&mut self, wanted: ExtensionSet, changed: ExtensionSet) {
        let ids = ExtensionId::ALL.iter().copied();
        let changed: Vec<_> = ids.filter(|&id| changed.contains(id)).collect();
        let mut on = self.extensions;
        for &id in changed.iter().filter(|&&id| wanted.contains(id)) {
            on.set(id, true);
        }
        let remote = ExtensionId::Remote;
        if on.contains(remote) && !self.extension_on(remote) {
            self.remote_keep_closed();
        }
        self.apply_extensions(on);
        for id in changed {
            if wanted.contains(id) || !self.extension_on(id) {
                self.keep_extension(id);
            } else if self.extension_states().turning_off.contains(id) {
                // Told already.
            } else if self.extension_work(id).is_empty() {
                self.end_extension(id);
            } else {
                self.extensions_ending.set(id, true);
                self.push_toast(ToastKind::Info, ending_text(id));
            }
        }
        self.schedule_redraw();
    }

    /// Before the loop waits: the ones whose work ended turn off. Whatever
    /// ends it wakes the loop, so nothing else has to.
    pub(super) fn settle_extensions(&mut self) {
        if self.extensions_ending == ExtensionSet::default() {
            return;
        }
        for &id in ExtensionId::ALL {
            let waits = self.extensions_ending.contains(id);
            if waits && !self.extensions_stopping.contains(id) && self.extension_work(id).is_empty()
            {
                self.end_extension(id);
            }
        }
    }

    fn open_extension_settings(&mut self, id: ExtensionId) {
        if let Some(page) = settings_page(id).filter(|_| self.extension_on(id)) {
            self.open_settings(page);
        }
    }

    /// Turns `id` on or off and saves it.
    pub(super) fn set_extension(&mut self, id: ExtensionId, on: bool) {
        if id == ExtensionId::Remote && on && !self.extension_on(id) {
            self.remote_keep_closed();
        }
        let mut set = self.extensions;
        set.set(id, on);
        self.keep_extension(id);
        self.extensions_set_at[id as usize] = Some(Instant::now());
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
        if self.bench.is_some() {
            return;
        }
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
        if on.contains(ExtensionId::AiCommit) && self.section_on_screen(SidebarSection::Changes) {
            // Its button too.
            self.ai_ask_key_status();
        }
        self.sync_port_detection();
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

/// The ones there are, with how many.
pub(super) fn counted<const N: usize>(what: [(usize, &str, &str); N]) -> Vec<String> {
    what.into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
        .collect()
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
            // One that the file turned off, waits for its work and is wanted
            // again.
            app.extensions_ending.set(ExtensionId::Api, true);
            app.extensions_in_file.set(ExtensionId::Api, false);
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
    fn turning_off_from_outside_waits_for_its_windows() {
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        open_endpoint(&test, "http://127.0.0.1:1");
        test.reload(json!({}), &[]);
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Api) && app.api.is_some());
            assert!(app.extensions_ending.contains(ExtensionId::Api));
        });
        // Wanted again, and not.
        test.reload(json!({}), &[ExtensionId::Api]);
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Api));
            assert_eq!(app.extensions_ending, ExtensionSet::default());
        });
        test.reload(json!({}), &[]);
        // Read again for something else.
        test.reload(json!({"padding": 5}), &[]);
        test.run(|app, event_loop| {
            assert!(app.extensions_ending.contains(ExtensionId::Api));
            let mut tabs = app.tabs.tabs().iter();
            let window = tabs.find(|t| !t.view.is_terminal()).expect("a window").id;
            app.close_tab(window, event_loop);
        });
        test.until("API Client off", |app| {
            !app.extension_on(ExtensionId::Api) && app.api.is_none()
        });
        test.until("its threads", |_| threads::live(ExtensionId::Api) == 0);
    }

    #[test]
    fn a_change_that_could_not_be_saved_lasts() {
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        test.run(|app, _| {
            let mut on = app.extensions;
            on.set(ExtensionId::Utilities, true);
            app.apply_extensions(on);
        });
        // A theme changed: the file is read again and says what it said.
        test.reload(json!({}), &[]);
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Utilities));
            // As if it was being saved: two writers would race for the file.
            app.extensions_set_at[ExtensionId::Utilities as usize] = Some(Instant::now());
        });
        // Another one changes meanwhile.
        test.reload(json!({}), &[ExtensionId::Linters]);
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Linters));
            assert!(app.extension_on(ExtensionId::Utilities));
        });
    }

    #[test]
    fn a_repaired_file_closes_what_it_turns_off() {
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        open_endpoint(&test, "http://127.0.0.1:1");
        test.run(|app, _| {
            app.extensions_step = Step::Broken;
            app.apply_extensions(ExtensionSet::all());
        });
        test.reload(json!({}), &[ExtensionId::Linters]);
        test.until("the decision", |app| app.extensions_step != Step::Broken);
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Linters));
            assert!(!app.extension_on(ExtensionId::Ssh), "nothing open");
            assert!(app.extension_on(ExtensionId::Api) && app.api.is_some());
            assert!(app.extensions_ending.contains(ExtensionId::Api));
        });
    }

    #[test]
    fn a_shell_that_does_not_start_does_not_keep_the_windows() {
        let config = json!({
            "default_profile": "broken",
            "profiles": [{"name": "broken", "command": "xlr8-no-such-shell"}],
        });
        let Some(test) = TestApp::start(&[ExtensionId::Api], config) else {
            return;
        };
        open_endpoint(&test, "http://127.0.0.1:1");
        test.run(|app, event_loop| {
            let mut tabs = app.tabs.tabs().iter();
            let terminal = tabs.find(|t| t.view.is_terminal()).expect("a terminal").id;
            app.close_tab(terminal, event_loop);
            assert_eq!(app.default_profile().name, "broken");
            app.turn_extension_off(ExtensionId::Api);
        });
        test.until("the terminal alone", |app| {
            let tabs = app.tabs.tabs();
            tabs.len() == 1 && tabs[0].view.is_terminal()
        });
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

    /// A project with one endpoint at `url`, its panel and its window open.
    fn open_endpoint(test: &TestApp, url: &str) -> std::path::PathBuf {
        use crate::api::model::{ApiProject, Endpoint, Item};
        use crate::api::store::{self, Store};
        let mut project = ApiProject::new("Shop");
        let mut endpoint = Endpoint::new("list");
        endpoint.url = url.to_owned();
        let id = endpoint.id.clone();
        project.items.push(Item::Endpoint(Box::new(endpoint)));
        let file = Store::new(&test.paths().data_dir).new_local_path(&project.id);
        store::save(&file, &project).expect("project");
        test.run(|app, _| app.open_tools(ToolsTab::Api));
        test.until("the project", |app| {
            app.api
                .as_ref()
                .is_some_and(|s| s.current_project().is_some())
        });
        test.run(move |app, _| app.api_open_endpoint(&id));
        test.until("its window", |app| app.api_work() == ["1 request window"]);
        file
    }

    fn rename_project(app: &mut App, name: &str) {
        let state = app.api.as_mut().expect("the client");
        let id = state.current.clone().expect("a project");
        state.open.get_mut(&id).expect("open").project.name = name.to_owned();
        state.touch(&id, Instant::now());
    }

    #[test]
    fn api_off_writes_the_changes_and_ends_its_requests() {
        let base = crate::api::http::test_server(|_, _, _| {
            std::thread::sleep(Duration::from_secs(20));
        });
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        let file = open_endpoint(&test, &base);
        test.run(|app, _| {
            let mut tabs = app.tabs.tabs().iter();
            let window = tabs.find(|t| matches!(t.view, TabView::Api(_)));
            let window = window.expect("a window").id;
            app.api_send(window);
            let work = ["1 request in progress", "1 request window"];
            assert_eq!(app.api_work(), work);
        });
        // It is waiting for the answer.
        std::thread::sleep(Duration::from_millis(200));
        test.run(|app, _| {
            app.toggle_extensions_view();
            rename_project(app, "Renamed");
            app.ask_extension_off(ExtensionId::Api);
            assert!(matches!(app.prompt, Prompt::ExtensionConfirm(_)));
            app.extension_confirm_button(TURN_OFF);
        });
        test.until("API Client off", |app| {
            !app.extension_on(ExtensionId::Api) && app.api.is_none() && app.api_work().is_empty()
        });
        let text = std::fs::read_to_string(&file).expect("project");
        assert!(text.contains("Renamed"));
        test.until("its threads", |_| threads::live(ExtensionId::Api) == 0);
        test.run(|app, _| {
            assert_eq!(app.tabs.len(), 1, "the terminal stays");
            app.open_tools(ToolsTab::Api);
            assert_eq!(app.api_tick(Instant::now()), None);
            assert!(app.api.is_none());
        });
    }

    #[test]
    fn api_off_waits_for_what_cannot_be_written() {
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        let file = open_endpoint(&test, "http://127.0.0.1:1");
        // A folder cannot be replaced by a file.
        std::fs::remove_file(&file).expect("remove");
        std::fs::create_dir_all(file.join("in the way")).expect("folder");
        test.run(|app, _| {
            app.toasts = crate::ui::toast::ToastManager::new();
            rename_project(app, "Renamed");
            app.turn_extension_off(ExtensionId::Api);
            assert!(app.extension_states().stopping.contains(ExtensionId::Api));
        });
        test.until("the failure", |app| {
            app.extensions_stopping == ExtensionSet::default()
        });
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Api));
            assert_eq!(app.api_work(), ["1 request window"]);
            let mut toasts = app.toasts.toasts().iter();
            assert!(toasts.any(|t| t.message.starts_with("API Client is still on: ")));
        });
        // The next time, what was not written goes first.
        std::fs::remove_dir_all(&file).expect("remove");
        test.run(|app, _| app.turn_extension_off(ExtensionId::Api));
        test.until("API Client off", |app| !app.extension_on(ExtensionId::Api));
        let text = std::fs::read_to_string(&file).expect("project");
        assert!(text.contains("Renamed"));
    }

    #[test]
    fn api_off_forgets_what_failed_in_a_deleted_project() {
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        let file = open_endpoint(&test, "http://127.0.0.1:1");
        std::fs::remove_file(&file).expect("remove");
        std::fs::create_dir_all(file.join("in the way")).expect("folder");
        test.run(|app, _| {
            rename_project(app, "Renamed");
            app.turn_extension_off(ExtensionId::Api);
        });
        test.until("the failure", |app| {
            app.extensions_stopping == ExtensionSet::default()
        });
        test.run(|app, _| {
            assert!(app.extension_on(ExtensionId::Api));
            app.api_delete_project();
            // As a change of another project would.
            app.api.as_mut().expect("the client").ask_again();
            app.turn_extension_off(ExtensionId::Api);
        });
        test.until("API Client off", |app| !app.extension_on(ExtensionId::Api));
    }

    #[test]
    fn api_off_with_nothing_else_open_leaves_a_terminal() {
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        open_endpoint(&test, "http://127.0.0.1:1");
        test.run(|app, event_loop| {
            let mut tabs = app.tabs.tabs().iter();
            let terminal = tabs.find(|t| t.view.is_terminal()).expect("a terminal").id;
            app.close_tab(terminal, event_loop);
            assert_eq!(app.tabs.len(), 1);
            app.turn_extension_off(ExtensionId::Api);
        });
        test.until("the terminal alone", |app| {
            let tabs = app.tabs.tabs();
            tabs.len() == 1 && tabs[0].view.is_terminal()
        });
    }

    #[cfg(feature = "sql")]
    fn sql_windows(app: &App) -> Vec<(TabId, &crate::ui::sql::window::SqlWindow)> {
        let tabs = app.tabs.tabs().iter();
        tabs.filter_map(|t| match &t.view {
            TabView::Sql(w) => Some((t.id, &**w)),
            _ => None,
        })
        .collect()
    }

    #[cfg(feature = "sql")]
    fn database(test: &TestApp) -> std::path::PathBuf {
        let file = test.dir.join("home").join("shop.db");
        let db = rusqlite::Connection::open(&file).expect("database");
        db.execute_batch("CREATE TABLE a (id INTEGER)")
            .expect("a table");
        file
    }

    #[cfg(feature = "sql")]
    #[test]
    fn sql_off_keeps_its_windows_and_rolls_back() {
        use crate::ui::sql::window::{RunStatus, Target};
        const WRITE: &str = "BEGIN; INSERT INTO a VALUES (1);";
        let Some(test) = TestApp::start(&[ExtensionId::Sql], json!({})) else {
            return;
        };
        let file = database(&test);
        let target = Target::Temporary(file.clone());
        test.run(move |app, _| {
            app.sql_open_window(Target::Saved("abc".to_owned()), "select 2".to_owned());
            app.sql_open_window(target, WRITE.to_owned());
        });
        test.until("its connection", |app| {
            sql_windows(app).iter().any(|(_, w)| w.connection.is_some())
        });
        test.run(|app, _| {
            let tab = app.sql_active().expect("a window");
            let view = &mut app.tabs.get_mut(tab).expect("its tab").view;
            let TabView::Sql(window) = view else {
                panic!("not a query window");
            };
            window.writes_unlocked = true;
            app.sql_run(tab, true);
        });
        let open = "1 open transaction, which is rolled back";
        test.until("the transaction", move |app| {
            app.sql_work() == ["2 query windows", open]
        });
        let kept = test.run(|app, _| {
            app.toggle_extensions_view();
            app.ask_extension_off(ExtensionId::Sql);
            assert!(matches!(app.prompt, Prompt::ExtensionConfirm(_)));
            app.extension_confirm_button(TURN_OFF);
            assert!(!app.extension_on(ExtensionId::Sql));
            serde_json::to_string(&app.sql_snapshot()).expect("json")
        });
        test.until("the client to go", |app| {
            sql_windows(app).is_empty() && app.sql.state.is_none()
        });
        test.until("its threads", |_| threads::live(ExtensionId::Sql) == 0);
        let db = rusqlite::Connection::open(&file).expect("database");
        let rows: i64 = db
            .query_row("SELECT count(*) FROM a", [], |r| r.get(0))
            .expect("count");
        assert_eq!(rows, 0);

        // The next run, with it still off, saves them as they were.
        test.restart(&[]);
        let saved = kept.clone();
        test.run(move |app, _| {
            app.sql_saved_windows(&serde_json::from_str::<Vec<_>>(&saved).expect("windows"));
            app.sql_restore_pending();
            assert!(sql_windows(app).is_empty() && app.sql.state.is_none());
            let again = serde_json::to_string(&app.sql_snapshot()).expect("json");
            assert_eq!(again, saved);
            app.set_extension(ExtensionId::Sql, true);
        });
        test.until("its windows", |app| sql_windows(app).len() == 2);
        test.run(move |app, _| {
            let windows = sql_windows(app);
            let texts: Vec<String> = windows.iter().map(|(_, w)| w.text()).collect();
            assert_eq!(texts, ["select 2", WRITE]);
            assert_eq!(windows[0].1.target, Target::Saved("abc".to_owned()));
            assert_eq!(windows[1].1.target, Target::Temporary(file));
            for (_, window) in windows {
                assert!(matches!(window.status, RunStatus::Idle));
                assert!(window.worker.is_none(), "nothing ran");
            }
        });
    }

    #[cfg(feature = "sql")]
    #[test]
    fn sql_off_offers_it_for_a_database() {
        use crate::files::document::OpenError;
        use crate::ui::viewer::ViewerAction;
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        let file = database(&test);
        let path = file.clone();
        test.run(move |app, _| app.open_file(path));
        test.until("the card", |app| {
            first_file(app).is_some_and(|v| v.error == Some(OpenError::Database))
        });
        test.run(|app, _| app.viewer_action(ViewerAction::TurnOnSql));
        test.until("the client instead", |app| {
            first_file(app).is_none() && sql_windows(app).len() == 1
        });
        test.run(move |app, _| {
            assert!(app.extension_on(ExtensionId::Sql));
            let target = &sql_windows(app)[0].1.target;
            assert_eq!(*target, crate::ui::sql::window::Target::Temporary(file));
            assert!(app.sql_active().is_some(), "it has the focus");
        });
    }

    #[cfg(feature = "browser")]
    #[test]
    fn browser_off_ends_its_page_and_live_preview() {
        let Some(test) = TestApp::start(&[ExtensionId::Browser], json!({})) else {
            return;
        };
        let page = test.dir.join("home").join("page.html");
        std::fs::write(&page, "<p>hi</p>").expect("page");
        test.run(move |app, _| {
            // What the last session had, with its panel closed.
            app.browser.page.url = "http://localhost:3000/".to_owned();
            assert!(app.browser_work().is_empty());
            app.open_html_live_preview(&page);
            assert!(app.opened_outside.is_empty() && app.live_preview.is_some());
            let work = ["The page that is open", "Live Preview"];
            assert_eq!(app.browser_work(), work);
            app.toggle_extensions_view();
            app.ask_extension_off(ExtensionId::Browser);
            assert!(matches!(app.prompt, Prompt::ExtensionConfirm(_)));
            app.extension_confirm_button(TURN_OFF);
            assert!(!app.extension_on(ExtensionId::Browser));
            assert!(app.web.is_none() && app.live_preview.is_none());
            assert!(!app.browser.open && app.browser.page.url.is_empty());
            assert!(app.browser_work().is_empty());
        });
        test.until("its threads", |_| threads::live(ExtensionId::Browser) == 0);
    }

    #[test]
    fn browser_off_opens_the_links_outside() {
        use crate::app::files_ui::FileMenuAction;
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        test.run(|app, _| {
            app.open_markdown_link("https://example.invalid/a");
            assert_eq!(app.opened_outside, ["https://example.invalid/a"]);
            app.opened_outside.clear();
            app.open_tools(ToolsTab::Project);
        });
        test.until("the project", |app| app.project.is_some());
        test.run(|app, _| {
            let state = app.project.as_mut().expect("a project");
            state.ports.list = vec![crate::project::ports::ListeningPort {
                port: 4321,
                address: std::net::Ipv4Addr::LOCALHOST.into(),
                pid: None,
                started: None,
                process: "node".to_owned(),
                tab: None,
            }];
            let open = crate::ui::project::PanelAction::OpenBrowser;
            app.port_action(0, open);
            assert_eq!(app.opened_outside, ["http://localhost:4321"]);
            assert!(!app.browser.open && app.browser.page.url.is_empty());
        });
        let page = test.dir.join("home").join("page.html");
        std::fs::write(&page, "<p>hi</p>").expect("page");
        let home = test.dir.join("home");
        let shown = page.clone();
        test.run(move |app, _| {
            app.open_tools(ToolsTab::Files);
            app.active_tab_mut().expect("a terminal").cwd = Some(home);
            app.sync_files_root(true);
        });
        test.until("the file in the tree", move |app| {
            let tree = app.sidebar.files.tree.as_ref();
            tree.is_some_and(|t| t.find(&shown).is_some())
        });
        for on in [false, cfg!(feature = "browser")] {
            let page = page.clone();
            test.run(move |app, _| {
                app.apply_extensions(if on {
                    ExtensionSet::all()
                } else {
                    ExtensionSet::default()
                });
                let tree = app.sidebar.files.tree.as_ref().expect("a tree");
                let row = tree.find(&page).expect("its row");
                app.open_row_menu(WidgetId::FileRow(row), crate::ui::layout::Rect::default());
                let Prompt::ContextMenu(menu) = &app.prompt else {
                    panic!("no menu");
                };
                let mut items = menu.menu.items.iter();
                let preview = items.any(|i| i.action == FileMenuAction::PreviewHtml);
                assert_eq!(preview, on);
                app.prompt = Prompt::None;
            });
        }
    }

    #[test]
    fn remote_off_frees_its_port_and_stays_closed() {
        use crate::remote::devices::{DeviceBook, DeviceStore};
        let devices = |test: &TestApp| crate::remote::devices_file(&test.paths().data_dir);
        let config = json!({"remote": {"enabled": true}});
        let Some(test) = TestApp::start(&[ExtensionId::Remote], config) else {
            return;
        };
        let file = devices(&test);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
        let before = DeviceStore::default().to_json();
        std::fs::write(&file, &before).expect("devices");
        let book = DeviceBook::load(&file).expect("devices");
        let port = test.run(move |app, _| {
            let port = app.remote_bench_server(book).expect("a server");
            app.toggle_extensions_view();
            app.ask_extension_off(ExtensionId::Remote);
            assert!(matches!(app.prompt, Prompt::ExtensionConfirm(_)));
            app.extension_confirm_button(TURN_OFF);
            assert!(!app.extension_on(ExtensionId::Remote));
            assert!(app.remote.is_none() && !app.settings.config.remote.enabled);
            port
        });
        test.until("its threads", |_| threads::live(ExtensionId::Remote) == 0);
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("the port is free");
        let paths = test.paths();
        test.until("config.json", move |_| {
            crate::config::load(&paths).is_ok_and(|(s, _)| !s.config.remote.enabled)
        });

        // On again, also with an access that was on in `config.json`.
        test.run(|app, _| {
            app.settings.config.remote.enabled = true;
            app.remote_sync();
            assert!(app.remote.is_none(), "off, nothing listens");
            app.set_extension(ExtensionId::Remote, true);
            app.remote_sync();
            assert!(app.remote.is_none() && !app.settings.config.remote.enabled);
        });
        assert_eq!(std::fs::read_to_string(&file).expect("devices"), before);
    }

    #[test]
    fn remote_on_from_outside_stays_closed() {
        let access = |enabled: bool| json!({"remote": {"enabled": enabled}});
        // The access was on in the file, or both change at once.
        for before in [true, false] {
            let Some(test) = TestApp::start(&[], access(before)) else {
                return;
            };
            test.reload(access(true), &[ExtensionId::Remote]);
            test.run(|app, _| {
                assert!(app.extension_on(ExtensionId::Remote));
                assert!(!app.settings.config.remote.enabled && app.remote.is_none());
            });
            // The same file, read again before that is saved.
            test.reload(access(true), &[ExtensionId::Remote]);
            test.run(|app, _| {
                app.remote_sync();
                assert!(!app.settings.config.remote.enabled && app.remote.is_none());
            });
        }
    }

    /// A profile whose `ssh` greets and stays, whatever its arguments are.
    fn fake_host(test_dir: &std::path::Path) -> serde_json::Value {
        let file = test_dir.join(if cfg!(windows) { "ssh.cmd" } else { "ssh.sh" });
        let text = if cfg!(windows) {
            "@echo hello from the host\r\n@ping -n 60 127.0.0.1 >nul\r\n"
        } else {
            "#!/bin/sh\necho hello from the host\nexec sleep 60\n"
        };
        std::fs::write(&file, text).expect("a fake ssh");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&file, mode).expect("executable");
        }
        json!({
            "ssh": {"command": file.display().to_string()},
            "default_profile": "web",
            "session": {"close_timeout_ms": 1000},
            "profiles": [
                {"name": "web", "integration": "off", "ssh": {"host": "web.invalid"}},
            ],
        })
    }

    fn ssh_tab(app: &App) -> Option<&crate::tabs::Tab> {
        let mut tabs = app.tabs.tabs().iter();
        tabs.find(|t| t.session.ssh().is_some())
    }

    fn said_hello(app: &App) -> bool {
        ssh_tab(app).is_some_and(|tab| {
            let term = tab.session.term().lock();
            crate::restore::snapshot::term_text(&term, 100).contains("hello from the host")
        })
    }

    fn ssh_bar(app: &App) -> Option<String> {
        let ssh = ssh_tab(app)?.session.ssh()?;
        let on = app.extension_on(ExtensionId::Ssh);
        Some(super::super::ssh_ui::bar_for(ssh.state(), &ssh.target.host, on)?.text)
    }

    #[test]
    fn ssh_off_ends_its_tabs_and_keeps_their_output() {
        use crate::ui::state::SshButton;
        let Some(test) = TestApp::start(&[ExtensionId::Ssh], json!({})) else {
            return;
        };
        test.reload(fake_host(&test.dir), &[ExtensionId::Ssh]);
        test.run(|app, _| {
            *app.profiles.lock().expect("profiles") = Some(Vec::new());
            let mut profiles = app.visible_profiles().into_iter();
            let web = profiles.find(|p| p.name == "web").expect("the profile");
            app.spawn_tab(web);
        });
        test.until("the connection", |app| said_hello(app));
        test.run(|app, _| {
            assert!(app.ssh_work()[0].starts_with("Connection to web.invalid"));
            app.toggle_extensions_view();
            app.ask_extension_off(ExtensionId::Ssh);
            assert!(matches!(app.prompt, Prompt::ExtensionConfirm(_)));
            app.extension_confirm_button(TURN_OFF);
            // It waits for `ssh`, and its switch with it.
            assert!(app.extension_states().stopping.contains(ExtensionId::Ssh));
            app.press_extension_switch(ExtensionId::Ssh);
            assert!(app.extension_states().stopping.contains(ExtensionId::Ssh));
        });
        test.until("SSH off", |app| !app.extension_on(ExtensionId::Ssh));
        let id = test.run(|app, _| {
            let tab = ssh_tab(app).expect("its tab stays");
            let id = tab.id;
            assert!(tab.session.has_exited() && said_hello(app));
            assert_eq!(ssh_bar(app).as_deref(), Some("SSH is off"));
            assert_eq!(app.ssh_stop_tick(Instant::now()), None);
            assert!(app.visible_profiles().iter().all(|p| p.ssh.is_none()));
            app.ssh_reconnect(id, false);
            app.ssh_button(id, SshButton::TurnOn);
            assert!(app.extension_on(ExtensionId::Ssh));
            let bar = ssh_bar(app).expect("not connected by itself");
            assert!(bar.starts_with("Connection to web.invalid closed"), "{bar}");
            id
        });
        assert_eq!(threads::live(ExtensionId::Ssh), 0);
        test.run(move |app, _| app.ssh_button(id, SshButton::Reconnect));
        test.until("the connection again", |app| {
            ssh_bar(app).is_none() && ssh_tab(app).is_some_and(|t| !t.session.has_exited())
        });
    }

    #[test]
    fn ssh_off_opens_the_platform_profile_instead() {
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        test.reload(fake_host(&test.dir), &[]);
        // It would be found if somebody looked.
        let ssh = test.dir.join("home").join(".ssh");
        std::fs::create_dir_all(&ssh).expect("folder");
        std::fs::write(ssh.join("config"), "Host box\n").expect("config");
        test.run(|app, _| {
            let (launch, notice, profile) = app.startup_launch();
            assert!(launch.ssh.is_none() && profile.ssh.is_none());
            let expected = format!("SSH is off: opened {}", profile.name);
            assert_eq!(notice.as_deref(), Some(expected.as_str()));
            app.requested_profile = Some("SSH: box".to_owned());
            let (_, notice, _) = app.startup_launch();
            assert_eq!(notice.as_deref(), Some(expected.as_str()));
            // Nor by the lists that show the hosts.
            app.open_profile_menu(None);
            assert_eq!(threads::live(ExtensionId::Ssh), 0);
        });
    }

    #[test]
    fn extension_usage_only_while_the_view_is_open() {
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        test.run(|app, _| {
            assert_eq!(app.extensions_usage_tick(Instant::now()), None);
            assert!(!app.extensions_usage.measuring);
            app.toggle_extensions_view();
        });
        test.until("the usage", |app| app.extensions_usage.last.is_some());
        test.run(|app, _| {
            assert!(app.extensions_usage_tick(Instant::now()).is_some());
            app.toggle_extensions_view();
            assert_eq!(app.extensions_usage_tick(Instant::now()), None);
            assert_eq!(app.extensions_usage.last, None);
        });
    }

    #[cfg(feature = "sql")]
    #[test]
    fn extension_usage_of_an_open_query() {
        use crate::ui::sql::window::Target;
        let Some(test) = TestApp::start(&[ExtensionId::Sql], json!({})) else {
            return;
        };
        let target = Target::Temporary(database(&test));
        test.run(move |app, _| app.sql_open_window(target, "select 'one row'".to_owned()));
        test.until("its connection", |app| {
            sql_windows(app).iter().any(|(_, w)| w.connection.is_some())
        });
        test.run(|app, _| {
            let tab = app.sql_active().expect("a window");
            app.sql_run(tab, true);
        });
        test.until("the result", |app| {
            sql_windows(app).iter().any(|(_, w)| w.result.is_some())
        });
        test.run(|app, _| app.toggle_extensions_view());
        test.until("the usage", |app| app.extensions_usage.last.is_some());
        test.run(|app, _| {
            let usage = app.extensions_usage.last.as_ref().expect("measured");
            let of = usage.of(ExtensionId::Sql);
            assert!(of.threads >= 1 && of.data_bytes > 0, "{of:?}");
            assert_eq!(of.connections, 1);
            let lines = usage.lines(ExtensionId::Sql);
            assert!(lines.iter().any(|l| l.contains("thread")), "{lines:?}");
            assert!(lines.iter().any(|l| l == "1 open connection"), "{lines:?}");
            assert!(lines.iter().any(|l| l.ends_with("of results")), "{lines:?}");
        });
    }

    #[test]
    fn welcome_opens_the_extensions() {
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        test.run(|app, _| {
            app.app_state.welcome_seen = false;
            app.open_welcome();
            app.welcome_button(None);
            assert!(matches!(app.prompt, Prompt::Welcome(_)));
            app.welcome_button(Some(WidgetId::WelcomeExtensions));
            assert!(matches!(app.prompt, Prompt::Extensions(_)));
            assert!(app.app_state.welcome_seen);
        });
    }

    #[test]
    fn welcome_to_the_extensions_only_after_the_update() {
        let Some(test) = TestApp::start(&[], json!({})) else {
            return;
        };
        let told = |app: &App| {
            let toasts = app.toasts.toasts().iter();
            toasts
                .filter(|t| matches!(t.action, Some(ToastAction::OpenExtensions)))
                .count()
        };
        test.run(move |app, _| {
            assert_eq!(told(app), 0);
            app.app_state.extensions_migrated = false;
            app.on_extensions_event(ExtensionsEvent::Written(Err("full".to_owned())));
            assert_eq!(told(app), 0, "the next start tries again");
            app.on_extensions_event(ExtensionsEvent::Written(Ok(())));
            assert_eq!(told(app), 1);
            assert!(app.app_state.extensions_migrated);
        });
        test.restart(&[]);
        test.run(move |app, _| assert_eq!(told(app), 0));
    }

    #[test]
    fn port_detection_only_for_the_extensions_that_use_it() {
        use std::sync::atomic::Ordering;
        let Some(test) = TestApp::start(&[ExtensionId::Api], json!({})) else {
            return;
        };
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = server.local_addr().expect("address").port();
        let print = move |app: &mut App| {
            let tab = app.tabs.active().expect("a terminal");
            let line = format!("echo http://localhost:{port}/\r");
            tab.session.write(line.as_bytes());
        };
        let found = move |app: &mut App| {
            let tab = app.tabs.active().expect("a terminal");
            tab.ports.urls.iter().any(|u| u.port == port)
        };
        test.run(move |app, _| {
            assert!(app.ports_enabled.load(Ordering::Relaxed));
            print(app);
        });
        test.until("the port", found);
        test.until("port-probe", |app| app.port_prober.is_some());
        test.run(|app, _| app.turn_extension_off(ExtensionId::Api));
        test.run(move |app, _| {
            assert!(!app.extension_on(ExtensionId::Api));
            assert!(!app.ports_enabled.load(Ordering::Relaxed));
            assert!(!found(app));
            assert!(app.port_prober.is_none());
        });
        test.until("port-probe to end", |_| threads::live_shared() == 0);
        // Printed again: nobody looks.
        test.run(move |app, _| print(app));
        std::thread::sleep(Duration::from_millis(500));
        test.run(move |app, _| {
            assert!(!found(app) && app.port_prober.is_none());
            if ExtensionId::ALL.contains(&ExtensionId::Browser) {
                app.set_extension(ExtensionId::Browser, true);
                assert!(app.ports_enabled.load(Ordering::Relaxed));
            }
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
        let running = || {
            let processes = threads::processes().into_iter();
            processes
                .filter(|(id, _)| *id == ExtensionId::LanguageServers)
                .count()
        };
        test.until("its process", move |_| running() == 1);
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
        test.until("the end of its process", move |_| running() == 0);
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
    fn hidden_when_off_the_palette_does_not_list_it() {
        let on = [ExtensionId::Api, ExtensionId::Sql];
        let Some(test) = TestApp::start(&on, json!({})) else {
            return;
        };
        let listed = |test: &TestApp, whose: &'static str| {
            test.run(move |app, _| {
                let entries = app.action_entries();
                let rows = entries.iter();
                rows.filter(|e| e.category == whose || e.title.starts_with(whose))
                    .count()
            })
        };
        let commands: &[&'static str] = if cfg!(feature = "sql") {
            &["API:", "SQL:"]
        } else {
            &["API:"]
        };
        for whose in commands {
            assert!(listed(&test, whose) > 0, "{whose}");
        }
        assert_eq!(listed(&test, "Utility"), 0);
        test.reload(json!({}), &[ExtensionId::Utilities]);
        for whose in commands {
            assert_eq!(listed(&test, whose), 0, "{whose}");
        }
        assert!(listed(&test, "Utility") > 0);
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
