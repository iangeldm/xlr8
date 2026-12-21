//! Controls of the settings screen (SPEC 10): switch, number field with
//! steppers, slider, dropdown, one-line text field, editable text list,
//! key/value list, button and the `↺` reset button.
//!
//! Each control is a pure value helper (tested here) plus a draw function
//! that registers its hit regions; the pages own the values and turn edits
//! into `ConfigPatch`es. The drawing goes through the shared components of
//! `crate::ui::widgets` (SPEC 12).

use serde_json::{Number, Value};
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use crate::input::Mods;
use crate::ui::design::{self, BODY, CAPTION, SPACE, metric_input_h, metric_row_compact_h};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, ButtonKind, EditView};

use super::Painter;
use super::fields::FieldKind;
#[allow(unused_imports)]
use crate::ui::design::*;

/// Control ids below this are indices into `FIELDS`; pages with their own
/// forms (profiles, themes, keybindings) number their controls from here.
pub const FORM_BASE: u16 = 0x100;

/// Part of a control, for controls with several hit regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlPart {
    /// `−` of a number field.
    Dec,
    /// `+` of a number field.
    Inc,
    /// Slider track (click or drag).
    Track,
    /// `↺`: back to the default.
    Reset,
    /// Option of an open dropdown.
    Option(u16),
    /// Value text field of a list item.
    Item(u16),
    /// Key text field of a key/value item.
    ItemKey(u16),
    /// Remove button of a list item.
    ItemRemove(u16),
    /// `Add` button of a list.
    Add,
    /// Filter field (and body) of the font picker.
    Filter,
    /// Color swatch (opens the sliders).
    Swatch,
    /// `none` toggle of an optional color.
    Clear,
    /// H, S or V slider of a color.
    Channel(u8),
}

pub fn part(id: u16, part: ControlPart) -> WidgetId {
    WidgetId::SettingsPart(id, part)
}

// ---------------------------------------------------------------------------
// Values

/// Rounds away binary noise (`0.1 + 0.2`) so values written to config.json
/// stay readable.
fn tidy(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// One step up (`dir > 0`) or down of an integer field, clamped.
pub fn step_int(value: i64, step: i64, dir: i8, min: i64, max: i64) -> i64 {
    value
        .saturating_add(step.saturating_mul(i64::from(dir.signum())))
        .clamp(min, max)
}

/// One step of a float field: snapped to the step grid, clamped.
pub fn step_float(value: f64, step: f64, dir: i8, min: f64, max: f64) -> f64 {
    let next = value + step * f64::from(dir.signum());
    snap(next, step, min, max)
}

/// `value` on the step grid (counted from `min`) and inside the range.
pub fn snap(value: f64, step: f64, min: f64, max: f64) -> f64 {
    if !value.is_finite() {
        return min;
    }
    let snapped = if step > 0.0 {
        min + ((value - min) / step).round() * step
    } else {
        value
    };
    tidy(snapped.clamp(min, max))
}

/// Position of `value` along a slider, 0..=1.
pub fn slider_fraction(value: f64, min: f64, max: f64) -> f32 {
    if max <= min {
        return 0.0;
    }
    ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
}

/// Value under the pointer at `x` on a slider track.
pub fn slider_value(x: f32, track: Rect, min: f64, max: f64, step: f64) -> f64 {
    let t = if track.w > 0.0 {
        ((x - track.x) / track.w).clamp(0.0, 1.0)
    } else {
        0.0
    };
    snap(min + f64::from(t) * (max - min), step, min, max)
}

/// JSON number of a numeric field.
pub fn number_value(kind: FieldKind, value: f64) -> Value {
    match kind {
        FieldKind::Int { .. } => Value::from(value.round() as i64),
        _ => Number::from_f64(tidy(value)).map_or(Value::Null, Value::Number),
    }
}

/// Number typed in a numeric field: `None` when it is not a number;
/// otherwise clamped to the range (a typed value is not snapped).
pub fn parse_number(kind: FieldKind, text: &str) -> Option<Value> {
    let text = text.trim();
    match kind {
        FieldKind::Int { min, max, .. } => {
            let v = text.parse::<i64>().ok().or_else(|| {
                // `400.0` typed in an integer field.
                text.parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite() && f.fract() == 0.0)
                    .map(|f| f as i64)
            })?;
            Some(Value::from(v.clamp(min, max)))
        }
        FieldKind::OptFloat { .. } if text.is_empty() => Some(Value::Null),
        FieldKind::Float { min, max, .. } | FieldKind::OptFloat { min, max, .. } => {
            let v = text.parse::<f64>().ok().filter(|v| v.is_finite())?;
            Some(number_value(kind, v.clamp(min, max)))
        }
        _ => None,
    }
}

/// Text shown in a numeric field for `value`: `15`, `1.2`, `0.05`.
pub fn format_number(value: &Value) -> String {
    match value {
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => i.to_string(),
            (None, Some(f)) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            (None, Some(f)) => {
                let s = format!("{:.6}", tidy(f));
                s.trim_end_matches('0').trim_end_matches('.').to_owned()
            }
            _ => n.to_string(),
        },
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Value of a text field: `OptText` turns empty (or blank) into `null`.
pub fn text_value(text: &str, optional: bool) -> Value {
    if optional && text.trim().is_empty() {
        Value::Null
    } else {
        Value::String(text.to_owned())
    }
}

// ---------------------------------------------------------------------------
// One-line text editing

/// What a key did to a [`LineEdit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOutcome {
    /// The text changed.
    Changed,
    /// Only the cursor moved.
    Moved,
    /// `Enter`: commit.
    Submit,
    /// `Esc`: cancel.
    Cancel,
    /// Not an editing key.
    Ignored,
}

/// Text being edited in a one-line field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEdit {
    pub text: String,
    /// Byte offset of the cursor, on a char boundary.
    pub cursor: usize,
    /// Everything selected: typing replaces the text.
    pub all_selected: bool,
}

impl LineEdit {
    /// Starts editing `text` with everything selected.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            cursor: text.len(),
            text,
            all_selected: true,
        }
    }

    fn take_selection(&mut self) -> bool {
        if std::mem::take(&mut self.all_selected) {
            self.text.clear();
            self.cursor = 0;
            true
        } else {
            false
        }
    }

    /// Inserts `s` at the cursor (newlines become spaces).
    pub fn insert_str(&mut self, s: &str) {
        self.take_selection();
        let clean: String = s
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    fn prev_boundary(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    pub fn backspace(&mut self) -> bool {
        if self.take_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let start = self.prev_boundary();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.take_selection() {
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let end = self.next_boundary();
        self.text.replace_range(self.cursor..end, "");
        true
    }

    /// Handles an editing key; `text` is the key's text (`KeyEvent::text`).
    pub fn handle_key(&mut self, key: &Key, text: Option<&str>, mods: Mods) -> EditOutcome {
        let shortcut = mods.ctrl() || mods.super_key();
        match key {
            Key::Named(NamedKey::Enter) => EditOutcome::Submit,
            Key::Named(NamedKey::Escape) => EditOutcome::Cancel,
            Key::Named(NamedKey::Backspace) => changed(self.backspace()),
            Key::Named(NamedKey::Delete) => changed(self.delete()),
            Key::Named(NamedKey::ArrowLeft) => {
                if std::mem::take(&mut self.all_selected) {
                    self.cursor = 0;
                } else {
                    self.cursor = self.prev_boundary();
                }
                EditOutcome::Moved
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.all_selected = false;
                self.cursor = self.next_boundary();
                EditOutcome::Moved
            }
            Key::Named(NamedKey::Home) => {
                self.all_selected = false;
                self.cursor = 0;
                EditOutcome::Moved
            }
            Key::Named(NamedKey::End) => {
                self.all_selected = false;
                self.cursor = self.text.len();
                EditOutcome::Moved
            }
            Key::Character(c) if shortcut && c.eq_ignore_ascii_case("a") => {
                self.all_selected = true;
                self.cursor = self.text.len();
                EditOutcome::Moved
            }
            _ if shortcut => EditOutcome::Ignored,
            _ => match text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                Some(t) => {
                    self.insert_str(t);
                    EditOutcome::Changed
                }
                None => EditOutcome::Ignored,
            },
        }
    }
}

fn changed(did: bool) -> EditOutcome {
    if did {
        EditOutcome::Changed
    } else {
        EditOutcome::Moved
    }
}

/// An open dropdown: its options and the highlighted one.
#[derive(Debug, Clone, PartialEq)]
pub struct DropdownState {
    /// Control that owns the dropdown.
    pub owner: u16,
    pub options: Vec<String>,
    pub highlighted: usize,
    /// Rectangle of the control it hangs from (last frame).
    pub anchor: Rect,
    /// Rectangle of the menu (last frame), for click-outside.
    pub rect: Rect,
}

impl DropdownState {
    pub fn new(owner: u16, options: Vec<String>, selected: Option<usize>, anchor: Rect) -> Self {
        Self {
            owner,
            options,
            highlighted: selected.unwrap_or(0),
            anchor,
            rect: Rect::default(),
        }
    }

    /// Moves the highlight by `delta`, clamped to the options.
    pub fn move_by(&mut self, delta: isize) {
        let n = self.options.len();
        if n == 0 {
            return;
        }
        self.highlighted = (self.highlighted as isize + delta).clamp(0, n as isize - 1) as usize;
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// Height of every single-line control slot: a text field (`metric_input_h()`).
pub fn control_height(p: &Painter) -> f32 {
    p.s(metric_input_h())
}

fn push_hit(hits: &mut Vec<HitRegion>, id: WidgetId, rect: Rect, cursor: CursorIcon) {
    hits.push(HitRegion {
        id,
        rect,
        cursor,
        tooltip: None,
        enabled: true,
    });
}

fn hovered(ui: &UiState, id: WidgetId) -> bool {
    ui.hovered == Some(id)
}

/// Where a settings row puts its parts.
#[derive(Debug, Clone, Copy)]
pub struct RowLayout {
    /// Room for the control (right column).
    pub control: Rect,
    /// Total height of the row.
    pub height: f32,
}

/// Draws the label column of a row (label, help, JSON key in
/// `ui.text_muted`) and, when the value is not the default, the `↺`
/// button. Returns where the control goes.
#[allow(clippy::too_many_arguments)]
pub fn draw_row(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    clip: Rect,
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    help: &str,
    key: &str,
    reset: Option<WidgetId>,
) -> RowLayout {
    let theme = p.theme;
    let muted = rgba(p.tokens().text_muted, 1.0);
    let gap = p.s(SPACE[5]);
    let control_w = p.s(SETTINGS_CONTROL_W).min((w * 0.45).floor());
    let reset_w = p.s(design::metric_control_h());
    let text_w = (w - control_w - reset_w - gap * 2.0).max(p.s(MIN_TEXT_W));
    let label_style = design::TypeStyle {
        weight: design::WEIGHT_MEDIUM,
        ..BODY
    };
    let label_t = p.styled(label, label_style, Some(text_w));
    p.emit(&label_t, x, y, rgba(theme.foreground, 1.0), clip);
    let mut text_h = label_t.height + p.s(SPACE[1]);
    if !help.is_empty() {
        let help_t = p.styled(help, CAPTION, Some(text_w));
        p.emit(&help_t, x, y + text_h, muted, clip);
        text_h += help_t.height + p.s(SPACE[1]);
    }
    if !key.is_empty() {
        let key_style = design::TypeStyle {
            font: UiFont::Mono,
            ..CAPTION
        };
        let key_t = p.styled(key, key_style, Some(text_w));
        p.emit(&key_t, x, y + text_h, muted, clip);
        text_h += key_t.height;
    }
    let ch = control_height(p);
    let control = Rect::new(x + w - control_w, y, control_w, ch);
    if let Some(id) = reset {
        let slot = Rect::new(
            control.x - p.s(SPACE[3]) - reset_w,
            y + (ch - reset_w) * 0.5,
            reset_w,
            reset_w,
        );
        draw_icon_button(p, ui, hits, slot, Icon::RotateCcw, id, clip);
    }
    RowLayout {
        control,
        height: text_h.max(ch),
    }
}

/// Small square icon button (`↺`, `−`, `+`, remove).
#[allow(clippy::too_many_arguments)]
pub fn draw_icon_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    icon: Icon,
    id: WidgetId,
    clip: Rect,
) {
    widgets::icon_button(p, ui, hits, rect, icon, id, clip);
    let tip = match icon {
        Icon::RotateCcw => "Reset to default",
        Icon::Minus => "Decrease",
        Icon::Plus => "Increase",
        Icon::Trash => "Remove",
        _ => return,
    };
    if let Some(hit) = hits.last_mut() {
        hit.tooltip = Some(tip.to_owned());
    }
}

/// On/off switch, right-aligned in `rect`.
pub fn draw_toggle(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    on: bool,
    id: WidgetId,
    clip: Rect,
) {
    widgets::switch(p, ui, hits, rect, on, id, clip);
}

impl LineEdit {
    /// What the field shows while this edit is in progress.
    pub fn view(&self) -> EditView<'_> {
        EditView {
            text: &self.text,
            cursor: self.cursor,
            all_selected: self.all_selected,
        }
    }
}

fn field_box(p: &mut Painter, rect: Rect, focused: bool, error: bool, clip: Rect) {
    widgets::field_box(p, rect, focused, error, clip);
}

fn field_text(
    p: &mut Painter,
    rect: Rect,
    text: &str,
    edit: Option<&LineEdit>,
    placeholder: &str,
    font: UiFont,
    clip: Rect,
) {
    widgets::field_text(
        p,
        rect,
        text,
        edit.map(LineEdit::view),
        placeholder,
        font,
        clip,
    );
}

/// One-line text field.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_field(
    p: &mut Painter,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    text: &str,
    edit: Option<&LineEdit>,
    placeholder: &str,
    error: bool,
    id: WidgetId,
    clip: Rect,
) {
    widgets::text_field(
        p,
        hits,
        rect,
        text,
        edit.map(LineEdit::view),
        placeholder,
        error,
        id,
        clip,
    );
}

/// Number field: `−` [value] `+`. The value is editable as text.
#[allow(clippy::too_many_arguments)]
pub fn draw_number(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    text: &str,
    edit: Option<&LineEdit>,
    error: bool,
    id: u16,
    clip: Rect,
) {
    let btn = rect.h;
    let w = rect.w.min(p.s(NUMBER_FIELD_W));
    let x = rect.right() - w;
    let dec = Rect::new(x, rect.y, btn, rect.h);
    let inc = Rect::new(x + w - btn, rect.y, btn, rect.h);
    let gap = p.s(SPACE[2]);
    let field = Rect::new(
        dec.right() + gap,
        rect.y,
        (w - btn * 2.0 - gap * 2.0).max(0.0),
        rect.h,
    );
    draw_icon_button(
        p,
        ui,
        hits,
        dec,
        Icon::Minus,
        part(id, ControlPart::Dec),
        clip,
    );
    field_box(p, field, edit.is_some(), error, clip);
    field_text(p, field, text, edit, "", UiFont::Mono, clip);
    push_hit(hits, WidgetId::SettingsField(id), field, CursorIcon::Text);
    draw_icon_button(
        p,
        ui,
        hits,
        inc,
        Icon::Plus,
        part(id, ControlPart::Inc),
        clip,
    );
}

/// Slider with the value printed on its right. `fraction` is 0..=1.
#[allow(clippy::too_many_arguments)]
pub fn draw_slider(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    fraction: f32,
    value_text: &str,
    id: u16,
    clip: Rect,
) -> Rect {
    let theme = p.theme;
    let tokens = *p.tokens();
    let value_w = p.s(SPACE[7] + SPACE[5]);
    let track_hit = Rect::new(
        rect.x,
        rect.y,
        (rect.w - value_w - p.s(SPACE[3])).max(0.0),
        rect.h,
    );
    let knob = p.s(SPACE[5]);
    let track = Rect::new(
        track_hit.x + knob * 0.5,
        rect.y + ((rect.h - p.s(SPACE[2])) * 0.5).floor(),
        (track_hit.w - knob).max(0.0),
        p.s(SPACE[2]),
    );
    let r = track.h * 0.5;
    p.rect(track, rgba(tokens.border, 1.0), None, r, clip);
    let filled = (track.w * fraction.clamp(0.0, 1.0)).round();
    p.rect(
        Rect::new(track.x, track.y, filled, track.h),
        rgba(tokens.accent, 1.0),
        None,
        r,
        clip,
    );
    let id_track = part(id, ControlPart::Track);
    let kx = track.x + filled - knob * 0.5;
    let ky = rect.y + ((rect.h - knob) * 0.5).floor();
    let knob_color = if hovered(ui, id_track) {
        rgba(tokens.accent, 1.0)
    } else {
        rgba(theme.foreground, 0.9)
    };
    p.rect(
        Rect::new(kx, ky, knob, knob),
        knob_color,
        Some(rgba(tokens.border, 1.0)),
        knob * 0.5,
        clip,
    );
    let value_style = design::TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let t = p.styled(value_text, value_style, None);
    p.emit(
        &t,
        rect.right() - t.width,
        rect.y + ((rect.h - t.height) * 0.5).floor(),
        rgba(theme.foreground, 0.85),
        clip,
    );
    push_hit(hits, id_track, track_hit, CursorIcon::Pointer);
    // The usable track, for `slider_value`.
    track
}

/// Closed dropdown showing `label`.
#[allow(clippy::too_many_arguments)]
pub fn draw_dropdown(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    label: &str,
    open: bool,
    id: u16,
    clip: Rect,
) {
    let theme = p.theme;
    let wid = WidgetId::SettingsField(id);
    field_box(p, rect, open, false, clip);
    if !open && let Some(tint) = widgets::Interaction::of(ui, wid).tint(p.tokens()) {
        let r = p.s(design::radius_md());
        p.rect(rect, tint, None, r, clip);
    }
    let pad = p.s(SPACE[3]);
    let chevron = Rect::new(rect.right() - rect.h, rect.y, rect.h, rect.h);
    let t = p.styled(label, BODY, Some((chevron.x - rect.x - pad).max(0.0)));
    p.emit(
        &t,
        rect.x + pad,
        rect.y + ((rect.h - t.height) * 0.5).floor(),
        rgba(theme.foreground, 1.0),
        clip,
    );
    let size = p.s(design::ICON_MD);
    let muted = rgba(p.tokens().text_muted, 1.0);
    p.icon(
        if open {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        },
        chevron,
        size,
        muted,
        clip,
    );
    push_hit(hits, wid, rect, CursorIcon::Pointer);
}

/// The open menu of a dropdown, drawn on top of the page. Long lists
/// scroll with the highlighted option kept visible.
pub fn draw_dropdown_menu(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut DropdownState,
    bounds: Rect,
) {
    let theme = p.theme;
    p.out.finish_layer();
    let row_h = p.s(metric_row_compact_h());
    let pad = p.s(SPACE[2]);
    let max_rows = 10usize;
    let rows = state.options.len().min(max_rows).max(1);
    let h = row_h * rows as f32 + pad * 2.0;
    let below = state.anchor.bottom() + pad;
    let y = if below + h <= bounds.bottom() {
        below
    } else {
        (state.anchor.y - pad - h).max(bounds.y)
    };
    let menu = Rect::new(state.anchor.x, y, state.anchor.w, h);
    state.rect = menu;
    let style = p.design.elevation(design::Elevation::Floating);
    let r = p.s(design::radius_lg());
    p.surface(menu, &style, r, bounds);
    let first = state
        .highlighted
        .saturating_sub(max_rows - 1)
        .min(state.options.len().saturating_sub(rows));
    let inner = Rect::new(menu.x, menu.y + pad, menu.w, row_h * rows as f32);
    for (row, i) in (first..state.options.len()).take(rows).enumerate() {
        let rect = Rect::new(
            menu.x + pad,
            inner.y + row as f32 * row_h,
            menu.w - pad * 2.0,
            row_h,
        );
        let id = part(state.owner, ControlPart::Option(i as u16));
        widgets::list_row(p, ui, hits, rect, i == state.highlighted, Some(id), menu);
        let text_pad = p.s(SPACE[3]);
        let t = p.styled(&state.options[i], BODY, Some(rect.w - text_pad * 2.0));
        p.emit_centered_y(
            &t,
            rect.x + text_pad,
            rect.y,
            rect.h,
            rgba(theme.foreground, 1.0),
            menu,
        );
    }
    p.out.finish_layer();
}

/// Look of a [`draw_button`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Normal,
    Primary,
    /// Destructive actions, and the second step of a confirmation.
    Danger,
}

impl ButtonStyle {
    fn kind(self) -> ButtonKind {
        match self {
            ButtonStyle::Normal => ButtonKind::Secondary,
            ButtonStyle::Primary => ButtonKind::Primary,
            ButtonStyle::Danger => ButtonKind::Danger,
        }
    }
}

/// Text button (with an optional icon), sized to its label and centered in
/// a control slot whose top is `y`. Returns its rectangle.
#[allow(clippy::too_many_arguments)]
pub fn draw_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    x: f32,
    y: f32,
    label: &str,
    icon: Option<Icon>,
    style: ButtonStyle,
    id: WidgetId,
    clip: Rect,
) -> Rect {
    let slack = ((control_height(p) - p.s(design::metric_control_h())) * 0.5).floor();
    widgets::button(
        p,
        ui,
        hits,
        x,
        y + slack,
        label,
        icon,
        style.kind(),
        id,
        clip,
    )
}

/// Editable list of texts: one field per item with a remove button, and an
/// `Add` button. Returns the height used. `editing` is the item being
/// edited and its edit.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_list(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    items: &[String],
    editing: Option<(u16, &LineEdit)>,
    placeholder: &str,
    id: u16,
    clip: Rect,
) -> f32 {
    let h = control_height(p);
    let gap = p.s(SPACE[3]);
    let mut y = rect.y;
    for (i, item) in items.iter().enumerate() {
        let i = i as u16;
        let field = Rect::new(rect.x, y, (rect.w - h - gap).max(0.0), h);
        let edit = editing.filter(|(e, _)| *e == i).map(|(_, e)| e);
        draw_text_field(
            p,
            hits,
            field,
            item,
            edit,
            placeholder,
            false,
            part(id, ControlPart::Item(i)),
            clip,
        );
        draw_icon_button(
            p,
            ui,
            hits,
            Rect::new(field.right() + gap, y, h, h),
            Icon::Trash,
            part(id, ControlPart::ItemRemove(i)),
            clip,
        );
        y += h + gap;
    }
    draw_button(
        p,
        ui,
        hits,
        rect.x,
        y,
        "Add",
        Some(Icon::Plus),
        ButtonStyle::Normal,
        part(id, ControlPart::Add),
        clip,
    );
    y + h - rect.y
}

/// Editable key/value list (`env`): key field, value field (empty =
/// `null`), remove button; then `Add`. `editing` is `(item, is_key, edit)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_kv_list(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    items: &[(String, String)],
    editing: Option<(u16, bool, &LineEdit)>,
    id: u16,
    clip: Rect,
) -> f32 {
    let h = control_height(p);
    let gap = p.s(SPACE[3]);
    let field_w = ((rect.w - h - gap * 2.0) * 0.5).floor().max(0.0);
    let mut y = rect.y;
    for (i, (k, v)) in items.iter().enumerate() {
        let i = i as u16;
        let key_rect = Rect::new(rect.x, y, field_w, h);
        let value_rect = Rect::new(key_rect.right() + gap, y, field_w, h);
        let key_edit = editing
            .filter(|(e, is_key, _)| *e == i && *is_key)
            .map(|(_, _, e)| e);
        let value_edit = editing
            .filter(|(e, is_key, _)| *e == i && !*is_key)
            .map(|(_, _, e)| e);
        draw_text_field(
            p,
            hits,
            key_rect,
            k,
            key_edit,
            "NAME",
            false,
            part(id, ControlPart::ItemKey(i)),
            clip,
        );
        draw_text_field(
            p,
            hits,
            value_rect,
            v,
            value_edit,
            "value (empty = unset)",
            false,
            part(id, ControlPart::Item(i)),
            clip,
        );
        draw_icon_button(
            p,
            ui,
            hits,
            Rect::new(value_rect.right() + gap, y, h, h),
            Icon::Trash,
            part(id, ControlPart::ItemRemove(i)),
            clip,
        );
        y += h + gap;
    }
    draw_button(
        p,
        ui,
        hits,
        rect.x,
        y,
        "Add",
        Some(Icon::Plus),
        ButtonStyle::Normal,
        part(id, ControlPart::Add),
        clip,
    );
    y + h - rect.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const INT: FieldKind = FieldKind::Int {
        min: 100,
        max: 900,
        step: 100,
    };
    const FLOAT: FieldKind = FieldKind::Float {
        min: 1.0,
        max: 2.0,
        step: 0.05,
        slider: true,
    };

    #[test]
    fn int_steps_are_clamped() {
        assert_eq!(step_int(400, 100, 1, 100, 900), 500);
        assert_eq!(step_int(400, 100, -1, 100, 900), 300);
        assert_eq!(step_int(900, 100, 1, 100, 900), 900);
        assert_eq!(step_int(100, 100, -1, 100, 900), 100);
        assert_eq!(step_int(i64::MAX, 1, 1, 0, i64::MAX), i64::MAX);
    }

    #[test]
    fn float_steps_snap_to_the_grid_without_noise() {
        assert_eq!(step_float(1.2, 0.05, 1, 1.0, 2.0), 1.25);
        assert_eq!(step_float(1.2, 0.05, -1, 1.0, 2.0), 1.15);
        // Off-grid values snap.
        assert_eq!(step_float(1.23, 0.05, 1, 1.0, 2.0), 1.3);
        assert_eq!(step_float(2.0, 0.05, 1, 1.0, 2.0), 2.0);
        assert_eq!(step_float(1.0, 0.05, -1, 1.0, 2.0), 1.0);
        assert_eq!(step_float(15.0, 0.5, 1, 6.0, 72.0), 15.5);
        assert_eq!(snap(f64::NAN, 0.5, 6.0, 72.0), 6.0);
    }

    #[test]
    fn slider_maps_position_to_snapped_value() {
        let track = Rect::new(100.0, 0.0, 200.0, 4.0);
        assert_eq!(slider_value(100.0, track, 1.0, 2.0, 0.05), 1.0);
        assert_eq!(slider_value(300.0, track, 1.0, 2.0, 0.05), 2.0);
        assert_eq!(slider_value(200.0, track, 1.0, 2.0, 0.05), 1.5);
        assert_eq!(slider_value(-50.0, track, 1.0, 2.0, 0.05), 1.0);
        assert_eq!(slider_value(999.0, track, 1.0, 2.0, 0.05), 2.0);
        assert_eq!(slider_value(201.0, track, 160.0, 480.0, 10.0), 320.0);
        assert_eq!(slider_fraction(1.5, 1.0, 2.0), 0.5);
        assert_eq!(slider_fraction(5.0, 1.0, 2.0), 1.0);
        assert_eq!(slider_fraction(1.0, 1.0, 1.0), 0.0);
    }

    #[test]
    fn typed_numbers_are_validated_and_clamped() {
        assert_eq!(parse_number(INT, " 500 "), Some(json!(500)));
        assert_eq!(parse_number(INT, "5000"), Some(json!(900)));
        assert_eq!(parse_number(INT, "700.0"), Some(json!(700)));
        assert_eq!(parse_number(INT, "7.5"), None);
        assert_eq!(parse_number(INT, "abc"), None);
        assert_eq!(parse_number(FLOAT, "1.3"), Some(json!(1.3)));
        assert_eq!(parse_number(FLOAT, "0"), Some(json!(1.0)));
        assert_eq!(parse_number(FLOAT, "NaN"), None);
        assert_eq!(parse_number(FieldKind::Bool, "1"), None);
    }

    #[test]
    fn numbers_are_written_and_shown_cleanly() {
        assert_eq!(number_value(INT, 499.6), json!(500));
        assert_eq!(number_value(FLOAT, 0.1 + 0.2), json!(0.3));
        assert_eq!(format_number(&json!(15.0)), "15");
        assert_eq!(format_number(&json!(1.2)), "1.2");
        assert_eq!(format_number(&json!(0.05)), "0.05");
        assert_eq!(format_number(&json!(400)), "400");
        assert_eq!(format_number(&Value::Null), "");
    }

    #[test]
    fn opt_text_empty_is_null() {
        assert_eq!(text_value("", true), Value::Null);
        assert_eq!(text_value("   ", true), Value::Null);
        assert_eq!(text_value("Iosevka", true), json!("Iosevka"));
        // A plain text field keeps empty and blank values.
        assert_eq!(text_value("", false), json!(""));
        assert_eq!(text_value(" ", false), json!(" "));
    }

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn line_edit_replaces_selection_then_edits() {
        let none = Mods::default();
        let mut e = LineEdit::new("15");
        assert!(e.all_selected);
        assert_eq!(
            e.handle_key(&ch("1"), Some("1"), none),
            EditOutcome::Changed
        );
        assert_eq!(e.text, "1");
        e.handle_key(&ch("8"), Some("8"), none);
        assert_eq!(e.text, "18");
        e.handle_key(&Key::Named(NamedKey::ArrowLeft), None, none);
        e.handle_key(&ch("."), Some("."), none);
        assert_eq!(e.text, "1.8");
        e.handle_key(&Key::Named(NamedKey::Backspace), None, none);
        assert_eq!(e.text, "18");
        e.handle_key(&Key::Named(NamedKey::Home), None, none);
        e.handle_key(&Key::Named(NamedKey::Delete), None, none);
        assert_eq!(e.text, "8");
        assert_eq!(
            e.handle_key(&Key::Named(NamedKey::Enter), None, none),
            EditOutcome::Submit
        );
        assert_eq!(
            e.handle_key(&Key::Named(NamedKey::Escape), None, none),
            EditOutcome::Cancel
        );
    }

    #[test]
    fn line_edit_handles_multibyte_and_paste() {
        let none = Mods::default();
        let mut e = LineEdit::new("");
        e.insert_str("añ€");
        e.handle_key(&Key::Named(NamedKey::Backspace), None, none);
        assert_eq!(e.text, "añ");
        e.handle_key(&Key::Named(NamedKey::ArrowLeft), None, none);
        e.handle_key(&Key::Named(NamedKey::Backspace), None, none);
        assert_eq!(e.text, "ñ");
        e.insert_str("x\ny");
        assert_eq!(e.text, "x yñ");
        // Control characters typed as text are ignored.
        assert_eq!(
            e.handle_key(&ch("\u{7f}"), Some("\u{7f}"), none),
            EditOutcome::Ignored
        );
    }

    #[test]
    fn dropdown_highlight_is_clamped() {
        let mut d = DropdownState::new(
            3,
            vec!["a".into(), "b".into(), "c".into()],
            Some(1),
            Rect::default(),
        );
        d.move_by(5);
        assert_eq!(d.highlighted, 2);
        d.move_by(-9);
        assert_eq!(d.highlighted, 0);
    }
}
