//! `suggest-worker` thread (SPEC 09): everything the completion providers
//! need from the disk, read off the UI thread.
//!
//! - Directory listings (at most [`MAX_DIR_ENTRIES`]).
//! - Project files of a `cwd`: `package.json` scripts, `Makefile` targets
//!   and `[alias]` keys of `.cargo/config.toml` (in `cwd` or its ancestors up
//!   to the project root).
//! - Project roots: the first ancestor of a `cwd` with `.git`.
//! - Explicit command paths of the editor: whether they can run.
//!
//! Results go to a shared [`SuggestCache`] that the UI thread only reads
//! with `try_read` (never blocks), followed by `UserEvent::SuggestCacheUpdated`
//! or `UserEvent::ProjectRootResolved`. Each file is re-read only when its
//! `mtime` changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use crate::editor::highlight::can_run;

/// Entries kept per directory listing (`node_modules`, network drives…).
pub const MAX_DIR_ENTRIES: usize = 2000;
/// Directories and `cwd`s cached before the oldest are dropped.
const MAX_CACHED_PATHS: usize = 256;

/// One entry of a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirItem {
    pub name: String,
    pub is_dir: bool,
}

/// Listing of one directory, sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirListing {
    pub items: Vec<DirItem>,
    /// More than [`MAX_DIR_ENTRIES`] entries: the rest was left out.
    pub truncated: bool,
}

/// Task runner names found for one `cwd`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFiles {
    /// `package.json` `scripts` keys.
    pub npm_scripts: Vec<String>,
    /// `Makefile` targets.
    pub make_targets: Vec<String>,
    /// `.cargo/config.toml` `[alias]` keys.
    pub cargo_aliases: Vec<String>,
}

/// Data shared with the UI thread.
#[derive(Debug, Default)]
pub struct CacheData {
    pub dirs: HashMap<PathBuf, DirListing>,
    pub project_files: HashMap<PathBuf, ProjectFiles>,
    /// Explicit command paths (`./x`), resolved: whether they can run.
    pub commands: HashMap<PathBuf, bool>,
}

/// Read-mostly cache filled by the worker.
pub type SuggestCache = Arc<RwLock<CacheData>>;

/// What the worker tells the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerEvent {
    /// `dirs` or `project_files` of `path` changed in the cache.
    CacheUpdated(PathBuf),
    /// Whether this command path can run changed in `commands`.
    CommandChecked(PathBuf),
    ProjectRoot {
        cwd: PathBuf,
        root: Option<PathBuf>,
    },
}

/// Priority of a job sent to `suggest-worker`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Priority {
    /// Interactive Tab press or live path-separator prefetch.
    High,
    /// Background tab `OSC 7` preload and project-file scan.
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum JobKind {
    Preload(PathBuf),
    ListDir(PathBuf),
    ProjectFiles(PathBuf),
    CheckCommand(PathBuf),
}

#[derive(Debug)]
struct Job {
    kind: JobKind,
    priority: Priority,
}

/// Handle of the `suggest-worker` thread.
pub struct SuggestWorker {
    tx: Sender<Job>,
    cache: SuggestCache,
}

impl SuggestWorker {
    pub fn spawn(emit: impl FnMut(WorkerEvent) + Send + 'static) -> Self {
        let cache: SuggestCache = Arc::default();
        let (tx, rx) = mpsc::channel();
        let shared = Arc::clone(&cache);
        let spawned = std::thread::Builder::new()
            .name("suggest-worker".to_owned())
            .spawn(move || Worker::new(shared, emit).run(&rx));
        if let Err(err) = spawned {
            log::warn!("suggest-worker thread failed to start: {err}");
        }
        Self { tx, cache }
    }

    pub fn cache(&self) -> &SuggestCache {
        &self.cache
    }

    /// The tab moved to `cwd`: resolve its project root and warm up its
    /// listing and project files.
    pub fn preload(&self, cwd: PathBuf) {
        let _ = self.tx.send(Job {
            kind: JobKind::Preload(cwd),
            priority: Priority::Low,
        });
    }

    /// Interactive directory listing (`Tab` or live path-separator prefetch).
    pub fn list_dir(&self, dir: PathBuf) {
        let _ = self.tx.send(Job {
            kind: JobKind::ListDir(dir),
            priority: Priority::High,
        });
    }

    /// Sends command paths to check; the answers land in `commands`.
    pub fn command_checker(&self) -> impl Fn(PathBuf) + Send + Sync + 'static {
        let tx = self.tx.clone();
        move |path| {
            let _ = tx.send(Job {
                kind: JobKind::CheckCommand(path),
                priority: Priority::High,
            });
        }
    }

    pub fn project_files(&self, cwd: PathBuf) {
        let _ = self.tx.send(Job {
            kind: JobKind::ProjectFiles(cwd),
            priority: Priority::Low,
        });
    }
}

struct Worker<E> {
    cache: SuggestCache,
    emit: E,
    /// `mtime`s of what is in the cache (dir, or every file a `cwd` read).
    seen: HashMap<PathBuf, Vec<Option<SystemTime>>>,
    /// Project root of each `cwd` that has one.
    roots: HashMap<PathBuf, PathBuf>,
}

impl<E: FnMut(WorkerEvent)> Worker<E> {
    fn new(cache: SuggestCache, emit: E) -> Self {
        Self {
            cache,
            emit,
            seen: HashMap::new(),
            roots: HashMap::new(),
        }
    }

    fn run(mut self, rx: &Receiver<Job>) {
        let mut high: Vec<JobKind> = Vec::new();
        let mut low: Vec<JobKind> = Vec::new();
        let enqueue = |job: Job, high: &mut Vec<JobKind>, low: &mut Vec<JobKind>| match job.priority
        {
            Priority::High => {
                // Interactive `ListDir` supersedes any older pending `ListDir`
                // so fast typing or repeated Tab presses don't waste I/O on
                // stale directories.
                if matches!(job.kind, JobKind::ListDir(_)) {
                    high.retain(|k| !matches!(k, JobKind::ListDir(_)));
                } else if matches!(job.kind, JobKind::CheckCommand(_)) {
                    // The newest request for a path replaces the pending one.
                    high.retain(|k| *k != job.kind);
                }
                high.push(job.kind);
            }
            Priority::Low => low.push(job.kind),
        };
        while let Ok(first) = rx.recv() {
            enqueue(first, &mut high, &mut low);
            for job in rx.try_iter() {
                enqueue(job, &mut high, &mut low);
            }
            let mut done = HashSet::new();
            while !high.is_empty() || !low.is_empty() {
                while !high.is_empty() {
                    let kind = high.remove(0);
                    // A command check is asked again after a change: always
                    // run it.
                    if matches!(kind, JobKind::CheckCommand(_)) || done.insert(kind.clone()) {
                        self.handle(kind);
                    }
                    // Drain any newer jobs that arrived while working.
                    for job in rx.try_iter() {
                        enqueue(job, &mut high, &mut low);
                    }
                }
                if !low.is_empty() {
                    let kind = low.remove(0);
                    if done.insert(kind.clone()) {
                        self.handle(kind);
                    }
                    // Let newly arrived High jobs preempt remaining Low jobs.
                    for job in rx.try_iter() {
                        enqueue(job, &mut high, &mut low);
                    }
                }
            }
        }
    }

    fn handle(&mut self, job: JobKind) {
        match job {
            JobKind::Preload(cwd) => {
                let root = self.root_of(&cwd);
                (self.emit)(WorkerEvent::ProjectRoot {
                    cwd: cwd.clone(),
                    root,
                });
                self.refresh_dir(&cwd);
                self.refresh_project_files(&cwd);
            }
            JobKind::ListDir(dir) => self.refresh_dir(&dir),
            JobKind::ProjectFiles(cwd) => self.refresh_project_files(&cwd),
            JobKind::CheckCommand(path) => self.check_command(path),
        }
    }

    fn check_command(&mut self, path: PathBuf) {
        let runs = can_run(&path);
        if self.cached(|c| c.commands.get(&path) == Some(&runs)) {
            return;
        }
        self.store(|c| {
            c.commands.insert(path.clone(), runs);
            trim(&mut c.commands, &path);
        });
        (self.emit)(WorkerEvent::CommandChecked(path));
    }

    fn root_of(&mut self, cwd: &Path) -> Option<PathBuf> {
        if let Some(root) = self.roots.get(cwd) {
            return Some(root.clone());
        }
        let root = find_project_root(cwd);
        // Without one, look again next time: `git init` makes it a project.
        if let Some(root) = &root {
            self.roots.insert(cwd.to_path_buf(), root.clone());
        }
        root
    }

    fn refresh_dir(&mut self, dir: &Path) {
        let key = dir.to_path_buf();
        let stamp = vec![mtime(dir)];
        if self.seen.get(&key) == Some(&stamp) && self.cached(|c| c.dirs.contains_key(dir)) {
            (self.emit)(WorkerEvent::CacheUpdated(key));
            return;
        }
        let listing = list_dir(dir);
        self.store(|c| {
            c.dirs.insert(key.clone(), listing);
            trim(&mut c.dirs, &key);
        });
        self.seen.insert(key.clone(), stamp);
        (self.emit)(WorkerEvent::CacheUpdated(key));
    }

    fn refresh_project_files(&mut self, cwd: &Path) {
        let root = self.root_of(cwd);
        let files = project_file_paths(cwd, root.as_deref());
        let stamp: Vec<_> = files.iter().map(|f| mtime(f)).collect();
        let key = cwd.to_path_buf();
        let cache_key = project_key(cwd);
        if self.seen.get(&cache_key) == Some(&stamp)
            && self.cached(|c| c.project_files.contains_key(cwd))
        {
            (self.emit)(WorkerEvent::CacheUpdated(key));
            return;
        }
        let found = read_project_files(cwd, root.as_deref());
        self.store(|c| {
            c.project_files.insert(key.clone(), found);
            trim(&mut c.project_files, &key);
        });
        self.seen.insert(cache_key, stamp);
        (self.emit)(WorkerEvent::CacheUpdated(key));
    }

    fn cached(&self, f: impl FnOnce(&CacheData) -> bool) -> bool {
        self.cache.read().map(|c| f(&c)).unwrap_or(false)
    }

    fn store(&self, f: impl FnOnce(&mut CacheData)) {
        match self.cache.write() {
            Ok(mut c) => f(&mut c),
            Err(poisoned) => f(&mut poisoned.into_inner()),
        }
    }
}

/// `seen` key of the project files of `cwd` (distinct from its listing).
fn project_key(cwd: &Path) -> PathBuf {
    cwd.join("\0project")
}

/// Keeps a map bounded: past [`MAX_CACHED_PATHS`], everything but `keep`
/// is dropped (re-read on demand).
fn trim<V>(map: &mut HashMap<PathBuf, V>, keep: &Path) {
    if map.len() > MAX_CACHED_PATHS {
        map.retain(|k, _| k == keep);
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// First ancestor of `cwd` (itself included) with a `.git` entry (directory
/// or worktree file).
pub fn find_project_root(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Sorted listing of `dir`, at most [`MAX_DIR_ENTRIES`] entries.
pub fn list_dir(dir: &Path) -> DirListing {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return DirListing::default();
    };
    let mut listing = DirListing::default();
    for entry in entries.flatten() {
        if listing.items.len() >= MAX_DIR_ENTRIES {
            listing.truncated = true;
            break;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // `file_type` does not follow symlinks; `metadata` does (a link to a
        // directory completes as a directory). Query `file_type()` once.
        let is_dir = match entry.file_type() {
            Ok(ft) if ft.is_dir() => true,
            Ok(ft) if ft.is_symlink() => entry.path().is_dir(),
            _ => false,
        };
        listing.items.push(DirItem { name, is_dir });
    }
    listing.items.sort_by(|a, b| a.name.cmp(&b.name));
    listing
}

const MAKEFILES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

/// Files that feed [`ProjectFiles`] for `cwd` (to compare `mtime`s).
fn project_file_paths(cwd: &Path, root: Option<&Path>) -> Vec<PathBuf> {
    let mut files = vec![cwd.join("package.json")];
    files.extend(MAKEFILES.iter().map(|m| cwd.join(m)));
    files.extend(cargo_config_dirs(cwd, root).map(|d| d.join(".cargo").join("config.toml")));
    files
}

/// `cwd` and its ancestors up to the project root (only `cwd` outside a
/// project).
fn cargo_config_dirs<'a>(cwd: &'a Path, root: Option<&'a Path>) -> impl Iterator<Item = &'a Path> {
    let mut done = false;
    cwd.ancestors().take_while(move |dir| {
        if done {
            return false;
        }
        done = root.is_none_or(|r| *dir == r);
        true
    })
}

fn read_project_files(cwd: &Path, root: Option<&Path>) -> ProjectFiles {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok();
    let npm_scripts = read(cwd.join("package.json"))
        .map(|t| parse_package_scripts(&t))
        .unwrap_or_default();
    let make_targets = MAKEFILES
        .iter()
        .find_map(|m| read(cwd.join(m)))
        .map(|t| parse_make_targets(&t))
        .unwrap_or_default();
    let mut cargo_aliases: Vec<String> = Vec::new();
    for dir in cargo_config_dirs(cwd, root) {
        if let Some(text) = read(dir.join(".cargo").join("config.toml")) {
            for alias in parse_cargo_aliases(&text) {
                if !cargo_aliases.contains(&alias) {
                    cargo_aliases.push(alias);
                }
            }
        }
    }
    cargo_aliases.sort();
    ProjectFiles {
        npm_scripts,
        make_targets,
        cargo_aliases,
    }
}

/// Keys of the `scripts` object of a `package.json`, sorted.
pub fn parse_package_scripts(text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let mut names: Vec<String> = value
        .get("scripts")
        .and_then(serde_json::Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// Targets of a Makefile: `name:` lines at column 0, without a leading `.`
/// (special targets), pattern rules (`%`), variables or assignments
/// (`VAR := x`). Sorted, without duplicates.
pub fn parse_make_targets(text: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t', '#']) {
            continue;
        }
        let Some(colon) = line.find(':') else {
            continue;
        };
        let rest = &line[colon + 1..];
        // `:=`, `::=`, `:::=` are assignments; `=` before the colon too.
        if rest.starts_with('=') || rest.starts_with(":=") || line[..colon].contains('=') {
            continue;
        }
        for name in line[..colon].split_whitespace() {
            if name.starts_with('.') || name.contains(['%', '$', '(', ')']) {
                continue;
            }
            if !targets.iter().any(|t| t == name) {
                targets.push(name.to_owned());
            }
        }
    }
    targets.sort();
    targets
}

/// Alias names of a `.cargo/config.toml`: keys of the `[alias]` table and
/// top-level `alias.<name> = …` keys. A small line reader, not a full TOML
/// parser (no new dependency).
pub fn parse_cargo_aliases(text: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    let mut in_alias = false;
    let mut top_level = true;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let header = line.trim_matches(|c| c == '[' || c == ']').trim();
            in_alias = header == "alias";
            top_level = false;
            continue;
        }
        let Some((key, _)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let name = if in_alias {
            Some(key)
        } else if top_level {
            key.strip_prefix("alias.")
        } else {
            None
        };
        if let Some(name) = name.map(|n| n.trim().trim_matches('"').trim_matches('\''))
            && !name.is_empty()
            && !aliases.iter().any(|a| a == name)
        {
            aliases.push(name.to_owned());
        }
    }
    aliases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::temp_dir;
    use std::time::Duration;

    #[test]
    fn package_scripts() {
        let text = r#"{ "name": "x", "scripts": { "dev": "vite", "build": "vite build", "test:unit": "vitest" } }"#;
        assert_eq!(parse_package_scripts(text), ["build", "dev", "test:unit"]);
        assert!(parse_package_scripts(r#"{ "name": "x" }"#).is_empty());
        assert!(parse_package_scripts(r#"{ "scripts": [] }"#).is_empty());
        assert!(parse_package_scripts("{ nope").is_empty());
    }

    #[test]
    fn make_targets() {
        let text = "\
CC := gcc
PREFIX ?= /usr
.PHONY: all clean
all: build test
build test:
\t$(CC) -o x x.c
%.o: %.c
clean: ; rm -f x
# comment: not a target
   indented: no
$(OUT): x
install::
FOO::=bar
";
        assert_eq!(
            parse_make_targets(text),
            ["all", "build", "clean", "install", "test"]
        );
    }

    #[test]
    fn cargo_aliases() {
        let text = r#"
alias.top = "run --bin top"
[build]
target-dir = "x"
alias.not-top = "ignored: inside [build]"

[alias]
b = "build"
"r-release" = ["run", "--release"]
xtask = "run --package xtask --"
# c = "check"

[target.x86_64-pc-windows-msvc]
linker = "lld"
"#;
        assert_eq!(
            parse_cargo_aliases(text),
            ["top", "b", "r-release", "xtask"]
        );
        assert!(parse_cargo_aliases("").is_empty());
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn project_root_and_files() {
        let dir = temp_dir("suggest-project");
        let root = dir.join("repo");
        let sub = root.join("crates").join("app");
        std::fs::create_dir_all(root.join(".git")).expect(".git");
        std::fs::create_dir_all(&sub).expect("sub");
        write(
            &root.join(".cargo").join("config.toml"),
            "[alias]\nroot-alias = \"x\"\n",
        );
        write(
            &sub.join(".cargo").join("config.toml"),
            "[alias]\nsub-alias = \"y\"\n",
        );
        // Outside the project: never read.
        write(
            &dir.join(".cargo").join("config.toml"),
            "[alias]\noutside = \"z\"\n",
        );
        write(
            &sub.join("package.json"),
            r#"{ "scripts": { "dev": "x" } }"#,
        );
        write(&sub.join("Makefile"), "all:\n");

        assert_eq!(find_project_root(&sub).as_deref(), Some(root.as_path()));
        assert_eq!(find_project_root(&root).as_deref(), Some(root.as_path()));
        let files = read_project_files(&sub, Some(&root));
        assert_eq!(files.npm_scripts, ["dev"]);
        assert_eq!(files.make_targets, ["all"]);
        assert_eq!(files.cargo_aliases, ["root-alias", "sub-alias"]);
        // Without a project only the cwd itself counts.
        let files = read_project_files(&root, None);
        assert_eq!(files.cargo_aliases, ["root-alias"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_becomes_a_project_with_git_init() {
        let dir = temp_dir("suggest-init");
        let mut worker = Worker::new(SuggestCache::default(), |_| {});
        let outside = worker.root_of(&dir);
        std::fs::create_dir_all(dir.join(".git")).expect(".git");
        assert_ne!(outside.as_deref(), Some(dir.as_path()));
        assert_eq!(worker.root_of(&dir).as_deref(), Some(dir.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn listing_is_sorted_and_bounded() {
        let dir = temp_dir("suggest-list");
        std::fs::create_dir_all(dir.join("b-dir")).expect("dir");
        write(&dir.join("a.txt"), "");
        write(&dir.join(".hidden"), "");
        let l = list_dir(&dir);
        let names: Vec<_> = l
            .items
            .iter()
            .map(|i| (i.name.as_str(), i.is_dir))
            .collect();
        assert_eq!(
            names,
            [(".hidden", false), ("a.txt", false), ("b-dir", true)]
        );
        assert!(!l.truncated);
        assert_eq!(list_dir(&dir.join("missing")), DirListing::default());

        let big = dir.join("big");
        for i in 0..(MAX_DIR_ENTRIES + 5) {
            write(&big.join(format!("f{i}")), "");
        }
        let l = list_dir(&big);
        assert_eq!(l.items.len(), MAX_DIR_ENTRIES);
        assert!(l.truncated);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_fills_the_cache_and_reports() {
        let dir = temp_dir("suggest-worker");
        std::fs::create_dir_all(dir.join(".git")).expect(".git");
        write(
            &dir.join("package.json"),
            r#"{ "scripts": { "dev": "x" } }"#,
        );
        let (tx, rx) = mpsc::channel();
        let worker = SuggestWorker::spawn(move |ev| {
            let _ = tx.send(ev);
        });
        worker.preload(dir.clone());
        let mut events = Vec::new();
        while events.len() < 3 {
            events.push(rx.recv_timeout(Duration::from_secs(5)).expect("event"));
        }
        assert_eq!(
            events[0],
            WorkerEvent::ProjectRoot {
                cwd: dir.clone(),
                root: Some(dir.clone())
            }
        );
        assert!(
            events[1..]
                .iter()
                .all(|e| *e == WorkerEvent::CacheUpdated(dir.clone()))
        );
        let cache = worker.cache().read().expect("cache");
        assert!(
            cache.dirs[&dir]
                .items
                .iter()
                .any(|i| i.name == "package.json")
        );
        assert_eq!(cache.project_files[&dir].npm_scripts, ["dev"]);
        drop(cache);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn high_priority_list_dir_preempts_low_and_supersedes_stale() {
        let dir = temp_dir("suggest-priority");
        let a = dir.join("a");
        let b = dir.join("b");
        let c = dir.join("c");
        std::fs::create_dir_all(&a).expect("a");
        std::fs::create_dir_all(&b).expect("b");
        std::fs::create_dir_all(&c).expect("c");

        let cache: SuggestCache = Arc::default();
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        // Queue a Low preload followed by two High ListDir requests before the
        // worker starts draining: `c` must supersede `b` and run before `a`.
        tx.send(Job {
            kind: JobKind::Preload(a.clone()),
            priority: Priority::Low,
        })
        .expect("send a");
        tx.send(Job {
            kind: JobKind::ListDir(b.clone()),
            priority: Priority::High,
        })
        .expect("send b");
        tx.send(Job {
            kind: JobKind::ListDir(c.clone()),
            priority: Priority::High,
        })
        .expect("send c");
        drop(tx);

        Worker::new(Arc::clone(&cache), move |ev| {
            let _ = ev_tx.send(ev);
        })
        .run(&rx);

        let events: Vec<_> = ev_rx.try_iter().collect();
        assert_eq!(
            events.first(),
            Some(&WorkerEvent::CacheUpdated(c.clone())),
            "latest High ListDir should run first: {events:?}"
        );
        assert!(
            !events.contains(&WorkerEvent::CacheUpdated(b)),
            "stale High ListDir should be superseded: {events:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
