//! Theme editor of the settings screen (SPEC 10), for user themes only:
//! `name`, `author`, `variant` and every color, each with a hex field, a
//! swatch and H/S/V sliders. A large preview sits above the form.
//!
//! Every change applies at once in memory (`SettingsAction::PreviewTheme`
//! when it is the active theme) and is written by `settings-worker` with a
//! 300 ms debounce; the reload that follows is idempotent.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::config::DEFAULT_THEME;
use crate::config::patch::{ConfigPatch, parse_path};
use crate::config::theme::{Rgb, Theme, Variant, theme_file};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::color_picker::{
    self, COLOR_COUNT, channel_at, color_key, color_section, hsv_to_rgb, parse_hex, rgb_to_hsv,
    to_hex,
};
use super::controls::{self, ButtonStyle, ControlPart, DropdownState, FORM_BASE, LineEdit, part};
use super::themes::{ThemeFileOp, draw_preview};
use super::{Outcome, PageContext, Painter, SettingsAction, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

pub const NAME: u16 = FORM_BASE + 0x30;
pub const AUTHOR: u16 = FORM_BASE + 0x31;
pub const VARIANT: u16 = FORM_BASE + 0x32;
/// Color `i` is control `COLOR_BASE + i` (`0x80..0x80 + COLOR_COUNT`: clear
/// of the other pages' ids, e.g. `transfer`'s `0x60`).
pub const COLOR_BASE: u16 = FORM_BASE + 0x80;

pub fn owns(id: u16) -> bool {
    (NAME..=VARIANT).contains(&id) || (COLOR_BASE..COLOR_BASE + COLOR_COUNT as u16).contains(&id)
}

fn color_of(id: u16) -> Option<usize> {
    id.checked_sub(COLOR_BASE)
        .map(usize::from)
        .filter(|&i| i < COLOR_COUNT)
}

/// The theme being edited.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeEditor {
    /// File written on every change.
    pub file: PathBuf,
    pub theme: Theme,
    /// Color whose sliders are open.
    pub open: Option<usize>,
    /// HSV of the open color (kept apart so the hue survives grays).
    pub hsv: [f32; 3],
    /// Slider tracks of the open color (last frame).
    pub tracks: [Rect; 3],
    /// Channel being dragged.
    pub drag: Option<u8>,
}

impl ThemeEditor {
    pub fn new(file: PathBuf, theme: Theme) -> Self {
        Self {
            file,
            theme,
            open: None,
            hsv: [0.0; 3],
            tracks: [Rect::default(); 3],
            drag: None,
        }
    }
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn active(values: &Value) -> &str {
    values
        .get("theme")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_THEME)
}

/// Opens the editor on gallery card `i` (user themes only).
pub fn open(state: &mut SettingsState, i: usize) {
    let Some(card) = state.themes.as_ref().and_then(|c| c.get(i)) else {
        return;
    };
    let (Some(file), false) = (card.file.clone(), card.bundled) else {
        return;
    };
    state.theme_editor = Some(ThemeEditor::new(file, (*card.theme).clone()));
    state.scroll = 0.0;
    state.edit = None;
}

/// The edited theme changed: show it (if active), update its card and
/// queue the debounced write.
fn changed(state: &mut SettingsState, out: &mut Outcome) {
    let Some(editor) = &state.theme_editor else {
        return;
    };
    let theme = editor.theme.clone();
    let file = editor.file.clone();
    if let Some(card) = state
        .themes
        .as_mut()
        .and_then(|cards| cards.iter_mut().find(|c| c.file.as_ref() == Some(&file)))
    {
        card.theme = Arc::new(theme.clone());
    }
    if same(active(&state.values), &theme.name) {
        out.actions
            .push(SettingsAction::PreviewTheme(Box::new(theme.clone())));
    }
    out.actions
        .push(SettingsAction::ThemeFile(ThemeFileOp::Write {
            file,
            theme: Box::new(theme),
        }));
    out.redraw = true;
}

fn set_color(state: &mut SettingsState, i: usize, c: Option<Rgb>, out: &mut Outcome) {
    let Some(editor) = &mut state.theme_editor else {
        return;
    };
    if color_picker::get(&editor.theme, i) == c {
        return;
    }
    color_picker::set(&mut editor.theme, i, c);
    changed(state, out);
}

/// Click on an editor control.
pub fn press(
    state: &mut SettingsState,
    id: u16,
    part_: Option<ControlPart>,
    rect: Rect,
    x: f32,
    out: &mut Outcome,
) {
    let Some(editor) = &state.theme_editor else {
        return;
    };
    out.redraw = true;
    let start = |state: &mut SettingsState, id: u16, text: String| {
        let wid = WidgetId::SettingsField(id);
        if state.edit.as_ref().is_none_or(|(e, _)| *e != wid) {
            state.edit = Some((wid, LineEdit::new(text)));
            state.edit_error = false;
        }
    };
    match (id, part_) {
        (NAME, None) => start(state, NAME, editor.theme.name.clone()),
        (AUTHOR, None) => start(state, AUTHOR, editor.theme.author.clone()),
        (VARIANT, None) => {
            let selected = usize::from(editor.theme.variant == Variant::Light);
            state.dropdown = Some((
                DropdownState::new(
                    VARIANT,
                    vec!["Dark".into(), "Light".into()],
                    Some(selected),
                    rect,
                ),
                vec![Value::from("dark"), Value::from("light")],
            ));
        }
        (id, None) => {
            if let Some(i) = color_of(id) {
                let text = color_picker::get(&editor.theme, i)
                    .map(to_hex)
                    .unwrap_or_default();
                start(state, id, text);
            }
        }
        (id, Some(ControlPart::Swatch)) => {
            let Some(i) = color_of(id) else {
                return;
            };
            let current = color_picker::get(&editor.theme, i)
                .or_else(|| color_picker::fallback(&editor.theme, i))
                .unwrap_or(editor.theme.foreground);
            if let Some(editor) = &mut state.theme_editor {
                if editor.open == Some(i) {
                    editor.open = None;
                } else {
                    editor.open = Some(i);
                    editor.hsv = rgb_to_hsv(current);
                }
            }
        }
        (id, Some(ControlPart::Clear)) => {
            // Optional colors: none (or derived) ↔ a color, starting from
            // what the unset color shows.
            if let Some(i) = color_of(id).filter(|&i| color_picker::optional(i)) {
                let next = match color_picker::get(&editor.theme, i) {
                    Some(_) => None,
                    None => color_picker::fallback(&editor.theme, i),
                };
                set_color(state, i, next, out);
            }
        }
        (id, Some(ControlPart::Channel(ch))) => {
            let Some(i) = color_of(id) else {
                return;
            };
            if let Some(editor) = &mut state.theme_editor {
                editor.drag = Some(ch);
            }
            drag_channel(state, i, ch, x, out);
        }
        _ => {}
    }
}

fn drag_channel(state: &mut SettingsState, i: usize, ch: u8, x: f32, out: &mut Outcome) {
    let Some(editor) = &mut state.theme_editor else {
        return;
    };
    let track = editor.tracks[usize::from(ch.min(2))];
    editor.hsv[usize::from(ch.min(2))] = channel_at(x, track, usize::from(ch));
    let c = hsv_to_rgb(editor.hsv);
    // A text being typed for this color gives way to the slider.
    if state
        .edit
        .as_ref()
        .is_some_and(|(e, _)| *e == WidgetId::SettingsField(COLOR_BASE + i as u16))
    {
        state.edit = None;
        state.edit_error = false;
    }
    out.redraw = true;
    set_color(state, i, Some(c), out);
}

/// Pointer motion while a channel slider is held.
pub fn drag_to(state: &mut SettingsState, x: f32) -> Option<Outcome> {
    let editor = state.theme_editor.as_ref()?;
    let (ch, i) = (editor.drag?, editor.open?);
    let mut out = Outcome::default();
    drag_channel(state, i, ch, x, &mut out);
    Some(out)
}

/// Button release: the drag ends (its writes are already queued).
pub fn release(state: &mut SettingsState) -> bool {
    state
        .theme_editor
        .as_mut()
        .is_some_and(|e| e.drag.take().is_some())
}

/// Live hex typing: a valid color applies at once, an invalid one marks
/// the field and applies nothing.
pub fn typed(state: &mut SettingsState, out: &mut Outcome) {
    let Some((WidgetId::SettingsField(id), edit)) = &state.edit else {
        return;
    };
    let Some(i) = color_of(*id) else {
        return;
    };
    match parse_hex(&edit.text) {
        Some(c) => {
            state.edit_error = false;
            if let Some(editor) = &mut state.theme_editor
                && editor.open == Some(i)
            {
                editor.hsv = rgb_to_hsv(c);
            }
            set_color(state, i, Some(c), out);
        }
        None => state.edit_error = true,
    }
}

/// Commits a text edit. An invalid hex or a bad name keeps the edit open
/// in error and returns `false`.
pub fn commit(
    state: &mut SettingsState,
    id: u16,
    edit: LineEdit,
    ctx: &PageContext,
    out: &mut Outcome,
) -> bool {
    let Some(editor) = &state.theme_editor else {
        return true;
    };
    out.redraw = true;
    let keep_open = |state: &mut SettingsState, edit: LineEdit| {
        state.edit = Some((WidgetId::SettingsField(id), edit));
        state.edit_error = true;
        false
    };
    match id {
        NAME => {
            let new = edit.text.trim().to_owned();
            let old = editor.theme.name.clone();
            if new == old {
                return true;
            }
            let from = editor.file.clone();
            let cards = state.themes.clone().unwrap_or_default();
            let taken = cards
                .iter()
                .any(|c| same(&c.theme.name, &new) && c.file.as_ref() != Some(&from));
            if new.is_empty() || taken {
                return keep_open(state, edit);
            }
            let files: Vec<PathBuf> = cards.iter().filter_map(|c| c.file.clone()).collect();
            let Some(dir) = ctx.themes_dir.as_deref() else {
                return true;
            };
            let target = theme_file(dir, &new, &files, Some(&from));
            let was_active = same(active(&state.values), &old);
            let Some(editor) = &mut state.theme_editor else {
                return true;
            };
            editor.theme.name = new.clone();
            editor.file = target.clone();
            let theme = editor.theme.clone();
            if let Some(card) = state
                .themes
                .as_mut()
                .and_then(|cards| cards.iter_mut().find(|c| c.file.as_ref() == Some(&from)))
            {
                card.theme = Arc::new(theme.clone());
                card.file = Some(target);
            }
            out.actions
                .push(SettingsAction::ThemeFile(ThemeFileOp::Rename {
                    from,
                    theme: Box::new(theme),
                }));
            if was_active {
                state.emit_patch(
                    ConfigPatch::for_value(parse_path("theme"), Value::from(new)),
                    out,
                );
            }
            true
        }
        AUTHOR => {
            if let Some(editor) = &mut state.theme_editor
                && editor.theme.author != edit.text
            {
                editor.theme.author = edit.text;
                changed(state, out);
            }
            true
        }
        id => {
            let Some(i) = color_of(id) else {
                return true;
            };
            match parse_hex(&edit.text) {
                Some(c) => {
                    state.edit_error = false;
                    set_color(state, i, Some(c), out);
                    true
                }
                None => keep_open(state, edit),
            }
        }
    }
}

/// The variant dropdown picked `value`.
pub fn pick(state: &mut SettingsState, value: Value, out: &mut Outcome) {
    let variant = if value.as_str() == Some("light") {
        Variant::Light
    } else {
        Variant::Dark
    };
    if let Some(editor) = &mut state.theme_editor
        && editor.theme.variant != variant
    {
        editor.theme.variant = variant;
        changed(state, out);
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// Draws the editor. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let mut y = y0;
    let back = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Back to gallery",
        None,
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::ThemeBack),
        clip,
    );
    y = back.bottom() + p.s(SPACE[5]);
    let Some(editor) = state.theme_editor.clone() else {
        return y - y0;
    };
    let preview = Rect::new(x, y, w, p.s(THEME_EDITOR_PREVIEW_H));
    draw_preview(p, &editor.theme, preview, clip);
    y = preview.bottom() + p.s(SPACE[5]);

    let gap = p.s(SPACE[5]);
    let edit_of = |id: u16| {
        state
            .edit
            .as_ref()
            .filter(|(e, _)| *e == WidgetId::SettingsField(id))
            .map(|(_, e)| e.clone())
    };
    let error = |id: u16| state.edit_error && edit_of(id).is_some();
    for (id, label, key, value) in [
        (NAME, "Name", "name", editor.theme.name.as_str()),
        (AUTHOR, "Author", "author", editor.theme.author.as_str()),
    ] {
        let row = controls::draw_row(p, ui, hits, clip, x, y, w, label, "", key, None);
        let e = edit_of(id);
        controls::draw_text_field(
            p,
            hits,
            row.control,
            value,
            e.as_ref(),
            "",
            error(id),
            WidgetId::SettingsField(id),
            clip,
        );
        y += row.height + gap;
    }
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Variant",
        "Missing colors come from xlr8 Dark or xlr8 Light.",
        "variant",
        None,
    );
    let open = state
        .dropdown
        .as_ref()
        .is_some_and(|(d, _)| d.owner == VARIANT);
    let label = if editor.theme.variant == Variant::Light {
        "Light"
    } else {
        "Dark"
    };
    controls::draw_dropdown(p, ui, hits, row.control, label, open, VARIANT, clip);
    y += row.height + gap;

    let mut section = "";
    let sw = controls::control_height(p);
    for i in 0..COLOR_COUNT {
        if color_section(i) != section {
            section = color_section(i);
            y += p.s(SPACE[3]);
            let t = p.styled(section, TITLE, None);
            p.emit(&t, x, y, rgba(theme.foreground, 1.0), clip);
            y += t.height + p.s(SPACE[4]);
        }
        let id = COLOR_BASE + i as u16;
        let key = color_key(i);
        let label = key.rsplit('.').next().unwrap_or(&key).replace('_', " ");
        let row = controls::draw_row(p, ui, hits, clip, x, y, w, &label, "", &key, None);
        let color = color_picker::get(&editor.theme, i);
        // Swatch (opens the sliders), then the hex field.
        let swatch = Rect::new(row.control.x, row.control.y, sw, sw);
        let r = p.s(radius_md());
        let shown = color.or_else(|| color_picker::fallback(&editor.theme, i));
        let fill = shown.map_or(rgba(theme.background, 1.0), |c| rgba(c, 1.0));
        let edge = if editor.open == Some(i) {
            theme.ui.accent
        } else {
            theme.ui.border
        };
        p.rect(swatch, fill, Some(rgba(edge, 1.0)), r, clip);
        hits.push(HitRegion {
            id: part(id, ControlPart::Swatch),
            rect: swatch,
            cursor: winit::window::CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        let mut field_w = p.s(HEX_FIELD_W);
        let field = Rect::new(swatch.right() + p.s(SPACE[3]), row.control.y, field_w, sw);
        let e = edit_of(id);
        let text = color.map(to_hex).unwrap_or_default();
        controls::draw_text_field(
            p,
            hits,
            field,
            &text,
            e.as_ref(),
            color_picker::unset_label(i),
            error(id),
            WidgetId::SettingsField(id),
            clip,
        );
        if color_picker::optional(i) {
            field_w += p.s(SPACE[3]);
            let label = match (color.is_some(), i == 5) {
                (true, true) => "Set none",
                (true, false) => "Set auto",
                (false, _) => "Set color",
            };
            controls::draw_button(
                p,
                ui,
                hits,
                field.x + field_w,
                row.control.y,
                label,
                None,
                ButtonStyle::Normal,
                part(id, ControlPart::Clear),
                clip,
            );
        }
        y += row.height + p.s(SPACE[3]);
        if editor.open == Some(i) {
            let (tracks, h) = color_picker::draw_sliders(
                p,
                ui,
                hits,
                editor.hsv,
                id,
                row.control.x,
                y,
                row.control.w,
                clip,
            );
            if let Some(ed) = &mut state.theme_editor {
                ed.tracks = tracks;
            }
            y += h + p.s(SPACE[3]);
        }
        y += p.s(SPACE[3]);
    }
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::ui::settings::ThemeCard;
    use crate::ui::settings::fields::SettingsPage;
    use serde_json::json;

    #[test]
    fn color_ids_do_not_collide_with_other_pages() {
        use crate::ui::settings::{keybindings, profiles, transfer};
        for id in COLOR_BASE..COLOR_BASE + COLOR_COUNT as u16 {
            assert!(
                !transfer::owns(id) && !keybindings::owns(id) && !profiles::owns(id),
                "{id:#x}"
            );
        }
    }

    fn state(active: bool) -> SettingsState {
        let mut values = serde_json::to_value(Config::default()).unwrap();
        if active {
            values["theme"] = json!("Mine");
        }
        let mut s = SettingsState::new(SettingsPage::Themes, std::time::Instant::now(), values);
        let mut theme = Theme::base(Variant::Dark);
        theme.name = "Mine".into();
        s.themes = Some(vec![ThemeCard {
            theme: Arc::new(theme),
            bundled: false,
            file: Some(PathBuf::from("themes/mine.json")),
        }]);
        open(&mut s, 0);
        s
    }

    fn writes(out: &Outcome) -> usize {
        out.actions
            .iter()
            .filter(|a| matches!(a, SettingsAction::ThemeFile(ThemeFileOp::Write { .. })))
            .count()
    }

    #[test]
    fn valid_hex_applies_live_and_invalid_applies_nothing() {
        let mut s = state(true);
        let bg = COLOR_BASE + 1;
        let mut out = Outcome::default();
        press(&mut s, bg, None, Rect::default(), 0.0, &mut out);
        // Invalid while typing: marked, nothing applied.
        if let Some((_, e)) = &mut s.edit {
            *e = LineEdit::new("#12zz56");
        }
        let mut out = Outcome::default();
        typed(&mut s, &mut out);
        assert!(s.edit_error);
        assert!(out.actions.is_empty());
        // Valid: applied in memory (active theme) and written.
        if let Some((_, e)) = &mut s.edit {
            *e = LineEdit::new("#102030");
        }
        let mut out = Outcome::default();
        typed(&mut s, &mut out);
        assert!(!s.edit_error);
        assert_eq!(
            s.theme_editor.as_ref().unwrap().theme.background,
            Rgb(0x10, 0x20, 0x30)
        );
        assert!(matches!(out.actions[0], SettingsAction::PreviewTheme(_)));
        assert_eq!(writes(&out), 1);
        // Enter with an invalid hex keeps the field in error.
        let mut out = Outcome::default();
        assert!(!commit(
            &mut s,
            bg,
            LineEdit::new("nope"),
            &PageContext::default(),
            &mut out
        ));
        assert!(s.edit_error);
    }

    #[test]
    fn sliders_change_the_color_and_inactive_themes_only_write() {
        let mut s = state(false);
        let fg = COLOR_BASE;
        let mut out = Outcome::default();
        press(
            &mut s,
            fg,
            Some(ControlPart::Swatch),
            Rect::default(),
            0.0,
            &mut out,
        );
        assert_eq!(s.theme_editor.as_ref().unwrap().open, Some(0));
        s.theme_editor.as_mut().unwrap().tracks = [Rect::new(0.0, 0.0, 100.0, 4.0); 3];
        let mut out = Outcome::default();
        // Value channel at 0 → black.
        press(
            &mut s,
            fg,
            Some(ControlPart::Channel(2)),
            Rect::default(),
            0.0,
            &mut out,
        );
        assert_eq!(
            s.theme_editor.as_ref().unwrap().theme.foreground,
            Rgb(0, 0, 0)
        );
        assert!(
            out.actions
                .iter()
                .all(|a| !matches!(a, SettingsAction::PreviewTheme(_)))
        );
        assert_eq!(writes(&out), 1);
        let out = drag_to(&mut s, 100.0).unwrap();
        assert_eq!(writes(&out), 1);
        assert!(release(&mut s));
        assert!(drag_to(&mut s, 50.0).is_none());
    }

    #[test]
    fn selection_foreground_can_be_none() {
        let mut s = state(false);
        let sel = COLOR_BASE + 5;
        let mut out = Outcome::default();
        let before = s.theme_editor.as_ref().unwrap().theme.selection_foreground;
        press(
            &mut s,
            sel,
            Some(ControlPart::Clear),
            Rect::default(),
            0.0,
            &mut out,
        );
        assert_ne!(
            s.theme_editor.as_ref().unwrap().theme.selection_foreground,
            before
        );
    }

    #[test]
    fn bundled_themes_do_not_open() {
        let mut s = state(false);
        s.theme_editor = None;
        if let Some(cards) = &mut s.themes {
            cards[0].bundled = true;
            cards[0].file = None;
        }
        open(&mut s, 0);
        assert!(s.theme_editor.is_none());
    }
}
