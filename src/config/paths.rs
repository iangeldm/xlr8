//! Platform config and data directories (SPEC 04).
//!
//! | OS      | Config                                  | Data                                       |
//! | ------- | --------------------------------------- | ------------------------------------------ |
//! | Windows | `%APPDATA%\xlr8`                        | `%LOCALAPPDATA%\xlr8`                      |
//! | Linux   | `$XDG_CONFIG_HOME/xlr8` or `~/.config`  | `$XDG_DATA_HOME/xlr8` or `~/.local/share`  |
//! | macOS   | `$XDG_CONFIG_HOME/xlr8` or `~/.config`  | `~/Library/Application Support/xlr8`       |
//!
//! `dirs` is only used for the home directory: `dirs::config_dir()` returns
//! Application Support on macOS, which is not where xlr8 keeps its config.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const APP_DIR: &str = "xlr8";

/// Operating system whose directory rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    Macos,
}

impl Os {
    /// The OS this binary was built for. Unix systems other than macOS follow
    /// the Linux (XDG) rules.
    pub fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        }
    }
}

/// Where xlr8 reads and writes its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `config.json`, `themes/` and the `*.schema.json` files.
    pub config_dir: PathBuf,
    /// `history.json`, `stats.json` and the session (SPEC 13). Only defined,
    /// never created here: the writers create it when they first save.
    pub data_dir: PathBuf,
}

impl Paths {
    /// Directories for the running system. `None` (with a warning) when the
    /// home directory cannot be determined: xlr8 then runs on the defaults
    /// without hot reload.
    ///
    /// On Windows the home directory is only looked up when `APPDATA` or
    /// `LOCALAPPDATA` is missing: `dirs::home_dir()` goes through
    /// `SHGetKnownFolderPath`, which loads shell32 and costs ~4 ms of the
    /// 5 ms startup budget.
    pub fn detect() -> Option<Self> {
        let os = Os::current();
        let set = |key| std::env::var_os(key).is_some_and(|v| !v.is_empty());
        let home = if os == Os::Windows && set("APPDATA") && set("LOCALAPPDATA") {
            PathBuf::new() // Not used by `resolve`.
        } else {
            let Some(home) = dirs::home_dir() else {
                log::warn!("config: cannot determine the home directory; using defaults");
                return None;
            };
            home
        };
        Some(Self::resolve(os, |key| std::env::var_os(key), &home))
    }

    /// Pure resolution: the environment and the home directory are injected
    /// so every OS can be tested anywhere.
    fn resolve(os: Os, env: impl Fn(&str) -> Option<OsString>, home: &Path) -> Self {
        // Unset and empty variables are treated the same, as XDG requires.
        let var = |key: &str| env(key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let (config_base, data_base) = match os {
            Os::Windows => (
                var("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming")),
                var("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local")),
            ),
            Os::Linux => (
                var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
                var("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share")),
            ),
            Os::Macos => (
                var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
                home.join("Library").join("Application Support"),
            ),
        };
        Self {
            config_dir: config_base.join(APP_DIR),
            data_dir: data_base.join(APP_DIR),
        }
    }

    /// `config_dir/config.json`.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    /// `config_dir/themes`.
    pub fn themes_dir(&self) -> PathBuf {
        self.config_dir.join("themes")
    }

    /// `config_dir/code-themes` (SPEC 22).
    #[allow(dead_code)] // Read by the settings worker in step 5 of SPEC 22.
    pub fn code_themes_dir(&self) -> PathBuf {
        self.config_dir.join("code-themes")
    }

    /// `data_dir/history.json` (SPEC 09).
    pub fn history_file(&self) -> PathBuf {
        self.data_dir.join("history.json")
    }

    /// `data_dir/stats.json` (SPEC 09).
    pub fn stats_file(&self) -> PathBuf {
        self.data_dir.join("stats.json")
    }

    /// `data_dir/ai_usage.json` (SPEC 12): AI usage read from the agents'
    /// logs.
    pub fn ai_usage_file(&self) -> PathBuf {
        self.data_dir.join("ai_usage.json")
    }

    /// `data_dir/state.json` (SPEC 12): local state, never exported.
    pub fn state_file(&self) -> PathBuf {
        self.data_dir.join("state.json")
    }
}

// Used from steps 4, 6 and 7 of SPEC 14 (lock, store, restore).
#[allow(dead_code)]
impl Paths {
    /// `data_dir/session.json` (SPEC 14): the saved session's metadata.
    pub fn session_file(&self) -> PathBuf {
        self.data_dir.join("session.json")
    }

    /// `data_dir/session/` (SPEC 14): one `<tab_key>.ansi` per tab.
    pub fn session_dir(&self) -> PathBuf {
        self.data_dir.join("session")
    }

    /// `data_dir/session.lock` (SPEC 14): held by the instance that owns
    /// the session.
    pub fn session_lock(&self) -> PathBuf {
        self.data_dir.join("session.lock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(vars: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |key| {
            vars.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn windows_uses_appdata_and_localappdata() {
        let env = env_of(&[
            ("APPDATA", r"C:\Users\u\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
        ]);
        let p = Paths::resolve(Os::Windows, env, Path::new(r"C:\Users\u"));
        assert_eq!(
            p.config_dir,
            PathBuf::from(r"C:\Users\u\AppData\Roaming").join("xlr8")
        );
        assert_eq!(
            p.data_dir,
            PathBuf::from(r"C:\Users\u\AppData\Local").join("xlr8")
        );
    }

    #[test]
    fn windows_without_env_falls_back_to_home() {
        let home = Path::new(r"C:\Users\u");
        let p = Paths::resolve(Os::Windows, env_of(&[]), home);
        assert_eq!(
            p.config_dir,
            home.join("AppData").join("Roaming").join("xlr8")
        );
        assert_eq!(p.data_dir, home.join("AppData").join("Local").join("xlr8"));
    }

    #[test]
    fn linux_with_xdg_vars() {
        let env = env_of(&[("XDG_CONFIG_HOME", "/cfg"), ("XDG_DATA_HOME", "/data")]);
        let p = Paths::resolve(Os::Linux, env, Path::new("/home/u"));
        assert_eq!(p.config_dir, PathBuf::from("/cfg").join("xlr8"));
        assert_eq!(p.data_dir, PathBuf::from("/data").join("xlr8"));
    }

    #[test]
    fn linux_without_xdg_vars() {
        let home = Path::new("/home/u");
        let p = Paths::resolve(Os::Linux, env_of(&[]), home);
        assert_eq!(p.config_dir, home.join(".config").join("xlr8"));
        assert_eq!(p.data_dir, home.join(".local").join("share").join("xlr8"));
    }

    #[test]
    fn empty_xdg_var_counts_as_unset() {
        let home = Path::new("/home/u");
        let p = Paths::resolve(Os::Linux, env_of(&[("XDG_CONFIG_HOME", "")]), home);
        assert_eq!(p.config_dir, home.join(".config").join("xlr8"));
    }

    #[test]
    fn macos_with_xdg_config_home() {
        let home = Path::new("/Users/u");
        let env = env_of(&[("XDG_CONFIG_HOME", "/cfg"), ("XDG_DATA_HOME", "/data")]);
        let p = Paths::resolve(Os::Macos, env, home);
        assert_eq!(p.config_dir, PathBuf::from("/cfg").join("xlr8"));
        // Data ignores XDG_DATA_HOME on macOS: Apple's convention.
        assert_eq!(
            p.data_dir,
            home.join("Library")
                .join("Application Support")
                .join("xlr8")
        );
    }

    #[test]
    fn macos_without_xdg_config_home() {
        let home = Path::new("/Users/u");
        let p = Paths::resolve(Os::Macos, env_of(&[]), home);
        assert_eq!(p.config_dir, home.join(".config").join("xlr8"));
        assert_eq!(
            p.data_dir,
            home.join("Library")
                .join("Application Support")
                .join("xlr8")
        );
    }

    #[test]
    fn file_helpers() {
        let p = Paths::resolve(Os::Linux, env_of(&[]), Path::new("/home/u"));
        assert_eq!(p.config_file(), p.config_dir.join("config.json"));
        assert_eq!(p.themes_dir(), p.config_dir.join("themes"));
        assert_eq!(p.history_file(), p.data_dir.join("history.json"));
        assert_eq!(p.stats_file(), p.data_dir.join("stats.json"));
        assert_eq!(p.session_file(), p.data_dir.join("session.json"));
        assert_eq!(p.session_dir(), p.data_dir.join("session"));
        assert_eq!(p.session_lock(), p.data_dir.join("session.lock"));
    }
}
