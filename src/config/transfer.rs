//! Export and import of all settings as one `xlr8-settings.json` (SPEC 04):
//! `{ "format": 2, "app_version": "0.10.0", "config": <config.json as is>,
//! "themes": [<each theme of themes/>], "history": <history.json>,
//! "stats": <stats.json>, "ai_usage": <ai_usage.json> }`. `history`,
//! `stats` (SPEC 09) and `ai_usage` (SPEC 12, exported with the statistics)
//! are optional; format 1 bundles (without them) are still accepted.
//!
//! Import validates everything before writing anything. Replaced files are
//! kept as `.bak` and every write is atomic. The imported history is merged
//! with the local one; the imported statistics replace the local ones. If
//! xlr8 is open, its watcher applies the config and its history store
//! notices the changed files before its next write.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::init::write_atomic;
use super::paths::Paths;
use super::theme::parse_theme;
use super::{ConfigError, ConfigWarning, parse_config};
use crate::history::History;
use crate::history::stats::Stats;

/// Current bundle format.
pub const SETTINGS_FORMAT: u32 = 2;
/// Oldest bundle format still imported.
pub const MIN_SETTINGS_FORMAT: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct SettingsBundle {
    pub format: u32,
    pub app_version: String,
    /// `config.json` as is.
    pub config: Value,
    pub themes: Vec<Value>,
    /// `history.json` as is (format 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Value>,
    /// `stats.json` as is (format 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<Value>,
    /// `ai_usage.json` as is (SPEC 12), with the statistics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_usage: Option<Value>,
}

#[derive(Debug)]
pub enum TransferError {
    Io(PathBuf, io::Error),
    /// A file is not valid JSON.
    Syntax(ConfigError),
    /// Valid JSON with the wrong content.
    Invalid(String),
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, err) => write!(f, "{}: {err}", path.display()),
            Self::Syntax(err) => write!(f, "{err}"),
            Self::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for TransferError {}

#[derive(Debug)]
pub struct ExportReport {
    pub path: PathBuf,
    pub themes: usize,
    /// Theme, history or stats files left out (invalid JSON or without a
    /// `name`).
    pub skipped: Vec<String>,
    pub history: bool,
    pub stats: bool,
}

/// What an export includes besides config and themes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportOptions {
    pub history: bool,
    pub stats: bool,
}

impl ExportOptions {
    /// `--export-settings`: everything that exists (SPEC 09 behavior).
    pub const ALL: ExportOptions = ExportOptions {
        history: true,
        stats: true,
    };
}

/// What importing a bundle would do, computed without writing (SPEC 10).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportPreview {
    pub has_config: bool,
    pub themes: Vec<String>,
    /// User themes that will be replaced.
    pub overwrites: Vec<String>,
    pub history: bool,
    pub stats: bool,
    pub warnings: Vec<ConfigWarning>,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub written: Vec<PathBuf>,
    pub backups: Vec<PathBuf>,
    /// Field warnings of the imported files: printed, never fatal.
    pub warnings: Vec<ConfigWarning>,
}

/// Writes `config.json` (or `{ "version": 1 }` when missing), every valid
/// theme of `themes/` and, as `options` asks, history and statistics to
/// `out`. A `config.json` with a syntax error aborts.
pub fn export(
    paths: &Paths,
    out: &Path,
    options: ExportOptions,
) -> Result<ExportReport, TransferError> {
    let config_file = paths.config_file();
    let mut config = match std::fs::read_to_string(&config_file) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|err| TransferError::Syntax(ConfigError::syntax(config_file, &err)))?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => json!({ "version": 1 }),
        Err(err) => return Err(TransferError::Io(config_file, err)),
    };

    // Remote access is this machine's own decision (SPEC 29).
    if let Some(object) = config.as_object_mut() {
        object.shift_remove("remote");
    }

    let mut themes = Vec::new();
    let mut skipped = Vec::new();
    for path in theme_files(&paths.themes_dir())? {
        let name = file_label(&path);
        let parsed = std::fs::read_to_string(&path)
            .map_err(|err| err.to_string())
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
        match parsed {
            Ok(value) if theme_name(&value).is_some() => themes.push(value),
            Ok(_) => skipped.push(format!("{name}: no \"name\"")),
            Err(err) => skipped.push(format!("{name}: {err}")),
        }
    }

    let history = if options.history {
        read_data_file(&paths.history_file(), "history.json", &mut skipped)?
    } else {
        None
    };
    let stats = if options.stats {
        read_data_file(&paths.stats_file(), "stats.json", &mut skipped)?
    } else {
        None
    };
    let ai_usage = if options.stats {
        read_data_file(&paths.ai_usage_file(), "ai_usage.json", &mut skipped)?
    } else {
        None
    };

    let bundle = SettingsBundle {
        format: SETTINGS_FORMAT,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        config,
        themes,
        history,
        stats,
        ai_usage,
    };
    write_atomic(out, &pretty(&bundle)?)
        .map_err(|err| TransferError::Io(out.to_path_buf(), err))?;
    Ok(ExportReport {
        path: out.to_path_buf(),
        themes: bundle.themes.len(),
        skipped,
        history: bundle.history.is_some(),
        stats: bundle.stats.is_some(),
    })
}

/// A data file (`history.json`, `stats.json`) as JSON: `None` when missing;
/// invalid JSON is left out with a note in `skipped`.
fn read_data_file(
    path: &Path,
    label: &str,
    skipped: &mut Vec<String>,
) -> Result<Option<Value>, TransferError> {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(value) => Ok(Some(value)),
            Err(err) => {
                skipped.push(format!("{label}: {err}"));
                Ok(None)
            }
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(TransferError::Io(path.to_path_buf(), err)),
    }
}

/// A bundle checked and ready to write.
struct Validated {
    config_text: Vec<u8>,
    themes: Vec<(String, Vec<u8>)>,
    history_text: Option<String>,
    stats_text: Option<String>,
    ai_usage_text: Option<String>,
    warnings: Vec<ConfigWarning>,
}

/// Checks the bundle at `src` (and reads the local history it merges
/// with). Never writes.
fn validate(paths: &Paths, src: &Path) -> Result<Validated, TransferError> {
    let text =
        std::fs::read_to_string(src).map_err(|err| TransferError::Io(src.to_path_buf(), err))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|err| TransferError::Syntax(ConfigError::syntax(src.to_path_buf(), &err)))?;
    let format = value.get("format").and_then(Value::as_u64);
    match format {
        Some(f) if (u64::from(MIN_SETTINGS_FORMAT)..=u64::from(SETTINGS_FORMAT)).contains(&f) => {}
        Some(f) if f > u64::from(SETTINGS_FORMAT) => {
            return Err(TransferError::Invalid(format!(
                "format {f} was written by a newer xlr8 (supported: {SETTINGS_FORMAT})"
            )));
        }
        _ => {
            return Err(TransferError::Invalid(format!(
                "not an xlr8 settings file: expected \"format\": {MIN_SETTINGS_FORMAT} to {SETTINGS_FORMAT}"
            )));
        }
    }
    let bundle: SettingsBundle = serde_json::from_value(value)
        .map_err(|err| TransferError::Invalid(format!("invalid settings file: {err}")))?;
    if !bundle.config.is_object() {
        return Err(TransferError::Invalid(
            "\"config\" must be an object".to_owned(),
        ));
    }
    let mut warnings_out: Vec<ConfigWarning> = Vec::new();
    // A bundle never turns Remote on: the local block stays as it is.
    let mut config = bundle.config.clone();
    if let Some(object) = config.as_object_mut() {
        object.shift_remove("remote");
        let mut local = std::fs::read_to_string(paths.config_file())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_default();
        // The extensions stay too when the bundle does not have them, as the
        // ones made before v1.16.0.
        for key in ["remote", "extensions"] {
            if !object.contains_key(key)
                && let Some(value) = local.get_mut(key).map(Value::take)
            {
                object.insert(key.to_owned(), value);
            }
        }
    }
    let config_text = pretty(&config)?;
    let mut warnings = Vec::new();
    let imported_config = parse_config(&String::from_utf8_lossy(&config_text), &mut warnings)
        .map_err(|err| TransferError::Invalid(format!("invalid \"config\": {err}")))?;
    let max_entries = imported_config.history.max_entries;
    warnings_out.extend(
        warnings
            .into_iter()
            .map(|w| ConfigWarning::new(prefixed("config.json", &w.path), w.message)),
    );

    let mut themes = Vec::new();
    for (i, theme) in bundle.themes.iter().enumerate() {
        let Some(name) = theme_name(theme) else {
            return Err(TransferError::Invalid(format!(
                "theme {} has no \"name\"; nothing was imported",
                i + 1
            )));
        };
        if themes
            .iter()
            .any(|(other, _): &(String, Vec<u8>)| other.eq_ignore_ascii_case(name))
        {
            return Err(TransferError::Invalid(format!(
                "two themes are named {name:?}; nothing was imported"
            )));
        }
        let text = pretty(theme)?;
        let mut warnings = Vec::new();
        parse_theme(&String::from_utf8_lossy(&text), &mut warnings)
            .map_err(|err| TransferError::Invalid(format!("theme {name:?}: {err}")))?;
        let file = format!("themes/{}.json", slug(name));
        warnings_out.extend(
            warnings
                .into_iter()
                .map(|w| ConfigWarning::new(prefixed(&file, &w.path), w.message)),
        );
        themes.push((name.to_owned(), text));
    }

    // History: merged with the local one (sum of counts, latest use, merged
    // projects, trimmed to the imported `max_entries`).
    let history_text = match &bundle.history {
        Some(value) => {
            let imported = History::from_json(&value.to_string(), max_entries)
                .map_err(|err| TransferError::Invalid(format!("invalid \"history\": {err}")))?;
            let local_file = paths.history_file();
            let mut merged = match std::fs::read_to_string(&local_file) {
                Ok(text) => History::from_json(&text, max_entries).unwrap_or_else(|err| {
                    warnings_out.push(ConfigWarning::new(
                        "history.json",
                        format!("local file is not valid ({err}); replaced by the imported one"),
                    ));
                    History::new(max_entries)
                }),
                Err(err) if err.kind() == io::ErrorKind::NotFound => History::new(max_entries),
                Err(err) => return Err(TransferError::Io(local_file, err)),
            };
            merged.merge(
                imported.entries().to_vec(),
                crate::history::unix_secs(std::time::SystemTime::now()),
            );
            Some(merged.to_json())
        }
        None => None,
    };
    // Statistics: replace the local ones (kept as `stats.json.bak`).
    let stats_text = match &bundle.stats {
        Some(value) => {
            let stats = Stats::from_json(&value.to_string())
                .map_err(|err| TransferError::Invalid(format!("invalid \"stats\": {err}")))?;
            Some(stats.to_json())
        }
        None => None,
    };

    // AI usage: replaces the local one, like the statistics.
    let ai_usage_text = match &bundle.ai_usage {
        Some(value) => Some(
            crate::history::ai_usage::AiStats::from_json(&value.to_string())
                .ok_or_else(|| TransferError::Invalid("invalid \"ai_usage\"".to_owned()))?
                .to_json(),
        ),
        None => None,
    };

    Ok(Validated {
        config_text,
        themes,
        history_text,
        stats_text,
        ai_usage_text,
        warnings: warnings_out,
    })
}

/// What importing `src` would do; reads but never writes.
pub fn inspect(paths: &Paths, src: &Path) -> Result<ImportPreview, TransferError> {
    let v = validate(paths, src)?;
    let existing: Vec<String> = theme_files(&paths.themes_dir())?
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .filter_map(|v| theme_name(&v).map(str::to_owned))
        .collect();
    let themes: Vec<String> = v.themes.iter().map(|(name, _)| name.clone()).collect();
    let overwrites = themes
        .iter()
        .filter(|name| existing.iter().any(|e| e.eq_ignore_ascii_case(name)))
        .cloned()
        .collect();
    Ok(ImportPreview {
        has_config: true,
        themes,
        overwrites,
        history: v.history_text.is_some(),
        stats: v.stats_text.is_some(),
        warnings: v.warnings,
    })
}

/// Imports the bundle at `src`. Nothing is written unless the whole bundle
/// is valid (syntax, `format`, config object, every theme with a `name`).
/// Then `config.json` is kept as `config.json.bak` and replaced; each theme
/// goes to `themes/<slug(name)>.json`, and the file at that path or with that
/// `name` is kept as `.bak`.
pub fn import(paths: &Paths, src: &Path) -> Result<ImportReport, TransferError> {
    // 1. Validate everything.
    let Validated {
        config_text,
        themes,
        history_text,
        stats_text,
        ai_usage_text,
        warnings,
    } = validate(paths, src)?;
    let mut report = ImportReport {
        warnings,
        ..ImportReport::default()
    };

    // 2. Write: themes first, config.json last (one reload when xlr8 is open).
    let themes_dir = paths.themes_dir();
    std::fs::create_dir_all(&themes_dir)
        .map_err(|err| TransferError::Io(themes_dir.clone(), err))?;
    let existing = theme_files(&themes_dir)?;
    for (name, text) in &themes {
        let target = themes_dir.join(format!("{}.json", slug(name)));
        for path in &existing {
            let same_name = std::fs::read_to_string(path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .is_some_and(|v| theme_name(&v).is_some_and(|n| n.eq_ignore_ascii_case(name)));
            if path != &target && same_name && path.exists() {
                report.backups.push(move_to_backup(path)?);
            }
        }
        if target.exists() {
            report.backups.push(copy_to_backup(&target)?);
        }
        write_atomic(&target, text).map_err(|err| TransferError::Io(target.clone(), err))?;
        report.written.push(target);
    }
    if history_text.is_some() || stats_text.is_some() || ai_usage_text.is_some() {
        std::fs::create_dir_all(&paths.data_dir)
            .map_err(|err| TransferError::Io(paths.data_dir.clone(), err))?;
    }
    if let Some(text) = &history_text {
        let file = paths.history_file();
        write_atomic(&file, text.as_bytes()).map_err(|err| TransferError::Io(file.clone(), err))?;
        report.written.push(file);
    }
    if let Some(text) = &stats_text {
        let file = paths.stats_file();
        if file.exists() {
            report.backups.push(copy_to_backup(&file)?);
        }
        write_atomic(&file, text.as_bytes()).map_err(|err| TransferError::Io(file.clone(), err))?;
        report.written.push(file);
    }
    if let Some(text) = &ai_usage_text {
        let file = paths.ai_usage_file();
        if file.exists() {
            report.backups.push(copy_to_backup(&file)?);
        }
        write_atomic(&file, text.as_bytes()).map_err(|err| TransferError::Io(file.clone(), err))?;
        report.written.push(file);
    }
    let config_file = paths.config_file();
    if config_file.exists() {
        report.backups.push(copy_to_backup(&config_file)?);
    }
    write_atomic(&config_file, &config_text)
        .map_err(|err| TransferError::Io(config_file.clone(), err))?;
    report.written.push(config_file);
    Ok(report)
}

/// File name for a theme: lower case, letters and digits, `-` between words.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("theme");
    }
    out
}

/// Non-empty `"name"` of a theme value.
fn theme_name(value: &Value) -> Option<&str> {
    value
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
}

/// `themes/*.json`, sorted; empty when the directory does not exist.
fn theme_files(dir: &Path) -> Result<Vec<PathBuf>, TransferError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(TransferError::Io(dir.to_path_buf(), err)),
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    Ok(files)
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    PathBuf::from(name)
}

/// Copies `path` to `<path>.bak` (the original stays until it is replaced).
fn copy_to_backup(path: &Path) -> Result<PathBuf, TransferError> {
    let bak = backup_path(path);
    std::fs::copy(path, &bak).map_err(|err| TransferError::Io(bak.clone(), err))?;
    Ok(bak)
}

/// Renames `path` to `<path>.bak`: it no longer counts as a theme.
fn move_to_backup(path: &Path) -> Result<PathBuf, TransferError> {
    let bak = backup_path(path);
    std::fs::rename(path, &bak).map_err(|err| TransferError::Io(bak.clone(), err))?;
    Ok(bak)
}

fn pretty(value: &impl Serialize) -> Result<Vec<u8>, TransferError> {
    let mut text = serde_json::to_vec_pretty(value)
        .map_err(|err| TransferError::Invalid(format!("cannot serialize: {err}")))?;
    text.push(b'\n');
    Ok(text)
}

fn prefixed(file: &str, path: &str) -> String {
    if path.is_empty() {
        file.to_owned()
    } else {
        format!("{file}: {path}")
    }
}

fn file_label(path: &Path) -> String {
    format!(
        "themes/{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn paths_in(dir: &Path) -> Paths {
        Paths {
            config_dir: dir.join("xlr8"),
            data_dir: dir.join("data"),
        }
    }

    fn read_json(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json")
    }

    /// Every file under `dir` (relative paths), sorted.
    fn listing(dir: &Path) -> Vec<String> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if path.is_dir() {
                    walk(base, &path, out);
                } else if let Ok(rel) = path.strip_prefix(base) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Catppuccin Mocha"), "catppuccin-mocha");
        assert_eq!(slug("  xlr8 Dark!! "), "xlr8-dark");
        assert_eq!(slug("***"), "theme");
    }

    #[test]
    fn export_then_import_round_trips() {
        let root = temp_dir("transfer-roundtrip");
        let from = paths_in(&root.join("a"));
        write(
            &from.config_file(),
            r#"{ "version": 1, "theme": "Mine", "padding": 8 }"#,
        );
        write(
            &from.themes_dir().join("mine.json"),
            r##"{ "name": "Mine", "background": "#101010" }"##,
        );
        write(
            &from.themes_dir().join("other.json"),
            r#"{ "name": "Other Theme", "variant": "light" }"#,
        );
        write(&from.themes_dir().join("broken.json"), "{ nope");

        let bundle = root.join("s.json");
        let report = export(&from, &bundle, ExportOptions::ALL).expect("export");
        assert_eq!(report.themes, 2);
        assert_eq!(report.skipped.len(), 1);
        let exported = read_json(&bundle);
        assert_eq!(exported["format"], 2);
        // No history or stats files: the keys are left out.
        assert!(exported.get("history").is_none());
        assert!(exported.get("stats").is_none());
        assert_eq!(exported["app_version"], env!("CARGO_PKG_VERSION"));

        let to = paths_in(&root.join("b"));
        let report = import(&to, &bundle).expect("import");
        assert!(report.backups.is_empty());
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(read_json(&to.config_file()), read_json(&from.config_file()));
        assert_eq!(
            read_json(&to.themes_dir().join("mine.json")),
            read_json(&from.themes_dir().join("mine.json"))
        );
        assert_eq!(
            read_json(&to.themes_dir().join("other-theme.json")),
            read_json(&from.themes_dir().join("other.json"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_options_choose_history_and_stats() {
        let root = temp_dir("transfer-options");
        let paths = paths_in(&root);
        write(&paths.config_file(), r#"{ "version": 1 }"#);
        write(&paths.history_file(), &History::new(100).to_json());
        write(&paths.stats_file(), &Stats::default().to_json());
        let out = root.join("s.json");
        let report = export(&paths, &out, ExportOptions::default()).expect("export");
        assert!(!report.history && !report.stats);
        let bundle = read_json(&out);
        assert!(bundle.get("history").is_none() && bundle.get("stats").is_none());
        let report = export(
            &paths,
            &out,
            ExportOptions {
                history: true,
                stats: true,
            },
        )
        .expect("export");
        assert!(report.history && report.stats);
        let bundle = read_json(&out);
        assert!(bundle.get("history").is_some() && bundle.get("stats").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_never_includes_state_json() {
        let root = temp_dir("transfer-state");
        let paths = paths_in(&root);
        write(&paths.config_file(), r#"{ "version": 1 }"#);
        write(
            &paths.state_file(),
            r#"{ "version": 1, "welcome_seen": true }"#,
        );
        let out = root.join("s.json");
        export(&paths, &out, ExportOptions::ALL).expect("export");
        let text = std::fs::read_to_string(&out).expect("bundle");
        assert!(!text.contains("welcome_seen"), "{text}");
        assert!(read_json(&out).get("state").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn inspect_reports_overwrites_and_writes_nothing() {
        let root = temp_dir("transfer-inspect");
        let from = paths_in(&root.join("a"));
        write(&from.config_file(), r#"{ "version": 1, "padding": 8 }"#);
        write(
            &from.themes_dir().join("mine.json"),
            r#"{ "name": "Mine" }"#,
        );
        write(
            &from.themes_dir().join("new.json"),
            r#"{ "name": "Brand New" }"#,
        );
        let bundle = root.join("s.json");
        export(&from, &bundle, ExportOptions::default()).expect("export");

        let to = paths_in(&root.join("b"));
        write(&to.config_file(), r#"{ "version": 1 }"#);
        write(&to.themes_dir().join("x.json"), r#"{ "name": "MINE" }"#);
        let before = listing(&root.join("b"));
        let preview = inspect(&to, &bundle).expect("inspect");
        assert!(preview.has_config);
        assert_eq!(preview.themes.len(), 2);
        assert_eq!(preview.overwrites, ["Mine"]);
        assert!(!preview.history && !preview.stats);
        assert_eq!(listing(&root.join("b")), before, "nothing written");
        assert_eq!(
            std::fs::read_to_string(to.config_file()).unwrap(),
            r#"{ "version": 1 }"#
        );
        // An invalid bundle is an error, not a preview.
        write(&root.join("bad.json"), r#"{ "format": 99 }"#);
        assert!(inspect(&to, &root.join("bad.json")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_without_config_uses_version_only() {
        let root = temp_dir("transfer-empty");
        let paths = paths_in(&root);
        let out = root.join("s.json");
        export(&paths, &out, ExportOptions::ALL).expect("export");
        let bundle = read_json(&out);
        assert_eq!(bundle["config"], json!({ "version": 1 }));
        assert_eq!(bundle["themes"], json!([]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_aborts_on_config_syntax_error() {
        let root = temp_dir("transfer-syntax");
        let paths = paths_in(&root);
        write(&paths.config_file(), "{ \"padding\": }");
        let out = root.join("s.json");
        assert!(matches!(
            export(&paths, &out, ExportOptions::ALL),
            Err(TransferError::Syntax(_))
        ));
        assert!(!out.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_bundle_writes_nothing() {
        let root = temp_dir("transfer-invalid");
        let paths = paths_in(&root.join("cfg"));
        write(&paths.config_file(), "{ \"padding\": 2 }");
        let before = listing(&root.join("cfg"));
        let bundle = root.join("bad.json");
        for text in [
            r#"{ "format": 1, "app_version": "0.5.0", "config": {}, "themes": [ { "name": "Ok" }, { "variant": "dark" } ] }"#,
            r#"{ "format": 3, "app_version": "9.0.0", "config": {}, "themes": [] }"#,
            r#"{ "format": 0, "app_version": "0.1.0", "config": {}, "themes": [] }"#,
            r#"{ "format": 2, "app_version": "0.10.0", "config": {}, "themes": [], "history": { "version": 9, "entries": [] } }"#,
            r#"{ "format": 2, "app_version": "0.10.0", "config": {}, "themes": [], "history": [] }"#,
            r#"{ "format": 2, "app_version": "0.10.0", "config": {}, "themes": [], "stats": { "version": 1, "totals": 3 } }"#,
            r#"{ "config": {}, "themes": [] }"#,
            r#"{ "format": 1, "app_version": "0.5.0", "config": [], "themes": [] }"#,
            r#"{ "format": 1, "app_version": "0.5.0", "config": {}, "themes": [ { "name": "A" }, { "name": "a" } ] }"#,
            "{ not json",
        ] {
            std::fs::write(&bundle, text).expect("write bundle");
            assert!(import(&paths, &bundle).is_err(), "{text}");
            assert_eq!(listing(&root.join("cfg")), before, "{text}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_over_existing_config_keeps_a_backup() {
        let root = temp_dir("transfer-bak");
        let paths = paths_in(&root);
        write(&paths.config_file(), "{ \"padding\": 2 }");
        let bundle = root.join("s.json");
        std::fs::write(
            &bundle,
            r#"{ "format": 1, "app_version": "0.5.0", "config": { "padding": 9 }, "themes": [] }"#,
        )
        .expect("write bundle");
        let report = import(&paths, &bundle).expect("import");
        let bak = paths.config_dir.join("config.json.bak");
        assert_eq!(report.backups, std::slice::from_ref(&bak));
        assert_eq!(
            std::fs::read_to_string(&bak).expect("bak"),
            "{ \"padding\": 2 }"
        );
        assert_eq!(read_json(&paths.config_file())["padding"], 9);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn imported_theme_backs_up_files_with_its_name_or_path() {
        let root = temp_dir("transfer-theme-bak");
        let paths = paths_in(&root);
        // Same name, different file: moved away so it no longer counts.
        write(
            &paths.themes_dir().join("old-copy.json"),
            r#"{ "name": "dracula" }"#,
        );
        // Same path as the imported theme: kept as .bak and replaced.
        write(
            &paths.themes_dir().join("dracula.json"),
            r#"{ "name": "Something Else" }"#,
        );
        let bundle = root.join("s.json");
        std::fs::write(
            &bundle,
            r##"{ "format": 1, "app_version": "0.5.0", "config": {}, "themes": [ { "name": "Dracula", "background": "#282a36" } ] }"##,
        )
        .expect("write bundle");
        let report = import(&paths, &bundle).expect("import");
        assert_eq!(report.backups.len(), 2, "{:?}", report.backups);
        assert_eq!(
            listing(&paths.themes_dir()),
            ["dracula.json", "dracula.json.bak", "old-copy.json.bak"]
        );
        assert_eq!(
            read_json(&paths.themes_dir().join("dracula.json"))["name"],
            "Dracula"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn field_warnings_do_not_abort_the_import() {
        let root = temp_dir("transfer-warn");
        let paths = paths_in(&root);
        let bundle = root.join("s.json");
        std::fs::write(
            &bundle,
            r#"{ "format": 1, "app_version": "0.5.0", "config": { "padding": 500 }, "themes": [] }"#,
        )
        .expect("write bundle");
        let report = import(&paths, &bundle).expect("import");
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.warnings[0].path, "config.json: padding");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn history_json(entries: &[(&str, u32, u64)]) -> String {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(c, n, t)| json!({ "command": c, "count": n, "last_used": t, "projects": [] }))
            .collect();
        json!({ "version": 1, "entries": entries }).to_string()
    }

    #[test]
    fn export_includes_history_and_stats() {
        let root = temp_dir("transfer-export-data");
        let paths = paths_in(&root);
        write(&paths.history_file(), &history_json(&[("ls", 3, 10)]));
        write(
            &paths.stats_file(),
            r#"{ "version": 1, "totals": { "executed": 7 } }"#,
        );
        let out = root.join("s.json");
        let report = export(&paths, &out, ExportOptions::ALL).expect("export");
        assert!(report.history && report.stats);
        let bundle = read_json(&out);
        assert_eq!(bundle["format"], 2);
        assert_eq!(bundle["history"]["entries"][0]["command"], "ls");
        assert_eq!(bundle["stats"]["totals"]["executed"], 7);

        // A broken data file is left out, not fatal.
        write(&paths.stats_file(), "{ nope");
        let report = export(&paths, &out, ExportOptions::ALL).expect("export");
        assert!(report.history && !report.stats);
        assert_eq!(report.skipped.len(), 1, "{:?}", report.skipped);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_format_1_still_works() {
        let root = temp_dir("transfer-format1");
        let paths = paths_in(&root);
        write(&paths.history_file(), &history_json(&[("ls", 1, 1)]));
        let bundle = root.join("s.json");
        std::fs::write(
            &bundle,
            r#"{ "format": 1, "app_version": "0.9.0", "config": { "padding": 3 }, "themes": [] }"#,
        )
        .expect("write bundle");
        let report = import(&paths, &bundle).expect("import");
        assert_eq!(report.written, [paths.config_file()]);
        // Local history untouched.
        assert_eq!(read_json(&paths.history_file())["entries"][0]["count"], 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_merges_history_and_replaces_stats() {
        let root = temp_dir("transfer-format2");
        let paths = paths_in(&root);
        write(
            &paths.history_file(),
            &history_json(&[("ls", 2, 100), ("local-only", 1, 50)]),
        );
        write(
            &paths.stats_file(),
            r#"{ "version": 1, "totals": { "executed": 5 } }"#,
        );
        let bundle = root.join("s.json");
        let text = format!(
            r#"{{ "format": 2, "app_version": "0.10.0", "config": {{}}, "themes": [], "history": {}, "stats": {{ "version": 1, "totals": {{ "executed": 42 }} }} }}"#,
            history_json(&[("ls", 3, 200), ("imported-only", 4, 10)])
        );
        std::fs::write(&bundle, text).expect("write bundle");
        let report = import(&paths, &bundle).expect("import");
        assert!(report.written.contains(&paths.history_file()));
        assert!(report.written.contains(&paths.stats_file()));
        let bak = paths.data_dir.join("stats.json.bak");
        assert!(report.backups.contains(&bak));
        assert_eq!(read_json(&bak)["totals"]["executed"], 5);
        assert_eq!(read_json(&paths.stats_file())["totals"]["executed"], 42);

        let merged = History::from_json(
            &std::fs::read_to_string(paths.history_file()).expect("history"),
            10_000,
        )
        .expect("parse");
        assert_eq!(merged.len(), 3);
        let ls = merged.get("ls").expect("ls");
        assert_eq!((ls.count, ls.last_used), (5, 200));
        assert!(merged.get("local-only").is_some());
        assert!(merged.get("imported-only").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_import_round_trip_with_data() {
        let root = temp_dir("transfer-roundtrip-data");
        let from = paths_in(&root.join("a"));
        write(
            &from.history_file(),
            &history_json(&[("git status", 9, 77)]),
        );
        write(
            &from.stats_file(),
            r#"{ "version": 1, "totals": { "executed": 9, "succeeded": 9 } }"#,
        );
        let bundle = root.join("s.json");
        export(&from, &bundle, ExportOptions::ALL).expect("export");
        let to = paths_in(&root.join("b"));
        import(&to, &bundle).expect("import");
        let h = History::from_json(
            &std::fs::read_to_string(to.history_file()).expect("history"),
            10_000,
        )
        .expect("parse");
        assert_eq!(h.get("git status").expect("entry").count, 9);
        assert_eq!(read_json(&to.stats_file())["totals"]["succeeded"], 9);
        assert!(!to.data_dir.join("stats.json.bak").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_import_without_extensions_keeps_the_local_ones() {
        let dir = temp_dir("extensions");
        let paths = paths_in(&dir);
        let local = r#"{"version":1,"extensions":{"api":true}}"#;
        write(&paths.config_file(), local);
        let out = dir.join("bundle.json");
        export(&paths, &out, ExportOptions::default()).unwrap();
        let mut bundle = read_json(&out);
        assert_eq!(bundle["config"]["extensions"], json!({"api": true}));

        // With its own section, the bundle wins.
        bundle["config"]["extensions"] = json!({"ssh": true});
        write(&out, &bundle.to_string());
        import(&paths, &out).unwrap();
        let config = read_json(&paths.config_file());
        assert_eq!(config["extensions"], json!({"ssh": true}));

        write(&paths.config_file(), local);
        bundle["config"]
            .as_object_mut()
            .unwrap()
            .remove("extensions");
        write(&out, &bundle.to_string());
        import(&paths, &out).unwrap();
        let config = read_json(&paths.config_file());
        assert_eq!(config["extensions"], json!({"api": true}));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remote_never_travels_in_a_bundle() {
        let dir = std::env::temp_dir().join(format!("xlr8-transfer-remote-{}", std::process::id()));
        let paths = Paths {
            config_dir: dir.join("config"),
            data_dir: dir.join("data"),
        };
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::write(
            paths.config_file(),
            r#"{"version":1,"remote":{"enabled":true,"https_port":9000}}"#,
        )
        .unwrap();
        let out = dir.join("bundle.json");
        export(&paths, &out, ExportOptions::default()).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(!text.contains("remote"), "{text}");

        // A bundle that carries the block does not turn Remote on.
        std::fs::write(paths.config_file(), r#"{"version":1}"#).unwrap();
        let mut bundle: Value = serde_json::from_str(&text).unwrap();
        bundle["config"]["remote"] = json!({"enabled": true});
        std::fs::write(&out, bundle.to_string()).unwrap();
        import(&paths, &out).unwrap();
        let written = std::fs::read_to_string(paths.config_file()).unwrap();
        assert!(!written.contains("remote"), "{written}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
