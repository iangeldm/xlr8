//! `<data_dir>/xlr8/quick-open.json` (SPEC 32): recent files per project and
//! recent actions, the `.env` chosen for a project and the repo commands
//! approved on this machine. Read and written only on `project-io`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::store::write_atomic;

pub const QUICK_OPEN_FORMAT: u32 = 1;
pub const FILE_NAME: &str = "quick-open.json";
pub const MAX_FILES: usize = 20;
pub const MAX_PROJECTS: usize = 50;
pub const MAX_ACTIONS: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickOpenFile {
    pub format: u32,
    /// Action names, newest first.
    #[serde(default)]
    pub actions: Vec<String>,
    /// Newest first.
    #[serde(default)]
    pub projects: Vec<ProjectLocal>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectLocal {
    pub root: PathBuf,
    /// Relative, `/` separators, newest first.
    #[serde(default)]
    pub files: Vec<String>,
    /// Chosen `.env`, relative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_file: Option<String>,
    /// Repo command id -> hash of its text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub approved: BTreeMap<String, u64>,
}

impl QuickOpenFile {
    fn empty() -> Self {
        Self {
            format: QUICK_OPEN_FORMAT,
            ..Self::default()
        }
    }

    pub fn project(&self, root: &Path) -> Option<&ProjectLocal> {
        self.projects.iter().find(|p| p.root == root)
    }

    /// The project's state, moved to the front as the newest.
    pub fn project_mut(&mut self, root: &Path) -> &mut ProjectLocal {
        let found = self.projects.iter().position(|p| p.root == root);
        let project = match found {
            Some(i) => self.projects.remove(i),
            None => ProjectLocal {
                root: root.to_path_buf(),
                ..ProjectLocal::default()
            },
        };
        self.projects.insert(0, project);
        self.projects.truncate(MAX_PROJECTS);
        &mut self.projects[0]
    }

    pub fn add_file(&mut self, root: &Path, file: &str) {
        push_front(&mut self.project_mut(root).files, file, MAX_FILES);
    }

    pub fn remove_file(&mut self, root: &Path, file: &str) {
        if let Some(p) = self.projects.iter_mut().find(|p| p.root == root) {
            p.files.retain(|f| f != file);
        }
    }

    pub fn add_action(&mut self, name: &str) {
        push_front(&mut self.actions, name, MAX_ACTIONS);
    }

    /// `Clear Recent Items`: what was used goes, what was chosen or approved
    /// stays.
    pub fn clear_recents(&mut self) {
        self.actions.clear();
        for p in &mut self.projects {
            p.files.clear();
        }
        self.projects
            .retain(|p| p.env_file.is_some() || !p.approved.is_empty());
    }
}

fn push_front(list: &mut Vec<String>, item: &str, max: usize) {
    list.retain(|x| x != item);
    list.insert(0, item.to_owned());
    list.truncate(max);
}

/// What was read and whether it may be written back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub file: QuickOpenFile,
    /// An invalid or newer file is never overwritten.
    pub read_only: bool,
}

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

pub fn load(path: &Path) -> Loaded {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            let read_only = err.kind() != io::ErrorKind::NotFound;
            if read_only {
                log::warn!("quick open: cannot read {}: {err}", path.display());
            }
            return Loaded {
                file: QuickOpenFile::empty(),
                read_only,
            };
        }
    };
    match serde_json::from_str::<QuickOpenFile>(&text) {
        Ok(file) => Loaded {
            read_only: file.format > QUICK_OPEN_FORMAT,
            file,
        },
        Err(err) => {
            log::warn!("quick open: {} is not valid: {err}", path.display());
            Loaded {
                file: QuickOpenFile::empty(),
                read_only: true,
            }
        }
    }
}

/// Reads, changes and writes the file. Jobs of `project-io` run in order, so
/// two changes never race.
pub fn update(path: &Path, change: impl FnOnce(&mut QuickOpenFile)) {
    let Loaded {
        mut file,
        read_only,
    } = load(path);
    if read_only {
        return;
    }
    let before = file.clone();
    change(&mut file);
    if file == before {
        return;
    }
    let written = serde_json::to_vec(&file)
        .map_err(io::Error::other)
        .and_then(|bytes| write_atomic(path, &bytes));
    if let Err(err) = written {
        log::warn!("quick open: cannot write {}: {err}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::store::TempDir;

    fn temp(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("xlr8-recent-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    #[test]
    fn newest_first_and_capped() {
        let mut f = QuickOpenFile::empty();
        let root = Path::new("/p");
        for n in 0..25 {
            f.add_file(root, &format!("f{n}"));
        }
        f.add_file(root, "f10");
        let files = &f.project(root).unwrap().files;
        assert_eq!(files.len(), MAX_FILES);
        assert_eq!(&files[..2], ["f10", "f24"]);
        for n in 0..60 {
            f.add_file(Path::new(&format!("/p{n}")), "a");
        }
        assert_eq!(f.projects.len(), MAX_PROJECTS);
        assert!(f.project(root).is_none(), "the oldest project goes");
    }

    #[test]
    fn survives_a_restart_and_clears() {
        let dir = temp("roundtrip");
        let path = path(&dir.0);
        update(&path, |f| {
            f.add_action("new_tab");
            f.add_file(Path::new("/p"), "a.rs");
        });
        let loaded = load(&path);
        assert_eq!(loaded.file.actions, ["new_tab"]);
        assert!(!loaded.read_only);
        update(&path, QuickOpenFile::clear_recents);
        assert_eq!(load(&path).file, QuickOpenFile::empty());
    }

    #[test]
    fn invalid_and_newer_files_are_not_overwritten() {
        let dir = temp("readonly");
        let path = path(&dir.0);
        for text in ["not json", r#"{"format":2}"#] {
            std::fs::write(&path, text).unwrap();
            assert!(load(&path).read_only);
            update(&path, |f| f.add_action("x"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }
}
