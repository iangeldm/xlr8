//! First run (SPEC 04): on its own `config-init` thread, so startup never
//! waits on disk writes. Creates the config directory and `themes/`, writes
//! the JSON Schemas when their content changed and a minimal `config.json`
//! when there is none. Failures are logged and the app carries on.

use std::io;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use super::paths::Paths;
use super::schema::{
    CODE_THEME_SCHEMA_FILE, CODE_THEME_SCHEMA_JSON, CONFIG_SCHEMA_FILE, CONFIG_SCHEMA_JSON,
    THEME_SCHEMA_FILE, THEME_SCHEMA_JSON,
};

/// `config.json` written on first run: only the schema link and the version,
/// so the defaults stay in code and improve with every release.
pub const MINIMAL_CONFIG: &str =
    "{\n  \"$schema\": \"./config.schema.json\",\n  \"version\": 1\n}\n";

/// Starts the `config-init` thread. `None` (logged) if the thread cannot be
/// spawned.
pub fn spawn(paths: Paths) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("config-init".to_owned())
        .spawn(move || match run(&paths) {
            Ok(written) if written.is_empty() => log::debug!("config: first-run files up to date"),
            Ok(written) => {
                for path in written {
                    log::debug!("config: wrote {}", path.display());
                }
            }
            Err(err) => log::warn!(
                "config: cannot prepare {}: {err}",
                paths.config_dir.display()
            ),
        })
        .map_err(|err| log::warn!("config: cannot start the config-init thread: {err}"))
        .ok()
}

/// Creates the directories and writes what is missing or outdated. Returns
/// the files written; a second run returns nothing.
pub fn run(paths: &Paths) -> io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(paths.themes_dir())?;
    std::fs::create_dir_all(paths.code_themes_dir())?;
    let mut written = Vec::new();
    for (name, text) in [
        (CONFIG_SCHEMA_FILE, CONFIG_SCHEMA_JSON),
        (THEME_SCHEMA_FILE, THEME_SCHEMA_JSON),
        (CODE_THEME_SCHEMA_FILE, CODE_THEME_SCHEMA_JSON),
    ] {
        let path = paths.config_dir.join(name);
        let text = crate::packed::text(text)?;
        if write_if_changed(&path, text.as_bytes())? {
            written.push(path);
        }
    }
    let config = paths.config_file();
    if !config.try_exists()? {
        write_atomic(&config, MINIMAL_CONFIG.as_bytes())?;
        written.push(config);
    }
    Ok(written)
}

/// Writes `bytes` to `path` unless it already holds exactly them. Returns
/// whether the file was written.
pub fn write_if_changed(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    match std::fs::read(path) {
        Ok(current) if current == bytes => return Ok(false),
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    write_atomic(path, bytes)?;
    Ok(true)
}

/// Atomic write: `bytes` go to `<path>.tmp`, which then replaces `path`, so
/// readers (the watcher, an editor) never see a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "xlr8-test-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        Paths {
            config_dir: dir.join("xlr8"),
            data_dir: dir.join("data"),
        }
    }

    #[test]
    fn first_run_creates_everything_once() {
        let paths = temp_paths("init");
        let written = run(&paths).expect("first run");
        assert_eq!(written.len(), 4, "{written:?}");
        assert!(paths.themes_dir().is_dir());
        assert!(paths.code_themes_dir().is_dir());
        assert_eq!(
            std::fs::read_to_string(paths.config_file()).expect("config.json"),
            MINIMAL_CONFIG
        );
        assert_eq!(
            std::fs::read_to_string(paths.config_dir.join(CONFIG_SCHEMA_FILE)).expect("schema"),
            crate::packed::text(CONFIG_SCHEMA_JSON).expect("packed schema")
        );
        assert!(!paths.config_dir.join("config.json.tmp").exists());
        // The data directory is only defined, never created here.
        assert!(!paths.data_dir.exists());

        // A second run rewrites nothing.
        assert!(run(&paths).expect("second run").is_empty());
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn existing_config_is_kept_and_stale_schema_rewritten() {
        let paths = temp_paths("init-existing");
        std::fs::create_dir_all(&paths.config_dir).expect("create dir");
        std::fs::write(paths.config_file(), "{ \"padding\": 9 }").expect("write config");
        let schema = paths.config_dir.join(THEME_SCHEMA_FILE);
        std::fs::write(&schema, "{}").expect("write stale schema");

        let written = run(&paths).expect("run");
        assert!(!written.contains(&paths.config_file()));
        assert!(written.contains(&schema));
        assert_eq!(
            std::fs::read_to_string(paths.config_file()).expect("config.json"),
            "{ \"padding\": 9 }"
        );
        assert_eq!(
            std::fs::read_to_string(&schema).expect("schema"),
            crate::packed::text(THEME_SCHEMA_JSON).expect("packed schema")
        );
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn minimal_config_parses_without_warnings() {
        let mut warnings = Vec::new();
        let config = super::super::parse_config(MINIMAL_CONFIG, &mut warnings).expect("valid");
        assert!(warnings.is_empty());
        assert_eq!(config, super::super::Config::default());
    }
}
