//! Themes: `themes/<file>.json` and the bundled themes (SPEC 04).
//!
//! A theme is identified by its `name` (case-insensitive), not by its file
//! name. User themes win over bundled ones with the same name. Fields missing
//! from a theme come from the base theme of its `variant` (xlr8 Dark or xlr8
//! Light), so a theme written for an older version keeps working when tokens
//! are added.

#[cfg(test)]
use std::borrow::Cow;
use std::fmt;
use std::path::{Path, PathBuf};

#[cfg(test)]
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use super::contrast::contrast_ratio;
use super::{ConfigError, ConfigWarning, DEFAULT_THEME, Reader, join, kind, migrate};

/// Current theme format version.
pub const THEME_VERSION: u32 = 1;

/// Migrations of theme files (see `config::migrate`). Empty in v1.
const THEME_MIGRATIONS: &[fn(Value) -> Value] = &[];

/// Bundled themes: (name, JSON). Parsed on demand only. Third-party licenses
/// are in `assets/themes/LICENSES.md`.
pub const BUNDLED: &[(&str, &str)] = &[
    (
        "xlr8 Dark",
        include_str!("../../assets/themes/xlr8-dark.json"),
    ),
    (
        "xlr8 Light",
        include_str!("../../assets/themes/xlr8-light.json"),
    ),
    (
        "xlr8 Mono",
        include_str!("../../assets/themes/xlr8-mono.json"),
    ),
    (
        "xlr8 Mono Light",
        include_str!("../../assets/themes/xlr8-mono-light.json"),
    ),
    (
        "Catppuccin Mocha",
        include_str!("../../assets/themes/catppuccin-mocha.json"),
    ),
    (
        "Catppuccin Latte",
        include_str!("../../assets/themes/catppuccin-latte.json"),
    ),
    ("Dracula", include_str!("../../assets/themes/dracula.json")),
    ("Nord", include_str!("../../assets/themes/nord.json")),
    (
        "Gruvbox Dark",
        include_str!("../../assets/themes/gruvbox-dark.json"),
    ),
    (
        "Tokyo Night",
        include_str!("../../assets/themes/tokyo-night.json"),
    ),
];

const THEME_KEYS: &[&str] = &[
    "$schema",
    "version",
    "name",
    "author",
    "variant",
    "ansi",
    "foreground",
    "terminal_foreground",
    "background",
    "cursor",
    "cursor_text",
    "selection_background",
    "selection_foreground",
    "search_match",
    "search_match_text",
    "search_current",
    "search_current_text",
    "ui",
];

/// sRGB color, `"#rrggbb"` in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parses `"#rrggbb"` (hex digits in either case).
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self(channel(0)?, channel(2)?, channel(4)?))
    }

    pub fn to_array(self) -> [u8; 3] {
        [self.0, self.1, self.2]
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

#[cfg(test)]
impl JsonSchema for Rgb {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "sRGB color \"#rrggbb\".",
            "type": "string",
            "pattern": "^#[0-9a-fA-F]{6}$"
        })
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Rgb::parse(&s).ok_or_else(|| D::Error::custom(format!("expected \"#rrggbb\", found {s:?}")))
    }
}

/// Light or dark theme: missing colors come from xlr8 Dark or xlr8 Light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Variant {
    Dark,
    Light,
}

/// xlr8 theme. Only `name` is required: every missing color comes from the
/// base theme of its `variant`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields, title = "xlr8 theme"))]
pub struct Theme {
    /// Format version of this file.
    #[cfg_attr(test, schemars(range(min = 1)))]
    pub version: u32,
    /// Theme name, used in `"theme"` of config.json (case-insensitive). A
    /// user theme with the name of a bundled one replaces it.
    #[cfg_attr(test, schemars(length(min = 1)))]
    pub name: String,
    /// Author of the theme.
    pub author: String,
    /// Base theme for the missing colors.
    pub variant: Variant,
    /// The 16 ANSI colors.
    pub ansi: AnsiColors,
    /// Text color of the interface, and of the bold default text in the
    /// terminals.
    pub foreground: Rgb,
    /// Default text color of the programs in the terminals; `foreground` when
    /// missing or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_foreground: Option<Rgb>,
    /// Default background color.
    pub background: Rgb,
    /// Cursor color.
    pub cursor: Rgb,
    /// Text under a block cursor.
    pub cursor_text: Rgb,
    /// Selection background.
    pub selection_background: Rgb,
    /// Selected text color; `null` keeps the text color.
    pub selection_foreground: Option<Rgb>,
    /// Background of the search matches.
    pub search_match: Rgb,
    /// Text of the search matches.
    pub search_match_text: Rgb,
    /// Background of the selected search match.
    pub search_current: Rgb,
    /// Text of the selected search match.
    pub search_current_text: Rgb,
    /// Interface colors.
    pub ui: UiTokens,
}

/// The 16 ANSI colors, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct AnsiColors {
    pub black: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub blue: Rgb,
    pub magenta: Rgb,
    pub cyan: Rgb,
    pub white: Rgb,
    pub bright_black: Rgb,
    pub bright_red: Rgb,
    pub bright_green: Rgb,
    pub bright_yellow: Rgb,
    pub bright_blue: Rgb,
    pub bright_magenta: Rgb,
    pub bright_cyan: Rgb,
    pub bright_white: Rgb,
}

/// JSON names of the ANSI colors, in palette order (0..=15).
pub const ANSI_NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

impl AnsiColors {
    /// Palette order: index 0..=15.
    pub fn to_array(self) -> [Rgb; 16] {
        [
            self.black,
            self.red,
            self.green,
            self.yellow,
            self.blue,
            self.magenta,
            self.cyan,
            self.white,
            self.bright_black,
            self.bright_red,
            self.bright_green,
            self.bright_yellow,
            self.bright_blue,
            self.bright_magenta,
            self.bright_cyan,
            self.bright_white,
        ]
    }

    fn from_array(c: [Rgb; 16]) -> Self {
        Self {
            black: c[0],
            red: c[1],
            green: c[2],
            yellow: c[3],
            blue: c[4],
            magenta: c[5],
            cyan: c[6],
            white: c[7],
            bright_black: c[8],
            bright_red: c[9],
            bright_green: c[10],
            bright_yellow: c[11],
            bright_blue: c[12],
            bright_magenta: c[13],
            bright_cyan: c[14],
            bright_white: c[15],
        }
    }
}

/// Interface colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct UiTokens {
    /// Panel background.
    pub surface: Rgb,
    /// Raised surfaces: overlay row (search, notices), menus.
    pub surface_elevated: Rgb,
    /// Borders and separators.
    pub border: Rgb,
    /// Accent (focus, active items).
    pub accent: Rgb,
    /// Secondary text; the scrollbar uses it at 50 % alpha.
    pub text_muted: Rgb,
    /// Success state.
    pub success: Rgb,
    /// Errors (also the error text of the overlay row).
    pub error: Rgb,
    /// Warnings.
    pub warning: Rgb,
    /// Added lines (git).
    pub git_added: Rgb,
    /// Deleted lines (git).
    pub git_deleted: Rgb,
    /// Level 3 surface (palette, dialogs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_overlay: Option<Rgb>,
    /// Veil behind dialogs (used at 50 % alpha).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrim: Option<Rgb>,
    /// Shadow color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Rgb>,
    /// Focus ring and border of selected items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Rgb>,
    /// Background of selected items (rows, blocks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_soft: Option<Rgb>,
    /// Text on `accent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<Rgb>,
    /// Fill of the chips (cwd, branch, last status) of the input editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip_background: Option<Rgb>,
    /// Text of the chips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip_text: Option<Rgb>,
    /// Text of the git branch chip and of the branch under each session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip_branch: Option<Rgb>,
    /// Window chrome: the top bar (title bar), the sidebar and the status bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chrome: Option<Rgb>,
    /// Hover, chips, selected rows and grouped controls (SPEC 27).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    /// Track of a switch in the off state (SPEC 27).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_off: Option<Rgb>,
    /// Background of added lines in the diff view (SPEC 13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_added_bg: Option<Rgb>,
    /// Background of deleted lines in the diff view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_deleted_bg: Option<Rgb>,
    /// Background of the changed words inside an added line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_added_word: Option<Rgb>,
    /// Background of the changed words inside a deleted line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_deleted_word: Option<Rgb>,
    /// Syntax highlighting colors of the code viewer; each one is optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub syntax: Option<SyntaxTokens>,
}

/// Syntax highlighting colors (SPEC 13, extended in SPEC 18). A missing color
/// comes from the theme's ANSI palette or another syntax token (see
/// [`resolve_ui`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct SyntaxTokens {
    /// Comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Rgb>,
    /// Strings and character literals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string: Option<Rgb>,
    /// Numbers and language constants (`true`, `null`…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<Rgb>,
    /// Keywords and storage modifiers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<Rgb>,
    /// Function names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<Rgb>,
    /// Type and class names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<Rgb>,
    /// Parameters and attribute names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<Rgb>,
    /// HTML, XML and JSX tag names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<Rgb>,
    /// Object properties and key names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<Rgb>,
    /// Language operators (`+`, `==`, `=>`…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<Rgb>,
    /// Punctuation and delimiters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punctuation: Option<Rgb>,
    /// Markup headings (drawn bold).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<Rgb>,
}

impl SyntaxTokens {
    /// Whether no color is set (the theme then writes no `syntax` object).
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// JSON keys of [`SyntaxTokens`], in field order.
pub const SYNTAX_KEYS: [&str; 12] = [
    "comment",
    "string",
    "number",
    "keyword",
    "function",
    "type",
    "parameter",
    "tag",
    "property",
    "operator",
    "punctuation",
    "heading",
];

/// Syntax colors with every token resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedSyntax {
    pub comment: Rgb,
    pub string: Rgb,
    pub number: Rgb,
    pub keyword: Rgb,
    pub function: Rgb,
    pub r#type: Rgb,
    pub parameter: Rgb,
    pub tag: Rgb,
    pub property: Rgb,
    pub operator: Rgb,
    pub punctuation: Rgb,
    pub heading: Rgb,
}

/// Interface colors with the optional tokens resolved (see [`resolve_ui`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedUiTokens {
    pub surface: Rgb,
    pub surface_elevated: Rgb,
    pub border: Rgb,
    pub accent: Rgb,
    pub text_muted: Rgb,
    pub success: Rgb,
    pub error: Rgb,
    pub warning: Rgb,
    pub git_added: Rgb,
    pub git_deleted: Rgb,
    pub surface_overlay: Rgb,
    pub scrim: Rgb,
    pub shadow: Rgb,
    pub focus: Rgb,
    pub accent_soft: Rgb,
    pub on_accent: Rgb,
    pub chip_background: Rgb,
    pub chip_text: Rgb,
    pub chip_branch: Rgb,
    pub chrome: Rgb,
    pub fill: Rgb,
    pub switch_off: Rgb,
    pub diff_added_bg: Rgb,
    pub diff_deleted_bg: Rgb,
    pub diff_added_word: Rgb,
    pub diff_deleted_word: Rgb,
    pub syntax: ResolvedSyntax,
}

/// Linear mix of `a` and `b` in sRGB: `t = 0` is `a`, `t = 1` is `b`.
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// The interface colors of `theme`, deriving each optional token it leaves
/// out (SPEC 12):
///
/// | Token | Derivation |
/// | ----- | ---------- |
/// | `surface_overlay` | `mix(surface_elevated, foreground, 0.04)` |
/// | `scrim` | `background` (dark) or `#000000` (light) |
/// | `shadow` | `#000000` |
/// | `focus` | `accent` |
/// | `accent_soft` | `mix(surface, accent, 0.18)` |
/// | `on_accent` | `#ffffff` or `#000000`, whichever contrasts more with `accent` |
/// | `chip_background` | `surface_elevated` |
/// | `chip_text` | `mix(text_muted, foreground, 0.5)` |
/// | `chip_branch` | `chip_text` |
/// | `chrome` | `surface` |
/// | `fill` | `mix(surface, foreground, 0.08)` |
/// | `switch_off` | `mix(surface, foreground, 0.42)` |
///
/// and the SPEC 13 diff and syntax tokens:
///
/// | Token | Derivation |
/// | ----- | ---------- |
/// | `diff_added_bg` | `mix(background, git_added, 0.15)` |
/// | `diff_deleted_bg` | `mix(background, git_deleted, 0.15)` |
/// | `diff_added_word` | `mix(background, git_added, 0.35)` |
/// | `diff_deleted_word` | `mix(background, git_deleted, 0.35)` |
/// | `syntax.comment` | `text_muted` |
/// | `syntax.string` | ANSI green (2) |
/// | `syntax.number` | ANSI yellow (3) |
/// | `syntax.keyword` | ANSI magenta (5) |
/// | `syntax.function` | ANSI blue (4) |
/// | `syntax.type` | ANSI cyan (6) |
/// | `syntax.parameter` | ANSI bright red (9) |
/// | `syntax.tag` | `syntax.string` |
/// | `syntax.property` | `syntax.parameter` |
/// | `syntax.operator` | `syntax.punctuation` |
/// | `syntax.punctuation` | `foreground` at 80 % (`mix(background, foreground, 0.8)`) |
/// | `syntax.heading` | ANSI blue (4) |
pub fn resolve_ui(theme: &Theme) -> ResolvedUiTokens {
    let u = &theme.ui;
    const BLACK: Rgb = Rgb(0, 0, 0);
    const WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
    let on_accent = || {
        if contrast_ratio(WHITE, u.accent) >= contrast_ratio(BLACK, u.accent) {
            WHITE
        } else {
            BLACK
        }
    };
    let chip_text = u
        .chip_text
        .unwrap_or_else(|| mix(u.text_muted, theme.foreground, 0.5));
    ResolvedUiTokens {
        surface: u.surface,
        surface_elevated: u.surface_elevated,
        border: u.border,
        accent: u.accent,
        text_muted: u.text_muted,
        success: u.success,
        error: u.error,
        warning: u.warning,
        git_added: u.git_added,
        git_deleted: u.git_deleted,
        surface_overlay: u
            .surface_overlay
            .unwrap_or_else(|| mix(u.surface_elevated, theme.foreground, 0.04)),
        scrim: u.scrim.unwrap_or(match theme.variant {
            Variant::Dark => theme.background,
            Variant::Light => BLACK,
        }),
        shadow: u.shadow.unwrap_or(BLACK),
        focus: u.focus.unwrap_or(u.accent),
        accent_soft: u
            .accent_soft
            .unwrap_or_else(|| mix(u.surface, u.accent, 0.18)),
        on_accent: u.on_accent.unwrap_or_else(on_accent),
        chip_background: u.chip_background.unwrap_or(u.surface_elevated),
        chip_text,
        chip_branch: u.chip_branch.unwrap_or(chip_text),
        chrome: u.chrome.unwrap_or(u.surface),
        fill: u
            .fill
            .unwrap_or_else(|| mix(u.surface, theme.foreground, 0.08)),
        switch_off: u
            .switch_off
            .unwrap_or_else(|| mix(u.surface, theme.foreground, 0.42)),
        diff_added_bg: u
            .diff_added_bg
            .unwrap_or_else(|| mix(theme.background, u.git_added, 0.15)),
        diff_deleted_bg: u
            .diff_deleted_bg
            .unwrap_or_else(|| mix(theme.background, u.git_deleted, 0.15)),
        diff_added_word: u
            .diff_added_word
            .unwrap_or_else(|| mix(theme.background, u.git_added, 0.35)),
        diff_deleted_word: u
            .diff_deleted_word
            .unwrap_or_else(|| mix(theme.background, u.git_deleted, 0.35)),
        syntax: resolve_syntax(theme),
    }
}

/// The syntax colors of `theme` (see the table of [`resolve_ui`]).
fn resolve_syntax(theme: &Theme) -> ResolvedSyntax {
    let s = theme.ui.syntax.unwrap_or_default();
    let a = &theme.ansi;
    let string = s.string.unwrap_or(a.green);
    let parameter = s.parameter.unwrap_or(a.bright_red);
    let punctuation = s
        .punctuation
        .unwrap_or_else(|| mix(theme.background, theme.foreground, 0.8));
    ResolvedSyntax {
        comment: s.comment.unwrap_or(theme.ui.text_muted),
        string,
        number: s.number.unwrap_or(a.yellow),
        keyword: s.keyword.unwrap_or(a.magenta),
        function: s.function.unwrap_or(a.blue),
        r#type: s.r#type.unwrap_or(a.cyan),
        parameter,
        tag: s.tag.unwrap_or(string),
        property: s.property.unwrap_or(parameter),
        operator: s.operator.unwrap_or(punctuation),
        punctuation,
        heading: s.heading.unwrap_or(a.blue),
    }
}

/// Optional `ui` color tokens (SPEC 12 and the SPEC 13 diff tokens): derived
/// by [`resolve_ui`] when missing. The `syntax` object is [`SYNTAX_KEYS`].
pub const UI_OPTIONAL_KEYS: [&str; 16] = [
    "surface_overlay",
    "scrim",
    "shadow",
    "focus",
    "accent_soft",
    "on_accent",
    "chip_background",
    "chip_text",
    "chip_branch",
    "chrome",
    "fill",
    "switch_off",
    "diff_added_bg",
    "diff_deleted_bg",
    "diff_added_word",
    "diff_deleted_word",
];

const UI_KEYS: [&str; 27] = [
    "surface",
    "surface_elevated",
    "border",
    "accent",
    "text_muted",
    "success",
    "error",
    "warning",
    "git_added",
    "git_deleted",
    "surface_overlay",
    "scrim",
    "shadow",
    "focus",
    "accent_soft",
    "on_accent",
    "chip_background",
    "chip_text",
    "chip_branch",
    "chrome",
    "fill",
    "switch_off",
    "diff_added_bg",
    "diff_deleted_bg",
    "diff_added_word",
    "diff_deleted_word",
    "syntax",
];

impl Theme {
    /// The base theme of `variant`: every field a theme leaves out comes from
    /// here.
    pub fn base(variant: Variant) -> Theme {
        let (name, fallback) = match variant {
            Variant::Dark => ("xlr8 Dark", Rgb(0xc9, 0xd1, 0xd9)),
            Variant::Light => ("xlr8 Light", Rgb(0x1f, 0x23, 0x28)),
        };
        let json = bundled_json(name).unwrap_or("{}");
        // Bases are complete documents, read strictly (a test guarantees it).
        let strict = serde_json::from_str::<Value>(json).and_then(|mut v| {
            if let Some(obj) = v.as_object_mut() {
                obj.remove("$schema");
            }
            serde_json::from_value::<Theme>(v)
        });
        strict.unwrap_or_else(|err| {
            log::error!("theme: bundled base theme {name:?} is invalid: {err}");
            Theme::emergency(name, variant, fallback)
        })
    }

    /// Two-color theme used only if a bundled base fails to parse.
    fn emergency(name: &str, variant: Variant, fg: Rgb) -> Theme {
        let bg = match variant {
            Variant::Dark => Rgb(0, 0, 0),
            Variant::Light => Rgb(0xff, 0xff, 0xff),
        };
        Theme {
            version: THEME_VERSION,
            name: name.to_owned(),
            author: String::new(),
            variant,
            ansi: AnsiColors::from_array([fg; 16]),
            foreground: fg,
            terminal_foreground: None,
            background: bg,
            cursor: fg,
            cursor_text: bg,
            selection_background: fg,
            selection_foreground: Some(bg),
            search_match: fg,
            search_match_text: bg,
            search_current: fg,
            search_current_text: bg,
            ui: UiTokens {
                surface: bg,
                surface_elevated: bg,
                border: fg,
                accent: fg,
                text_muted: fg,
                success: fg,
                error: fg,
                warning: fg,
                git_added: fg,
                git_deleted: fg,
                surface_overlay: None,
                scrim: None,
                shadow: None,
                focus: None,
                accent_soft: None,
                on_accent: None,
                chip_background: None,
                chip_text: None,
                chip_branch: None,
                chrome: None,
                fill: None,
                switch_off: None,
                diff_added_bg: None,
                diff_deleted_bg: None,
                diff_added_word: None,
                diff_deleted_word: None,
                syntax: None,
            },
        }
    }
}

fn bundled_json(name: &str) -> Option<&'static str> {
    BUNDLED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, json)| *json)
}

/// Tolerant parse of a theme; missing fields come from the base theme of its
/// `variant`. A missing `name` leaves it empty (with a warning): such a theme
/// can never be selected.
pub fn parse_theme(
    text: &str,
    warnings: &mut Vec<ConfigWarning>,
) -> Result<Theme, serde_json::Error> {
    let value: Value = serde_json::from_str(text)?;
    Ok(theme_from_value(value, warnings))
}

fn theme_from_value(value: Value, warnings: &mut Vec<ConfigWarning>) -> Theme {
    let value = migrate(value, THEME_VERSION, THEME_MIGRATIONS, warnings);
    let Some(root) = value.as_object() else {
        warnings.push(ConfigWarning::new(
            "",
            format!(
                "expected an object, found {}; using {DEFAULT_THEME}",
                kind(&value)
            ),
        ));
        return Theme::base(Variant::Dark);
    };
    let mut r = Reader { warnings };
    r.unknown_keys(root, "", THEME_KEYS);
    let variant = r.choice(
        root,
        "variant",
        "",
        Variant::Dark,
        &[("dark", Variant::Dark), ("light", Variant::Light)],
    );
    let base = Theme::base(variant);

    let name = match root.get("name") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        other => {
            let found = other.map_or("nothing", kind);
            r.warn(
                "name".to_owned(),
                format!("expected a non-empty string, found {found}; the theme cannot be selected"),
            );
            String::new()
        }
    };

    let ansi = match r.section(root, "ansi", "") {
        Some(obj) => {
            r.unknown_keys(obj, "ansi", &ANSI_NAMES);
            let base = base.ansi.to_array();
            let mut colors = base;
            for (i, key) in ANSI_NAMES.iter().enumerate() {
                colors[i] = color(&mut r, obj, key, "ansi", base[i]);
            }
            AnsiColors::from_array(colors)
        }
        None => base.ansi,
    };

    let ui = match r.section(root, "ui", "") {
        Some(obj) => {
            r.unknown_keys(obj, "ui", &UI_KEYS);
            let b = base.ui;
            let mut c = |key, default| color(&mut r, obj, key, "ui", default);
            UiTokens {
                surface: c("surface", b.surface),
                surface_elevated: c("surface_elevated", b.surface_elevated),
                border: c("border", b.border),
                accent: c("accent", b.accent),
                text_muted: c("text_muted", b.text_muted),
                success: c("success", b.success),
                error: c("error", b.error),
                warning: c("warning", b.warning),
                git_added: c("git_added", b.git_added),
                git_deleted: c("git_deleted", b.git_deleted),
                surface_overlay: opt_color(&mut r, obj, "surface_overlay", "ui"),
                scrim: opt_color(&mut r, obj, "scrim", "ui"),
                shadow: opt_color(&mut r, obj, "shadow", "ui"),
                focus: opt_color(&mut r, obj, "focus", "ui"),
                accent_soft: opt_color(&mut r, obj, "accent_soft", "ui"),
                on_accent: opt_color(&mut r, obj, "on_accent", "ui"),
                chip_background: opt_color(&mut r, obj, "chip_background", "ui"),
                chip_text: opt_color(&mut r, obj, "chip_text", "ui"),
                chip_branch: opt_color(&mut r, obj, "chip_branch", "ui"),
                chrome: opt_color(&mut r, obj, "chrome", "ui"),
                fill: opt_color(&mut r, obj, "fill", "ui"),
                switch_off: opt_color(&mut r, obj, "switch_off", "ui"),
                diff_added_bg: opt_color(&mut r, obj, "diff_added_bg", "ui"),
                diff_deleted_bg: opt_color(&mut r, obj, "diff_deleted_bg", "ui"),
                diff_added_word: opt_color(&mut r, obj, "diff_added_word", "ui"),
                diff_deleted_word: opt_color(&mut r, obj, "diff_deleted_word", "ui"),
                syntax: syntax_tokens(&mut r, obj),
            }
        }
        None => base.ui,
    };

    let selection_foreground = match root.get("selection_foreground") {
        None => base.selection_foreground,
        Some(Value::Null) => None,
        Some(_) => Some(color(
            &mut r,
            root,
            "selection_foreground",
            "",
            base.selection_foreground.unwrap_or(base.foreground),
        )),
    };

    Theme {
        version: THEME_VERSION,
        name,
        author: r.string(root, "author", "", String::new()),
        variant,
        ansi,
        foreground: color(&mut r, root, "foreground", "", base.foreground),
        // A theme with its own text color does not take the base's.
        terminal_foreground: opt_color(&mut r, root, "terminal_foreground", "").or_else(|| {
            let inherits =
                !root.contains_key("foreground") && !root.contains_key("terminal_foreground");
            base.terminal_foreground.filter(|_| inherits)
        }),
        background: color(&mut r, root, "background", "", base.background),
        cursor: color(&mut r, root, "cursor", "", base.cursor),
        cursor_text: color(&mut r, root, "cursor_text", "", base.cursor_text),
        selection_background: color(
            &mut r,
            root,
            "selection_background",
            "",
            base.selection_background,
        ),
        selection_foreground,
        search_match: color(&mut r, root, "search_match", "", base.search_match),
        search_match_text: color(
            &mut r,
            root,
            "search_match_text",
            "",
            base.search_match_text,
        ),
        search_current: color(&mut r, root, "search_current", "", base.search_current),
        search_current_text: color(
            &mut r,
            root,
            "search_current_text",
            "",
            base.search_current_text,
        ),
        ui,
    }
}

/// `ui.syntax`: each color optional; `None` when the object is missing,
/// `null`, of another type (warned) or sets no color.
fn syntax_tokens(r: &mut Reader<'_>, ui: &Map<String, Value>) -> Option<SyntaxTokens> {
    let obj = match ui.get("syntax") {
        None | Some(Value::Null) => return None,
        Some(Value::Object(obj)) => obj,
        Some(other) => {
            r.warn(
                "ui.syntax".to_owned(),
                format!(
                    "expected an object or null, found {}; deriving every syntax color",
                    kind(other)
                ),
            );
            return None;
        }
    };
    let p = "ui.syntax";
    r.unknown_keys(obj, p, &SYNTAX_KEYS);
    let tokens = SyntaxTokens {
        comment: opt_color(r, obj, "comment", p),
        string: opt_color(r, obj, "string", p),
        number: opt_color(r, obj, "number", p),
        keyword: opt_color(r, obj, "keyword", p),
        function: opt_color(r, obj, "function", p),
        r#type: opt_color(r, obj, "type", p),
        parameter: opt_color(r, obj, "parameter", p),
        tag: opt_color(r, obj, "tag", p),
        property: opt_color(r, obj, "property", p),
        operator: opt_color(r, obj, "operator", p),
        punctuation: opt_color(r, obj, "punctuation", p),
        heading: opt_color(r, obj, "heading", p),
    };
    (!tokens.is_empty()).then_some(tokens)
}

/// An optional `"#rrggbb"` field: `None` when missing or `null` (derived by
/// [`resolve_ui`]) and when malformed (warned). Never taken from the base
/// theme, so a theme's own colors drive the derivation.
pub(super) fn opt_color(
    r: &mut Reader<'_>,
    obj: &Map<String, Value>,
    key: &str,
    prefix: &str,
) -> Option<Rgb> {
    match obj.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => {
            let parsed = v.as_str().and_then(Rgb::parse);
            if parsed.is_none() {
                r.warn(
                    join(prefix, key),
                    format!("expected a color \"#rrggbb\" or null, found {v}; deriving it"),
                );
            }
            parsed
        }
    }
}

/// A `"#rrggbb"` field; the base color when missing or malformed (warned).
fn color(
    r: &mut Reader<'_>,
    obj: &Map<String, Value>,
    key: &str,
    prefix: &str,
    default: Rgb,
) -> Rgb {
    let Some(v) = obj.get(key) else {
        return default;
    };
    if let Some(c) = v.as_str().and_then(Rgb::parse) {
        return c;
    }
    r.warn(
        join(prefix, key),
        format!("expected a color \"#rrggbb\", found {v}; using {default}"),
    );
    default
}

/// Lists all available theme names (bundled + user `themes/*.json`),
/// deduplicated case-insensitively while preserving bundled order first.
pub fn list_available(themes_dir: Option<&Path>) -> Vec<String> {
    let mut names: Vec<String> = BUNDLED.iter().map(|(name, _)| (*name).to_owned()).collect();
    let Some(dir) = themes_dir else {
        return names;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return names;
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if let Some(name) = value
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !names.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            names.push(name.to_owned());
        }
    }
    names
}

/// `name`, or `name (2)`, `name (3)`…: the first one `taken` does not
/// hold (case-insensitive).
pub fn unique_name(name: &str, taken: &[String]) -> String {
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if free(name) {
        return name.to_owned();
    }
    (2..)
        .map(|i| format!("{name} ({i})"))
        .find(|n| free(n))
        .unwrap_or_else(|| name.to_owned())
}

/// File for a theme called `name` in `dir`: `<slug>.json`, or
/// `<slug>-2.json`… when another theme's file already uses the slug.
/// `keep` is the theme's own current file (a rename may reuse it).
pub fn theme_file(dir: &Path, name: &str, existing: &[PathBuf], keep: Option<&Path>) -> PathBuf {
    let slug = super::transfer::slug(name);
    let taken = |p: &Path| existing.iter().any(|e| e == p) && keep != Some(p);
    let first = dir.join(format!("{slug}.json"));
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|i| dir.join(format!("{slug}-{i}.json")))
        .find(|p| !taken(p))
        .unwrap_or(first)
}

/// `*.json` files of `dir`, sorted; empty when it does not exist.
pub fn theme_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    files
}

/// Every theme for the settings gallery: bundled ones (in memory), then the
/// valid user themes of `dir` with their file. A user theme with a bundled
/// theme's name replaces it. Invalid files become warnings. Reads disk:
/// call it off the UI thread.
pub fn load_gallery(dir: &Path) -> (Vec<(Theme, Option<PathBuf>)>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut themes: Vec<(Theme, Option<PathBuf>)> = BUNDLED
        .iter()
        .filter_map(|(_, json)| parse_theme(json, &mut Vec::new()).ok())
        .map(|t| (t, None))
        .collect();
    for path in theme_files(dir) {
        let label = format!(
            "themes/{}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                warnings.push(format!("{label}: {err}"));
                continue;
            }
        };
        let theme = match parse_theme(&text, &mut Vec::new()) {
            Ok(theme) if !theme.name.trim().is_empty() => theme,
            Ok(_) => {
                warnings.push(format!("{label}: no \"name\"; skipped"));
                continue;
            }
            Err(err) => {
                warnings.push(format!("{label}: {err}"));
                continue;
            }
        };
        match themes
            .iter()
            .position(|(t, _)| t.name.eq_ignore_ascii_case(&theme.name))
        {
            // A bundled theme is replaced; a second user file with the same
            // name loses (the first file wins, as in `resolve`).
            Some(i) if themes[i].1.is_none() => themes[i] = (theme, Some(path)),
            Some(_) => warnings.push(format!(
                "{label}: duplicate theme {:?}; skipped",
                theme.name
            )),
            None => themes.push((theme, Some(path))),
        }
    }
    (themes, warnings)
}

/// The theme called `name` (case-insensitive): first in `themes_dir` (user
/// themes win over bundled ones), then in [`BUNDLED`]. Unknown names fall back
/// to xlr8 Dark with a warning.
pub fn resolve(name: &str, themes_dir: Option<&Path>, warnings: &mut Vec<ConfigWarning>) -> Theme {
    if let Some(theme) = themes_dir.and_then(|dir| find_user_theme(dir, name, warnings)) {
        if bundled_json(name).is_some() {
            log::info!(
                "theme: user theme {:?} overrides the bundled one",
                theme.name
            );
        }
        return theme;
    }
    if let Some(json) = bundled_json(name) {
        let mut local = Vec::new();
        match parse_theme(json, &mut local) {
            Ok(theme) => {
                for w in &local {
                    log::error!("theme: bundled theme {name:?}: {w}");
                }
                return theme;
            }
            Err(err) => log::error!("theme: bundled theme {name:?} is invalid: {err}"),
        }
    }
    warnings.push(ConfigWarning::new(
        "theme",
        format!("theme {name:?} not found; using {DEFAULT_THEME}"),
    ));
    Theme::base(Variant::Dark)
}

/// Scans `dir/*.json` for a theme whose `name` matches. Files are visited in
/// name order; only the match is parsed field by field. A missing directory is
/// not an error.
fn find_user_theme(dir: &Path, name: &str, warnings: &mut Vec<ConfigWarning>) -> Option<Theme> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            log::warn!("theme: cannot read {}: {err}", dir.display());
            return None;
        }
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();

    let mut found: Option<(String, Theme)> = None;
    for path in files {
        let file = format!(
            "themes/{}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                log::warn!("{}", ConfigError::Io(path.clone(), err));
                continue;
            }
        };
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(err) => {
                let err = ConfigError::syntax(path.clone(), &err);
                warnings.push(ConfigWarning::new(file, format!("{err}; ignored")));
                continue;
            }
        };
        let matches = value
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.eq_ignore_ascii_case(name));
        if !matches {
            continue;
        }
        if let Some((first, _)) = &found {
            warnings.push(ConfigWarning::new(
                file,
                format!("another theme named {name:?} is already in {first}; ignored"),
            ));
            continue;
        }
        let mut local = Vec::new();
        let theme = theme_from_value(value, &mut local);
        warnings.extend(
            local
                .into_iter()
                .map(|w| ConfigWarning::new(join_file(&file, &w.path), w.message)),
        );
        found = Some((file, theme));
    }
    found.map(|(_, theme)| theme)
}

/// `themes/x.json: ansi.red`, or just the file for root-level warnings.
fn join_file(file: &str, path: &str) -> String {
    if path.is_empty() {
        file.to_owned()
    } else {
        format!("{file}: {path}")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    fn parse_clean(text: &str) -> Theme {
        let mut warnings = Vec::new();
        let theme = parse_theme(text, &mut warnings).expect("valid JSON");
        assert!(warnings.is_empty(), "{warnings:?}");
        theme
    }

    #[test]
    fn mix_is_linear_in_srgb() {
        let (a, b) = (Rgb(0, 100, 200), Rgb(100, 200, 0));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), Rgb(50, 150, 100));
        assert_eq!(mix(a, b, 2.0), b);
    }

    #[test]
    fn missing_optional_ui_tokens_are_derived_without_warnings() {
        for (variant, scrim_is_background) in [("dark", true), ("light", false)] {
            let theme = parse_clean(&format!(
                r##"{{ "name": "T", "variant": "{variant}", "foreground": "#ffffff", "background": "#101010",
                    "ui": {{ "surface": "#000000", "surface_elevated": "#202020", "accent": "#3080ff" }} }}"##
            ));
            assert_eq!(theme.ui.surface_overlay, None);
            assert_eq!(theme.ui.on_accent, None);
            let r = resolve_ui(&theme);
            let fg = Rgb(0xff, 0xff, 0xff);
            assert_eq!(r.surface_overlay, mix(Rgb(0x20, 0x20, 0x20), fg, 0.04));
            assert_eq!(r.surface_overlay, Rgb(0x29, 0x29, 0x29));
            let scrim = if scrim_is_background {
                Rgb(0x10, 0x10, 0x10)
            } else {
                Rgb(0, 0, 0)
            };
            assert_eq!(r.scrim, scrim, "{variant}");
            assert_eq!(r.shadow, Rgb(0, 0, 0));
            assert_eq!(r.focus, Rgb(0x30, 0x80, 0xff));
            assert_eq!(
                r.accent_soft,
                mix(Rgb(0, 0, 0), Rgb(0x30, 0x80, 0xff), 0.18)
            );
            assert_eq!(r.fill, mix(Rgb(0, 0, 0), fg, 0.08));
            assert_eq!(r.switch_off, mix(Rgb(0, 0, 0), fg, 0.42));
            // #3080ff: black text contrasts more than white.
            assert_eq!(r.on_accent, Rgb(0, 0, 0));
            assert_eq!(r.surface, theme.ui.surface);
            assert_eq!(r.git_deleted, theme.ui.git_deleted);
        }
        // A dark accent gets white text.
        let theme = parse_clean(r##"{ "name": "T", "ui": { "accent": "#203060" } }"##);
        assert_eq!(resolve_ui(&theme).on_accent, Rgb(0xff, 0xff, 0xff));
    }

    #[test]
    fn diff_and_syntax_tokens_are_derived_without_warnings() {
        let theme = parse_clean(
            r##"{ "name": "T", "foreground": "#ffffff", "background": "#000000",
                "ansi": { "green": "#00aa00", "yellow": "#aaaa00", "blue": "#0000aa",
                          "magenta": "#aa00aa", "cyan": "#00aaaa", "bright_red": "#ff5555" },
                "ui": { "text_muted": "#808080", "git_added": "#00ff00", "git_deleted": "#ff0000" } }"##,
        );
        assert_eq!(theme.ui.diff_added_bg, None);
        assert_eq!(theme.ui.syntax, None);
        let r = resolve_ui(&theme);
        let bg = Rgb(0, 0, 0);
        assert_eq!(r.diff_added_bg, mix(bg, Rgb(0, 0xff, 0), 0.15));
        assert_eq!(r.diff_deleted_bg, mix(bg, Rgb(0xff, 0, 0), 0.15));
        assert_eq!(r.diff_added_word, mix(bg, Rgb(0, 0xff, 0), 0.35));
        assert_eq!(r.diff_deleted_word, mix(bg, Rgb(0xff, 0, 0), 0.35));
        let s = r.syntax;
        assert_eq!(s.comment, Rgb(0x80, 0x80, 0x80));
        assert_eq!(s.string, Rgb(0, 0xaa, 0));
        assert_eq!(s.number, Rgb(0xaa, 0xaa, 0));
        assert_eq!(s.keyword, Rgb(0xaa, 0, 0xaa));
        assert_eq!(s.function, Rgb(0, 0, 0xaa));
        assert_eq!(s.r#type, Rgb(0, 0xaa, 0xaa));
        assert_eq!(s.parameter, Rgb(0xff, 0x55, 0x55));
        assert_eq!(s.tag, s.string);
        assert_eq!(s.property, s.parameter);
        assert_eq!(s.operator, s.punctuation);
        assert_eq!(s.punctuation, Rgb(0xcc, 0xcc, 0xcc));
        assert_eq!(s.heading, Rgb(0, 0, 0xaa));
    }

    #[test]
    fn vercel_docs_syntax_palette_applies_only_to_xlr8_dark_and_light() {
        let dark = resolve_ui(&Theme::base(Variant::Dark)).syntax;
        assert_eq!(dark.comment.to_string(), "#8f8f8f");
        assert_eq!(dark.string.to_string(), "#62c073");
        assert_eq!(dark.number.to_string(), "#52a8ff");
        assert_eq!(dark.keyword.to_string(), "#f75f8f");
        assert_eq!(dark.function.to_string(), "#bf7af0");
        assert_eq!(dark.r#type.to_string(), "#52a8ff");
        assert_eq!(dark.parameter.to_string(), "#ff990a");
        assert_eq!(dark.tag.to_string(), "#62c073");
        assert_eq!(dark.property.to_string(), "#52a8ff");
        assert_eq!(dark.operator.to_string(), "#f75f8f");
        assert_eq!(dark.punctuation.to_string(), "#a1a1a1");
        assert_eq!(dark.heading.to_string(), "#52a8ff");

        let light = resolve_ui(&Theme::base(Variant::Light)).syntax;
        assert_eq!(light.comment.to_string(), "#666666");
        assert_eq!(light.string.to_string(), "#067a6e");
        assert_eq!(light.number.to_string(), "#0068d6");
        assert_eq!(light.keyword.to_string(), "#d11a61");
        assert_eq!(light.function.to_string(), "#7820bc");
        assert_eq!(light.r#type.to_string(), "#0068d6");
        assert_eq!(light.parameter.to_string(), "#a35200");
        assert_eq!(light.tag.to_string(), "#067a6e");
        assert_eq!(light.property.to_string(), "#0068d6");
        assert_eq!(light.operator.to_string(), "#d11a61");
        assert_eq!(light.punctuation.to_string(), "#666666");
        assert_eq!(light.heading.to_string(), "#0068d6");

        // All other bundled themes keep their existing palette without ui.syntax overrides.
        for (name, json) in BUNDLED {
            let theme = parse_clean(json);
            if matches!(*name, "xlr8 Dark" | "xlr8 Light") {
                assert!(theme.ui.syntax.is_some(), "{name} should define ui.syntax");
            } else {
                assert_eq!(theme.ui.syntax, None, "{name} should not define ui.syntax");
            }
        }
    }

    #[test]
    fn user_theme_without_new_syntax_tokens_derives_them_without_warnings() {
        let theme = parse_clean(
            r##"{ "name": "Legacy", "ui": { "syntax": {
                "string": "#11aa22", "parameter": "#cc8800", "punctuation": "#778899"
            } } }"##,
        );
        let s = resolve_ui(&theme).syntax;
        assert_eq!(s.tag, Rgb(0x11, 0xaa, 0x22));
        assert_eq!(s.property, Rgb(0xcc, 0x88, 0x00));
        assert_eq!(s.operator, Rgb(0x77, 0x88, 0x99));
    }

    #[test]
    fn diff_and_syntax_tokens_parse_and_round_trip() {
        let theme = parse_clean(
            r##"{ "name": "T", "ui": { "diff_added_bg": "#010101", "diff_deleted_word": "#020202",
                "syntax": { "keyword": "#030303", "type": "#040404", "heading": null } } }"##,
        );
        let r = resolve_ui(&theme);
        assert_eq!(r.diff_added_bg, Rgb(1, 1, 1));
        assert_eq!(r.diff_deleted_word, Rgb(2, 2, 2));
        assert_eq!(r.syntax.keyword, Rgb(3, 3, 3));
        assert_eq!(r.syntax.r#type, Rgb(4, 4, 4));
        // The rest stay derived.
        assert_eq!(r.syntax.string, theme.ansi.green);
        let json = serde_json::to_string(&theme).expect("serialize");
        assert!(
            json.contains(r##""syntax":{"keyword":"#030303","type":"#040404"}"##),
            "{json}"
        );
        assert_eq!(parse_clean(&json).ui, theme.ui);
        // An empty or all-null object is the same as no object.
        let theme = parse_clean(r##"{ "name": "T", "ui": { "syntax": { "string": null } } }"##);
        assert_eq!(theme.ui.syntax, None);
    }

    #[test]
    fn malformed_syntax_tokens_warn_and_are_derived() {
        let mut warnings = Vec::new();
        let theme = parse_theme(
            r##"{ "name": "T", "ui": { "syntax": { "keyword": "pink", "colour": "#000000" },
                "diff_added_word": 4 } }"##,
            &mut warnings,
        )
        .expect("valid JSON");
        assert_eq!(theme.ui.syntax, None);
        assert_eq!(theme.ui.diff_added_word, None);
        let mut paths: Vec<_> = warnings.iter().map(|w| w.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                "ui.diff_added_word",
                "ui.syntax.colour",
                "ui.syntax.keyword"
            ]
        );
        let mut warnings = Vec::new();
        let theme = parse_theme(
            r##"{ "name": "T", "ui": { "syntax": [] } }"##,
            &mut warnings,
        )
        .expect("valid JSON");
        assert_eq!(theme.ui.syntax, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "ui.syntax");
    }

    #[test]
    fn defined_optional_ui_tokens_are_used_as_is() {
        let theme = parse_clean(
            r##"{ "name": "T", "ui": {
                "surface_overlay": "#010101", "scrim": "#020202", "shadow": "#030303",
                "focus": "#040404", "accent_soft": "#050505", "on_accent": "#060606" } }"##,
        );
        let r = resolve_ui(&theme);
        assert_eq!(
            [
                r.surface_overlay,
                r.scrim,
                r.shadow,
                r.focus,
                r.accent_soft,
                r.on_accent
            ],
            [1, 2, 3, 4, 5, 6].map(|v| Rgb(v, v, v))
        );
        // `null` means derived, with no warning.
        let theme = parse_clean(r##"{ "name": "T", "ui": { "focus": null } }"##);
        assert_eq!(resolve_ui(&theme).focus, theme.ui.accent);
    }

    #[test]
    fn malformed_optional_ui_token_warns_and_is_derived() {
        let mut warnings = Vec::new();
        let theme = parse_theme(
            r##"{ "name": "T", "ui": { "accent_soft": "teal", "focus": 3 } }"##,
            &mut warnings,
        )
        .expect("valid JSON");
        assert_eq!(theme.ui.accent_soft, None);
        assert_eq!(theme.ui.focus, None);
        let paths: Vec<_> = warnings.iter().map(|w| w.path.as_str()).collect();
        assert_eq!(paths, ["ui.focus", "ui.accent_soft"]);
    }

    #[test]
    fn explicit_fill_and_switch_off_win_over_the_derivation() {
        let theme = parse_clean(
            r##"{ "name": "T", "ui": { "fill": "#111111", "switch_off": "#222222" } }"##,
        );
        let r = resolve_ui(&theme);
        assert_eq!(r.fill, Rgb(0x11, 0x11, 0x11));
        assert_eq!(r.switch_off, Rgb(0x22, 0x22, 0x22));
    }

    #[test]
    fn unset_optional_ui_tokens_are_not_written() {
        let theme = Theme::base(Variant::Dark);
        let json = serde_json::to_string(&theme).expect("serialize");
        for key in UI_OPTIONAL_KEYS {
            assert_eq!(
                json.contains(&format!("\"{key}\"")),
                theme_has(&theme, key),
                "{key}"
            );
        }
        let mut with = theme.clone();
        with.ui.focus = Some(Rgb(1, 2, 3));
        let json = serde_json::to_string(&with).expect("serialize");
        assert!(json.contains(r##""focus":"#010203""##), "{json}");
        let back = parse_clean(&json);
        assert_eq!(back.ui, with.ui);
    }

    fn theme_has(theme: &Theme, key: &str) -> bool {
        let u = &theme.ui;
        match key {
            "surface_overlay" => u.surface_overlay.is_some(),
            "scrim" => u.scrim.is_some(),
            "shadow" => u.shadow.is_some(),
            "focus" => u.focus.is_some(),
            "accent_soft" => u.accent_soft.is_some(),
            "on_accent" => u.on_accent.is_some(),
            "chip_background" => u.chip_background.is_some(),
            "chip_text" => u.chip_text.is_some(),
            "chip_branch" => u.chip_branch.is_some(),
            "chrome" => u.chrome.is_some(),
            "fill" => u.fill.is_some(),
            "switch_off" => u.switch_off.is_some(),
            "diff_added_bg" => u.diff_added_bg.is_some(),
            "diff_deleted_bg" => u.diff_deleted_bg.is_some(),
            "diff_added_word" => u.diff_added_word.is_some(),
            "diff_deleted_word" => u.diff_deleted_word.is_some(),
            _ => false,
        }
    }

    #[test]
    fn unique_names_get_a_number() {
        let taken = vec!["Nord".to_owned(), "nord (2)".to_owned()];
        assert_eq!(unique_name("Nord", &taken), "Nord (3)");
        assert_eq!(unique_name("NORD", &taken), "NORD (3)");
        assert_eq!(unique_name("Dracula", &taken), "Dracula");
    }

    #[test]
    fn theme_files_follow_the_slug_without_clobbering() {
        let dir = Path::new("themes");
        let existing = vec![dir.join("my-theme.json")];
        assert_eq!(
            theme_file(dir, "Solar Flare", &existing, None),
            dir.join("solar-flare.json")
        );
        // Another theme already has the slug.
        assert_eq!(
            theme_file(dir, "My Theme", &existing, None),
            dir.join("my-theme-2.json")
        );
        // Renaming a theme whose own file has the slug keeps it.
        let own = dir.join("my-theme.json");
        assert_eq!(theme_file(dir, "my theme", &existing, Some(&own)), own);
    }

    #[test]
    fn gallery_lists_bundled_then_user_themes() {
        let dir = temp_dir("gallery");
        std::fs::write(dir.join("a.json"), r#"{ "name": "Mine" }"#).unwrap();
        std::fs::write(
            dir.join("b.json"),
            r#"{ "name": "xlr8 Dark", "author": "me" }"#,
        )
        .unwrap();
        std::fs::write(dir.join("c.json"), "{ nope").unwrap();
        let (themes, warnings) = load_gallery(&dir);
        assert_eq!(themes.len(), BUNDLED.len() + 1);
        let dark = &themes[0];
        assert_eq!(
            (dark.0.name.as_str(), dark.0.author.as_str()),
            ("xlr8 Dark", "me")
        );
        assert!(dark.1.is_some(), "user file replaces the bundled theme");
        assert_eq!(themes.last().unwrap().0.name, "Mine");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fresh empty directory under the system temp dir.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xlr8-test-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn rgb_parses_and_prints() {
        assert_eq!(Rgb::parse("#0d1117"), Some(Rgb(0x0d, 0x11, 0x17)));
        assert_eq!(Rgb::parse("#FFaa00"), Some(Rgb(0xff, 0xaa, 0x00)));
        assert_eq!(Rgb::parse("0d1117"), None);
        assert_eq!(Rgb::parse("#fff"), None);
        assert_eq!(Rgb::parse("#gg0000"), None);
        assert_eq!(Rgb(0x0d, 0x11, 0x17).to_string(), "#0d1117");
    }

    #[test]
    fn bundled_bases_parse_strictly_and_without_warnings() {
        for (name, json) in BUNDLED {
            let mut warnings = Vec::new();
            let theme = parse_theme(json, &mut warnings).expect("valid JSON");
            assert!(warnings.is_empty(), "{name}: {warnings:?}");
            assert_eq!(theme.name, *name);
        }
        assert_eq!(Theme::base(Variant::Dark).name, "xlr8 Dark");
        assert_eq!(Theme::base(Variant::Light).name, "xlr8 Light");
        assert_eq!(Theme::base(Variant::Light).variant, Variant::Light);
    }

    #[test]
    fn all_bundled_themes_are_complete_and_unique() {
        assert_eq!(BUNDLED.len(), 10);
        let mut names = Vec::new();
        for (name, json) in BUNDLED {
            // Complete documents: every field present (strict serde read).
            let mut value: Value = serde_json::from_str(json).expect("valid JSON");
            if let Some(obj) = value.as_object_mut() {
                obj.remove("$schema");
            }
            let strict: Theme = serde_json::from_value(value).expect(name);
            assert_eq!(strict.name, *name);
            assert_eq!(resolve(name, None, &mut Vec::new()).name, *name);
            let lower = name.to_lowercase();
            assert!(!names.contains(&lower), "duplicate bundled theme {name}");
            names.push(lower);
        }
    }

    #[test]
    fn xlr8_dark_matches_v0_4_0_palette() {
        let t = Theme::base(Variant::Dark);
        let hex = |c: Rgb| c.to_string();
        let ansi: Vec<String> = t.ansi.to_array().into_iter().map(hex).collect();
        assert_eq!(
            ansi,
            [
                "#303030", "#ff7b72", "#3fb950", "#d29922", "#58a6ff", "#bc8cff", "#39c5cf",
                "#d4d4d4", "#737373", "#ffa198", "#56d364", "#e3b341", "#79c0ff", "#d2a8ff",
                "#56d4dd", "#ffffff",
            ]
        );
        // v0.16.0: the default dark theme is pure black with neutral greys
        // (no blue or warm tint); SPEC 27 sets the text to #f5f5f5.
        assert_eq!(hex(t.foreground), "#f5f5f5");
        assert_eq!(hex(t.background), "#000000");
        assert_eq!(hex(t.cursor), "#ffffff");
        assert_eq!(hex(t.selection_background), "#1d314d");
        assert_eq!(t.selection_foreground, None);
        assert_eq!(hex(t.search_match), "#9e6a03");
        assert_eq!(hex(t.search_match_text), "#ffffff");
        assert_eq!(hex(t.search_current), "#f0883e");
        assert_eq!(hex(t.search_current_text), "#000000");
        // Derived v0.4.0 colors: overlay row, its error text, scrollbar.
        // SPEC 27: every floating surface is the single surface grey.
        assert_eq!(hex(t.ui.surface_elevated), "#080808");
        assert_eq!(hex(t.ui.error), "#f85149");
        assert_eq!(hex(t.ui.text_muted), "#a3a3a3");
        assert_eq!(t.ui.chrome.map(hex).as_deref(), Some("#080808"));
    }

    #[test]
    fn partial_light_theme_fills_from_xlr8_light() {
        let mut warnings = Vec::new();
        let theme = parse_theme(r#"{ "name": "Mine", "variant": "light" }"#, &mut warnings)
            .expect("valid JSON");
        assert!(warnings.is_empty(), "{warnings:?}");
        let light = Theme::base(Variant::Light);
        assert_eq!(
            theme,
            Theme {
                name: "Mine".to_owned(),
                author: String::new(),
                ..light
            }
        );
    }

    #[test]
    fn malformed_color_warns_and_uses_base() {
        let mut warnings = Vec::new();
        let theme = parse_theme(
            r##"{ "name": "X", "background": "#12345", "ansi": { "red": 3 } }"##,
            &mut warnings,
        )
        .expect("valid JSON");
        let dark = Theme::base(Variant::Dark);
        assert_eq!(theme.background, dark.background);
        assert_eq!(theme.ansi.red, dark.ansi.red);
        let paths: Vec<_> = warnings.iter().map(|w| w.path.as_str()).collect();
        assert_eq!(paths, ["ansi.red", "background"]);
    }

    #[test]
    fn missing_name_warns() {
        let mut warnings = Vec::new();
        let theme = parse_theme(r#"{ "variant": "dark" }"#, &mut warnings).expect("valid JSON");
        assert!(theme.name.is_empty());
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "name");
    }

    #[test]
    fn selection_foreground_accepts_null_and_color() {
        let mut w = Vec::new();
        let t = parse_theme(
            r##"{ "name": "a", "selection_foreground": "#010203" }"##,
            &mut w,
        )
        .expect("valid JSON");
        assert_eq!(t.selection_foreground, Some(Rgb(1, 2, 3)));
        let t = parse_theme(r#"{ "name": "a", "selection_foreground": null }"#, &mut w)
            .expect("valid JSON");
        assert_eq!(t.selection_foreground, None);
        assert!(w.is_empty(), "{w:?}");
    }

    #[test]
    fn resolve_bundled_is_case_insensitive() {
        let mut warnings = Vec::new();
        let theme = resolve("XLR8 light", None, &mut warnings);
        assert_eq!(theme.name, "xlr8 Light");
        assert!(warnings.is_empty());
    }

    #[test]
    fn resolve_unknown_falls_back_to_xlr8_dark() {
        let mut warnings = Vec::new();
        let theme = resolve("No existe", None, &mut warnings);
        assert_eq!(theme, Theme::base(Variant::Dark));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "theme");
    }

    #[test]
    fn user_theme_overrides_bundled_by_name() {
        let dir = temp_dir("theme-override");
        std::fs::write(
            dir.join("custom.json"),
            r##"{ "name": "xlr8 dark", "variant": "dark", "background": "#000000" }"##,
        )
        .expect("write theme");
        std::fs::write(dir.join("broken.json"), "{ nope").expect("write theme");
        std::fs::write(dir.join("notes.txt"), "ignored").expect("write file");

        let mut warnings = Vec::new();
        let theme = resolve("xlr8 Dark", Some(&dir), &mut warnings);
        assert_eq!(theme.name, "xlr8 dark");
        assert_eq!(theme.background, Rgb(0, 0, 0));
        assert_eq!(theme.foreground, Theme::base(Variant::Dark).foreground);
        // The broken file is reported, the rest still resolves.
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].path, "themes/broken.json");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_user_theme_names_keep_the_first_file() {
        let dir = temp_dir("theme-dup");
        std::fs::write(
            dir.join("a.json"),
            r##"{ "name": "Dup", "background": "#010101" }"##,
        )
        .expect("write theme");
        std::fs::write(
            dir.join("b.json"),
            r##"{ "name": "dup", "background": "#020202" }"##,
        )
        .expect("write theme");
        let mut warnings = Vec::new();
        let theme = resolve("DUP", Some(&dir), &mut warnings);
        assert_eq!(theme.background, Rgb(1, 1, 1));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "themes/b.json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// JSON blocks of a doc (fenced with ```json).
    pub(crate) fn doc_json_blocks(doc: &str) -> Vec<String> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join(doc);
        let text = std::fs::read_to_string(&path).expect("read doc");
        let mut blocks = Vec::new();
        let mut current: Option<String> = None;
        for line in text.lines() {
            match (&mut current, line.trim()) {
                (None, "```json") => current = Some(String::new()),
                (Some(block), "```") => {
                    blocks.push(std::mem::take(block));
                    current = None;
                }
                (Some(block), _) => {
                    block.push_str(line);
                    block.push('\n');
                }
                (None, _) => {}
            }
        }
        blocks
    }

    #[test]
    fn theme_doc_examples_parse_without_warnings() {
        let blocks = doc_json_blocks("themes.md");
        assert!(blocks.len() >= 2);
        for block in blocks {
            let mut warnings = Vec::new();
            // A code theme (SPEC 22) is the example with `dark` and `light`.
            if block.contains("\"dark\": {") {
                use crate::config::code_theme::{CodeThemeSource, parse};
                let theme = parse(&block, "", CodeThemeSource::Builtin, &mut warnings);
                let theme = theme.expect("valid JSON");
                assert!(theme.dark.is_some() && theme.light.is_some());
            } else {
                let theme = parse_theme(&block, &mut warnings).expect("valid JSON");
                assert!(!theme.name.is_empty());
            }
            assert!(warnings.is_empty(), "{block}\n{warnings:?}");
        }
    }

    #[test]
    fn missing_themes_dir_is_not_an_error() {
        let dir = std::env::temp_dir().join("xlr8-test-does-not-exist-themes");
        let mut warnings = Vec::new();
        let theme = resolve("xlr8 Dark", Some(&dir), &mut warnings);
        assert_eq!(theme.name, "xlr8 Dark");
        assert!(warnings.is_empty());
    }
}
