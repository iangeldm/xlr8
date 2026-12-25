//! `Keybindings` page of the settings screen (SPEC 10): every action with
//! its combination on this OS, a filter, capture of a new combination,
//! conflicts (`Used by …` with `Reassign` / `Cancel`) and `↺`.
//!
//! Overrides go to `keybindings.<os>` unless `Apply to all platforms` is
//! on, which writes the general map (`keybindings.<action>`). The keymap
//! shown is rebuilt from the local values, so a change is visible before
//! the reload.

use serde_json::Value;
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use crate::bindings::{
    Action, Combo, KeyId, Keymap, ModMask, Platform, combo_to_config, format_combo_label,
    function_key_number, is_bindable,
};
use crate::config::patch::{ConfigPatch, JsonPath};
use crate::config::{ConfigWarning, KeybindingsConfig};
use crate::extensions::ExtensionSet;
use crate::input::Mods;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::controls::{self, ButtonStyle, FORM_BASE, LineEdit};
use super::{Outcome, Painter, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

/// Filter field of the page.
pub const FILTER: u16 = FORM_BASE + 0x20;
/// `Apply to all platforms` switch.
pub const ALL_PLATFORMS: u16 = FORM_BASE + 0x21;

pub fn owns(id: u16) -> bool {
    id == FILTER || id == ALL_PLATFORMS
}

/// Buttons of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyOp {
    Redefine,
    Reset,
    Reassign,
    Cancel,
}

/// A captured combination that another action already uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub action: Action,
    pub combo: Combo,
    pub other: Action,
}

/// What a key press does in capture mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// A modifier on its own: keep waiting.
    Wait,
    /// `Esc`: leave capture mode.
    Cancel,
    /// `Backspace`: disable the shortcut (`null`).
    Disable,
    /// Not accepted; the message is shown on the row.
    Reject(&'static str),
    Bind(Combo),
}

/// Classifies a key pressed in capture mode. `key` is the key without
/// modifiers. Keys without a modifier are refused (they would steal normal
/// keys from the shell) except `F1`–`F24`.
pub fn capture(key: &Key, mods: Mods) -> Capture {
    let mask = ModMask::from_mods(mods);
    match key {
        Key::Named(
            NamedKey::Shift
            | NamedKey::Control
            | NamedKey::Alt
            | NamedKey::AltGraph
            | NamedKey::Super
            | NamedKey::Meta
            | NamedKey::Hyper,
        ) => return Capture::Wait,
        Key::Named(NamedKey::Escape) if mask.is_empty() => return Capture::Cancel,
        Key::Named(NamedKey::Backspace) if mask.is_empty() => return Capture::Disable,
        _ => {}
    }
    let Some(id) = KeyId::from_key(key).filter(|&id| is_bindable(id)) else {
        return Capture::Reject("Unsupported key");
    };
    let function = matches!(id, KeyId::Named(n) if function_key_number(n).is_some());
    if mask.is_empty() && !function {
        return Capture::Reject("Add a modifier");
    }
    Capture::Bind((id, mask))
}

/// The action other than `action` that `combo` triggers in `keymap`.
pub fn conflict(keymap: &Keymap, action: Action, combo: Combo) -> Option<Action> {
    keymap.action_for(combo).filter(|&other| other != action)
}

/// `keybindings` of the effective config.
pub fn config_of(values: &Value) -> KeybindingsConfig {
    values
        .get("keybindings")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Keymap of this OS from the local values, and its warnings (conflicts
/// already in config.json).
pub fn keymap_of(
    values: &Value,
    platform: Platform,
    on: ExtensionSet,
) -> (Keymap, Vec<ConfigWarning>) {
    let mut warnings = Vec::new();
    let keymap = Keymap::from_config(&config_of(values), platform, on, &mut warnings);
    (keymap, warnings)
}

fn os_key(platform: Platform) -> &'static str {
    match platform {
        Platform::Windows => "windows",
        Platform::Linux => "linux",
        Platform::Macos => "macos",
    }
}

/// Where an override of `action` is written.
pub fn target_path(action: Action, all: bool, platform: Platform) -> JsonPath {
    let mut path = vec!["keybindings".to_owned()];
    if !all {
        path.push(os_key(platform).to_owned());
    }
    path.push(action.name().to_owned());
    path
}

/// Whether the target map has an override for `action`.
pub fn has_override(values: &Value, action: Action, all: bool, platform: Platform) -> bool {
    let cfg = config_of(values);
    let map = if all {
        &cfg.all
    } else {
        match platform {
            Platform::Windows => &cfg.windows,
            Platform::Linux => &cfg.linux,
            Platform::Macos => &cfg.macos,
        }
    };
    map.contains_key(action.name())
}

/// Whether `action` matches the filter (label, config name or combination).
pub fn matches(action: Action, combo: &str, filter: &str) -> bool {
    let q = filter.trim().to_lowercase();
    q.is_empty()
        || action.label().to_lowercase().contains(&q)
        || action.name().contains(&q)
        || combo.to_lowercase().contains(&q)
}

fn set(state: &mut SettingsState, action: Action, value: Value, out: &mut Outcome) {
    let path = target_path(action, state.kb_all, Platform::current());
    state.emit_patch(ConfigPatch::Set { path, value }, out);
}

impl SettingsState {
    /// A key pressed while `capture` is set. `key` is without modifiers.
    pub fn capture_key(&mut self, key: &Key, mods: Mods) -> Outcome {
        let mut out = Outcome::default();
        let Some(action) = self.capture else {
            return out;
        };
        out.redraw = true;
        match capture(key, mods) {
            Capture::Wait => out.redraw = false,
            Capture::Cancel => {
                self.capture = None;
                self.kb_notice = None;
            }
            Capture::Disable => {
                self.capture = None;
                self.kb_notice = None;
                set(self, action, Value::Null, &mut out);
            }
            Capture::Reject(message) => self.kb_notice = Some((action, message)),
            Capture::Bind(combo) => {
                self.capture = None;
                self.kb_notice = None;
                let (keymap, _) = keymap_of(&self.values, Platform::current(), self.extensions);
                match conflict(&keymap, action, combo) {
                    Some(other) => {
                        self.kb_conflict = Some(Conflict {
                            action,
                            combo,
                            other,
                        })
                    }
                    None => set(self, action, Value::from(combo_to_config(combo)), &mut out),
                }
            }
        }
        out
    }
}

/// A row button was pressed.
pub fn press_button(state: &mut SettingsState, action: Action, op: KeyOp, out: &mut Outcome) {
    out.redraw = true;
    match op {
        KeyOp::Redefine => {
            state.kb_conflict = None;
            state.kb_notice = None;
            state.capture = (state.capture != Some(action)).then_some(action);
        }
        KeyOp::Reset => {
            state.capture = None;
            let path = target_path(action, state.kb_all, Platform::current());
            state.emit_patch(ConfigPatch::Remove { path }, out);
        }
        KeyOp::Reassign => {
            if let Some(c) = state.kb_conflict.take() {
                set(state, c.other, Value::Null, out);
                set(state, c.action, Value::from(combo_to_config(c.combo)), out);
            }
        }
        KeyOp::Cancel => state.kb_conflict = None,
    }
}

/// Click on the filter or the `Apply to all platforms` switch.
pub fn press(state: &mut SettingsState, id: u16, out: &mut Outcome) {
    out.redraw = true;
    if id == ALL_PLATFORMS {
        state.kb_all = !state.kb_all;
    } else if id == FILTER
        && state
            .edit
            .as_ref()
            .is_none_or(|(e, _)| *e != WidgetId::SettingsField(FILTER))
    {
        let mut edit = LineEdit::new(state.kb_filter.clone());
        edit.all_selected = false;
        state.edit = Some((WidgetId::SettingsField(FILTER), edit));
    }
}

// ---------------------------------------------------------------------------
// Drawing

fn button_width(p: &mut Painter, label: &str) -> f32 {
    let t = p.styled(label, BODY_MEDIUM, None);
    (t.width + p.s(SPACE[6])).ceil()
}

/// Draws the page. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let platform = Platform::current();
    let (keymap, warnings) = keymap_of(&state.values, platform, state.extensions);
    let mut y = y0;

    for warning in warnings
        .iter()
        .filter(|w| w.path.starts_with("keybindings"))
    {
        let t = p.styled(
            &format!("⚠ {}: {}", warning.path, warning.message),
            CAPTION,
            Some(w),
        );
        p.emit(&t, x, y, rgba(theme.ui.warning, 1.0), clip);
        y += t.height + p.s(SPACE[2]);
    }
    if !warnings.is_empty() {
        y += p.s(SPACE[3]);
    }

    let target = if state.kb_all {
        "keybindings".to_owned()
    } else {
        format!("keybindings.{}", os_key(platform))
    };
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Apply to all platforms",
        "Off: changes apply only on this OS. On: they go to the general map and apply on every OS.",
        &target,
        None,
    );
    controls::draw_toggle(
        p,
        ui,
        hits,
        row.control,
        state.kb_all,
        WidgetId::SettingsField(ALL_PLATFORMS),
        clip,
    );
    y += row.height + p.s(SPACE[5]);

    let filter_id = WidgetId::SettingsField(FILTER);
    let filter_edit = state
        .edit
        .as_ref()
        .filter(|(e, _)| *e == filter_id)
        .map(|(_, e)| e);
    let fh = controls::control_height(p);
    controls::draw_text_field(
        p,
        hits,
        Rect::new(x, y, w.min(p.s(KEY_FILTER_W)), fh),
        &state.kb_filter,
        filter_edit,
        "Filter by name, key or shortcut",
        false,
        filter_id,
        clip,
    );
    y += fh + p.s(SPACE[4]);

    let filter = filter_edit.map_or(state.kb_filter.as_str(), |e| e.text.as_str());
    y += render_rows(p, ui, hits, state, &keymap, filter, x, y, w, clip);
    y - y0
}

/// Rows of the actions matching `filter` (the page list and the settings
/// search). Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render_rows(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    keymap: &Keymap,
    filter: &str,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let platform = Platform::current();
    let mut y = y0;
    let row_h = p.s(SPACE[7] + SPACE[4]);
    let gap = p.s(SPACE[2]);
    let ch = controls::control_height(p);
    for action in Action::ALL {
        let combo = keymap.combo_of(action);
        let label = combo.map_or_else(
            || "Disabled".to_owned(),
            |c| format_combo_label(c, platform),
        );
        if !action.enabled(state.extensions) || !matches(action, &label, filter) {
            continue;
        }
        let conflict = state.kb_conflict.filter(|c| c.action == action);
        let h = if conflict.is_some() {
            row_h + ch + p.s(SPACE[3])
        } else {
            row_h
        };
        let row = Rect::new(x, y, w, h);
        let rid = WidgetId::KeybindingRow(action);
        if ui.hovered == Some(rid) {
            let r = p.s(radius_md());
            p.rect(row, rgba(theme.foreground, 0.04), None, r, clip);
        }
        hits.push(HitRegion {
            id: rid,
            rect: row,
            cursor: CursorIcon::Default,
            tooltip: None,
            enabled: true,
        });

        // Buttons, right to left.
        let by = y + ((row_h - ch) * 0.5).floor();
        let capturing = state.capture == Some(action);
        let redefine = if capturing { "Cancel" } else { "Redefine" };
        let mut bx = row.right() - button_width(p, redefine);
        controls::draw_button(
            p,
            ui,
            hits,
            bx,
            by,
            redefine,
            None,
            ButtonStyle::Normal,
            WidgetId::SettingsButton(SettingsButton::Key(action, KeyOp::Redefine)),
            clip,
        );
        if has_override(&state.values, action, state.kb_all, platform) {
            let slot = Rect::new(
                bx - p.s(SPACE[7]),
                by + (ch - p.s(metric_row_compact_h())) * 0.5,
                p.s(metric_row_compact_h()),
                p.s(metric_row_compact_h()),
            );
            controls::draw_icon_button(
                p,
                ui,
                hits,
                slot,
                Icon::RotateCcw,
                WidgetId::SettingsButton(SettingsButton::Key(action, KeyOp::Reset)),
                clip,
            );
        }
        bx -= p.s(SPACE[7] + SPACE[3]);

        // Combination box.
        let (text, color) = if capturing {
            match state.kb_notice.filter(|(a, _)| *a == action) {
                Some((_, msg)) => (msg.to_owned(), rgba(theme.ui.warning, 1.0)),
                None => (
                    "Press a shortcut… (Esc cancels, Backspace disables)".to_owned(),
                    rgba(theme.ui.accent, 1.0),
                ),
            }
        } else if combo.is_none() {
            (label.clone(), rgba(theme.ui.text_muted, 1.0))
        } else {
            (label.clone(), rgba(theme.foreground, 1.0))
        };
        let box_w = p
            .s(if capturing { 320.0 } else { 150.0 })
            .min(bx - x - p.s(NUMBER_FIELD_W))
            .max(p.s(MIN_TEXT_W));
        let combo_box = Rect::new(bx - box_w, by, box_w, ch);
        let r = p.s(radius_md());
        let edge = if capturing {
            theme.ui.accent
        } else {
            theme.ui.border
        };
        p.rect(
            combo_box,
            rgba(p.tokens().fill, 1.0),
            Some(rgba(edge, 1.0)),
            r,
            clip,
        );
        let t = p.styled(&text, CAPTION_MONO, Some(box_w - p.s(SPACE[5])));
        p.emit(
            &t,
            combo_box.x + p.s(SPACE[3]),
            combo_box.y + ((ch - t.height) * 0.5).floor(),
            color,
            clip,
        );

        // Label and config name.
        let text_w = (combo_box.x - x - p.s(SPACE[4])).max(p.s(SPACE[7] + SPACE[3]));
        let name = p.styled(action.label(), BODY_MEDIUM, Some(text_w));
        let key = p.styled(action.name(), CAPTION_MONO, Some(text_w));
        let ty = y + ((row_h - name.height - key.height) * 0.5).floor();
        p.emit(
            &name,
            x + p.s(SPACE[3]),
            ty,
            rgba(theme.foreground, 1.0),
            clip,
        );
        p.emit(
            &key,
            x + p.s(SPACE[3]),
            ty + name.height,
            rgba(theme.ui.text_muted, 1.0),
            clip,
        );

        if let Some(c) = conflict {
            let cy = y + row_h;
            let msg = format!(
                "{} is used by {}",
                format_combo_label(c.combo, platform),
                c.other.label()
            );
            let t = p.styled(&msg, LABEL, Some(w * 0.5));
            p.emit(
                &t,
                x + p.s(SPACE[3]),
                cy + ((ch - t.height) * 0.5).floor(),
                rgba(theme.ui.warning, 1.0),
                clip,
            );
            let mut cx = x + p.s(SPACE[5]) + t.width;
            for (label, op, style) in [
                ("Reassign", KeyOp::Reassign, ButtonStyle::Danger),
                ("Cancel", KeyOp::Cancel, ButtonStyle::Normal),
            ] {
                let b = controls::draw_button(
                    p,
                    ui,
                    hits,
                    cx,
                    cy,
                    label,
                    None,
                    style,
                    WidgetId::SettingsButton(SettingsButton::Key(action, op)),
                    clip,
                );
                cx = b.right() + p.s(SPACE[3]);
            }
        }
        y += h + gap;
    }
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::patch::parse_path;
    use crate::ui::settings::SettingsAction;
    use crate::ui::settings::fields::SettingsPage;
    use serde_json::json;

    fn mods(ctrl: bool, shift: bool, cmd: bool) -> Mods {
        Mods {
            lctrl: ctrl,
            lshift: shift,
            lsuper: cmd,
            ..Mods::default()
        }
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn capture_turns_keys_into_config_strings() {
        let Capture::Bind(c) = capture(&ch("t"), mods(true, true, false)) else {
            panic!()
        };
        assert_eq!(combo_to_config(c), "ctrl+shift+t");
        let Capture::Bind(c) = capture(&ch(","), mods(false, false, true)) else {
            panic!()
        };
        assert_eq!(combo_to_config(c), "cmd+,");
        let Capture::Bind(c) = capture(&Key::Named(NamedKey::F5), Mods::default()) else {
            panic!()
        };
        assert_eq!(combo_to_config(c), "f5");
    }

    #[test]
    fn capture_rejects_plain_keys_and_handles_esc_backspace() {
        assert_eq!(
            capture(&ch("a"), Mods::default()),
            Capture::Reject("Add a modifier")
        );
        assert_eq!(
            capture(&Key::Named(NamedKey::Enter), Mods::default()),
            Capture::Reject("Add a modifier")
        );
        assert_eq!(
            capture(&Key::Named(NamedKey::Shift), mods(false, true, false)),
            Capture::Wait
        );
        assert_eq!(
            capture(&Key::Named(NamedKey::Escape), Mods::default()),
            Capture::Cancel
        );
        assert_eq!(
            capture(&Key::Named(NamedKey::Backspace), Mods::default()),
            Capture::Disable
        );
        assert_eq!(
            capture(&Key::Named(NamedKey::CapsLock), mods(true, false, false)),
            Capture::Reject("Unsupported key")
        );
        // With a modifier, Esc and Backspace are ordinary combinations.
        assert!(matches!(
            capture(&Key::Named(NamedKey::Backspace), mods(true, false, false)),
            Capture::Bind(_)
        ));
    }

    #[test]
    fn conflicts_are_detected_on_this_platform() {
        let keymap = Keymap::defaults(Platform::Windows);
        let combo = crate::bindings::parse_combo("ctrl+shift+t").unwrap();
        assert_eq!(
            conflict(&keymap, Action::CloseTab, combo),
            Some(Action::NewTab)
        );
        assert_eq!(
            conflict(&keymap, Action::NewTab, combo),
            None,
            "its own combination"
        );
        let free = crate::bindings::parse_combo("ctrl+alt+k").unwrap();
        assert_eq!(conflict(&keymap, Action::CloseTab, free), None);
    }

    fn patches(out: &Outcome) -> Vec<ConfigPatch> {
        out.actions
            .iter()
            .filter_map(|a| match a {
                SettingsAction::Patch(p) => Some(p.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn redefine_writes_the_os_map_or_the_general_one() {
        let values = serde_json::to_value(Config::default()).unwrap();
        let mut s =
            SettingsState::new(SettingsPage::Keybindings, std::time::Instant::now(), values);
        let os = os_key(Platform::current());
        let mut out = Outcome::default();
        press_button(&mut s, Action::OpenStats, KeyOp::Redefine, &mut out);
        assert_eq!(s.capture, Some(Action::OpenStats));
        let out = s.capture_key(&ch("y"), mods(true, true, false));
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path(&format!("keybindings.{os}.open_stats")),
                value: json!("ctrl+shift+y")
            }]
        );
        assert!(s.capture.is_none());
        assert!(has_override(
            &s.values,
            Action::OpenStats,
            false,
            Platform::current()
        ));

        s.kb_all = true;
        let mut out = Outcome::default();
        press_button(&mut s, Action::OpenStats, KeyOp::Redefine, &mut out);
        let out = s.capture_key(&Key::Named(NamedKey::Backspace), Mods::default());
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("keybindings.open_stats"),
                value: Value::Null
            }]
        );
        let mut out = Outcome::default();
        press_button(&mut s, Action::OpenStats, KeyOp::Reset, &mut out);
        assert_eq!(
            patches(&out),
            [ConfigPatch::Remove {
                path: parse_path("keybindings.open_stats")
            }]
        );
    }

    #[test]
    fn conflict_reassign_disables_the_other_action() {
        let values = serde_json::to_value(Config::default()).unwrap();
        let mut s =
            SettingsState::new(SettingsPage::Keybindings, std::time::Instant::now(), values);
        let (keymap, _) = keymap_of(&s.values, Platform::current(), s.extensions);
        let taken = keymap.combo_of(Action::NewTab).unwrap();
        s.capture = Some(Action::OpenStats);
        let out = s.capture_key(
            &Key::Character(match taken.0 {
                KeyId::Char(c) => c.to_string().into(),
                KeyId::Named(_) => unreachable!(),
            }),
            {
                let m = taken.1;
                Mods {
                    lctrl: m.with(ModMask::CTRL) == m,
                    lshift: m.with(ModMask::SHIFT) == m,
                    lsuper: m.with(ModMask::CMD) == m,
                    ..Mods::default()
                }
            },
        );
        assert!(patches(&out).is_empty());
        let c = s.kb_conflict.unwrap();
        assert_eq!((c.action, c.other), (Action::OpenStats, Action::NewTab));
        let mut out = Outcome::default();
        press_button(&mut s, Action::OpenStats, KeyOp::Reassign, &mut out);
        let os = os_key(Platform::current());
        assert_eq!(
            patches(&out),
            [
                ConfigPatch::Set {
                    path: parse_path(&format!("keybindings.{os}.new_tab")),
                    value: Value::Null
                },
                ConfigPatch::Set {
                    path: parse_path(&format!("keybindings.{os}.open_stats")),
                    value: Value::from(combo_to_config(taken))
                }
            ]
        );
    }

    #[test]
    fn filter_matches_label_name_and_combo() {
        assert!(matches(Action::NewTab, "Ctrl+Shift+T", "new"));
        assert!(matches(Action::NewTab, "Ctrl+Shift+T", "new_tab"));
        assert!(matches(Action::NewTab, "Ctrl+Shift+T", "shift+t"));
        assert!(!matches(Action::NewTab, "Ctrl+Shift+T", "palette"));
        assert!(matches(Action::NewTab, "", "  "));
    }
}
