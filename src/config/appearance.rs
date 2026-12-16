//! `appearance` of `config.json` (SPEC 27): the look on top of the active
//! theme. Overrides are applied once, when the theme is resolved.

#[cfg(test)]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::theme::{Rgb, Theme, Variant};
use super::{Reader, join};

/// Look of the interface on top of the active theme.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct AppearanceConfig {
    /// Color overrides applied to every dark theme.
    pub dark: ColorOverrides,
    /// Color overrides applied to every light theme.
    pub light: ColorOverrides,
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
    r.unknown_keys(obj, "appearance", &["dark", "light"]);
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
    AppearanceConfig {
        dark: variant(r, "dark"),
        light: variant(r, "light"),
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
