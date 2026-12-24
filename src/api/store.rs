//! Project files on disk (SPEC 28): listing, loading, atomic saves, the
//! projects of the repository, moving and copying. Blocking: runs on
//! `api-io`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::model::{ApiIndex, ApiProject, PROJECT_FORMAT, ProjectLocalState};

/// Where a project file lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    /// `<data_dir>/api/projects/`.
    Local,
    /// `<repo>/.xlr8/api/`.
    Repo,
}

/// The warning of a file written by a newer xlr8.
pub const NEWER_FORMAT: &str = "Created by a newer version of xlr8";

/// A project file, as the selector lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMeta {
    /// Empty when the file cannot be read.
    pub id: String,
    pub name: String,
    pub location: Location,
    pub path: PathBuf,
    /// Why the file cannot be opened (it is never overwritten then).
    pub error: Option<String>,
}

/// A loaded project.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub project: ApiProject,
    /// Written by a newer version: never saved.
    pub read_only: bool,
}

/// The client's folder under the data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("api"),
        }
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    pub fn local_path(&self, project: &str) -> PathBuf {
        self.root.join("local").join(format!("{project}.json"))
    }

    pub fn history_dir(&self, project: &str) -> PathBuf {
        self.root.join("history").join(project)
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// The local projects, then those of `repo`, each group by name.
    pub fn list(&self, repo: Option<&Path>) -> Vec<ProjectMeta> {
        let mut out = list_dir(&self.projects_dir(), Location::Local);
        if let Some(repo) = repo {
            out.extend(list_dir(&repo_dir(repo), Location::Repo));
        }
        out
    }

    pub fn local_state(&self, project: &str) -> ProjectLocalState {
        read_json(&self.local_path(project)).unwrap_or_default()
    }

    pub fn save_local_state(&self, project: &str, state: &ProjectLocalState) -> io::Result<()> {
        write_json(&self.local_path(project), state)
    }

    pub fn index(&self) -> ApiIndex {
        read_json(&self.index_path()).unwrap_or_default()
    }

    pub fn save_index(&self, index: &ApiIndex) -> io::Result<()> {
        write_json(&self.index_path(), index)
    }

    /// The path of a new local project.
    pub fn new_local_path(&self, id: &str) -> PathBuf {
        self.projects_dir().join(format!("{id}.json"))
    }

    /// Deletes the file, the local state and the history.
    pub fn delete(&self, path: &Path, id: &str) -> io::Result<()> {
        fs::remove_file(path)?;
        let _ = fs::remove_file(self.local_path(id));
        let _ = fs::remove_dir_all(self.history_dir(id));
        Ok(())
    }

    /// Moves a local project to `<repo>/.xlr8/api/<slug>.json`.
    pub fn move_to_repo(&self, from: &Path, repo: &Path) -> Result<PathBuf, String> {
        let loaded = load(from)?;
        let to = free_path(&repo_dir(repo), &slug(&loaded.project.name));
        save(&to, &loaded.project).map_err(|err| err.to_string())?;
        fs::remove_file(from).map_err(|err| err.to_string())?;
        Ok(to)
    }

    /// Copies a repository project to the local projects, under a new id when
    /// the old one is taken.
    pub fn copy_to_local(&self, from: &Path) -> Result<PathBuf, String> {
        let mut project = load(from)?.project;
        if self.new_local_path(&project.id).exists() {
            project.id = super::model::new_id("p");
        }
        let to = self.new_local_path(&project.id);
        save(&to, &project).map_err(|err| err.to_string())?;
        Ok(to)
    }
}

pub fn repo_dir(repo: &Path) -> PathBuf {
    repo.join(".xlr8").join("api")
}

/// The file name of a project in a repository.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "project".to_owned()
    } else {
        out.to_owned()
    }
}

/// `<dir>/<stem>.json`, numbered until it does not exist.
fn free_path(dir: &Path, stem: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.json"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{n}.json"));
        n += 1;
    }
    path
}

fn list_dir(dir: &Path, location: Location) -> Vec<ProjectMeta> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<ProjectMeta> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .map(|path| {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            match load(&path) {
                Ok(loaded) => ProjectMeta {
                    id: loaded.project.id,
                    name: loaded.project.name,
                    location,
                    path,
                    error: None,
                },
                Err(error) => ProjectMeta {
                    id: String::new(),
                    name: stem,
                    location,
                    path,
                    error: Some(error),
                },
            }
        })
        .collect();
    out.sort_by_key(|m| (m.name.to_lowercase(), m.path.clone()));
    out
}

/// Reads a project file. The error is `serde_json`'s message.
pub fn load(path: &Path) -> Result<Loaded, String> {
    let text = fs::read_to_string(path).map_err(|err| err.to_string())?;
    match serde_json::from_str::<ApiProject>(&text) {
        Ok(project) => {
            let read_only = project.format > PROJECT_FORMAT;
            Ok(Loaded { project, read_only })
        }
        Err(err) => {
            // A newer format may not parse at all: say why.
            let newer = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("format")?.as_u64())
                .is_some_and(|f| f > u64::from(PROJECT_FORMAT));
            Err(if newer {
                NEWER_FORMAT.to_owned()
            } else {
                err.to_string()
            })
        }
    }
}

/// Writes a project atomically. A file that already holds the same bytes is
/// left alone.
pub fn save(path: &Path, project: &ApiProject) -> io::Result<()> {
    write_json(path, project)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            if err.kind() != io::ErrorKind::NotFound {
                log::warn!("api: cannot read {}: {err}", path.display());
            }
            return None;
        }
    };
    match serde_json::from_str(&text) {
        Ok(value) => Some(value),
        Err(err) => {
            log::warn!("api: cannot read {}: {err}", path.display());
            None
        }
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

/// As [`crate::config::init::write_atomic`], creating the folders. A file
/// that already holds `bytes` is left alone.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    crate::config::init::write_atomic(path, bytes)
}

/// A folder for a test, removed when dropped.
#[cfg(test)]
pub(crate) struct TempDir(pub PathBuf);

#[cfg(test)]
impl TempDir {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "xlr8-api-{tag}-{}-{:x}",
            std::process::id(),
            super::model::random_u64()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::{Endpoint, Item};

    fn project() -> ApiProject {
        let mut p = ApiProject::new("My Shop API");
        p.items
            .push(Item::Endpoint(Box::new(Endpoint::new("Health"))));
        p
    }

    #[test]
    fn save_load_list_and_delete() {
        let dir = TempDir::new("store");
        let store = Store::new(&dir.0);
        let p = project();
        let path = store.new_local_path(&p.id);
        save(&path, &p).expect("save");
        let first = fs::read(&path).expect("bytes");
        save(&path, &p).expect("save again");
        assert_eq!(fs::read(&path).expect("bytes"), first, "stable bytes");
        assert_eq!(load(&path).expect("load").project, p);
        let list = store.list(None);
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].id.as_str(), list[0].error.as_ref()),
            (p.id.as_str(), None)
        );
        store.delete(&path, &p.id).expect("delete");
        assert!(store.list(None).is_empty());
    }

    #[test]
    fn an_invalid_file_is_listed_with_its_error_and_kept() {
        let dir = TempDir::new("invalid");
        let store = Store::new(&dir.0);
        let path = store.new_local_path("broken");
        write_atomic(&path, b"<<<<<<< HEAD\n{").expect("write");
        let list = store.list(None);
        assert_eq!(list[0].name, "broken");
        assert!(list[0].error.is_some());
        assert_eq!(fs::read(&path).expect("kept"), b"<<<<<<< HEAD\n{");
    }

    #[test]
    fn a_newer_format_is_read_only() {
        let dir = TempDir::new("newer");
        let path = dir.0.join("p.json");
        let mut p = project();
        p.format = PROJECT_FORMAT + 1;
        save(&path, &p).expect("save");
        assert!(load(&path).expect("load").read_only);
        write_atomic(&path, br#"{"format":99,"new":true}"#).expect("write");
        assert_eq!(load(&path), Err(NEWER_FORMAT.to_owned()));
    }

    #[test]
    fn repo_projects_move_and_copy() {
        let dir = TempDir::new("repo");
        let repo = dir.0.join("repo");
        let store = Store::new(&dir.0.join("data"));
        let p = project();
        let local = store.new_local_path(&p.id);
        save(&local, &p).expect("save");
        let moved = store.move_to_repo(&local, &repo).expect("move");
        assert_eq!(moved, repo_dir(&repo).join("my-shop-api.json"));
        assert!(!local.exists());
        let list = store.list(Some(&repo));
        assert_eq!((list.len(), list[0].location), (1, Location::Repo));
        let copy = store.copy_to_local(&moved).expect("copy");
        assert!(copy.exists() && moved.exists());
        let again = store.copy_to_local(&moved).expect("copy again");
        assert_ne!(again, copy, "a new id");
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("  My Shop / API! "), "my-shop-api");
        assert_eq!(slug("***"), "project");
    }
}
