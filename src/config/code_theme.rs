//! Code themes of the editor and the diffs (SPEC 22): a dark and a light
//! variant each, chosen by the app theme's mode. `xlr8` (the default) follows
//! the app theme; the others come from JSON files.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::contrast::{contrast_ratio, relative_luminance};
use super::theme::{
    ResolvedSyntax, Rgb, SYNTAX_KEYS, SyntaxTokens, Theme, Variant, mix, opt_color, resolve_ui,
};
use super::{ConfigWarning, Reader, join, kind};

/// Name of the default code theme.
pub const DEFAULT_CODE_THEME: &str = "xlr8";

/// Highest relative luminance of a `dark` variant's background.
const DARK_MAX_LUMINANCE: f32 = 0.2;
/// Lowest relative luminance of a `light` variant's background.
const LIGHT_MIN_LUMINANCE: f32 = 0.6;
/// Minimum contrast of code text on its background (WCAG AA).
const MIN_CONTRAST: f32 = 4.5;

/// The bundled code themes (`assets/themes/LICENSES.md`), in list order.
const BUILTIN: [&str; 4] = [
    include_str!("../../assets/code-themes/one.json"),
    include_str!("../../assets/code-themes/github.json"),
    include_str!("../../assets/code-themes/tokyo-night.json"),
    include_str!("../../assets/code-themes/catppuccin.json"),
];

const VARIANT_KEYS: [&str; 10] = [
    "background",
    "foreground",
    "gutter_foreground",
    "gutter_active_foreground",
    "current_line",
    "selection",
    "indent_guide",
    "indent_guide_active",
    "bracket_match",
    "syntax",
];

/// A code theme: always a dark and a light variant.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeTheme {
    pub name: String,
    pub source: CodeThemeSource,
    /// `None`: invalid or missing, `xlr8` is used in dark mode.
    pub dark: Option<CodeThemeVariant>,
    /// `None`: invalid or missing, `xlr8` is used in light mode.
    pub light: Option<CodeThemeVariant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeThemeSource {
    /// `xlr8`: follows the app theme.
    Default,
    /// `assets/code-themes/*.json`, embedded.
    Builtin,
    /// `config_dir/code-themes/*.json`.
    User(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeThemeVariant {
    pub background: Rgb,
    pub foreground: Rgb,
    pub gutter_foreground: Rgb,
    pub gutter_active_foreground: Rgb,
    pub current_line: Rgb,
    pub selection: Rgb,
    pub indent_guide: Rgb,
    pub indent_guide_active: Rgb,
    pub bracket_match: Rgb,
    pub syntax: ResolvedSyntax,
}

/// The colors the editor and the diffs paint with, computed when the app
/// theme or the code theme changes (never per frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedCodeTheme {
    pub colors: CodeThemeVariant,
    pub diff_added_bg: Rgb,
    pub diff_deleted_bg: Rgb,
    pub diff_added_word: Rgb,
    pub diff_deleted_word: Rgb,
    /// Band of the «N unchanged lines» rows and its text.
    pub fold_band: Rgb,
    pub fold_text: Rgb,
    /// Line between the two sides of a side by side diff.
    pub divider: Rgb,
}

impl ResolvedCodeTheme {
    /// `xlr8`: every color is the app theme's, as before code themes.
    fn of_app(app: &Theme) -> Self {
        let ui = resolve_ui(app);
        Self {
            colors: from_app_theme(app),
            diff_added_bg: ui.diff_added_bg,
            diff_deleted_bg: ui.diff_deleted_bg,
            diff_added_word: ui.diff_added_word,
            diff_deleted_word: ui.diff_deleted_word,
            fold_band: ui.surface,
            fold_text: ui.text_muted,
            divider: ui.border,
        }
    }

    /// A theme's own colors: the app's git colors mixed over its
    /// background.
    fn of_variant(colors: CodeThemeVariant, app: &Theme) -> Self {
        let ui = resolve_ui(app);
        let diff = |git: Rgb, t: f32| readable_mix(colors.background, colors.foreground, git, t);
        let toward = |t: f32| mix(colors.background, colors.foreground, t);
        Self {
            colors,
            diff_added_bg: diff(ui.git_added, 0.15),
            diff_deleted_bg: diff(ui.git_deleted, 0.15),
            diff_added_word: diff(ui.git_added, 0.35),
            diff_deleted_word: diff(ui.git_deleted, 0.35),
            fold_band: toward(0.04),
            fold_text: toward(0.7),
            divider: toward(0.12),
        }
    }
}

/// `color` over `background`, `amount` of it or as much less as `foreground`
/// needs to stay readable on the result.
fn readable_mix(background: Rgb, foreground: Rgb, color: Rgb, amount: f32) -> Rgb {
    let mut amount = amount;
    loop {
        let mixed = mix(background, color, amount);
        if amount <= 0.0 || contrast_ratio(foreground, mixed) >= MIN_CONTRAST {
            return mixed;
        }
        amount -= 0.01;
    }
}

/// The colors of the theme named `name` under `app`. `themes` is what
/// `settings-worker` loaded; until then the bundled ones answer.
pub fn colors_of(themes: &[CodeTheme], name: &str, app: &Theme) -> ResolvedCodeTheme {
    let mut warnings = Vec::new();
    let theme = if themes.is_empty() && !name.eq_ignore_ascii_case(DEFAULT_CODE_THEME) {
        find(&builtin(), name, &mut warnings)
    } else {
        find(themes, name, &mut warnings)
    };
    for w in warnings {
        log::warn!("code theme: {}: {}", w.path, w.message);
    }
    theme.resolve(app)
}

impl CodeTheme {
    /// The `xlr8` theme: no variants of its own.
    pub fn follow_app() -> Self {
        Self {
            name: DEFAULT_CODE_THEME.to_owned(),
            source: CodeThemeSource::Default,
            dark: None,
            light: None,
        }
    }

    /// The colors to paint with under the app theme `app`: the variant of its
    /// mode, or the app theme's own colors.
    pub fn resolve(&self, app: &Theme) -> ResolvedCodeTheme {
        let variant = match app.variant {
            Variant::Dark => self.dark,
            Variant::Light => self.light,
        };
        match variant {
            Some(colors) => ResolvedCodeTheme::of_variant(colors, app),
            None => ResolvedCodeTheme::of_app(app),
        }
    }
}

/// The bundled themes, without `xlr8`.
pub fn builtin() -> Vec<CodeTheme> {
    let mut warnings = Vec::new();
    let themes = BUILTIN
        .iter()
        .filter_map(|text| parse(text, "", CodeThemeSource::Builtin, &mut warnings))
        .collect();
    for w in warnings {
        log::error!("code theme: bundled: {}: {}", w.path, w.message);
    }
    themes
}

/// The theme named `name` (case-insensitive) in `themes`; `xlr8` with a
/// warning when there is none.
pub fn find(themes: &[CodeTheme], name: &str, warnings: &mut Vec<ConfigWarning>) -> CodeTheme {
    if name.eq_ignore_ascii_case(DEFAULT_CODE_THEME) {
        return CodeTheme::follow_app();
    }
    if let Some(theme) = themes.iter().find(|t| t.name.eq_ignore_ascii_case(name)) {
        return theme.clone();
    }
    warnings.push(ConfigWarning {
        path: "code_editor.theme".to_owned(),
        message: format!("unknown code theme {name:?}; using {DEFAULT_CODE_THEME:?}"),
    });
    CodeTheme::follow_app()
}

/// The themes to choose from besides `xlr8`: the bundled ones and those of
/// `dir`. A file with the name of a bundled theme replaces it.
pub fn load_all(dir: &Path, warnings: &mut Vec<ConfigWarning>) -> Vec<CodeTheme> {
    let mut themes = builtin();
    for theme in load_dir(dir, warnings) {
        match themes
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&theme.name))
        {
            Some(existing) => *existing = theme,
            None => themes.push(theme),
        }
    }
    themes
}

/// Every `*.json` code theme of `dir`, in file name order. A file that cannot
/// be used adds a warning and the rest still load.
pub fn load_dir(dir: &Path, warnings: &mut Vec<ConfigWarning>) -> Vec<CodeTheme> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    let mut themes: Vec<CodeTheme> = Vec::new();
    for path in files {
        let file = path
            .file_name()
            .map(|n| format!("code-themes/{}", n.to_string_lossy()))
            .unwrap_or_default();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                warnings.push(ConfigWarning {
                    path: file,
                    message: format!("cannot read the code theme: {err}"),
                });
                continue;
            }
        };
        let stem = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let source = CodeThemeSource::User(path.clone());
        let mut own = Vec::new();
        let theme = parse(&text, &stem, source, &mut own);
        warnings.extend(own.into_iter().map(|w| ConfigWarning {
            path: if w.path.is_empty() {
                file.clone()
            } else {
                join(&file, &w.path)
            },
            message: w.message,
        }));
        match theme {
            Some(theme) if theme.name.eq_ignore_ascii_case(DEFAULT_CODE_THEME) => {
                warnings.push(ConfigWarning {
                    path: file,
                    message: format!("the name {DEFAULT_CODE_THEME:?} is reserved; ignored"),
                });
            }
            Some(theme) => themes.push(theme),
            None => {}
        }
    }
    themes
}

/// Parses one code theme; `fallback_name` names it when it sets none. `None`
/// (with a warning) when the text is not a JSON object.
pub fn parse(
    text: &str,
    fallback_name: &str,
    source: CodeThemeSource,
    warnings: &mut Vec<ConfigWarning>,
) -> Option<CodeTheme> {
    let mut r = Reader { warnings };
    let root = match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(root)) => root,
        Ok(other) => {
            r.warn(
                String::new(),
                format!("expected an object, found {}; ignored", kind(&other)),
            );
            return None;
        }
        Err(err) => {
            r.warn(String::new(), format!("invalid JSON, ignored: {err}"));
            return None;
        }
    };
    r.unknown_keys(&root, "", &["$schema", "name", "dark", "light"]);
    let name = r.string(&root, "name", "", fallback_name.to_owned());
    let name = if name.trim().is_empty() {
        fallback_name.to_owned()
    } else {
        name
    };
    let dark = variant(&mut r, &root, Variant::Dark);
    let light = variant(&mut r, &root, Variant::Light);
    Some(CodeTheme {
        name,
        source,
        dark,
        light,
    })
}

/// The `dark` or `light` object of a theme, with its missing colors derived.
/// `None` when it is missing or breaks the mode rules (warned).
fn variant(
    r: &mut Reader<'_>,
    root: &Map<String, Value>,
    mode: Variant,
) -> Option<CodeThemeVariant> {
    let key = match mode {
        Variant::Dark => "dark",
        Variant::Light => "light",
    };
    let obj = r.section(root, key, "")?;
    r.unknown_keys(obj, key, &VARIANT_KEYS);
    let background = opt_color(r, obj, "background", key);
    let foreground = opt_color(r, obj, "foreground", key);
    let (Some(background), Some(foreground)) = (background, foreground) else {
        r.warn(
            key.to_owned(),
            "background and foreground are required; using xlr8".to_owned(),
        );
        return None;
    };
    let luminance = relative_luminance(background);
    let fits = match mode {
        Variant::Dark => luminance <= DARK_MAX_LUMINANCE,
        Variant::Light => luminance >= LIGHT_MIN_LUMINANCE,
    };
    if !fits {
        r.warn(
            join(key, "background"),
            format!("{background} is not a {key} background; using xlr8"),
        );
        return None;
    }
    if contrast_ratio(foreground, background) < MIN_CONTRAST {
        r.warn(
            join(key, "foreground"),
            format!("{foreground} on {background} is under {MIN_CONTRAST}:1; using xlr8"),
        );
        return None;
    }
    let toward = |t: f32| mix(background, foreground, t);
    let syntax = syntax(r, obj, key, mode, background, foreground);
    let mut color = |name: &str, default: Rgb| opt_color(r, obj, name, key).unwrap_or(default);
    Some(CodeThemeVariant {
        background,
        foreground,
        gutter_foreground: color("gutter_foreground", toward(0.45)),
        gutter_active_foreground: color("gutter_active_foreground", foreground),
        current_line: color("current_line", toward(0.06)),
        selection: color("selection", toward(0.25)),
        indent_guide: color("indent_guide", toward(0.12)),
        indent_guide_active: color("indent_guide_active", toward(0.30)),
        bracket_match: color("bracket_match", toward(0.20)),
        syntax,
    })
}

/// The `syntax` object of a variant, derived as an app theme's `ui.syntax`
/// over the xlr8 base of its mode (SPEC 13). Low contrast only logs.
fn syntax(
    r: &mut Reader<'_>,
    variant: &Map<String, Value>,
    prefix: &str,
    mode: Variant,
    background: Rgb,
    foreground: Rgb,
) -> ResolvedSyntax {
    let prefix = join(prefix, "syntax");
    let empty = Map::new();
    let obj = r
        .section(variant, "syntax", prefix.trim_end_matches(".syntax"))
        .unwrap_or(&empty);
    r.unknown_keys(obj, &prefix, &SYNTAX_KEYS);
    let mut color = |name: &str| opt_color(r, obj, name, &prefix);
    let tokens = SyntaxTokens {
        comment: color("comment"),
        string: color("string"),
        number: color("number"),
        keyword: color("keyword"),
        function: color("function"),
        r#type: color("type"),
        parameter: color("parameter"),
        tag: color("tag"),
        property: color("property"),
        operator: color("operator"),
        punctuation: color("punctuation"),
        heading: color("heading"),
    };
    for (name, value) in SYNTAX_KEYS.iter().zip([
        tokens.comment,
        tokens.string,
        tokens.number,
        tokens.keyword,
        tokens.function,
        tokens.r#type,
        tokens.parameter,
        tokens.tag,
        tokens.property,
        tokens.operator,
        tokens.punctuation,
        tokens.heading,
    ]) {
        if let Some(value) = value
            && contrast_ratio(value, background) < MIN_CONTRAST
        {
            log::warn!("code theme: {prefix}.{name} {value} is hard to read on {background}");
        }
    }
    let mut base = Theme::base(mode);
    base.background = background;
    base.foreground = foreground;
    base.ui.syntax = Some(tokens);
    resolve_ui(&base).syntax
}

/// What the `xlr8` code theme paints with: the app theme's colors.
fn from_app_theme(app: &Theme) -> CodeThemeVariant {
    let ui = resolve_ui(app);
    let toward = |t: f32| mix(app.background, app.foreground, t);
    CodeThemeVariant {
        background: app.background,
        foreground: app.foreground,
        gutter_foreground: ui.text_muted,
        gutter_active_foreground: app.foreground,
        // SPEC 27: the surface and border of the app theme; a theme whose
        // surface is its background keeps a derived active line.
        current_line: if ui.surface == app.background {
            ui.accent_soft
        } else {
            ui.surface
        },
        selection: app.selection_background,
        indent_guide: ui.border,
        indent_guide_active: ui.text_muted,
        bracket_match: toward(0.20),
        syntax: ui.syntax,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_xlr8_code_theme_paints_with_the_app_surfaces() {
        let app = Theme::base(Variant::Dark);
        let ui = resolve_ui(&app);
        let code = from_app_theme(&app);
        assert_eq!(code.background, app.background);
        assert_eq!(code.current_line, ui.accent_soft);
        assert_eq!(code.indent_guide, ui.border);
        assert_eq!(code.indent_guide_active, ui.text_muted);
        assert_eq!(code.gutter_foreground, ui.text_muted);
        assert_eq!(code.gutter_active_foreground, app.foreground);
        let mut flat = app.clone();
        flat.ui.surface = flat.background;
        assert_ne!(from_app_theme(&flat).current_line, flat.background);
    }

    fn parsed(text: &str) -> (Option<CodeTheme>, Vec<ConfigWarning>) {
        let mut warnings = Vec::new();
        let theme = parse(text, "file", CodeThemeSource::Builtin, &mut warnings);
        (theme, warnings)
    }

    #[test]
    fn builtin_themes_are_complete_and_readable() {
        let mut names = Vec::new();
        for text in BUILTIN {
            let (theme, warnings) = parsed(text);
            assert!(warnings.is_empty(), "{warnings:?}");
            let theme = theme.expect("bundled theme");
            names.push(theme.name.clone());
            let json: Value = serde_json::from_str(text).expect("json");
            for (key, variant) in [("dark", theme.dark), ("light", theme.light)] {
                let name = format!("{} {key}", theme.name);
                // `None` would mean the mode rules failed.
                let v = variant.unwrap_or_else(|| panic!("{name} missing"));
                for field in VARIANT_KEYS {
                    assert!(json[key].get(field).is_some(), "{name}: {field}");
                }
                for token in SYNTAX_KEYS {
                    let color = json[key]["syntax"][token].as_str().and_then(Rgb::parse);
                    let color = color.unwrap_or_else(|| panic!("{name}: syntax.{token}"));
                    let ratio = contrast_ratio(color, v.background);
                    assert!(ratio >= MIN_CONTRAST, "{name}: syntax.{token} {ratio}");
                }
            }
        }
        assert_eq!(names, ["One", "GitHub", "Tokyo Night", "Catppuccin"]);
    }

    #[test]
    fn a_user_theme_replaces_the_bundled_one_of_its_name() {
        let dir = std::env::temp_dir().join(format!("xlr8-code-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("one.json"), r#"{ "name": "one" }"#).expect("one");
        std::fs::write(dir.join("mine.json"), r#"{ "name": "Mine" }"#).expect("mine");

        let themes = load_all(&dir, &mut Vec::new());
        let _ = std::fs::remove_dir_all(&dir);

        let names: Vec<_> = themes.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            ["one", "GitHub", "Tokyo Night", "Catppuccin", "Mine"]
        );
        assert!(matches!(themes[0].source, CodeThemeSource::User(_)));
    }

    #[test]
    fn diff_backgrounds_of_the_bundled_themes_stay_readable() {
        for theme in builtin() {
            for mode in [Variant::Dark, Variant::Light] {
                let resolved = theme.resolve(&Theme::base(mode));
                for bg in [
                    resolved.diff_added_bg,
                    resolved.diff_deleted_bg,
                    resolved.diff_added_word,
                    resolved.diff_deleted_word,
                ] {
                    let ratio = contrast_ratio(resolved.colors.foreground, bg);
                    assert!(ratio >= MIN_CONTRAST, "{} {mode:?}: {ratio}", theme.name);
                }
            }
        }
    }

    #[test]
    fn missing_fields_are_derived() {
        let (theme, warnings) = parsed(
            r##"{ "dark": { "background": "#000000", "foreground": "#ffffff",
                  "syntax": { "keyword": "#c678dd" } } }"##,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let theme = theme.expect("theme");
        assert_eq!(theme.name, "file");
        assert_eq!(theme.light, None);
        let dark = theme.dark.expect("dark");
        assert_eq!(dark.gutter_foreground, Rgb(115, 115, 115));
        assert_eq!(dark.current_line, Rgb(15, 15, 15));
        assert_eq!(dark.indent_guide, Rgb(31, 31, 31));
        assert_eq!(dark.indent_guide_active, Rgb(77, 77, 77));
        assert_eq!(dark.bracket_match, Rgb(51, 51, 51));
        assert_eq!(dark.selection, Rgb(64, 64, 64));
        assert_eq!(dark.syntax.keyword, Rgb(0xc6, 0x78, 0xdd));
        assert_eq!(dark.syntax.string, Theme::base(Variant::Dark).ansi.green);
    }

    #[test]
    fn a_variant_that_breaks_the_mode_rules_falls_back_to_the_app_theme() {
        // A light background as `dark`, and unreadable text as `light`.
        let (theme, warnings) = parsed(
            r##"{ "name": "Bad",
                  "dark": { "background": "#ffffff", "foreground": "#000000" },
                  "light": { "background": "#ffffff", "foreground": "#cccccc" } }"##,
        );
        let theme = theme.expect("theme");
        assert_eq!((theme.dark, theme.light), (None, None));
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        for mode in [Variant::Dark, Variant::Light] {
            let app = Theme::base(mode);
            let resolved = theme.resolve(&app);
            assert_eq!(resolved.colors.background, app.background);
            assert_eq!(resolved.colors.syntax, resolve_ui(&app).syntax);
        }
    }

    #[test]
    fn the_variant_of_the_app_mode_is_painted() {
        let (theme, _) = parsed(
            r##"{ "dark": { "background": "#101010", "foreground": "#eeeeee" },
                  "light": { "background": "#fafafa", "foreground": "#202020" } }"##,
        );
        let theme = theme.expect("theme");
        let background = |mode| theme.resolve(&Theme::base(mode)).colors.background;
        assert_eq!(background(Variant::Dark), Rgb(0x10, 0x10, 0x10));
        assert_eq!(background(Variant::Light), Rgb(0xfa, 0xfa, 0xfa));
    }

    #[test]
    fn invalid_json_and_unknown_names_fall_back_to_xlr8() {
        let (theme, warnings) = parsed("{ nope");
        assert_eq!(theme, None);
        assert_eq!(warnings.len(), 1);

        let mut warnings = Vec::new();
        assert_eq!(find(&[], "Nope", &mut warnings), CodeTheme::follow_app());
        assert_eq!(warnings.len(), 1);
        assert_eq!(find(&[], "XLR8", &mut warnings), CodeTheme::follow_app());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_folder_loads_the_good_files_and_warns_about_the_rest() {
        let dir = std::env::temp_dir().join(format!("xlr8-code-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("a.json"), "not json").expect("a");
        std::fs::write(
            dir.join("b.json"),
            r##"{ "dark": { "background": "#000000", "foreground": "#ffffff" } }"##,
        )
        .expect("b");
        std::fs::write(dir.join("c.json"), r#"{ "name": "xlr8" }"#).expect("c");
        std::fs::write(dir.join("notes.txt"), "ignored").expect("txt");

        let mut warnings = Vec::new();
        let themes = load_dir(&dir, &mut warnings);
        let _ = std::fs::remove_dir_all(&dir);

        let names: Vec<_> = themes.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["b"]);
        let paths: Vec<_> = warnings.iter().map(|w| w.path.as_str()).collect();
        assert_eq!(paths, ["code-themes/a.json", "code-themes/c.json"]);
    }
}
