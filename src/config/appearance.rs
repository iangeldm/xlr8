//! `appearance` of `config.json` (SPEC 27): the look on top of the active
//! theme. Overrides are applied once, when the theme is resolved.

#[cfg(test)]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::theme::{Rgb, Theme, Variant};
use super::{Reader, join};
use crate::ui::design::{Shape, UI_FONT_SIZE};

pub const CORNER_RADIUS_RANGE: (f32, f32) = (0.0, 2.0);
pub const UI_FONT_SIZE_RANGE: (f32, f32) = (11.0, 18.0);
pub const OPACITY_RANGE: (f32, f32) = (0.3, 1.0);

impl AppearanceConfig {
    /// The measures of the interface this configuration asks for.
    pub fn shape(&self) -> Shape {
        Shape {
            compact: self.density == Density::Compact,
            radius: self.corner_radius,
            font_size: self.ui_font_size.unwrap_or(UI_FONT_SIZE),
        }
    }
}

/// Look of the interface on top of the active theme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct AppearanceConfig {
    /// Color overrides applied to every dark theme.
    pub dark: ColorOverrides,
    /// Color overrides applied to every light theme.
    pub light: ColorOverrides,
    /// "normal" or "compact" row and bar heights.
    pub density: Density,
    /// Multiplier of the corner radii; 0 gives square corners.
    #[cfg_attr(test, schemars(range(min = 0.0, max = 2.0)))]
    pub corner_radius: f32,
    /// Base size of the interface text in logical pixels; `null` is 13. The
    /// terminal and editor fonts are not affected.
    #[cfg_attr(test, schemars(range(min = 11.0, max = 18.0)))]
    pub ui_font_size: Option<f32>,
    /// Opacity of the window's background; the text stays opaque. Below 1 it
    /// needs a GPU driver that composites the window.
    #[cfg_attr(test, schemars(range(min = 0.3, max = 1.0)))]
    pub opacity: f32,
    /// What a translucent window shows behind it: "none" the desktop as it
    /// is, "blur" blurred, "mica" tinted with the wallpaper (Windows 11;
    /// "blur" elsewhere).
    pub backdrop: Backdrop,
}

/// Effect behind a translucent window (`appearance.backdrop`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    #[default]
    None,
    Blur,
    Mica,
}

/// Height of the rows and bars of the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Density {
    #[default]
    Normal,
    Compact,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            dark: ColorOverrides::default(),
            light: ColorOverrides::default(),
            density: Density::Normal,
            corner_radius: 1.0,
            ui_font_size: None,
            opacity: 1.0,
            backdrop: Backdrop::None,
        }
    }
}

/// Keys of [`ColorOverrides`], in the order of the Customize page.
pub const COLOR_KEYS: [&str; 14] = [
    "stage",
    "surface",
    "fill",
    "border",
    "switch_off",
    "text",
    "text_muted",
    "accent",
    "on_accent",
    "focus",
    "selection",
    "success",
    "warning",
    "error",
];

/// Colors that replace the theme's; every one is optional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct ColorOverrides {
    /// Background of the terminal, the editor and the viewers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<Rgb>,
    /// Bars, panels, the mosaic's background, dialogs and popups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<Rgb>,
    /// Hover, chips and selected rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    /// Borders, dividers and the pressed state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Rgb>,
    /// Track of a switch in the off state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switch_off: Option<Rgb>,
    /// Main text of the interface and the terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<Rgb>,
    /// Secondary text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_muted: Option<Rgb>,
    /// Accent (active items, primary buttons).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<Rgb>,
    /// Text on the accent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<Rgb>,
    /// Focus ring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<Rgb>,
    /// Selection background.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<Rgb>,
    /// Success state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success: Option<Rgb>,
    /// Warnings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<Rgb>,
    /// Errors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Rgb>,
}

impl ColorOverrides {
    /// The override named `key` (one of [`COLOR_KEYS`]).
    pub fn slot(&mut self, key: &str) -> Option<&mut Option<Rgb>> {
        Some(match key {
            "stage" => &mut self.stage,
            "surface" => &mut self.surface,
            "fill" => &mut self.fill,
            "border" => &mut self.border,
            "switch_off" => &mut self.switch_off,
            "text" => &mut self.text,
            "text_muted" => &mut self.text_muted,
            "accent" => &mut self.accent,
            "on_accent" => &mut self.on_accent,
            "focus" => &mut self.focus,
            "selection" => &mut self.selection,
            "success" => &mut self.success,
            "warning" => &mut self.warning,
            "error" => &mut self.error,
            _ => return None,
        })
    }

    /// Replaces the colors of `theme` that are set here.
    fn apply(&self, theme: &mut Theme) {
        let set = |to: &mut Rgb, from: Option<Rgb>| {
            if let Some(c) = from {
                *to = c;
            }
        };
        set(&mut theme.background, self.stage);
        set(&mut theme.foreground, self.text);
        if self.text.is_some() {
            // The chosen text color is for the terminals too.
            theme.terminal_foreground = None;
        }
        set(&mut theme.selection_background, self.selection);
        let ui = &mut theme.ui;
        set(&mut ui.surface, self.surface);
        set(&mut ui.surface_elevated, self.surface);
        set(&mut ui.border, self.border);
        set(&mut ui.text_muted, self.text_muted);
        set(&mut ui.accent, self.accent);
        set(&mut ui.success, self.success);
        set(&mut ui.warning, self.warning);
        set(&mut ui.error, self.error);
        ui.surface_overlay = self.surface.or(ui.surface_overlay);
        ui.chrome = self.surface.or(ui.chrome);
        ui.fill = self.fill.or(ui.fill);
        ui.accent_soft = self.fill.or(ui.accent_soft);
        ui.chip_background = self.fill.or(ui.chip_background);
        ui.switch_off = self.switch_off.or(ui.switch_off);
        ui.chip_text = self.text_muted.or(ui.chip_text);
        ui.on_accent = self.on_accent.or(ui.on_accent);
        ui.focus = self.focus.or(ui.focus);
    }
}

impl AppearanceConfig {
    /// Applies the overrides of the variant of `theme`.
    pub fn apply(&self, theme: &mut Theme) {
        match theme.variant {
            Variant::Dark => self.dark.apply(theme),
            Variant::Light => self.light.apply(theme),
        }
    }
}

/// The `appearance` object; a wrong color warns and is ignored.
pub(super) fn parse(r: &mut Reader<'_>, obj: &Map<String, Value>) -> AppearanceConfig {
    r.unknown_keys(
        obj,
        "appearance",
        &[
            "dark",
            "light",
            "density",
            "corner_radius",
            "ui_font_size",
            "opacity",
            "backdrop",
        ],
    );
    let variant = |r: &mut Reader<'_>, key: &str| {
        let mut out = ColorOverrides::default();
        let Some(map) = r.section(obj, key, "appearance") else {
            return out;
        };
        let prefix = join("appearance", key);
        r.unknown_keys(map, &prefix, &COLOR_KEYS);
        for name in COLOR_KEYS {
            let color = match map.get(name) {
                None | Some(Value::Null) => continue,
                Some(value) => value.as_str().and_then(Rgb::parse),
            };
            match (color, out.slot(name)) {
                (Some(c), Some(slot)) => *slot = Some(c),
                _ => r.warn(
                    join(&prefix, name),
                    "expected \"#rrggbb\"; keeping the theme's color".to_owned(),
                ),
            }
        }
        out
    };
    let dark = variant(r, "dark");
    let light = variant(r, "light");
    let d = AppearanceConfig::default();
    let density = r.choice(
        obj,
        "density",
        "appearance",
        d.density,
        &[("normal", Density::Normal), ("compact", Density::Compact)],
    );
    let corner_radius = r.float(
        obj,
        "corner_radius",
        "appearance",
        d.corner_radius,
        CORNER_RADIUS_RANGE,
    );
    let ui_font_size = match obj.get("ui_font_size") {
        None | Some(Value::Null) => None,
        Some(_) => Some(r.float(
            obj,
            "ui_font_size",
            "appearance",
            UI_FONT_SIZE,
            UI_FONT_SIZE_RANGE,
        )),
    };
    AppearanceConfig {
        dark,
        light,
        density,
        corner_radius,
        ui_font_size,
        opacity: r.float(obj, "opacity", "appearance", d.opacity, OPACITY_RANGE),
        backdrop: r.choice(
            obj,
            "backdrop",
            "appearance",
            d.backdrop,
            &[
                ("none", Backdrop::None),
                ("blur", Backdrop::Blur),
                ("mica", Backdrop::Mica),
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::theme::resolve_ui;
    use super::*;

    #[test]
    fn an_override_applies_to_its_variant_and_survives_a_theme_change() {
        let mut appearance = AppearanceConfig::default();
        appearance.dark.surface = Some(Rgb(0x14, 0x14, 0x14));
        appearance.dark.accent = Some(Rgb(1, 2, 3));
        for name in ["xlr8 Dark", "Gruvbox Dark"] {
            let mut theme = super::super::theme::resolve(name, None, &mut Vec::new());
            appearance.apply(&mut theme);
            let ui = resolve_ui(&theme);
            for surface in [
                ui.surface,
                ui.surface_elevated,
                ui.surface_overlay,
                ui.chrome,
            ] {
                assert_eq!(surface, Rgb(0x14, 0x14, 0x14), "{name}");
            }
            assert_eq!(ui.accent, Rgb(1, 2, 3), "{name}");
        }
        let mut light = Theme::base(Variant::Light);
        appearance.apply(&mut light);
        assert_eq!(light, Theme::base(Variant::Light));
    }

    #[test]
    fn every_key_has_a_slot() {
        let mut overrides = ColorOverrides::default();
        for key in COLOR_KEYS {
            assert!(overrides.slot(key).is_some(), "{key}");
        }
    }
}
