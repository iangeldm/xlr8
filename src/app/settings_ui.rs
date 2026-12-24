//! The settings screen in the window: its keys, its jobs and what a change
//! of the settings applies.

use std::time::Instant;

use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use crate::blocks::InputMode;
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::config::{ConfigWarning, LayoutMode, Settings, theme};
use crate::editor::render::compute_editor_height_px;
use crate::event::UserEvent;
use crate::input::Mods;
use crate::input::mouse::MouseButton;
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::themes::ThemeFileOp;
use crate::ui::settings::worker::SettingsJob;
use crate::ui::settings::{Outcome, PageContext, SettingsAction, SettingsState};
use crate::ui::sidebar::SidebarSection;
use crate::ui::statusbar;
use crate::ui::toast::ToastKind;

use super::{App, NavTooltips, Prompt, content_font, zoom_factor};

/// Opens `uri` with the system handler, if its scheme is allowed. Does not
/// block: the handler runs detached.
/// Overlay text for the warnings of a reload: `config.json: <first> (+N
/// more)`. Theme warnings already name their file.
pub(super) fn notice_text(warnings: &[ConfigWarning]) -> Option<String> {
    let first = warnings.first()?;
    // A theme file names itself; anything else is in config.json.
    let mut text = if ["themes/", "code-themes/"]
        .iter()
        .any(|dir| first.path.starts_with(dir))
    {
        first.to_string()
    } else {
        format!("config.json: {first}")
    };
    if warnings.len() > 1 {
        text.push_str(&format!(" (+{} more)", warnings.len() - 1));
    }
    Some(text)
}

/// Which parts of the settings changed between two reloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct SettingsDiff {
    /// Font or padding: new metrics, atlas, resize.
    pub(super) font: bool,
    /// `ui_scale`: chrome insets, UI text cache, resize.
    pub(super) ui_scale: bool,
    pub(super) layout: bool,
    pub(super) blocks_or_editor: bool,
    pub(super) theme: bool,
    /// Cursor style, scrollback or word separators: `Term::set_options`.
    pub(super) term: bool,
    pub(super) option_as_meta: bool,
    /// Measures of the interface (SPEC 27): density, corner radius, text
    /// size, status bar or mosaic style.
    pub(super) shape: bool,
    /// `appearance.opacity` or `backdrop`, or the theme's tone under them.
    pub(super) transparency: bool,
    /// Anything else (keymap, behavior flags, default_profile…):
    /// stored, no work and no frame.
    pub(super) other: bool,
}

impl SettingsDiff {
    pub(super) fn new(old: &Settings, new: &Settings) -> Self {
        let (a, b) = (&old.config, &new.config);
        let font = a.font != b.font
            || a.padding != b.padding
            || a.layout.content_zoom != b.layout.content_zoom;
        let ui_scale = a.ui_scale != b.ui_scale;
        let layout = a.layout.mode != b.layout.mode
            || a.layout.sidebar_width != b.layout.sidebar_width
            || a.layout.tools_width != b.layout.tools_width
            || a.layout.sidebar_open != b.layout.sidebar_open;
        let blocks_or_editor = a.blocks != b.blocks || a.editor != b.editor;
        let theme = old.theme != new.theme;
        let term = a.cursor != b.cursor
            || a.scrollback_lines != b.scrollback_lines
            || a.behavior.word_separators != b.behavior.word_separators;
        let option_as_meta = a.behavior.option_as_meta != b.behavior.option_as_meta;
        let transparency = a.appearance.opacity != b.appearance.opacity
            || a.appearance.backdrop != b.appearance.backdrop
            || (b.appearance.opacity < 1.0 && old.theme.variant != new.theme.variant);
        let shape = a.appearance.shape() != b.appearance.shape()
            || a.layout.sessions_zoom != b.layout.sessions_zoom
            || a.layout.tools_zoom != b.layout.tools_zoom
            || a.layout.status_bar != b.layout.status_bar
            || a.layout.mosaic != b.layout.mosaic;
        Self {
            font,
            ui_scale,
            layout,
            blocks_or_editor,
            theme,
            term,
            option_as_meta,
            shape,
            transparency,
            other: old != new
                && !(font
                    || ui_scale
                    || layout
                    || blocks_or_editor
                    || theme
                    || term
                    || option_as_meta
                    || shape),
        }
    }

    pub(super) fn any(self) -> bool {
        self != Self::default()
    }

    /// Whether the window content changes: a frame is needed.
    pub(super) fn visible(self) -> bool {
        self.font
            || self.ui_scale
            || self.layout
            || self.blocks_or_editor
            || self.theme
            || self.term
            || self.shape
            || self.transparency
    }
}

/// Hands the interface measures of `config` to the painters (SPEC 27).
pub(super) fn apply_ui_globals(config: &crate::config::Config) {
    crate::ui::design::set_shape(config.appearance.shape());
    statusbar::set_visible(config.layout.status_bar.visible);
    crate::ui::mosaic::set_style(config.layout.mosaic);
    crate::project::env::set_hide_values(config.project.hide_env_values);
}

impl App {
    /// Opens the settings screen on `page` (SPEC 10). Prompts and popups
    /// close: the screen owns the keyboard and the mouse.
    pub(super) fn open_settings(&mut self, page: SettingsPage) {
        let now = Instant::now();
        // The Files page lists the detected editors; Extensions lists LSP/linter status.
        self.detect_editors(false);
        self.refresh_extensions_status();
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        if matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.commit_rename_tab();
        }
        self.prompt = Prompt::None;
        self.completion = None;
        self.editor_dragging = false;
        self.panel_resizing = None;
        self.tab_drag = None;
        self.sidebar_tab_drag = None;
        self.sidebar.files.drag = None;
        self.ui_state.pressed = None;
        match &mut self.settings_ui {
            Some(state) => {
                state.select_page(page);
            }
            None => {
                let values = serde_json::to_value(&self.settings.config).unwrap_or_default();
                self.settings_ui = Some(SettingsState::new(page, now, values));
                // Where the OpenRouter key comes from (the keyring may block).
                self.ai_send(crate::ai::worker::AiJob::KeyStatus);
                // Gallery cards and theme names, read off the UI thread.
                if let Some(worker) = &self.settings_worker {
                    worker.send(SettingsJob::LoadThemes);
                    worker.send(SettingsJob::LoadCodeThemes);
                }
            }
        }
        self.ui_state.focused = None;
        self.sync_settings_page();
        self.schedule_redraw();
    }

    /// Closes the settings screen and frees its state; the terminal gets the
    /// keyboard back and redraws what it missed.
    pub(super) fn close_settings(&mut self) -> bool {
        if let Some(state) = &mut self.settings_ui
            && !state.request_leave(crate::ui::settings::json_page::LeaveIntent::Close)
        {
            // Unsaved config.json: the bar asks first.
            self.schedule_redraw();
            return false;
        }
        if self.settings_ui.take().is_some() {
            self.ui_state.focused = None;
            self.schedule_redraw();
        }
        true
    }

    /// The config.json page needs its text: created on first show and
    /// loaded by `settings-worker`.
    pub(super) fn sync_settings_page(&mut self) {
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        if state.page == SettingsPage::ConfigJson && state.json.is_none() {
            state.json = Some(crate::ui::settings::json_page::JsonPage::new());
            self.send_settings_job(SettingsJob::LoadConfigText);
        }
    }

    /// Keys while the settings screen is open: nothing reaches the PTY or
    /// the input editor.
    pub(super) fn settings_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        if matches!(self.prompt, Prompt::SettingsMenu(_)) {
            self.settings_menu_key(event);
            return;
        }
        let line = (40.0 * self.effective_ui_scale()).round();
        let mods = Mods::from_winit(&self.modifiers);
        let ctx = self.settings_page_context();
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        if state.capture.is_some() {
            // Keybinding capture: the key without modifiers and the exact
            // modifiers, as the keymap matches them.
            let outcome = state.capture_key(&event.key_without_modifiers(), mods);
            self.run_settings_outcome(outcome, event_loop);
            return;
        }
        let text = event.text.as_ref().map(|t| t.as_str());
        if let Some(outcome) = state.key(&event.logical_key, text, mods, &ctx) {
            self.run_settings_outcome(outcome, event_loop);
            return;
        }
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        let page = (state.content_rect.h * 0.8).max(line);
        let changed = match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.close_settings();
                return;
            }
            Key::Named(NamedKey::Tab) if mods.ctrl() => {
                state.cycle_page(if mods.shift() { -1 } else { 1 })
            }
            Key::Named(NamedKey::ArrowDown) => state.scroll_by(line),
            Key::Named(NamedKey::ArrowUp) => state.scroll_by(-line),
            Key::Named(NamedKey::PageDown) => state.scroll_by(page),
            Key::Named(NamedKey::PageUp) => state.scroll_by(-page),
            Key::Named(NamedKey::Home) => state.scroll_by(-state.max_scroll),
            Key::Named(NamedKey::End) => state.scroll_by(state.max_scroll),
            _ => false,
        };
        if changed {
            self.sync_settings_page();
            self.schedule_redraw();
        }
    }

    /// Clicks while the settings screen is open; none reaches the terminal.
    pub(super) fn settings_mouse(
        &mut self,
        pressed: bool,
        button: MouseButton,
        pos: [f32; 2],
        event_loop: &ActiveEventLoop,
    ) {
        if pressed && self.settings_menu_press(pos, button == MouseButton::Left) {
            return;
        }
        if button == MouseButton::Right {
            if pressed {
                self.settings_text_menu(pos);
            }
            return;
        }
        if button != MouseButton::Left {
            return;
        }
        let ctx = self.settings_page_context();
        let hit = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| (h.id, h.rect));
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        let outcome = if pressed {
            let shift = Mods::from_winit(&self.modifiers).shift();
            state.press_at(hit, pos[0], pos[1], shift, &ctx)
        } else {
            state.release()
        };
        self.run_settings_outcome(outcome, event_loop);
    }

    /// Data the settings pages show from the rest of the app.
    pub(super) fn settings_page_context(&self) -> PageContext {
        // The gallery's list once `settings-worker` loaded it (user themes
        // included); the bundled names until then.
        let mut theme_names: Vec<String> =
            match self.settings_ui.as_ref().and_then(|s| s.themes.as_ref()) {
                Some(cards) => cards.iter().map(|c| c.theme.name.clone()).collect(),
                None => theme::BUNDLED
                    .iter()
                    .map(|(name, _)| (*name).to_owned())
                    .collect(),
            };
        let current = &self.settings.theme.name;
        if !theme_names.iter().any(|n| n.eq_ignore_ascii_case(current)) {
            theme_names.push(current.clone());
        }
        let (detected_profiles, profiles_ready) = {
            let guard = self
                .profiles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match guard.as_ref() {
                Some(list) => (
                    list.iter()
                        .map(|p| crate::ui::settings::profiles::DetectedProfile {
                            name: p.name.clone(),
                            command: p.command.display().to_string(),
                            icon: p.icon.clone(),
                        })
                        .collect(),
                    true,
                ),
                None => (Vec::new(), false),
            }
        };
        PageContext {
            theme_names,
            profile_names: self
                .visible_profiles()
                .into_iter()
                .map(|p| p.name)
                .collect(),
            history_paused: self.suggest.history().is_paused(),
            detected_profiles,
            profiles_ready,
            default_command: self.default_profile().command.display().to_string(),
            themes_dir: self.themes_dir.clone(),
            editors: self.editors.clone().unwrap_or_default(),
            editors_scanning: self.editors_scanning,
        }
    }

    pub(super) fn send_settings_job(&mut self, job: SettingsJob) {
        match &self.settings_worker {
            Some(worker) => worker.send(job),
            None => self.push_toast(
                ToastKind::Error,
                "No config directory: this is not available".to_owned(),
            ),
        }
    }

    /// Opens a native file dialog for `kind`. Created here, on the main
    /// thread (macOS requires it), and awaited by `settings-worker`; on
    /// Linux the worker creates it through the xdg portal (or falls back).
    pub(super) fn open_file_dialog(&mut self, kind: crate::ui::settings::transfer::DialogKind) {
        #[cfg(target_os = "linux")]
        {
            self.send_settings_job(SettingsJob::OpenDialog(kind));
        }
        #[cfg(not(target_os = "linux"))]
        {
            let future =
                crate::ui::settings::transfer::dialog_future(&kind, self.window.as_deref());
            self.send_settings_job(SettingsJob::AwaitDialog(kind, future));
        }
    }

    /// Exports user snippets (`code_editor.snippets.by_language`) to a JSON file off the UI thread.
    pub(super) fn export_snippets_dialog(&mut self) {
        let by_lang = self
            .settings
            .config
            .code_editor
            .snippets
            .by_language
            .clone();
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("snippets-export".to_owned())
            .spawn(move || {
                let Some(path) = rfd::FileDialog::new()
                    .set_file_name("xlr8-snippets.json")
                    .add_filter("JSON", &["json"])
                    .save_file()
                else {
                    return;
                };
                match crate::files::snippets::export_snippets_json(&by_lang)
                    .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()))
                {
                    Ok(()) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Snippets exported to {}", path.display()),
                            error: false,
                        });
                    }
                    Err(err) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Could not export snippets: {err}"),
                            error: true,
                        });
                    }
                }
            });
    }

    /// Imports xlr8 or VS Code snippets JSON and merges them into `config.json` off the UI thread.
    pub(super) fn import_snippets_dialog(&mut self, default_language: String) {
        let current = self
            .settings
            .config
            .code_editor
            .snippets
            .by_language
            .clone();
        let Some(paths) = crate::config::paths::Paths::detect() else {
            self.push_toast(
                ToastKind::Warning,
                "Cannot locate config directory to save imported snippets.".to_owned(),
            );
            return;
        };
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("snippets-import".to_owned())
            .spawn(move || {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                else {
                    return;
                };
                let res = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|raw| {
                        crate::ui::settings::worker::import_snippets(
                            &paths,
                            &raw,
                            &default_language,
                            current,
                        )
                    });
                match res {
                    Ok(count) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Imported {count} snippet(s)"),
                            error: false,
                        });
                    }
                    Err(err) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Could not import snippets: {err}"),
                            error: true,
                        });
                    }
                }
            });
    }

    /// Runs what the settings screen asked for.
    pub(super) fn run_settings_outcome(&mut self, outcome: Outcome, event_loop: &ActiveEventLoop) {
        let mut rest = Outcome {
            redraw: outcome.redraw,
            actions: Vec::new(),
        };
        let mut blocked = false;
        for action in outcome.actions {
            match action {
                // A close held back by the unsaved-changes bar also holds
                // back what was to follow it (`Open statistics`).
                SettingsAction::Close => blocked |= !self.close_settings(),
                SettingsAction::Perform(_) if blocked => {}
                SettingsAction::Perform(action) => {
                    self.perform(action, event_loop);
                    self.schedule_redraw();
                }
                other => rest.actions.push(other),
            }
        }
        self.run_settings_side_effects(rest);
        self.sync_settings_page();
    }

    /// Runs every settings action that needs no event loop (`Perform` is
    /// ignored here).
    pub(super) fn run_settings_side_effects(&mut self, outcome: Outcome) {
        if outcome.redraw {
            self.schedule_redraw();
        }
        for action in outcome.actions {
            match action {
                SettingsAction::PreviewTheme(theme) => {
                    if theme.name.eq_ignore_ascii_case(&self.settings.theme.name) {
                        self.settings.theme = *theme;
                        self.settings
                            .config
                            .appearance
                            .apply(&mut self.settings.theme);
                        self.refresh_code_colors();
                        if let Some(renderer) = &mut self.renderer {
                            renderer.set_theme(&self.settings.theme);
                        }
                        self.renderers_changed();
                        self.schedule_redraw();
                    }
                }
                SettingsAction::Patch(patch) => match &self.settings_worker {
                    Some(worker) => worker.send(SettingsJob::Patch(patch)),
                    None => self.push_toast(
                        ToastKind::Error,
                        "No config directory: settings cannot be saved".to_owned(),
                    ),
                },
                SettingsAction::Perform(action) => {
                    log::debug!("settings: {action:?} needs the event loop; ignored");
                }
                SettingsAction::Close => {
                    self.close_settings();
                }
                SettingsAction::SaveConfig(text) => {
                    self.send_settings_job(SettingsJob::SaveConfigText(text));
                }
                SettingsAction::Toast { message, error } => {
                    let kind = if error {
                        ToastKind::Error
                    } else {
                        ToastKind::Info
                    };
                    self.push_toast(kind, message);
                }
                SettingsAction::Copy(text) => self.clipboard.store(ClipboardKind::Clipboard, text),
                SettingsAction::Paste => {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::SettingsJson);
                }
                SettingsAction::PasteField => {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::SettingsField);
                }
                SettingsAction::ThemeFile(op) => {
                    let job = match op {
                        ThemeFileOp::Write { file, theme } => SettingsJob::WriteTheme {
                            file,
                            theme: *theme,
                        },
                        ThemeFileOp::Rename { from, theme } => SettingsJob::RenameTheme {
                            from,
                            theme: *theme,
                        },
                        ThemeFileOp::Delete(file) => SettingsJob::DeleteTheme(file),
                    };
                    match &self.settings_worker {
                        Some(worker) => worker.send(job),
                        None => self.push_toast(
                            ToastKind::Error,
                            "No config directory: themes cannot be saved".to_owned(),
                        ),
                    }
                }
                SettingsAction::Ssh(command) => self.ssh_command(command),
                #[cfg(feature = "sql")]
                SettingsAction::Sql(command) => self.sql_command(command),
                SettingsAction::Dialog(kind) => self.open_file_dialog(kind),
                SettingsAction::ExportSnippets => self.export_snippets_dialog(),
                SettingsAction::ImportSnippets { default_language } => {
                    self.import_snippets_dialog(default_language);
                }
                SettingsAction::RestoreDefaultSnippets => {
                    self.send_settings_job(SettingsJob::Patch(
                        crate::config::patch::ConfigPatch::Remove {
                            path: vec![
                                "code_editor".to_owned(),
                                "snippets".to_owned(),
                                "by_language".to_owned(),
                            ],
                        },
                    ));
                    self.push_toast(
                        ToastKind::Info,
                        "Restored default snippets (built-in HTML5 ! active).".to_owned(),
                    );
                }
                SettingsAction::InstallExtension(id) => {
                    self.run_extension_job(id, true);
                }
                SettingsAction::UninstallExtension(id) => {
                    self.run_extension_job(id, false);
                }
                SettingsAction::Remote(command) => self.remote_command(command),
                SettingsAction::RefreshExtensions => {
                    self.refresh_extensions_status();
                }
                SettingsAction::ImportBundle(path) => {
                    self.send_settings_job(SettingsJob::ImportBundle(path))
                }
                SettingsAction::OpenConfigFolder => {
                    self.send_settings_job(SettingsJob::OpenConfigFolder)
                }
                SettingsAction::OpenCodeThemesFolder => {
                    self.send_settings_job(SettingsJob::OpenCodeThemesFolder)
                }
                SettingsAction::ResetPanels => self.reset_panel_positions(),
                SettingsAction::RescanEditors => self.detect_editors(true),
                SettingsAction::NeedModels => {
                    self.ai_send(crate::ai::worker::AiJob::Models { force: false });
                }
                SettingsAction::SaveApiKey(text) => {
                    if let Some(key) = crate::ai::secret::ApiKey::new(&text) {
                        self.ai_send(crate::ai::worker::AiJob::SaveKey(key));
                    }
                }
                SettingsAction::RemoveApiKey => self.ai_send(crate::ai::worker::AiJob::DeleteKey),
                SettingsAction::TestAi(model) => {
                    self.ai_send(crate::ai::worker::AiJob::Test { model });
                }
                SettingsAction::NeedFonts => {
                    // The font database is already in memory; listing it
                    // happens once per run, when the picker first opens.
                    let fonts = self
                        .renderer
                        .as_mut()
                        .map(|r| r.fonts_mut().monospace_families());
                    if let (Some(state), Some(fonts)) = (&mut self.settings_ui, fonts) {
                        state.set_fonts(fonts);
                        self.schedule_redraw();
                    }
                }
            }
        }
    }

    /// Applies settings read by the config watcher, part by part. Unchanged
    /// settings cost nothing: no work and no frame.
    /// Returns whether anything changed.
    pub(super) fn apply_settings(&mut self, settings: Settings, changed_at: Instant) -> bool {
        let diff = SettingsDiff::new(&self.settings, &settings);
        if !diff.any() {
            log::debug!("config: no effective change");
            return false;
        }
        let old_history = self.settings.config.history.clone();
        let old_decorations = self.settings.config.window.decorations;
        let old_files = self.settings.config.files;
        let old_keybindings = self.settings.config.keybindings.clone();
        self.settings = settings;
        apply_ui_globals(&self.settings.config);
        self.refresh_code_colors();
        if self.settings.config.keybindings != old_keybindings {
            self.nav_tooltips = NavTooltips::build(&self.settings.keymap);
        }
        self.sync_port_detection();
        // `browser.embedded: false` closes the built-in browser (SPEC 14).
        if !self.settings.config.browser.embedded && self.browser.open {
            self.close_browser_panel();
        }
        if !self.settings.config.notifications.enabled {
            // `notifications.enabled: false` turns the badges off too.
            for tab in self.tabs.tabs_mut() {
                tab.attention = false;
            }
        }
        if self.settings.config.files != old_files {
            self.sync_files_root(true);
        }
        if self.settings.config.window.decorations != old_decorations {
            self.apply_decorations();
        }
        self.ui_state
            .anims
            .set_mode(self.settings.config.ui.animations);
        self.toasts.set_mode(self.settings.config.ui.animations);
        self.usage_monitor
            .set_enabled(self.settings.config.ui.show_app_usage, &self.proxy);
        if !self.settings.config.ui.show_app_usage && self.app_usage.take().is_some() {
            self.schedule_redraw();
        }
        self.apply_history_config(&old_history);
        let active_mode = self.active_input_mode();
        let active_editor_lines = self.tabs.active().map_or(1, |t| t.editor.line_count());
        let dock_now = self.renderer.as_ref().map(|r| {
            let eff = self.settings.config.ui_scale
                * zoom_factor(self.settings.config.font.size, self.font_zoom)
                * r.scale();
            self.dock_px(r.surface_size()[0], eff, Instant::now())
        });
        if diff.font || diff.theme || diff.shape {
            self.renderers_changed();
        }
        let config = &self.settings.config;
        let mut resized = false;
        if let Some(renderer) = &mut self.renderer {
            if diff.font {
                let params = content_font(config, self.font_zoom);
                resized |= renderer.set_font(&params, config.padding);
                self.text_cache.clear();
            }
            if diff.ui_scale {
                let [w, h] = renderer.surface_size();
                let eff = config.ui_scale
                    * zoom_factor(config.font.size, self.font_zoom)
                    * renderer.scale();
                let sb_w = dock_now.unwrap_or_default();
                let ed_h = match active_mode {
                    InputMode::Editor => compute_editor_height_px(
                        active_editor_lines,
                        config.editor.max_height_lines,
                        renderer.cell().height,
                        eff,
                        false,
                    ),
                    InputMode::DirectCommand => {
                        compute_editor_height_px(1, 1, renderer.cell().height, eff, true)
                    }
                    InputMode::DirectTui | InputMode::Classic => 0.0,
                };
                let insets = Self::chrome_insets(
                    config.ui_scale * zoom_factor(config.font.size, self.font_zoom),
                    renderer.scale(),
                    w,
                    h,
                    sb_w,
                    ed_h,
                    self.dock_right_logical,
                    self.solo.is_none(),
                );
                resized |= renderer.set_insets(insets);
                self.text_cache.clear();
            }
            if diff.theme {
                renderer.set_theme(&self.settings.theme);
            }
        }
        if diff.term {
            for tab in self.tabs.tabs_mut() {
                tab.session.set_options(config);
            }
            if let Some(renderer) = &mut self.renderer {
                renderer.damage_all();
            }
        }
        #[cfg(target_os = "macos")]
        if diff.option_as_meta
            && let Some(window) = &self.window
        {
            use winit::platform::macos::WindowExtMacOS;
            window.set_option_as_alt(super::option_as_alt(config.behavior.option_as_meta));
        }
        if diff.layout {
            self.layout_mode = self.settings.config.layout.mode;
            self.dock.set_open(
                SidebarSection::Sessions,
                self.settings.config.layout.sidebar_open,
            );
            self.dock.set_width(
                SidebarSection::Sessions,
                self.settings.config.layout.sidebar_width,
            );
            self.dock.set_width(
                SidebarSection::Files,
                self.settings.config.layout.tools_width,
            );
            if self.layout_mode == LayoutMode::Tabs
                && self.sidebar.section == SidebarSection::Sessions
            {
                self.sidebar.section = SidebarSection::Files;
            }
            self.sync_watch();
            self.sync_layout_anims();
        }
        if diff.transparency {
            self.sync_transparency();
        }
        if diff.shape {
            // Every measured text and every bar height may have changed.
            self.text_cache.clear();
            self.relayout();
        }
        // Keymap and behavior flags are read from `self.settings` directly.
        if resized && let Some(size) = self.window.as_ref().map(|window| window.inner_size()) {
            self.resize_session(size);
        }
        log::debug!(
            "config: applied {:?} after the file event",
            changed_at.elapsed()
        );
        if diff.visible() {
            self.schedule_redraw();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_text_shows_first_warning_and_count() {
        assert_eq!(notice_text(&[]), None);
        let one = [ConfigWarning::new("font.size", "500 is out of range")];
        assert_eq!(
            notice_text(&one).as_deref(),
            Some("config.json: font.size: 500 is out of range")
        );
        let three = [
            ConfigWarning::new("themes/x.json: ansi.red", "bad color"),
            ConfigWarning::new("padding", "a"),
            ConfigWarning::new("theme", "b"),
        ];
        assert_eq!(
            notice_text(&three).as_deref(),
            Some("themes/x.json: ansi.red: bad color (+2 more)")
        );
    }

    #[test]
    fn settings_diff_detects_each_part() {
        let base = Settings::default();
        assert!(!SettingsDiff::new(&base, &base.clone()).any());

        let mut s = base.clone();
        s.config.font.size = 20.0;
        let d = SettingsDiff::new(&base, &s);
        assert!(d.font && !d.theme && !d.term && d.visible());

        let mut s = base.clone();
        s.config.padding = 8.0;
        assert!(SettingsDiff::new(&base, &s).font);

        let mut s = base.clone();
        s.config.ui_scale = 1.5;
        let d = SettingsDiff::new(&base, &s);
        assert!(d.ui_scale && !d.font && d.visible());

        let mut s = base.clone();
        s.theme = crate::config::theme::Theme::base(crate::config::theme::Variant::Light);
        let d = SettingsDiff::new(&base, &s);
        assert!(d.theme && !d.font && d.visible());

        let mut s = base.clone();
        s.config.scrollback_lines = 100;
        assert!(SettingsDiff::new(&base, &s).term);

        let mut s = base.clone();
        s.config.behavior.copy_on_select = !base.config.behavior.copy_on_select;
        let d = SettingsDiff::new(&base, &s);
        assert!(d.any() && d.other && !d.visible(), "{d:?}");

        let mut s = base.clone();
        s.keymap = crate::bindings::Keymap::defaults(crate::bindings::Platform::Macos);
        if s.keymap != base.keymap {
            let d = SettingsDiff::new(&base, &s);
            assert!(d.other && !d.visible());
        }
    }
}
