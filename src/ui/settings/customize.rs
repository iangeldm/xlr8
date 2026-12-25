//! Settings › Customize (SPEC 27): color overrides per theme variant, shape
//! and density, panel sides, status bar and mosaic. Every change patches
//! `config.json` and applies on reload, like the other pages.

use serde_json::Value;

use crate::config::StatusItem;
use crate::config::appearance::COLOR_KEYS;
use crate::config::patch::{ConfigPatch, parse_path};
use crate::config::theme::{Rgb, Theme, Variant, resolve_ui};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::color_picker::{self, channel_at, hsv_to_rgb, parse_hex, rgb_to_hsv, to_hex};
use super::controls::{self, ButtonStyle, ControlPart, FORM_BASE, LineEdit, part};
use super::fields::{SettingsPage, fields_of};
use super::interact::value_at;
use super::pages::render_field;
use super::{Outcome, Painter, SettingsAction, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

/// Color `i` of [`COLOR_KEYS`] is control `COLOR_BASE + i`.
const COLOR_BASE: u16 = FORM_BASE + 0x200;
/// Status bar item `i` of [`StatusItem::ALL`] is control `ITEM_BASE + i`.
const ITEM_BASE: u16 = FORM_BASE + 0x220;

pub fn owns(id: u16) -> bool {
    color_of(id).is_some() || item_of(id).is_some()
}

fn color_of(id: u16) -> Option<usize> {
    id.checked_sub(COLOR_BASE)
        .map(usize::from)
        .filter(|&i| i < COLOR_KEYS.len())
}

fn item_of(id: u16) -> Option<StatusItem> {
    id.checked_sub(ITEM_BASE)
        .and_then(|i| StatusItem::ALL.get(usize::from(i)).copied())
}

/// What the page keeps between frames.
#[derive(Debug, Clone, Default)]
pub struct Customize {
    /// Editing the colors of light themes (else dark).
    pub light: bool,
    /// Color whose sliders are open.
    open: Option<usize>,
    hsv: [f32; 3],
    tracks: [Rect; 3],
    drag: Option<u8>,
    /// Color each row showed last frame.
    shown: Vec<Rgb>,
}

impl Customize {
    fn variant(&self) -> &'static str {
        if self.light { "light" } else { "dark" }
    }
}

const COLOR_ROWS: [(&str, &str); 14] = [
    ("Stage", "Background of the terminal, editor and viewers."),
    (
        "Surface",
        "Bars, panels, the mosaic's background and popups.",
    ),
    ("Fill", "Hover, chips and selected rows."),
    ("Border", "Borders, dividers and the pressed state."),
    ("Switch off", "Track of a switch in the off state."),
    ("Text", "Main text of the interface and the terminal."),
    ("Muted text", "Descriptions and secondary icons."),
    ("Accent", "Active items and primary buttons."),
    ("Text on accent", "Text of primary buttons."),
    ("Focus", "Focus ring."),
    ("Selection", "Selection background."),
    ("Success", "Success state."),
    ("Warning", "Warnings."),
    ("Error", "Errors."),
];

fn color_path(state: &SettingsState, i: usize) -> String {
    format!("appearance.{}.{}", state.customize.variant(), COLOR_KEYS[i])
}

fn override_of(state: &SettingsState, i: usize) -> Option<Rgb> {
    value_at(&state.values, &color_path(state, i))
        .as_str()
        .and_then(Rgb::parse)
}

/// The color of token `key` in `theme`.
fn theme_color(theme: &Theme, key: &str) -> Rgb {
    let ui = resolve_ui(theme);
    match key {
        "stage" => theme.background,
        "surface" => ui.surface,
        "fill" => ui.fill,
        "border" => ui.border,
        "switch_off" => ui.switch_off,
        "text" => theme.foreground,
        "text_muted" => ui.text_muted,
        "accent" => ui.accent,
        "on_accent" => ui.on_accent,
        "focus" => ui.focus,
        "selection" => theme.selection_background,
        "success" => ui.success,
        "warning" => ui.warning,
        _ => ui.error,
    }
}

fn set_color(state: &mut SettingsState, i: usize, c: Option<Rgb>, out: &mut Outcome) {
    if override_of(state, i) == c {
        return;
    }
    let path = parse_path(&color_path(state, i));
    let patch = match c {
        Some(c) => ConfigPatch::Set {
            path,
            value: Value::from(c.to_string()),
        },
        None => ConfigPatch::Remove { path },
    };
    state.emit_patch(patch, out);
}

/// Click on a control of the page.
pub fn press(
    state: &mut SettingsState,
    id: u16,
    part_: Option<ControlPart>,
    x: f32,
    out: &mut Outcome,
) {
    out.redraw = true;
    if let Some(item) = item_of(id) {
        toggle_item(state, item, out);
        return;
    }
    let Some(i) = color_of(id) else {
        return;
    };
    match part_ {
        None => {
            let wid = WidgetId::SettingsField(id);
            if state.edit.as_ref().is_none_or(|(e, _)| *e != wid) {
                let text = override_of(state, i).map(to_hex).unwrap_or_default();
                state.edit = Some((wid, LineEdit::new(text)));
                state.edit_error = false;
            }
        }
        Some(ControlPart::Reset) => {
            state.edit = None;
            set_color(state, i, None, out);
        }
        Some(ControlPart::Swatch) => {
            if state.customize.open == Some(i) {
                state.customize.open = None;
            } else {
                let current = override_of(state, i)
                    .or_else(|| state.customize.shown.get(i).copied())
                    .unwrap_or(Rgb(0, 0, 0));
                state.customize.open = Some(i);
                state.customize.hsv = rgb_to_hsv(current);
            }
        }
        Some(ControlPart::Channel(ch)) => {
            state.customize.drag = Some(ch);
            drag_channel(state, i, ch, x, out);
        }
        _ => {}
    }
}

/// Shows or hides `item`, keeping the fixed order of the list.
fn toggle_item(state: &mut SettingsState, item: StatusItem, out: &mut Outcome) {
    let shown = shown_items(state);
    let next: Vec<Value> = StatusItem::ALL
        .into_iter()
        .filter(|&i| shown.contains(&i) != (i == item))
        .map(|i| Value::from(i.name()))
        .collect();
    let patch = ConfigPatch::for_value(parse_path("layout.status_bar.items"), Value::from(next));
    state.emit_patch(patch, out);
}

fn shown_items(state: &SettingsState) -> Vec<StatusItem> {
    let value = value_at(&state.values, "layout.status_bar.items");
    StatusItem::ALL
        .into_iter()
        .filter(|item| {
            value
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(item.name())))
        })
        .collect()
}

/// The page buttons.
pub fn button(state: &mut SettingsState, button: SettingsButton, out: &mut Outcome) {
    out.redraw = true;
    match button {
        SettingsButton::CustomizeVariant(light) => {
            state.customize.light = light;
            state.customize.open = None;
            state.edit = None;
        }
        SettingsButton::CustomizeResetColors => {
            state.edit = None;
            let path = parse_path(&format!("appearance.{}", state.customize.variant()));
            state.emit_patch(ConfigPatch::Remove { path }, out);
        }
        SettingsButton::ResetPanelPositions => out.actions.push(SettingsAction::ResetPanels),
        _ => {}
    }
}

fn drag_channel(state: &mut SettingsState, i: usize, ch: u8, x: f32, out: &mut Outcome) {
    let ch = usize::from(ch.min(2));
    let page = &mut state.customize;
    page.hsv[ch] = channel_at(x, page.tracks[ch], ch);
    let c = hsv_to_rgb(page.hsv);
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
    let (ch, i) = (state.customize.drag?, state.customize.open?);
    let mut out = Outcome::default();
    drag_channel(state, i, ch, x, &mut out);
    Some(out)
}

/// Button release: the drag ends.
pub fn release(state: &mut SettingsState) -> bool {
    state.customize.drag.take().is_some()
}

/// Live hex typing: a valid color applies at once.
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
            if state.customize.open == Some(i) {
                state.customize.hsv = rgb_to_hsv(c);
            }
            set_color(state, i, Some(c), out);
        }
        None => state.edit_error = true,
    }
}

/// Commits a hex edit: empty removes the override; an invalid color keeps
/// the edit open in error and returns `false`.
pub fn commit(state: &mut SettingsState, id: u16, edit: LineEdit, out: &mut Outcome) -> bool {
    let Some(i) = color_of(id) else {
        return true;
    };
    out.redraw = true;
    let text = edit.text.trim();
    if text.is_empty() {
        set_color(state, i, None, out);
        return true;
    }
    match parse_hex(text) {
        Some(c) => {
            set_color(state, i, Some(c), out);
            true
        }
        None => {
            state.edit = Some((WidgetId::SettingsField(id), edit));
            state.edit_error = true;
            false
        }
    }
}

/// Draws the page. Returns the height used.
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
    let gap = p.s(SPACE[5]);
    let mut y = y0;
    y += heading(p, "Colors", Icon::Pencil, x, y, w, clip);
    y += colors(p, ui, hits, state, x, y, w, clip);
    for (title, icon, paths) in [
        (
            "Shape & density",
            Icon::Settings,
            &[
                "appearance.density",
                "appearance.corner_radius",
                "appearance.ui_font_size",
            ][..],
        ),
        (
            "Transparency",
            Icon::Eye,
            &["appearance.opacity", "appearance.backdrop"],
        ),
        (
            "Panels",
            Icon::PanelLeft,
            &[
                "layout.panels.sessions",
                "layout.panels.files",
                "layout.panels.changes",
            ],
        ),
        ("Status bar", Icon::Terminal, &["layout.status_bar.visible"]),
        (
            "Mosaic",
            Icon::Folder,
            &[
                "layout.mosaic.gap",
                "layout.mosaic.pane_headers",
                "layout.mosaic.focus_border",
                "layout.maximize_on_switch",
            ],
        ),
    ] {
        y += p.s(SPACE[4]);
        y += heading(p, title, icon, x, y, w, clip);
        for (i, field) in fields_of(SettingsPage::Customize, state.extensions) {
            if paths.contains(&field.path) {
                y += render_field(p, ui, hits, state, i as u16, field, x, y, w, clip) + gap;
            }
        }
        if title == "Panels" {
            let r = controls::draw_button(
                p,
                ui,
                hits,
                x,
                y,
                "Reset positions",
                None,
                ButtonStyle::Normal,
                WidgetId::SettingsButton(SettingsButton::ResetPanelPositions),
                clip,
            );
            y += r.h + gap;
        }
        if title == "Status bar" {
            y += items(p, ui, hits, state, x, y, w, clip);
        }
    }
    y - y0
}

fn heading(p: &mut Painter, title: &str, icon: Icon, x: f32, y: f32, w: f32, clip: Rect) -> f32 {
    let t = *p.tokens();
    let shaped = p.styled(title, TITLE, Some(w));
    let icon_px = p.s(ICON_MD);
    p.icon(
        icon,
        Rect::new(x, y, icon_px, shaped.height),
        icon_px,
        rgba(t.text_muted, 1.0),
        clip,
    );
    p.emit(&shaped, x + icon_px + p.s(SPACE[2]), y, p.fg(1.0), clip);
    shaped.height + p.s(SPACE[4])
}

/// The variant selector, one row per color and «Reset all».
#[allow(clippy::too_many_arguments)]
fn colors(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let mut y = y0;
    let mut bx = x;
    let mut row_h = 0.0;
    for (label, light) in [("Dark", false), ("Light", true)] {
        let style = if state.customize.light == light {
            ButtonStyle::Primary
        } else {
            ButtonStyle::Normal
        };
        let r = controls::draw_button(
            p,
            ui,
            hits,
            bx,
            y,
            label,
            None,
            style,
            WidgetId::SettingsButton(SettingsButton::CustomizeVariant(light)),
            clip,
        );
        bx = r.right() + p.s(SPACE[3]);
        row_h = r.h;
    }
    controls::draw_button(
        p,
        ui,
        hits,
        bx + p.s(SPACE[4]),
        y,
        "Reset all",
        None,
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::CustomizeResetColors),
        clip,
    );
    y += row_h + p.s(SPACE[5]);

    // Unset colors show the theme's: the active one when it is of the
    // edited variant, else the xlr8 base of that variant.
    let variant = if state.customize.light {
        Variant::Light
    } else {
        Variant::Dark
    };
    let base;
    let theme: &Theme = if p.theme.variant == variant {
        p.theme
    } else {
        base = Theme::base(variant);
        &base
    };
    state.customize.shown = COLOR_KEYS
        .iter()
        .map(|key| theme_color(theme, key))
        .collect();
    let sw = controls::control_height(p);
    for (i, (label, help)) in COLOR_ROWS.into_iter().enumerate() {
        let id = COLOR_BASE + i as u16;
        let set = override_of(state, i);
        let shown = set.unwrap_or(state.customize.shown[i]);
        let row = controls::draw_row(
            p,
            ui,
            hits,
            clip,
            x,
            y,
            w,
            label,
            help,
            &color_path(state, i),
            set.is_some().then_some(part(id, ControlPart::Reset)),
        );
        let swatch = Rect::new(row.control.x, row.control.y, sw, sw);
        let edge = if state.customize.open == Some(i) {
            p.theme.ui.accent
        } else {
            p.theme.ui.border
        };
        let radius = p.s(radius_md());
        p.rect(
            swatch,
            rgba(shown, 1.0),
            Some(rgba(edge, 1.0)),
            radius,
            clip,
        );
        hits.push(HitRegion {
            id: part(id, ControlPart::Swatch),
            rect: swatch,
            cursor: winit::window::CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        let field = Rect::new(
            swatch.right() + p.s(SPACE[3]),
            row.control.y,
            p.s(HEX_FIELD_W),
            sw,
        );
        let wid = WidgetId::SettingsField(id);
        let edit = state
            .edit
            .as_ref()
            .filter(|(e, _)| *e == wid)
            .map(|(_, e)| e);
        let error = edit.is_some() && state.edit_error;
        controls::draw_text_field(
            p,
            hits,
            field,
            &set.map(to_hex).unwrap_or_default(),
            edit,
            "theme",
            error,
            wid,
            clip,
        );
        y += row.height + p.s(SPACE[4]);
        if state.customize.open == Some(i) {
            let (tracks, h) = color_picker::draw_sliders(
                p,
                ui,
                hits,
                state.customize.hsv,
                id,
                row.control.x,
                y,
                row.control.w,
                clip,
            );
            state.customize.tracks = tracks;
            y += h + p.s(SPACE[4]);
        }
    }
    y - y0
}

/// One switch per status bar item.
#[allow(clippy::too_many_arguments)]
fn items(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let shown = shown_items(state);
    let mut y = y0;
    for (i, item) in StatusItem::ALL.into_iter().enumerate() {
        let (label, help) = match item {
            StatusItem::Profile => ("Profile", "The shell's logo and name."),
            StatusItem::Cwd => ("Folder", "The current folder and «Open with»."),
            StatusItem::Branch => ("Git branch", "Branch, ahead/behind and changed lines."),
            StatusItem::Activity => ("Activity", "A running source control operation."),
        };
        let row = controls::draw_row(
            p,
            ui,
            hits,
            clip,
            x,
            y,
            w,
            label,
            help,
            "layout.status_bar.items",
            None,
        );
        controls::draw_toggle(
            p,
            ui,
            hits,
            row.control,
            shown.contains(&item),
            WidgetId::SettingsField(ITEM_BASE + i as u16),
            clip,
        );
        y += row.height + p.s(SPACE[4]);
    }
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn state() -> SettingsState {
        let values = serde_json::to_value(Config::default()).unwrap();
        SettingsState::new(SettingsPage::Customize, std::time::Instant::now(), values)
    }

    #[test]
    fn a_color_patches_its_variant_and_reset_removes_it() {
        let mut s = state();
        let mut out = Outcome::default();
        button(&mut s, SettingsButton::CustomizeVariant(true), &mut out);
        set_color(&mut s, 1, Some(Rgb(0x14, 0x14, 0x14)), &mut out);
        assert_eq!(
            value_at(&s.values, "appearance.light.surface").as_str(),
            Some("#141414")
        );
        assert_eq!(override_of(&s, 1), Some(Rgb(0x14, 0x14, 0x14)));
        set_color(&mut s, 1, None, &mut out);
        assert_eq!(override_of(&s, 1), None);
        assert!(matches!(
            out.actions.last(),
            Some(SettingsAction::Patch(ConfigPatch::Remove { .. }))
        ));
    }

    #[test]
    fn status_items_keep_their_fixed_order() {
        let mut s = state();
        let mut out = Outcome::default();
        toggle_item(&mut s, StatusItem::Profile, &mut out);
        toggle_item(&mut s, StatusItem::Profile, &mut out);
        toggle_item(&mut s, StatusItem::Cwd, &mut out);
        assert_eq!(
            shown_items(&s),
            [
                StatusItem::Profile,
                StatusItem::Branch,
                StatusItem::Activity
            ]
        );
    }

    #[test]
    fn ids_do_not_collide_with_other_pages() {
        use crate::ui::settings::{keybindings, profiles, theme_editor, transfer};
        for id in (0..u16::MAX).filter(|&id| owns(id)) {
            assert!(
                !theme_editor::owns(id)
                    && !transfer::owns(id)
                    && !keybindings::owns(id)
                    && !profiles::owns(id),
                "{id:#x}"
            );
        }
    }
}
