//! JSON Schemas of `config.json` and the theme files, generated from the
//! types with `schemars` (SPEC 04).
//!
//! The repo keeps a copy in `schemas/`; the `schemas_up_to_date` test checks
//! it matches the types (`UPDATE_SCHEMAS=1 cargo test schemas` regenerates
//! it). Production builds embed those committed files, compressed, so
//! `schemars` stays in `[dev-dependencies]` (SPEC 20).

#[cfg(test)]
use schemars::generate::SchemaSettings;
#[cfg(test)]
use schemars::{JsonSchema, Schema};
#[cfg(test)]
use serde_json::{Value, json};

#[cfg(test)]
use super::Config;
#[cfg(test)]
use super::theme::{Rgb, SyntaxTokens, Theme};
use crate::packed::packed;

/// File name of the config schema, next to `config.json`.
pub const CONFIG_SCHEMA_FILE: &str = "config.schema.json";
/// File name of the theme schema, in the config directory (themes refer to it
/// as `../theme.schema.json`).
pub const THEME_SCHEMA_FILE: &str = "theme.schema.json";

/// File name of the code theme schema (`../code-theme.schema.json` in a file
/// of `code-themes/`).
pub const CODE_THEME_SCHEMA_FILE: &str = "code-theme.schema.json";
/// Embedded JSON Schema of code theme files (SPEC 22).
pub const CODE_THEME_SCHEMA_JSON: &[u8] = packed!("code-theme.schema.json");

/// Embedded JSON Schema of `config.json`, kept in sync by `schemas_up_to_date`.
pub const CONFIG_SCHEMA_JSON: &[u8] = packed!("config.schema.json");
/// Embedded JSON Schema of theme files, kept in sync by `schemas_up_to_date`.
pub const THEME_SCHEMA_JSON: &[u8] = packed!("theme.schema.json");

/// Schema of `config.json`, as stable pretty-printed JSON.
#[cfg(test)]
pub fn config_schema() -> String {
    let mut schema = root_schema::<Config>();
    allow_schema_key(&mut schema);
    to_text(&schema)
}

/// File name of the API project files' schema (SPEC 28).
#[cfg(test)]
pub const API_PROJECT_SCHEMA_FILE: &str = "api-project.schema.json";

/// File name of the SQL connections schema (SPEC 37).
#[cfg(all(test, feature = "sql"))]
pub const SQL_SCHEMA_FILE: &str = "sql-connections.schema.json";

/// Schema of `sql/connections.json`.
#[cfg(all(test, feature = "sql"))]
pub fn sql_connections_schema() -> String {
    let mut schema = root_schema::<crate::sql::store::SqlConnections>();
    allow_schema_key(&mut schema);
    to_text(&schema)
}

/// Schema of an API project file (`.xlr8/api/*.json`).
#[cfg(test)]
pub fn api_project_schema() -> String {
    let mut schema = root_schema::<crate::api::model::ApiProject>();
    allow_schema_key(&mut schema);
    to_text(&schema)
}

/// File name of the saved commands' schema (SPEC 32).
#[cfg(test)]
pub const COMMANDS_SCHEMA_FILE: &str = "commands.schema.json";

/// Schema of a saved commands file (`.xlr8/commands.json`).
#[cfg(test)]
pub fn commands_schema() -> String {
    let mut schema = root_schema::<crate::project::commands::CommandsFile>();
    allow_schema_key(&mut schema);
    to_text(&schema)
}

/// Schema of a theme file, as stable pretty-printed JSON.
#[cfg(test)]
pub fn theme_schema() -> String {
    let mut schema = root_schema::<Theme>();
    allow_schema_key(&mut schema);
    // Themes are partial: only `name` is required, every other field falls
    // back to the base theme of its variant.
    if let Some(obj) = schema.as_object_mut() {
        obj.insert("required".to_owned(), json!(["name"]));
        if let Some(Value::Object(defs)) = obj.get_mut("definitions") {
            for def in defs.values_mut() {
                if let Some(def) = def.as_object_mut() {
                    def.remove("required");
                }
            }
        }
    }
    to_text(&schema)
}

/// A file of `code-themes/`, as the schema describes it (parsing is in
/// `code_theme`).
#[cfg(test)]
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields, title = "xlr8 code theme")]
#[allow(dead_code)] // Only its schema is used.
struct CodeThemeFile {
    /// Theme name, used in `"code_editor.theme"`; the file's name if omitted.
    name: Option<String>,
    /// Colors used under a dark app theme.
    dark: Option<CodeThemeColors>,
    /// Colors used under a light app theme.
    light: Option<CodeThemeColors>,
}

#[cfg(test)]
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
#[allow(dead_code)] // Only its schema is used.
struct CodeThemeColors {
    /// Editor background: luminance at most 0.2 (dark) or at least 0.6
    /// (light).
    background: Rgb,
    /// Code text: at least 4.5:1 on the background.
    foreground: Rgb,
    /// Line numbers.
    gutter_foreground: Option<Rgb>,
    /// Line number of the cursor's line.
    gutter_active_foreground: Option<Rgb>,
    /// Background of the cursor's line.
    current_line: Option<Rgb>,
    /// Selected text background.
    selection: Option<Rgb>,
    /// Indentation guides.
    indent_guide: Option<Rgb>,
    /// Guide of the block with the cursor.
    indent_guide_active: Option<Rgb>,
    /// Box around a matching bracket pair.
    bracket_match: Option<Rgb>,
    /// Syntax colors; the missing ones are derived.
    syntax: Option<SyntaxTokens>,
}

/// Schema of a code theme file, as stable pretty-printed JSON.
#[cfg(test)]
pub fn code_theme_schema() -> String {
    let mut schema = root_schema::<CodeThemeFile>();
    allow_schema_key(&mut schema);
    to_text(&schema)
}

/// Draft-07: the draft editors (VS Code included) support best.
#[cfg(test)]
fn root_schema<T: JsonSchema>() -> Schema {
    SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

/// Files carry `"$schema"` for their editor; it is not part of the types.
#[cfg(test)]
fn allow_schema_key(schema: &mut Schema) {
    if let Some(Value::Object(props)) = schema.get_mut("properties") {
        props.insert(
            "$schema".to_owned(),
            json!({
                "description": "Path of the JSON Schema used by editors.",
                "type": "string"
            }),
        );
    }
}

/// Readable output: doc-comment line breaks become spaces and `f32` values
/// lose their binary noise (`1.2`, not `1.2000000476837158`).
#[cfg(test)]
fn tidy(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                match v {
                    Value::String(s) if key == "description" => {
                        *s = s.split('\n').map(str::trim).collect::<Vec<_>>().join(" ");
                    }
                    _ => tidy(v),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(tidy),
        Value::Number(n) if n.is_f64() => {
            let rounded = n.as_f64().map(|f| (f * 1e6).round() / 1e6);
            if let Some(num) = rounded.and_then(serde_json::Number::from_f64) {
                *n = num;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
fn to_text(schema: &Schema) -> String {
    let mut value = schema.as_value().clone();
    tidy(&mut value);
    let mut text = serde_json::to_string_pretty(&value).unwrap_or_else(|err| {
        log::error!("schema: cannot serialize: {err}");
        String::from("{}")
    });
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_schema(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("schemas")
            .join(name)
    }

    /// The committed schemas match the types. With `UPDATE_SCHEMAS=1` the
    /// files are rewritten instead.
    #[test]
    fn schemas_up_to_date() {
        let update = std::env::var_os("UPDATE_SCHEMAS").is_some_and(|v| v == "1");
        for (name, text) in [
            (CONFIG_SCHEMA_FILE, config_schema()),
            (THEME_SCHEMA_FILE, theme_schema()),
            (CODE_THEME_SCHEMA_FILE, code_theme_schema()),
            (API_PROJECT_SCHEMA_FILE, api_project_schema()),
            (COMMANDS_SCHEMA_FILE, commands_schema()),
            #[cfg(feature = "sql")]
            (SQL_SCHEMA_FILE, sql_connections_schema()),
        ] {
            let path = repo_schema(name);
            if update {
                std::fs::create_dir_all(path.parent().expect("schemas dir"))
                    .expect("create schemas/");
                std::fs::write(&path, &text).expect("write schema");
                continue;
            }
            // A checkout with CRLF line endings is still up to date.
            let committed = std::fs::read_to_string(&path)
                .unwrap_or_default()
                .replace("\r\n", "\n");
            assert!(
                committed == text,
                "{} is out of date; run `UPDATE_SCHEMAS=1 cargo test schemas`",
                path.display()
            );
        }
    }

    #[test]
    fn config_schema_describes_keys_ranges_and_enums() {
        let schema: Value = serde_json::from_str(&config_schema()).expect("valid JSON");
        let props = &schema["properties"];
        assert_eq!(props["$schema"]["type"], "string");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(props["scrollback_lines"]["maximum"], 100_000);
        let font = &schema["definitions"]["FontConfig"]["properties"];
        assert_eq!(font["size"]["minimum"], 6.0);
        assert_eq!(font["size"]["maximum"], 72.0);
        let shapes = &schema["definitions"]["CursorShapeConfig"]["enum"];
        assert_eq!(*shapes, json!(["block", "beam", "underline"]));
        assert!(schema.get("required").is_none());
        let profile = &schema["definitions"]["ProfileConfig"];
        assert_eq!(profile["required"], json!(["name"]));
        assert_eq!(profile["additionalProperties"], false);
        assert_eq!(
            schema["definitions"]["IntegrationMode"]["enum"],
            json!(["auto", "off"])
        );
        let layout = &schema["definitions"]["LayoutConfig"]["properties"];
        assert_eq!(layout["sidebar_width"]["minimum"], 160.0);
        assert_eq!(layout["sidebar_width"]["maximum"], 480.0);
        assert_eq!(
            schema["definitions"]["LayoutMode"]["enum"],
            json!(["tabs", "sidebar", "both"])
        );
        let blocks = &schema["definitions"]["BlocksConfig"];
        assert_eq!(blocks["additionalProperties"], false);
        assert_eq!(blocks["properties"]["enabled"]["type"], "boolean");
        let editor = &schema["definitions"]["EditorConfig"];
        assert_eq!(editor["additionalProperties"], false);
        assert_eq!(editor["properties"]["submit_on_enter"]["type"], "boolean");
        assert_eq!(editor["properties"]["max_height_lines"]["minimum"], 2);
        assert_eq!(editor["properties"]["max_height_lines"]["maximum"], 32);
    }

    #[test]
    fn theme_schema_requires_only_name() {
        let schema: Value = serde_json::from_str(&theme_schema()).expect("valid JSON");
        assert_eq!(schema["required"], json!(["name"]));
        assert!(
            schema["definitions"]["AnsiColors"]
                .get("required")
                .is_none()
        );
        assert!(schema["definitions"]["UiTokens"].get("required").is_none());
        assert_eq!(
            schema["definitions"]["Color"]["pattern"],
            "^#[0-9a-fA-F]{6}$"
        );
        assert_eq!(schema["properties"]["$schema"]["type"], "string");
    }
}
