//! The context menu of the settings screen's text fields: Cut, Copy, Paste
//! and Select all.

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};

use super::{App, Prompt};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::settings::interact::is_text_field;
use crate::ui::state::WidgetId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextMenuAction {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

pub(super) struct SettingsMenu {
    pub(super) menu: ContextMenu<TextMenuAction>,
}

pub(super) fn primary_hint(key: &str) -> &'static str {
    let mac = cfg!(target_os = "macos");
    match key {
        "X" if mac => "Cmd+X",
        "X" => "Ctrl+X",
        "C" if mac => "Cmd+C",
        "C" => "Ctrl+C",
        "V" if mac => "Cmd+V",
        "V" => "Ctrl+V",
        _ if mac => "Cmd+A",
        _ => "Ctrl+A",
    }
}

impl App {
    /// A right click on a settings field: starts editing it if it is a text
    /// field, and opens the menu.
    pub(super) fn settings_text_menu(&mut self, pos: [f32; 2]) -> bool {
        let hit = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| (h.id, h.rect));
        let Some((WidgetId::SettingsField(id), _)) = hit else {
            return false;
        };
        let editing = self.settings_ui.as_ref().is_some_and(|s| {
            s.edit
                .as_ref()
                .is_some_and(|(w, _)| *w == WidgetId::SettingsField(id))
        });
        if !editing && !is_text_field(id) {
            return false;
        }
        if !editing {
            // The same as a left click: the field starts editing.
            let ctx = self.settings_page_context();
            let Some(state) = &mut self.settings_ui else {
                return false;
            };
            let outcome = state.press_at(hit, pos[0], pos[1], false, &ctx);
            self.run_settings_side_effects(outcome);
        }
        let Some(state) = &self.settings_ui else {
            return false;
        };
        if state.edit.is_none() {
            return false;
        }
        let secret = state.edit_is_secret();
        let items = vec![
            MenuItem::new("Cut", None, TextMenuAction::Cut)
                .shortcut(primary_hint("X"))
                .enabled(!secret),
            MenuItem::new("Copy", Some(Icon::Copy), TextMenuAction::Copy)
                .shortcut(primary_hint("C"))
                .enabled(!secret),
            MenuItem::new("Paste", None, TextMenuAction::Paste).shortcut(primary_hint("V")),
            MenuItem::new("Select all", None, TextMenuAction::SelectAll)
                .shortcut(primary_hint("A"))
                .group(),
        ];
        let menu = ContextMenu::new(items, Rect::new(pos[0], pos[1], 0.0, 0.0));
        self.prompt = Prompt::SettingsMenu(Box::new(SettingsMenu { menu }));
        self.schedule_redraw();
        true
    }

    fn settings_menu_close(&mut self, action: Option<TextMenuAction>) {
        let Prompt::SettingsMenu(_) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        let Some(action) = action else {
            self.schedule_redraw();
            return;
        };
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        let mut out = crate::ui::settings::Outcome::redraw();
        match action {
            TextMenuAction::Cut => state.edit_clipboard("x", &mut out),
            TextMenuAction::Copy => state.edit_clipboard("c", &mut out),
            TextMenuAction::Paste => state.edit_clipboard("v", &mut out),
            TextMenuAction::SelectAll => {
                if let Some((_, edit)) = &mut state.edit {
                    edit.all_selected = true;
                    edit.cursor = edit.text.len();
                }
            }
        }
        self.run_settings_side_effects(out);
    }

    pub(super) fn settings_menu_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let Prompt::SettingsMenu(menu) = &mut self.prompt else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => menu.menu.move_by(-1),
            Key::Named(NamedKey::ArrowDown) => menu.menu.move_by(1),
            Key::Named(NamedKey::Enter) => {
                let action = menu.menu.selected_action();
                self.settings_menu_close(action);
            }
            Key::Named(NamedKey::Escape) => self.settings_menu_close(None),
            _ => {}
        }
        self.schedule_redraw();
    }

    /// A press while the menu is open. Returns whether it was the menu's.
    pub(super) fn settings_menu_press(&mut self, pos: [f32; 2], left: bool) -> bool {
        let Prompt::SettingsMenu(menu) = &self.prompt else {
            return false;
        };
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        if let Some(WidgetId::ContextMenuItem(i)) = hit {
            if left {
                let action = menu.menu.action_at(usize::from(i));
                self.settings_menu_close(action);
            }
        } else if !menu.menu.rect.contains(pos[0], pos[1]) {
            self.settings_menu_close(None);
        }
        self.schedule_redraw();
        true
    }
}
