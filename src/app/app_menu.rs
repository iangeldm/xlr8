//! The app's menu (SPEC 40): `xlr8` at the left of the title bar, or the
//! `app_menu` action. It is not a [`Prompt`](super::Prompt), so what is open
//! under it (Settings, Stats, a field) stays as it was.

use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use super::remote_ui::RemoteAsk;
use super::{App, Prompt, open_link};
use crate::bindings::{Action, Platform};
use crate::config::LayoutMode;
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::settings::fields::SettingsPage;
use crate::ui::sidebar::{SidebarSection, ToolsTab};
use crate::ui::state::WidgetId;
use crate::ui::widgets::ButtonKind;

const DOCUMENTATION: &str = "https://xlr8-terminal-website.vercel.app/docs";
const REPOSITORY: &str = "https://github.com/iangeldm/xlr8";

/// Buttons of the About dialog.
const CLOSE: u8 = 0;
const RELEASE_NOTES: u8 = 1;
const GITHUB: u8 = 2;

/// What a row of the menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppMenuAction {
    About,
    /// What its shortcut does.
    Run(Action),
    Stats,
    Remote,
    CheckForUpdates,
    Documentation,
    Exit,
}

/// What is open, for the marks of the rows.
#[derive(Debug, Clone, Copy, Default)]
struct Open {
    /// `None`: `layout.mode: "tabs"` has no Sessions panel.
    sessions: Option<bool>,
    /// The tab of the tools panel on screen.
    tools: Option<ToolsTab>,
    settings: bool,
    extensions_view: bool,
    stats: bool,
    remote: bool,
    /// A phone is connected.
    connected: bool,
    /// Which extensions have a row.
    extensions: ExtensionSet,
}

fn rows(open: Open, shortcut: impl Fn(Action) -> Option<String>) -> Vec<MenuItem<AppMenuAction>> {
    let run = |label: &str, icon: Icon, action: Action| {
        MenuItem::new(label, Some(icon), AppMenuAction::Run(action)).shortcut_of(shortcut(action))
    };
    let tab = |tab: ToolsTab| open.tools == Some(tab);
    let mut rows = vec![
        MenuItem::new("About xlr8", Some(Icon::Info), AppMenuAction::About),
        run("Settings", Icon::Settings, Action::OpenSettings)
            .checked(open.settings)
            .group(),
        run("Extensions", Icon::Blocks, Action::OpenExtensions).checked(open.extensions_view),
        run("Command Palette", Icon::Search, Action::OpenPalette),
        run("New Terminal", Icon::SquareTerminal, Action::NewTab).group(),
        run("New Group", Icon::LayersPlus, Action::NewGroup),
    ];
    let mut panels = Vec::with_capacity(6);
    if let Some(shown) = open.sessions {
        panels.push(run("Sessions", Icon::PanelLeft, Action::ToggleSidebar).checked(shown));
    }
    panels.extend([
        run("Tools Panel", Icon::PanelRight, Action::TogglePanel).checked(open.tools.is_some()),
        run("Files", Icon::Files, Action::ToggleFiles).checked(tab(ToolsTab::Files)),
        run("Source Control", Icon::GitBranch, Action::OpenChanges).checked(tab(ToolsTab::Changes)),
        run("Project", Icon::FolderCog, Action::ToggleProjectPanel).checked(tab(ToolsTab::Project)),
    ]);
    if open.extensions.contains(ExtensionId::Browser) {
        let browser = run("Browser", Icon::Globe, Action::OpenBrowser);
        panels.push(browser.checked(tab(ToolsTab::Browser)));
    }
    panels[0].separator = true;
    rows.extend(panels);
    let remote = if open.connected {
        "Remote · connected"
    } else {
        "Remote"
    };
    rows.push(
        MenuItem::new("Stats", Some(Icon::BarChart), AppMenuAction::Stats)
            .shortcut_of(shortcut(Action::OpenStats))
            .checked(open.stats)
            .group(),
    );
    if open.extensions.contains(ExtensionId::Remote) {
        rows.push(
            MenuItem::new(remote, Some(Icon::Smartphone), AppMenuAction::Remote)
                .checked(open.remote),
        );
    }
    rows.extend([
        MenuItem::new(
            "Check for Updates",
            Some(Icon::Download),
            AppMenuAction::CheckForUpdates,
        )
        .group(),
        MenuItem::new(
            "Documentation",
            Some(Icon::ExternalLink),
            AppMenuAction::Documentation,
        ),
        MenuItem::new("Exit xlr8", Some(Icon::Power), AppMenuAction::Exit).group(),
    ]);
    rows
}

impl App {
    /// Opens the menu under `xlr8`, or closes it.
    pub(super) fn toggle_app_menu(&mut self) {
        // A window of its own has no `xlr8` in its bar.
        if self.solo.is_some() || self.app_menu.take().is_some() {
            self.schedule_redraw();
            return;
        }
        let on_remote = self
            .settings_ui
            .as_ref()
            .is_some_and(|s| s.page == SettingsPage::Remote);
        let open = Open {
            sessions: (self.layout_mode != LayoutMode::Tabs)
                .then(|| self.panel_visible(SidebarSection::Sessions)),
            tools: self.tools_visible().then_some(self.tools_tab),
            settings: self.settings_ui.is_some() && !on_remote,
            extensions_view: self.prompt.extensions_panel().is_some(),
            stats: matches!(self.prompt, Prompt::Stats(_)),
            remote: on_remote,
            connected: self.remote_client_name().is_some(),
            extensions: self.extensions,
        };
        let keymap = &self.settings.keymap;
        let items = rows(open, |action| {
            keymap.combo_label(action, Platform::current())
        });
        let anchor = self.ui_state.rect_of(WidgetId::AppMenu).unwrap_or_default();
        self.app_menu = Some(ContextMenu::new(items, anchor));
        self.reuse.ask_all();
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// The open menu takes every key.
    pub(super) fn app_menu_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let Some(menu) = &mut self.app_menu else {
            return;
        };
        if event.state != ElementState::Pressed {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => menu.move_by(-1),
            Key::Named(NamedKey::ArrowDown) => menu.move_by(1),
            Key::Named(NamedKey::Home) => menu.select(0),
            Key::Named(NamedKey::End) => menu.select(menu.items.len().saturating_sub(1)),
            Key::Named(NamedKey::Enter) => {
                let action = menu.selected_action();
                self.close_app_menu(action, event_loop);
            }
            Key::Named(NamedKey::Escape) => self.app_menu = None,
            _ => {}
        }
        self.schedule_redraw();
    }

    /// A press while the menu is open: on a row runs it, outside closes it.
    pub(super) fn app_menu_press(
        &mut self,
        pos: [f32; 2],
        left: bool,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(menu) = &self.app_menu else {
            return;
        };
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        if let Some(WidgetId::ContextMenuItem(i)) = hit {
            if left {
                let action = menu.action_at(usize::from(i));
                self.close_app_menu(action, event_loop);
            }
        } else if !menu.rect.contains(pos[0], pos[1]) {
            self.app_menu = None;
        }
        self.schedule_redraw();
    }

    fn close_app_menu(&mut self, action: Option<AppMenuAction>, event_loop: &ActiveEventLoop) {
        let Some(action) = action else {
            return;
        };
        self.app_menu = None;
        match action {
            AppMenuAction::About => self.open_about(),
            AppMenuAction::Run(Action::OpenSettings) if self.settings_ui.is_some() => {
                let on_remote = self
                    .settings_ui
                    .as_ref()
                    .is_some_and(|s| s.page == SettingsPage::Remote);
                if on_remote {
                    self.open_settings(SettingsPage::Appearance);
                } else {
                    self.close_settings();
                }
            }
            AppMenuAction::Run(action) => {
                self.perform(action, event_loop);
            }
            AppMenuAction::Stats => {
                if matches!(self.prompt, Prompt::Stats(_)) {
                    self.prompt = Prompt::None;
                } else {
                    self.perform(Action::OpenStats, event_loop);
                }
            }
            AppMenuAction::Remote => {
                if self
                    .settings_ui
                    .as_ref()
                    .is_some_and(|s| s.page == SettingsPage::Remote)
                {
                    self.close_settings();
                } else {
                    self.open_settings(SettingsPage::Remote);
                }
            }
            AppMenuAction::CheckForUpdates => self.check_for_updates(),
            AppMenuAction::Documentation => open_link(DOCUMENTATION),
            AppMenuAction::Exit => self.request_close(event_loop),
        }
        self.schedule_redraw();
    }

    fn open_about(&mut self) {
        let system = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            other => other,
        };
        self.prompt = Prompt::RemoteConfirm(Box::new(ConfirmDialog {
            title: format!("xlr8 v{}", env!("CARGO_PKG_VERSION")),
            message: Some(format!(
                "GPU-accelerated terminal for {system} ({}). MIT license.",
                std::env::consts::ARCH,
            )),
            warning: None,
            buttons: vec![
                DialogButton::new("Close", ButtonKind::Primary),
                DialogButton::new("Release notes", ButtonKind::Secondary),
                DialogButton::new("GitHub", ButtonKind::Secondary),
            ],
            cancel: CLOSE,
            dont_ask: None,
            purpose: RemoteAsk::About,
        }));
    }

    pub(super) fn answer_about(&mut self, button: u8) {
        if button > GITHUB {
            return;
        }
        self.prompt = Prompt::None;
        match button {
            RELEASE_NOTES => open_link(&format!(
                "{REPOSITORY}/releases/tag/v{}",
                env!("CARGO_PKG_VERSION")
            )),
            GITHUB => open_link(REPOSITORY),
            _ => {}
        }
        self.schedule_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::Keymap;

    fn labels(rows: &[MenuItem<AppMenuAction>]) -> Vec<&str> {
        rows.iter().map(|r| r.label.as_str()).collect()
    }

    #[test]
    fn the_rows_carry_their_icon_shortcut_and_mark() {
        let map = Keymap::defaults(Platform::Windows);
        let open = Open {
            sessions: Some(true),
            tools: Some(ToolsTab::Files),
            extensions: [ExtensionId::Browser, ExtensionId::Remote]
                .into_iter()
                .collect(),
            ..Open::default()
        };
        let rows = rows(open, |a| map.combo_label(a, Platform::Windows));
        assert_eq!(
            labels(&rows),
            [
                "About xlr8",
                "Settings",
                "Extensions",
                "Command Palette",
                "New Terminal",
                "New Group",
                "Sessions",
                "Tools Panel",
                "Files",
                "Source Control",
                "Project",
                "Browser",
                "Stats",
                "Remote",
                "Check for Updates",
                "Documentation",
                "Exit xlr8",
            ]
        );
        assert!(rows.iter().all(|r| r.icon.is_some()));
        assert_eq!(rows[1].shortcut.as_deref(), Some("Ctrl+,"));
        let marked: Vec<&str> = rows
            .iter()
            .filter(|r| r.checked)
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(marked, ["Sessions", "Tools Panel", "Files"]);
    }

    #[test]
    fn it_follows_the_layout_the_keymap_and_the_phone() {
        let open = Open {
            connected: true,
            extensions: [ExtensionId::Remote].into_iter().collect(),
            ..Open::default()
        };
        let rows = rows(open, |_| None);
        // No Sessions panel with `layout.mode: "tabs"`: its group starts at
        // the next row.
        assert!(!labels(&rows).contains(&"Sessions"));
        let tools = rows.iter().find(|r| r.label == "Tools Panel").unwrap();
        assert!(tools.separator);
        assert!(labels(&rows).contains(&"Remote · connected"));
        assert!(rows.iter().all(|r| r.shortcut.is_none()));
    }

    #[test]
    fn hidden_when_off_the_menu_has_no_browser_nor_remote() {
        let rows = rows(Open::default(), |_| None);
        assert!(!labels(&rows).contains(&"Browser"));
        assert!(!labels(&rows).contains(&"Remote"));
        assert!(labels(&rows).contains(&"Stats"));
        // The view is always there: it is how they come back.
        assert!(labels(&rows).contains(&"Extensions"));
    }
}
