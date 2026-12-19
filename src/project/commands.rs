//! Saved commands (SPEC 32): global ones and each project's, in the data
//! folder or in `<repo>/.xlr8/commands.json`. Read and written only on
//! `project-io`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::model::random_u64;
use crate::api::store::write_atomic;

pub const COMMANDS_FORMAT: u32 = 1;
/// Folder of the global and local files, inside the data folder.
const DIR: &str = "commands";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct CommandsFile {
    pub format: u32,
    /// Project root, only in local project files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
    /// In the order they are listed.
    #[serde(default)]
    pub commands: Vec<SavedCommand>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SavedCommand {
    /// `c_` and 16 hex digits; it stays through edits.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// One line, with `{{variables}}`.
    pub command: String,
    /// Variable name to its default value.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub defaults: BTreeMap<String, String>,
}

pub fn new_id() -> String {
    format!("c_{:016x}", random_u64())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandScope {
    /// This project, in the data folder.
    Local,
    /// This project, in the repository.
    Repo,
    Global,
}

impl CommandScope {
    /// The order in which the groups are listed.
    pub const ALL: [CommandScope; 3] = [
        CommandScope::Local,
        CommandScope::Repo,
        CommandScope::Global,
    ];

    pub fn title(self) -> &'static str {
        match self {
            CommandScope::Local => "This project",
            CommandScope::Repo => "Repository",
            CommandScope::Global => "Global",
        }
    }
}

/// Where each scope's file is.
#[derive(Debug, Clone)]
pub struct Store {
    pub data_dir: PathBuf,
    pub root: PathBuf,
}

impl Store {
    pub fn path(&self, scope: CommandScope) -> PathBuf {
        match scope {
            CommandScope::Global => self.data_dir.join(DIR).join("global.json"),
            CommandScope::Local => {
                let id = super::stable_hash(self.root.to_string_lossy().as_bytes());
                self.data_dir
                    .join(DIR)
                    .join("projects")
                    .join(format!("{id:016x}.json"))
            }
            CommandScope::Repo => self.root.join(".xlr8").join("commands.json"),
        }
    }

    /// Every command, in listing order, and what could not be read.
    pub fn load(&self) -> CommandList {
        let mut list = CommandList::default();
        for scope in CommandScope::ALL {
            let loaded = load(&self.path(scope));
            list.warnings.extend(loaded.warning);
            if loaded.read_only {
                list.read_only.push(scope);
            }
            list.commands
                .extend(loaded.file.commands.into_iter().map(|c| (scope, c)));
        }
        list
    }

    /// Reads a scope's file, changes it and writes it back. An invalid or
    /// newer file is left alone.
    pub fn update(
        &self,
        scope: CommandScope,
        change: impl FnOnce(&mut Vec<SavedCommand>),
    ) -> Result<(), String> {
        let path = self.path(scope);
        let Loaded {
            mut file,
            read_only,
            warning,
        } = load(&path);
        if read_only {
            return Err(warning.unwrap_or_else(|| format!("{} is read only", path.display())));
        }
        let before = file.commands.clone();
        change(&mut file.commands);
        if file.commands == before {
            return Ok(());
        }
        file.format = COMMANDS_FORMAT;
        file.root = (scope == CommandScope::Local).then(|| self.root.clone());
        serde_json::to_vec_pretty(&file)
            .map_err(io::Error::other)
            .and_then(|bytes| write_atomic(&path, &bytes))
            .map_err(|err| format!("Cannot write {}: {err}", path.display()))
    }

    /// Moves this project's local commands into the repository file.
    pub fn move_to_repo(&self) -> Result<(), String> {
        let local = load(&self.path(CommandScope::Local));
        if local.read_only {
            return Err("The local commands file cannot be changed".to_owned());
        }
        self.update(CommandScope::Repo, |repo| {
            for command in local.file.commands {
                if !repo.iter().any(|c| c.id == command.id) {
                    repo.push(command);
                }
            }
        })?;
        self.update(CommandScope::Local, Vec::clear)
    }

    /// Copies the repository's commands into the local file.
    pub fn copy_to_local(&self) -> Result<(), String> {
        let repo = load(&self.path(CommandScope::Repo)).file.commands;
        self.update(CommandScope::Local, |local| {
            for command in repo {
                let there = local
                    .iter()
                    .any(|c| c.name == command.name && c.command == command.command);
                if !there {
                    local.push(SavedCommand {
                        id: new_id(),
                        ..command
                    });
                }
            }
        })
    }
}

/// Replaces the command of the same id, or appends it.
pub fn upsert(list: &mut Vec<SavedCommand>, command: SavedCommand) {
    match list.iter_mut().find(|c| c.id == command.id) {
        Some(slot) => *slot = command,
        None => list.push(command),
    }
}

/// A copy of `id` right after it.
pub fn duplicate(list: &mut Vec<SavedCommand>, id: &str) {
    if let Some(at) = list.iter().position(|c| c.id == id) {
        let mut copy = list[at].clone();
        copy.id = new_id();
        copy.name.push_str(" (copy)");
        list.insert(at + 1, copy);
    }
}

/// Puts `id` where `onto` is now (dragging a row onto another).
pub fn reorder(list: &mut Vec<SavedCommand>, id: &str, onto: &str) {
    let from = list.iter().position(|c| c.id == id);
    let to = list.iter().position(|c| c.id == onto);
    if let (Some(from), Some(to)) = (from, to) {
        let moved = list.remove(from);
        list.insert(to, moved);
    }
}

#[derive(Debug, Clone, Default)]
pub struct CommandList {
    pub commands: Vec<(CommandScope, SavedCommand)>,
    pub read_only: Vec<CommandScope>,
    pub warnings: Vec<String>,
}

struct Loaded {
    file: CommandsFile,
    read_only: bool,
    warning: Option<String>,
}

fn load(path: &Path) -> Loaded {
    let empty = |read_only, warning| Loaded {
        file: CommandsFile::default(),
        read_only,
        warning,
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return empty(false, None),
        Err(err) => {
            return empty(true, Some(format!("Cannot read {}: {err}", path.display())));
        }
    };
    match serde_json::from_str::<CommandsFile>(&text) {
        Ok(file) => {
            let newer = file.format > COMMANDS_FORMAT;
            Loaded {
                warning: newer
                    .then(|| format!("{} is from a newer xlr8: read only", path.display())),
                read_only: newer,
                file,
            }
        }
        Err(err) => empty(
            true,
            Some(format!("{} is not valid: {err}", path.display())),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::store::TempDir;

    fn store(name: &str) -> (TempDir, Store) {
        let dir = std::env::temp_dir().join(format!("xlr8-cmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        let store = Store {
            data_dir: dir.join("data"),
            root: dir.join("repo"),
        };
        (TempDir(dir), store)
    }

    fn command(id: &str) -> SavedCommand {
        SavedCommand {
            id: id.to_owned(),
            name: id.to_owned(),
            command: format!("echo {id}"),
            ..SavedCommand::default()
        }
    }

    fn ids(store: &Store) -> Vec<(CommandScope, String)> {
        store
            .load()
            .commands
            .into_iter()
            .map(|(s, c)| (s, c.id))
            .collect()
    }

    #[test]
    fn scopes_edit_reorder_and_move_to_the_repository() {
        use CommandScope::{Global, Local, Repo};
        let (_dir, store) = store("scopes");
        for id in ["a", "b", "c"] {
            store.update(Local, |l| upsert(l, command(id))).unwrap();
        }
        store.update(Global, |l| upsert(l, command("g"))).unwrap();
        store.update(Local, |l| reorder(l, "c", "a")).unwrap();
        store.update(Local, |l| duplicate(l, "a")).unwrap();
        let local: Vec<_> = store
            .load()
            .commands
            .into_iter()
            .filter(|(s, _)| *s == Local)
            .map(|(_, c)| c.name)
            .collect();
        assert_eq!(local, ["c", "a", "a (copy)", "b"]);
        store.move_to_repo().unwrap();
        assert!(store.path(Repo).ends_with(".xlr8/commands.json"));
        let after = ids(&store);
        assert_eq!(after.len(), 5);
        assert!(after.iter().all(|(s, _)| *s != Local));
        store.copy_to_local().unwrap();
        store.copy_to_local().unwrap();
        assert_eq!(ids(&store).len(), 9, "copied once");
    }

    #[test]
    fn invalid_and_newer_files_are_left_alone() {
        let (_dir, store) = store("invalid");
        let path = store.path(CommandScope::Repo);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for text in ["{", r#"{"format":9,"commands":[]}"#] {
            std::fs::write(&path, text).unwrap();
            let list = store.load();
            assert_eq!(list.read_only, [CommandScope::Repo]);
            assert_eq!(list.warnings.len(), 1);
            assert!(
                store
                    .update(CommandScope::Repo, |l| upsert(l, command("x")))
                    .is_err()
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }
}
