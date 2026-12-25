//! Minimal edits to `config.json` from the settings screen (SPEC 10).
//!
//! The file belongs to the user: a patch touches only the key it names, keeps
//! the order of every other key (`serde_json` with `preserve_order`) and never
//! dumps defaults. A value equal to its default removes the key instead.

use std::fmt;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::{CONFIG_VERSION, Config};

/// Dotted path inside config.json: ["font", "size"], ["keybindings", "windows", "new_tab"].
pub type JsonPath = Vec<String>;

#[derive(Debug, Clone, PartialEq)]
pub enum ConfigPatch {
    Set {
        path: JsonPath,
        value: Value,
    },
    Remove {
        path: JsonPath,
    },
    /// Replaces the whole `profiles` array (profile form, add/delete/duplicate).
    SetProfiles(Vec<Value>),
    /// "Reset all settings": writes `{ "version": 1 }` after `config.json.bak`.
    /// `extensions` stays: they are not preferences, and turning them off
    /// would close open work.
    ResetAll,
}

impl ConfigPatch {
    /// Patch for a control change: `Set`, or `Remove` when `value` equals the
    /// default of that key.
    pub fn for_value(path: JsonPath, value: Value) -> Self {
        if default_at(&path) == Some(&value) {
            Self::Remove { path }
        } else {
            Self::Set { path, value }
        }
    }

    /// Path this patch writes, used to coalesce pending patches. `None` for
    /// patches that replace more than one key.
    pub fn path(&self) -> Option<&[String]> {
        match self {
            Self::Set { path, .. } | Self::Remove { path } => Some(path),
            Self::SetProfiles(_) | Self::ResetAll => None,
        }
    }
}

/// Splits a dotted option path (`"font.size"`) into a [`JsonPath`].
pub fn parse_path(dotted: &str) -> JsonPath {
    dotted.split('.').map(str::to_owned).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// `config.json` is not valid JSON; nothing is written.
    Syntax {
        line: usize,
        column: usize,
        message: String,
    },
    /// The root of `config.json` is not an object.
    NotObject,
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax {
                line,
                column,
                message,
            } => write!(f, "config.json syntax error at {line}:{column}: {message}"),
            Self::NotObject => f.write_str("config.json root is not a JSON object"),
        }
    }
}

impl std::error::Error for PatchError {}

/// Default value of every key, as `Config::default()` serializes it.
fn defaults() -> &'static Value {
    static DEFAULTS: OnceLock<Value> = OnceLock::new();
    DEFAULTS.get_or_init(|| serde_json::to_value(Config::default()).unwrap_or(Value::Null))
}

/// Default value at `path`, `None` when the default tree has no such key
/// (keybinding overrides, for instance).
pub fn default_at(path: &[String]) -> Option<&'static Value> {
    path.iter()
        .try_fold(defaults(), |node, key| node.as_object()?.get(key))
}

/// The document written when `config.json` does not exist or is reset.
pub fn empty_document() -> Value {
    let mut root = Map::new();
    root.insert("version".to_owned(), Value::from(CONFIG_VERSION));
    Value::Object(root)
}

/// Applies patches to the parsed config.json tree. Pure; tested without disk.
pub fn apply(root: &mut Value, patches: &[ConfigPatch]) -> Result<(), PatchError> {
    if !root.is_object() {
        return Err(PatchError::NotObject);
    }
    for patch in patches {
        match patch {
            ConfigPatch::Set { path, value } => set(root, path, value.clone()),
            ConfigPatch::Remove { path } => {
                remove(root, path);
            }
            ConfigPatch::SetProfiles(profiles) => {
                let path = ["profiles".to_owned()];
                if profiles.is_empty() {
                    remove(root, &path);
                } else {
                    set(root, &path, Value::Array(profiles.clone()));
                }
            }
            ConfigPatch::ResetAll => {
                let kept = root.get("extensions").cloned();
                *root = empty_document();
                if let Some(extensions) = kept {
                    root["extensions"] = extensions;
                }
            }
        }
    }
    Ok(())
}

/// Applies patches to the text of `config.json` (`None` = the file does not
/// exist) and returns the new text: 2-space indentation and a final newline.
pub fn apply_to_text(current: Option<&str>, patches: &[ConfigPatch]) -> Result<String, PatchError> {
    let mut root = match current {
        None => empty_document(),
        Some(text) => serde_json::from_str::<Value>(text).map_err(|err| PatchError::Syntax {
            line: err.line(),
            column: err.column(),
            message: err.to_string(),
        })?,
    };
    apply(&mut root, patches)?;
    let mut text = serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_owned());
    text.push('\n');
    Ok(text)
}

/// Sets `path` to `value`, creating (or replacing non-object) intermediate
/// objects. New keys go at the end of their object.
fn set(root: &mut Value, path: &[String], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut node = root;
    for key in parents {
        let Value::Object(map) = node else { return };
        let child = map
            .entry(key.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        if !child.is_object() {
            *child = Value::Object(Map::new());
        }
        node = child;
    }
    if let Value::Object(map) = node {
        map.insert(last.clone(), value);
    }
}

/// Removes `path`; a parent object left empty is removed too. Returns whether
/// `node` is now an empty object.
fn remove(node: &mut Value, path: &[String]) -> bool {
    let Value::Object(map) = node else {
        return false;
    };
    match path {
        [] => false,
        [key] => {
            map.shift_remove(key);
            map.is_empty()
        }
        [key, rest @ ..] => {
            if let Some(child) = map.get_mut(key)
                && remove(child, rest)
            {
                map.shift_remove(key);
            }
            map.is_empty()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(dotted: &str) -> JsonPath {
        parse_path(dotted)
    }

    #[test]
    fn set_keeps_user_key_order() {
        let text = "{\n  \"theme\": \"Nord\",\n  \"font\": { \"size\": 12, \"family\": \"Iosevka\" },\n  \"version\": 1\n}";
        let out = apply_to_text(
            Some(text),
            &[ConfigPatch::Set {
                path: p("font.size"),
                value: json!(15),
            }],
        )
        .unwrap();
        let theme = out.find("\"theme\"").unwrap();
        let font = out.find("\"font\"").unwrap();
        let version = out.find("\"version\"").unwrap();
        assert!(theme < font && font < version, "{out}");
        assert!(out.find("\"size\": 15").unwrap() < out.find("\"family\"").unwrap());
        assert!(out.ends_with("}\n"));
        assert!(out.contains("\n  \"theme\""), "2-space indent: {out}");
    }

    #[test]
    fn new_keys_go_last_in_their_object() {
        let mut root = json!({ "font": { "size": 12 }, "theme": "Nord" });
        apply(
            &mut root,
            &[
                ConfigPatch::Set {
                    path: p("font.family"),
                    value: json!("Iosevka"),
                },
                ConfigPatch::Set {
                    path: p("padding"),
                    value: json!(8.0),
                },
            ],
        )
        .unwrap();
        let font: Vec<_> = root["font"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(font, ["size", "family"]);
        let keys: Vec<_> = root.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["font", "theme", "padding"]);
    }

    #[test]
    fn value_equal_to_default_removes_key() {
        let default_size = default_at(&p("font.size")).unwrap().clone();
        let patch = ConfigPatch::for_value(p("font.size"), default_size);
        assert_eq!(
            patch,
            ConfigPatch::Remove {
                path: p("font.size")
            }
        );
        assert!(matches!(
            ConfigPatch::for_value(p("font.size"), json!(99.5)),
            ConfigPatch::Set { .. }
        ));
        // `null` for a default `null` (font.family) removes too.
        assert!(matches!(
            ConfigPatch::for_value(p("font.family"), Value::Null),
            ConfigPatch::Remove { .. }
        ));
        // A keybinding override has no default: `null` disables it.
        assert!(matches!(
            ConfigPatch::for_value(p("keybindings.windows.new_tab"), Value::Null),
            ConfigPatch::Set { .. }
        ));
    }

    #[test]
    fn remove_cleans_up_empty_objects() {
        let mut root = json!({ "version": 1, "font": { "size": 14 }, "theme": "Nord" });
        apply(
            &mut root,
            &[ConfigPatch::Remove {
                path: p("font.size"),
            }],
        )
        .unwrap();
        assert_eq!(root, json!({ "version": 1, "theme": "Nord" }));

        let mut root = json!({ "keybindings": { "windows": { "new_tab": null } } });
        apply(
            &mut root,
            &[ConfigPatch::Remove {
                path: p("keybindings.windows.new_tab"),
            }],
        )
        .unwrap();
        assert_eq!(root, json!({}));
    }

    #[test]
    fn remove_missing_key_is_noop() {
        let mut root = json!({ "theme": "Nord" });
        apply(
            &mut root,
            &[ConfigPatch::Remove {
                path: p("font.size"),
            }],
        )
        .unwrap();
        assert_eq!(root, json!({ "theme": "Nord" }));
    }

    #[test]
    fn missing_file_is_created_with_version() {
        let out = apply_to_text(
            None,
            &[ConfigPatch::Set {
                path: p("theme"),
                value: json!("Nord"),
            }],
        )
        .unwrap();
        assert_eq!(out, "{\n  \"version\": 1,\n  \"theme\": \"Nord\"\n}\n");
    }

    #[test]
    fn syntax_error_is_rejected() {
        let err = apply_to_text(
            Some("{ \"theme\": \"Nord\",, }"),
            &[ConfigPatch::Set {
                path: p("padding"),
                value: json!(8),
            }],
        )
        .unwrap_err();
        assert!(matches!(err, PatchError::Syntax { line: 1, .. }), "{err}");
        assert_eq!(
            apply(&mut json!([1, 2]), &[ConfigPatch::ResetAll]),
            Err(PatchError::NotObject)
        );
    }

    #[test]
    fn set_replaces_non_object_parent() {
        let mut root = json!({ "font": 12 });
        apply(
            &mut root,
            &[ConfigPatch::Set {
                path: p("font.size"),
                value: json!(14),
            }],
        )
        .unwrap();
        assert_eq!(root, json!({ "font": { "size": 14 } }));
    }

    #[test]
    fn migrate_reset_all_keeps_the_extensions() {
        let mut root = json!({ "theme": "Nord", "extensions": { "api": true } });
        apply(&mut root, &[ConfigPatch::ResetAll]).unwrap();
        assert_eq!(root, json!({ "version": 1, "extensions": { "api": true } }));
    }

    #[test]
    fn set_profiles_and_reset_all() {
        let mut root = json!({ "theme": "Nord", "profiles": [{ "name": "a" }] });
        apply(
            &mut root,
            &[ConfigPatch::SetProfiles(vec![
                json!({ "name": "b", "command": "bash" }),
            ])],
        )
        .unwrap();
        assert_eq!(
            root["profiles"],
            json!([{ "name": "b", "command": "bash" }])
        );
        apply(&mut root, &[ConfigPatch::SetProfiles(Vec::new())]).unwrap();
        assert!(root.get("profiles").is_none());

        apply(&mut root, &[ConfigPatch::ResetAll]).unwrap();
        assert_eq!(root, json!({ "version": 1 }));
    }
}
