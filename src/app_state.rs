//! `data_dir/state.json` (SPEC 12): local state of this machine, not
//! preferences (so it is never exported): what was seen or done once.
//!
//! Read once at startup; a missing or invalid file is the default (the
//! invalid one with a warning), it never blocks startup. Written atomically
//! with [`JsonWriter`] on a short-lived thread, never on the UI thread.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::persist::JsonWriter;

/// Format version of `state.json`.
pub const STATE_VERSION: u32 = 1;

/// Contents of `state.json`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub version: u32,
    /// The welcome screen was dismissed once.
    pub welcome_seen: bool,
    /// The extensions in use were kept when updating to v1.16.0 (SPEC 42).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub extensions_migrated: bool,
    /// The offer of Language Servers over the code was dismissed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lsp_hint_dismissed: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            welcome_seen: false,
            extensions_migrated: false,
            lsp_hint_dismissed: false,
        }
    }
}

impl AppState {
    /// Parses `state.json`; an invalid file is the default, with a warning.
    pub fn parse(text: &str) -> Self {
        match serde_json::from_str::<AppState>(text) {
            Ok(state) => state,
            Err(err) => {
                log::warn!("state.json: {err}; using the defaults");
                Self::default()
            }
        }
    }

    /// Reads `path`; a missing file is the default.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                log::warn!("state.json: cannot read {}: {err}", path.display());
                Self::default()
            }
        }
    }

    /// Writes `self` to `path` atomically, off the calling thread.
    pub fn save_in_background(&self, path: PathBuf) {
        let json = match serde_json::to_string_pretty(self) {
            Ok(json) => json,
            Err(err) => {
                log::error!("state.json: cannot serialize: {err}");
                return;
            }
        };
        let spawned = std::thread::Builder::new()
            .name("state-writer".to_owned())
            .spawn(move || {
                if let Err(err) = JsonWriter::new().write(&path, &json) {
                    log::warn!("state.json: cannot write {}: {err}", path.display());
                }
            });
        if let Err(err) = spawned {
            log::warn!("state.json: cannot start the writer thread: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_partial_files_fall_back_to_defaults() {
        assert_eq!(AppState::parse("{ nope"), AppState::default());
        assert_eq!(AppState::parse("[1, 2]"), AppState::default());
        assert_eq!(
            AppState::parse(r#"{ "welcome_seen": "yes" }"#),
            AppState::default()
        );
        let partial = AppState::parse(r#"{ "welcome_seen": true }"#);
        assert!(partial.welcome_seen);
        assert_eq!(partial.version, STATE_VERSION);
        // Unknown keys (a newer xlr8) are ignored.
        assert!(AppState::parse(r#"{ "welcome_seen": true, "later": 1 }"#).welcome_seen);
    }

    #[test]
    fn missing_file_is_the_default_and_saves_round_trip() {
        let dir = std::env::temp_dir().join(format!("xlr8-state-{}", std::process::id()));
        let path = dir.join("state.json");
        let _ = std::fs::remove_file(&path);
        assert_eq!(AppState::load(&path), AppState::default());
        let seen = AppState {
            welcome_seen: true,
            ..AppState::default()
        };
        JsonWriter::new()
            .write(&path, &serde_json::to_string_pretty(&seen).unwrap())
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""welcome_seen": true"#), "{text}");
        assert_eq!(AppState::load(&path), seen);
        let _ = std::fs::remove_dir_all(dir);
    }
}
