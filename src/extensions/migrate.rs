//! Which extensions are on the first time v1.16.0 runs (SPEC 42): none in a
//! new installation; after an update, the ones that left a trace of use.
//!
//! The files are looked at before the first frame, once. The keyring and
//! `PATH` can take long, so [`Upgrade::finish`] asks them on `ext-migrate`.
//! `state.json` is marked last: closed halfway, it is done again.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{ExtensionId, ExtensionSet};
use crate::config::patch::ConfigPatch;
use crate::config::paths::Paths;

/// The extensions of this start and what is left to do about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Startup {
    pub on: ExtensionSet,
    pub step: Step,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `config.json` says which ones are on.
    Settled,
    /// The same, and `state.json` does not say so yet.
    Mark,
    /// An update: [`Upgrade::finish`] after the first frame.
    Upgrade(Upgrade),
    /// `config.json` does not parse: everything is on, in memory, until it
    /// does.
    Broken,
}

/// What a slow answer can still turn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Upgrade {
    pub ask_keyring: bool,
    pub find_servers: bool,
}

/// What `config.json` holds.
enum File {
    Missing,
    Broken,
    Read(Value),
}

impl Startup {
    /// Nothing to decide: `on` is what there is (`--bench`, no config
    /// directory).
    pub fn settled(on: ExtensionSet) -> Self {
        Self {
            on,
            step: Step::Settled,
        }
    }
}

/// Decides from the files. `migrated` is the mark of `state.json`.
pub fn begin(paths: &Paths, migrated: bool, home: Option<&Path>) -> Startup {
    let env_key = crate::ai::secret::env_key().is_some_and(|key| !key.trim().is_empty());
    begin_with(paths, migrated, home, env_key)
}

fn begin_with(paths: &Paths, migrated: bool, home: Option<&Path>, env_key: bool) -> Startup {
    let file = match std::fs::read_to_string(paths.config_file()) {
        Ok(text) => serde_json::from_str(&text).map_or(File::Broken, File::Read),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => File::Missing,
        Err(_) => File::Broken,
    };
    let done = if migrated { Step::Settled } else { Step::Mark };
    let config = match file {
        File::Broken => {
            return Startup {
                on: ExtensionSet::all(),
                step: Step::Broken,
            };
        }
        File::Missing if migrated || !paths.state_file().exists() => {
            return Startup {
                on: ExtensionSet::default(),
                step: done,
            };
        }
        File::Missing => Value::Null,
        File::Read(config) => config,
    };
    if migrated || config.get("extensions").is_some() {
        return Startup {
            on: in_config(&config),
            step: done,
        };
    }
    let (on, upgrade) = traces(&config, paths, home, env_key);
    Startup {
        on,
        step: Step::Upgrade(upgrade),
    }
}

/// The ones that `config` turns on.
fn in_config(config: &Value) -> ExtensionSet {
    let section = &config["extensions"];
    ExtensionId::ALL
        .iter()
        .copied()
        .filter(|id| section[id.spec().key] == Value::Bool(true))
        .collect()
}

/// The extensions with a trace in the files, and what is left to ask.
fn traces(
    config: &Value,
    paths: &Paths,
    home: Option<&Path>,
    env_key: bool,
) -> (ExtensionSet, Upgrade) {
    let data = &paths.data_dir;
    let session = read_json(&paths.session_file());
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let lsp = &config["code_editor"]["lsp"];
    let lsp_off = lsp["enabled"] == Value::Bool(false);
    let mut upgrade = Upgrade::default();
    let on = ExtensionId::ALL
        .iter()
        .copied()
        .filter(|id| match id {
            ExtensionId::Api => config.get("api").is_some() || has_file(&data.join("api")),
            ExtensionId::Sql => {
                config.get("sql").is_some()
                    || data.join("sql").join("connections.json").exists()
                    || !list(&session["sql_windows"]).is_empty()
            }
            ExtensionId::Remote => {
                config["remote"]["enabled"] == Value::Bool(true)
                    || crate::remote::devices_file(data).exists()
            }
            ExtensionId::Ssh => {
                list(&config["profiles"])
                    .iter()
                    .any(|p| p["ssh"].is_object())
                    || list(&session["tabs"])
                        .iter()
                        .any(|tab| tab["remote_cwd"].is_string())
                    || home.is_some_and(|home| home.join(".ssh").join("config").exists())
            }
            ExtensionId::AiCommit => {
                let used = config["source_control"].get("ai").is_some()
                    || data.join(crate::ai::models::CACHE_FILE).exists()
                    || env_key;
                upgrade.ask_keyring = !used;
                used
            }
            ExtensionId::LanguageServers => {
                let used = lsp.is_object() && !lsp_off;
                upgrade.find_servers = !used && !lsp_off;
                used
            }
            // They leave no trace that can be trusted.
            ExtensionId::Browser | ExtensionId::Linters | ExtensionId::Utilities => true,
        })
        .collect();
    (on, upgrade)
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Whether there is a file in `dir` or in a folder of it.
fn has_file(dir: &Path) -> bool {
    let mut left: Vec<PathBuf> = vec![dir.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => left.push(entry.path()),
                Ok(_) => return true,
                Err(_) => {}
            }
        }
    }
    false
}

impl Upgrade {
    /// Asks the keyring and looks for language servers: what they add to the
    /// set. Not for the UI thread.
    pub fn finish(self) -> ExtensionSet {
        self.finish_with(
            || {
                use crate::ai::secret::{KeyringStore, SecretStore};
                matches!(KeyringStore.get(), Ok(Some(_)))
            },
            crate::lsp::registry::any_server_installed,
        )
    }

    fn finish_with(
        self,
        has_key: impl FnOnce() -> bool,
        has_server: impl FnOnce() -> bool,
    ) -> ExtensionSet {
        let mut found = ExtensionSet::default();
        found.set(ExtensionId::AiCommit, self.ask_keyring && has_key());
        found.set(
            ExtensionId::LanguageServers,
            self.find_servers && has_server(),
        );
        found
    }
}

/// The patches that write the whole section, `false` included: a section
/// means that the update was done.
pub fn patches(on: ExtensionSet) -> Vec<ConfigPatch> {
    ExtensionId::ALL
        .iter()
        .map(|&id| patch(id, on.contains(id)))
        .collect()
}

/// The patch that turns one on or off.
pub fn patch(id: ExtensionId, on: bool) -> ConfigPatch {
    ConfigPatch::Set {
        path: vec!["extensions".to_owned(), id.spec().key.to_owned()],
        value: Value::Bool(on),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::patch::apply_to_text;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "xlr8-migrate-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("dir");
            Self(dir)
        }

        fn paths(&self) -> Paths {
            Paths {
                config_dir: self.0.join("config"),
                data_dir: self.0.join("data"),
            }
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(path, text).expect("write");
        }

        fn begin(&self, migrated: bool) -> Startup {
            begin_with(&self.paths(), migrated, Some(&self.0.join("home")), false)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const V1_15: &str = r#"{ "version": 1, "padding": 6 }"#;

    #[test]
    fn migrate_leaves_a_new_installation_with_everything_off() {
        let dir = Dir::new("new");
        let start = dir.begin(false);
        assert_eq!(start.on, ExtensionSet::default());
        assert_eq!(start.step, Step::Mark);
        // The next start: `config-init` wrote the minimal file.
        dir.write("config/config.json", crate::config::init::MINIMAL_CONFIG);
        dir.write("data/state.json", "{}");
        assert_eq!(dir.begin(true), Startup::settled(ExtensionSet::default()));
    }

    #[test]
    fn migrate_turns_on_what_left_a_trace() {
        let always: Vec<ExtensionId> = [
            ExtensionId::Browser,
            ExtensionId::Linters,
            ExtensionId::Utilities,
        ]
        .into_iter()
        .filter(|id| ExtensionId::ALL.contains(id))
        .collect();
        let bare = Dir::new("bare");
        bare.write("config/config.json", V1_15);
        // Folders without files are not a trace.
        std::fs::create_dir_all(bare.0.join("data/api/projects")).expect("dir");
        let start = bare.begin(false);
        assert_eq!(start.on, always.iter().copied().collect());
        let Step::Upgrade(left) = start.step else {
            panic!("an update");
        };
        assert!(left.ask_keyring && left.find_servers);

        use ExtensionId::*;
        let cases: &[(ExtensionId, &str, &str)] = &[
            (Api, "data/api/projects/a/project.json", "{}"),
            (Api, "config/config.json", r#"{ "api": {} }"#),
            (Sql, "data/sql/connections.json", "{}"),
            (Sql, "data/session.json", r#"{ "sql_windows": [{}] }"#),
            (Sql, "config/config.json", r#"{ "sql": {} }"#),
            (Remote, "data/remote/devices.json", "{}"),
            (
                Remote,
                "config/config.json",
                r#"{ "remote": { "enabled": true } }"#,
            ),
            (Ssh, "home/.ssh/config", "Host a"),
            (
                Ssh,
                "config/config.json",
                r#"{ "profiles": [{ "name": "a", "ssh": { "host": "a" } }] }"#,
            ),
            (
                Ssh,
                "data/session.json",
                r#"{ "tabs": [{ "remote_cwd": "/srv" }] }"#,
            ),
            (AiCommit, "data/openrouter_models.json", "{}"),
            (
                AiCommit,
                "config/config.json",
                r#"{ "source_control": { "ai": {} } }"#,
            ),
            (
                LanguageServers,
                "config/config.json",
                r#"{ "code_editor": { "lsp": { "enabled": true } } }"#,
            ),
        ];
        for &(id, file, text) in cases {
            let dir = Dir::new("trace");
            dir.write("config/config.json", V1_15);
            dir.write(file, text);
            let mut want: ExtensionSet = always.iter().copied().collect();
            want.set(id, ExtensionId::ALL.contains(&id));
            assert_eq!(dir.begin(false).on, want, "{file}: {text}");
        }
        // Not traces: Remote off, and the servers turned off by hand.
        let dir = Dir::new("off");
        dir.write(
            "config/config.json",
            r#"{ "remote": { "enabled": false }, "code_editor": { "lsp": { "enabled": false } } }"#,
        );
        let start = dir.begin(false);
        assert_eq!(start.on, always.iter().copied().collect());
        assert_eq!(
            start.step,
            Step::Upgrade(Upgrade {
                ask_keyring: true,
                find_servers: false
            })
        );
        let env = begin_with(&dir.paths(), false, None, true);
        assert!(env.on.contains(AiCommit));
    }

    #[test]
    fn migrate_adds_the_slow_answers() {
        let ask = Upgrade {
            ask_keyring: true,
            find_servers: true,
        };
        let found = ask.finish_with(|| true, || true);
        assert!(found.contains(ExtensionId::AiCommit));
        assert!(found.contains(ExtensionId::LanguageServers));
        assert_eq!(ask.finish_with(|| false, || false), ExtensionSet::default());
        // What was already known is not asked.
        let none = Upgrade::default();
        assert_eq!(
            none.finish_with(|| panic!("asked"), || panic!("asked")),
            ExtensionSet::default()
        );
    }

    #[test]
    fn migrate_happens_once() {
        let dir = Dir::new("once");
        dir.write("config/config.json", V1_15);
        dir.write("data/api/a.json", "{}");
        let first = dir.begin(false);
        let text = apply_to_text(Some(V1_15), &patches(first.on)).expect("written");
        dir.write("config/config.json", &text);
        // Closed before the mark: the section is respected.
        std::fs::remove_dir_all(dir.0.join("data/api")).expect("remove");
        let again = dir.begin(false);
        assert_eq!((again.on, again.step), (first.on, Step::Mark));
        let marked = dir.begin(true);
        assert_eq!((marked.on, marked.step), (first.on, Step::Settled));
    }

    #[test]
    fn migrate_keeps_everything_on_while_the_config_is_broken() {
        let dir = Dir::new("broken");
        dir.write("config/config.json", "{ \"padding\": ,}");
        for migrated in [false, true] {
            let start = dir.begin(migrated);
            assert_eq!(start.on, ExtensionSet::all());
            assert_eq!(start.step, Step::Broken);
        }
        // Reading it changes nothing.
        let text = std::fs::read_to_string(dir.paths().config_file()).expect("read");
        assert_eq!(text, "{ \"padding\": ,}");
        // Repaired: the update goes on.
        dir.write("config/config.json", V1_15);
        assert!(matches!(dir.begin(false).step, Step::Upgrade(_)));
    }
}
