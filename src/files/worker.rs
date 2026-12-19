//! `fs-worker`: the thread that lists folders for the file tree and reads
//! the files of the viewer (SPEC 13).
//!
//! Listing uses the `ignore` crate one level deep, so `.gitignore`, `.ignore`,
//! `.git/info/exclude` and the global git excludes apply (including the ones
//! of parent folders); `.git/` is always hidden. Answers go back to the event
//! loop as [`UserEvent::DirListed`]; the UI drops answers of an old
//! generation.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::SystemTime;

use winit::event_loop::EventLoopProxy;

use super::tree::{DirEntryInfo, EntryKind, NodeId, compare_entries};
use super::{INDEX_BATCH, MAX_DIR_ENTRIES, MAX_INDEX_ENTRIES};
use crate::event::UserEvent;

/// What `fs-worker` is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsRequest {
    ListDir {
        generation: u64,
        node: NodeId,
        path: PathBuf,
        opts: WalkOpts,
    },
    /// Every path under `root` for the filter, in batches. A newer
    /// `BuildIndex` or [`FsWorker::cancel_index`] stops it; `ListDir`
    /// requests are served between batches.
    BuildIndex {
        generation: u64,
        root: PathBuf,
        opts: WalkOpts,
    },
    /// Reads a file for the viewer; answered as `FileLoaded`. Served
    /// between index batches, like `ListDir`.
    ReadFile {
        request: u64,
        path: PathBuf,
        force_plain: bool,
    },
    /// Finds `needle` in a document's text; answered as `SearchDone`.
    /// The text travels with the request (the worker keeps no documents).
    Search {
        request: u64,
        text: Arc<str>,
        line_starts: Arc<[u32]>,
        needle: String,
        case_sensitive: bool,
    },
    /// Atomically writes `bytes` to `path`; answered as `FileSaved` (SPEC 18).
    WriteFile {
        request: u64,
        path: PathBuf,
        bytes: Vec<u8>,
        version: u64,
    },
    /// Creates a new empty file (creating intermediate parents); answered as `FsOpDone`.
    CreateFile { request: u64, path: PathBuf },
    /// Creates a new folder (creating intermediate parents); answered as `FsOpDone`.
    CreateDir { request: u64, path: PathBuf },
    /// Renames a file or folder; answered as `FsOpDone`.
    RenamePath {
        request: u64,
        from: PathBuf,
        to: PathBuf,
    },
    /// Duplicates a file or folder in place; answered as `FsOpDone`.
    DuplicatePath { request: u64, source: PathBuf },
    /// Moves a file or folder into `dest_dir`; answered as `FsOpDone`.
    MovePath {
        request: u64,
        source: PathBuf,
        dest_dir: PathBuf,
    },
    /// Copies a file or folder from outside into `dest_dir`.
    ImportPath {
        request: u64,
        source: PathBuf,
        dest_dir: PathBuf,
    },
    /// Deletes a file or folder (to OS trash when `to_trash` is true); answered as `FsOpDone`.
    DeletePath {
        request: u64,
        path: PathBuf,
        to_trash: bool,
    },
}

/// Filters of a walk, from `config.json` → `files`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalkOpts {
    pub show_hidden: bool,
    pub respect_gitignore: bool,
}

impl From<crate::config::FilesConfig> for WalkOpts {
    fn from(c: crate::config::FilesConfig) -> Self {
        Self {
            show_hidden: c.show_hidden,
            respect_gitignore: c.respect_gitignore,
        }
    }
}

/// Handle of the `fs-worker` thread. Dropping it ends the thread.
pub struct FsWorker {
    tx: mpsc::Sender<FsRequest>,
    /// Generation of the index wanted now; `0` cancels any walk.
    wanted_index: Arc<AtomicU64>,
}

impl std::fmt::Debug for FsWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FsWorker")
    }
}

impl Drop for FsWorker {
    /// The thread ends with the channel; its walk must not outlive it.
    fn drop(&mut self) {
        self.cancel_index();
    }
}

impl FsWorker {
    /// Starts `fs-worker`, answering through `proxy`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with(move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    fn spawn_with<E>(mut emit: E) -> Self
    where
        E: FnMut(UserEvent) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<FsRequest>();
        let wanted_index = Arc::new(AtomicU64::new(0));
        let wanted = Arc::clone(&wanted_index);
        let spawned = thread::Builder::new()
            .name("fs-worker".into())
            .spawn(move || {
                let mut queue: VecDeque<FsRequest> = VecDeque::new();
                let mut rules_cache = DirRulesCache::default();
                loop {
                    let request = match queue.pop_front() {
                        Some(request) => request,
                        None => match rx.recv() {
                            Ok(request) => request,
                            Err(_) => break,
                        },
                    };
                    match request {
                        FsRequest::BuildIndex {
                            generation,
                            root,
                            opts,
                        } => {
                            let cancelled = || wanted.load(Ordering::Acquire) != generation;
                            // Between batches: listings first, the rest
                            // waits in the queue.
                            let mut between = |emit: &mut dyn FnMut(UserEvent)| {
                                while let Ok(next) = rx.try_recv() {
                                    match next {
                                        list @ (FsRequest::ListDir { .. }
                                        | FsRequest::ReadFile { .. }
                                        | FsRequest::Search { .. }
                                        | FsRequest::WriteFile { .. }
                                        | FsRequest::CreateFile { .. }
                                        | FsRequest::CreateDir { .. }
                                        | FsRequest::RenamePath { .. }
                                        | FsRequest::DuplicatePath { .. }
                                        | FsRequest::MovePath { .. }
                                        | FsRequest::ImportPath { .. }
                                        | FsRequest::DeletePath { .. }) => {
                                            handle(list, &mut rules_cache, emit);
                                        }
                                        other => queue.push_back(other),
                                    }
                                }
                            };
                            build_index(
                                &root,
                                opts,
                                generation,
                                MAX_INDEX_ENTRIES,
                                INDEX_BATCH,
                                &cancelled,
                                &mut between,
                                &mut emit,
                            );
                        }
                        other => handle(other, &mut rules_cache, &mut emit),
                    }
                }
            });
        if let Err(err) = spawned {
            log::warn!("fs-worker thread failed to start: {err}");
        }
        Self { tx, wanted_index }
    }

    pub fn request(&self, request: FsRequest) {
        if let FsRequest::BuildIndex { generation, .. } = &request {
            self.wanted_index.store(*generation, Ordering::Release);
        }
        if self.tx.send(request).is_err() {
            log::warn!("fs-worker is not running; request dropped");
        }
    }

    /// Stops the index walk in progress (new root, sidebar closed).
    pub fn cancel_index(&self) {
        self.wanted_index.store(0, Ordering::Release);
    }
}

/// Walks `root` for the filter: relative file paths, sent in batches of
/// `batch` as `IndexProgress`, at most `cap`. Stops quietly once
/// `cancelled` (nothing more is sent); `between` runs after every batch
/// with the same sink.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn build_index(
    root: &Path,
    opts: WalkOpts,
    generation: u64,
    cap: usize,
    batch: usize,
    cancelled: &dyn Fn() -> bool,
    between: &mut dyn FnMut(&mut dyn FnMut(UserEvent)),
    emit: &mut dyn FnMut(UserEvent),
) {
    let mut paths: Vec<String> = Vec::with_capacity(batch);
    let mut total = 0usize;
    let mut truncated = false;
    for item in walker(root, opts, None).build() {
        if cancelled() {
            return;
        }
        let Ok(entry) = item else {
            continue;
        };
        if !entry
            .file_type()
            .is_some_and(|t| t.is_file() || t.is_symlink())
        {
            continue;
        }
        if total == cap {
            truncated = true;
            break;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        paths.push(rel.join("/"));
        total += 1;
        if paths.len() == batch {
            emit(UserEvent::IndexProgress {
                generation,
                paths: std::mem::replace(&mut paths, Vec::with_capacity(batch)),
                done: false,
                truncated: false,
            });
            between(emit);
        }
    }
    if cancelled() {
        return;
    }
    emit(UserEvent::IndexProgress {
        generation,
        paths,
        done: true,
        truncated,
    });
}

fn handle(request: FsRequest, rules_cache: &mut DirRulesCache, emit: &mut dyn FnMut(UserEvent)) {
    match request {
        // Run by the worker loop itself (it needs the queue).
        FsRequest::BuildIndex { .. } => {}
        FsRequest::ListDir {
            generation,
            node,
            path,
            opts,
        } => {
            let (entries, truncated) = match list_dir_cached(&path, opts, Some(rules_cache)) {
                Ok((entries, truncated)) => (Ok(entries), truncated),
                Err(err) => (Err(err), 0),
            };
            emit(UserEvent::DirListed {
                generation,
                node,
                entries,
                truncated,
            });
        }
        FsRequest::ReadFile {
            request,
            path,
            force_plain,
        } => {
            let result = super::document::load(request, &path, force_plain);
            emit(UserEvent::FileLoaded { request, result });
        }
        FsRequest::Search {
            request,
            text,
            line_starts,
            needle,
            case_sensitive,
        } => {
            let matches = super::document::find_all(
                &text,
                &line_starts,
                &needle,
                case_sensitive,
                super::document::MAX_MATCHES,
            );
            emit(UserEvent::SearchDone { request, matches });
        }
        FsRequest::WriteFile {
            request,
            path,
            bytes,
            version,
        } => match super::ops::write_file_atomic(&path, &bytes) {
            Ok(mtime) => emit(UserEvent::FileSaved {
                request,
                path,
                version,
                mtime,
                error: None,
            }),
            Err(err) => emit(UserEvent::FileSaved {
                request,
                path,
                version,
                mtime: None,
                error: Some(err),
            }),
        },
        FsRequest::CreateFile { request, path } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::CreateFile,
                result: super::ops::create_file(&path),
            });
        }
        FsRequest::CreateDir { request, path } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::CreateDir,
                result: super::ops::create_dir(&path),
            });
        }
        FsRequest::RenamePath { request, from, to } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::Rename,
                result: super::ops::rename(&from, &to),
            });
        }
        FsRequest::DuplicatePath { request, source } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::Duplicate,
                result: super::ops::duplicate(&source),
            });
        }
        FsRequest::ImportPath {
            request,
            source,
            dest_dir,
        } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::Import,
                result: super::ops::import(&source, &dest_dir),
            });
        }
        FsRequest::MovePath {
            request,
            source,
            dest_dir,
        } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::Move,
                result: super::ops::move_path(&source, &dest_dir),
            });
        }
        FsRequest::DeletePath {
            request,
            path,
            to_trash,
        } => {
            emit(UserEvent::FsOpDone {
                request,
                kind: super::ops::FsOpKind::Delete { to_trash },
                result: super::ops::delete(&path, to_trash),
            });
        }
    }
}

/// A walker over `path` with the tree's filters, `depth` levels deep.
pub fn walker(path: &Path, opts: WalkOpts, depth: Option<usize>) -> ignore::WalkBuilder {
    let mut builder = ignore::WalkBuilder::new(path);
    let respect = opts.respect_gitignore;
    builder
        .max_depth(depth)
        .follow_links(false)
        .hidden(!opts.show_hidden)
        .parents(respect)
        .ignore(respect)
        .git_ignore(respect)
        .git_global(respect)
        .git_exclude(respect)
        .filter_entry(|e| e.file_name() != ".git");
    builder
}

/// Lists `path` one level deep: entries in tree order, at most
/// [`MAX_DIR_ENTRIES`], and how many were left out.
///
/// `std::fs::read_dir` plus the ignore rules of `path` and its parents
/// (`.ignore`, and inside a git repository `.gitignore`,
/// `.git/info/exclude` and the global excludes). An `ignore` walk one level
/// deep reads the ignore files of every subfolder too, ~250 µs each on
/// Windows: half a second for a folder of 2 000 folders.
#[cfg(test)]
pub fn list_dir(path: &Path, opts: WalkOpts) -> Result<(Vec<DirEntryInfo>, u32), String> {
    list_dir_cached(path, opts, None)
}

fn list_dir_cached(
    path: &Path,
    opts: WalkOpts,
    cache: Option<&mut DirRulesCache>,
) -> Result<(Vec<DirEntryInfo>, u32), String> {
    let read = std::fs::read_dir(path).map_err(|err| err.to_string())?;
    let rules = opts.respect_gitignore.then(|| match cache {
        Some(c) => c.get_or_build(path),
        None => Arc::new(DirRules::of(path)),
    });
    let mut entries: Vec<(DirEntryInfo, std::fs::DirEntry)> = Vec::new();
    for item in read {
        let entry = match item {
            Ok(entry) => entry,
            Err(err) => {
                log::debug!("fs-worker: {}: {err}", path.display());
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || (!opts.show_hidden && name.starts_with('.')) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let entry_path = entry.path();
        let kind = if file_type.is_symlink() {
            EntryKind::Symlink {
                target_is_dir: std::fs::metadata(&entry_path).is_ok_and(|m| m.is_dir()),
            }
        } else if file_type.is_dir() {
            EntryKind::Dir
        } else {
            // Size is read below, only for the entries that are kept.
            EntryKind::File { size: 0 }
        };
        let is_dir = matches!(
            kind,
            EntryKind::Dir
                | EntryKind::Symlink {
                    target_is_dir: true
                }
        );
        if rules
            .as_ref()
            .is_some_and(|r| r.ignores(&entry_path, is_dir))
        {
            continue;
        }
        entries.push((DirEntryInfo { name, kind }, entry));
    }
    entries.sort_by(|a, b| compare_entries(&a.0, &b.0));
    let truncated = entries.len().saturating_sub(MAX_DIR_ENTRIES);
    entries.truncate(MAX_DIR_ENTRIES);
    let entries = entries
        .into_iter()
        .map(|(mut info, entry)| {
            if let EntryKind::File { size } = &mut info.kind {
                *size = entry.metadata().map_or(0, |m| m.len());
            }
            info
        })
        .collect();
    Ok((entries, u32::try_from(truncated).unwrap_or(u32::MAX)))
}

type IgnoreStamp = Vec<(PathBuf, Option<SystemTime>)>;

/// Bounded cache of compiled [`DirRules`] keyed by directory path and validated
/// against the `(path, mtime)` stamp of every applicable ignore file.
#[derive(Default)]
struct DirRulesCache {
    entries: HashMap<PathBuf, (IgnoreStamp, Arc<DirRules>)>,
}

const MAX_RULES_CACHE: usize = 64;

impl DirRulesCache {
    fn get_or_build(&mut self, dir: &Path) -> Arc<DirRules> {
        let stamp = ignore_files_stamp(dir);
        if let Some((cached_stamp, rules)) = self.entries.get(dir)
            && *cached_stamp == stamp
        {
            return Arc::clone(rules);
        }
        let rules = Arc::new(DirRules::of(dir));
        if self.entries.len() >= MAX_RULES_CACHE {
            self.entries.clear();
        }
        self.entries
            .insert(dir.to_path_buf(), (stamp, Arc::clone(&rules)));
        rules
    }
}

fn ignore_files_stamp(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let repo = dir.ancestors().find(|a| a.join(".git").exists());
    let mut stamp = Vec::new();
    for level in dir.ancestors() {
        for name in [".ignore", ".gitignore"] {
            if name == ".gitignore" && repo.is_none() {
                continue;
            }
            let file = level.join(name);
            if let Ok(meta) = std::fs::metadata(&file)
                && meta.is_file()
            {
                stamp.push((file, meta.modified().ok()));
            }
        }
        if Some(level) == repo {
            break;
        }
    }
    if let Some(repo) = repo {
        let exclude = repo.join(".git").join("info").join("exclude");
        if let Ok(meta) = std::fs::metadata(&exclude)
            && meta.is_file()
        {
            stamp.push((exclude, meta.modified().ok()));
        }
    }
    stamp
}

/// The ignore rules that apply to the entries of one folder, most
/// specific first.
struct DirRules {
    matchers: Vec<ignore::gitignore::Gitignore>,
}

impl DirRules {
    fn of(dir: &Path) -> Self {
        use ignore::gitignore::{Gitignore, GitignoreBuilder};
        let repo = dir.ancestors().find(|a| a.join(".git").exists());
        let mut matchers = Vec::new();
        for level in dir.ancestors() {
            // `.ignore` wins over `.gitignore` at the same level;
            // `.gitignore` counts only inside a repository.
            for name in [".ignore", ".gitignore"] {
                if name == ".gitignore" && repo.is_none() {
                    continue;
                }
                let file = level.join(name);
                if file.is_file() {
                    let (matcher, err) = Gitignore::new(&file);
                    if let Some(err) = err {
                        log::debug!("fs-worker: {}: {err}", file.display());
                    }
                    if !matcher.is_empty() {
                        matchers.push(matcher);
                    }
                }
            }
            if Some(level) == repo {
                break;
            }
        }
        if let Some(repo) = repo {
            let mut exclude = GitignoreBuilder::new(repo);
            exclude.add(repo.join(".git").join("info").join("exclude"));
            if let Ok(matcher) = exclude.build()
                && !matcher.is_empty()
            {
                matchers.push(matcher);
            }
            let (global, _) = Gitignore::global();
            if !global.is_empty() {
                matchers.push(global);
            }
        }
        Self { matchers }
    }

    /// Whether the first rule that says anything about `path` ignores it.
    fn ignores(&self, path: &Path, is_dir: bool) -> bool {
        for matcher in &self.matchers {
            match matcher.matched(path, is_dir) {
                ignore::Match::Ignore(_) => return true,
                ignore::Match::Whitelist(_) => return false,
                ignore::Match::None => {}
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("xlr8-fs-{tag}-{}-{nanos}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    const ALL: WalkOpts = WalkOpts {
        show_hidden: true,
        respect_gitignore: true,
    };

    fn names(path: &Path, opts: WalkOpts) -> Vec<String> {
        let (entries, _) = list_dir(path, opts).expect("listed");
        entries.into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn gitignore_is_respected_unless_disabled() {
        let dir = temp_dir("gitignore");
        // A `.git` folder makes `ignore` treat this as a repository.
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".gitignore"), "target/\n*.log\n").unwrap();
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("build.log"), "x").unwrap();
        fs::write(dir.join("main.rs"), "fn main() {}").unwrap();
        fs::write(dir.join("src").join("trace.log"), "x").unwrap();
        fs::write(dir.join("src").join("lib.rs"), "").unwrap();

        assert_eq!(names(&dir, ALL), ["src", ".gitignore", "main.rs"]);
        // Parent `.gitignore` files apply to a subfolder.
        assert_eq!(names(&dir.join("src"), ALL), ["lib.rs"]);
        let no_ignore = WalkOpts {
            respect_gitignore: false,
            ..ALL
        };
        // `.git/` stays hidden either way.
        assert_eq!(
            names(&dir, no_ignore),
            ["src", "target", ".gitignore", "build.log", "main.rs"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hidden_entries_follow_show_hidden() {
        let dir = temp_dir("hidden");
        fs::create_dir_all(dir.join(".config")).unwrap();
        fs::write(dir.join(".env"), "A=1").unwrap();
        fs::write(dir.join("README.md"), "").unwrap();
        assert_eq!(names(&dir, ALL), [".config", ".env", "README.md"]);
        let no_hidden = WalkOpts {
            show_hidden: false,
            ..ALL
        };
        assert_eq!(names(&dir, no_hidden), ["README.md"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn order_sizes_and_truncation() {
        let dir = temp_dir("order");
        fs::create_dir_all(dir.join("zeta")).unwrap();
        fs::create_dir_all(dir.join("Alpha")).unwrap();
        fs::write(dir.join("b.txt"), "12345").unwrap();
        fs::write(dir.join("A.txt"), "").unwrap();
        let (entries, truncated) = list_dir(&dir, ALL).unwrap();
        let got: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            got,
            [
                ("Alpha", EntryKind::Dir),
                ("zeta", EntryKind::Dir),
                ("A.txt", EntryKind::File { size: 0 }),
                ("b.txt", EntryKind::File { size: 5 }),
            ]
        );
        assert_eq!(truncated, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_over_the_cap_is_truncated() {
        let dir = temp_dir("cap");
        for i in 0..MAX_DIR_ENTRIES + 1_000 {
            fs::write(dir.join(format!("f{i:05}.txt")), "").unwrap();
        }
        let (entries, truncated) = list_dir(&dir, ALL).unwrap();
        assert_eq!(entries.len(), MAX_DIR_ENTRIES);
        assert_eq!(truncated, 1_000);
        assert_eq!(entries[0].name, "f00000.txt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn symlinks_are_listed_not_followed() {
        let dir = temp_dir("symlink");
        fs::create_dir_all(dir.join("real").join("inner")).unwrap();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).is_ok();
        // Needs Developer Mode or admin rights on Windows: skipped without.
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(dir.join("real"), dir.join("link")).is_ok();
        if !made {
            eprintln!("symlinks unavailable here; skipped");
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        let (entries, _) = list_dir(&dir, ALL).unwrap();
        let link = entries.iter().find(|e| e.name == "link").expect("link");
        assert_eq!(
            link.kind,
            EntryKind::Symlink {
                target_is_dir: true
            }
        );
        // In the tree a link never becomes a folder node.
        let mut tree = super::super::tree::FileTree::new(dir.clone(), None, 1);
        tree.begin_load(0);
        tree.apply_listing(0, Ok(entries), 0);
        let id = tree.find(&dir.join("link")).expect("link node");
        assert_eq!(tree.begin_load(id), None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Runs [`build_index`] on `dir` and returns its messages.
    fn index(dir: &Path, cap: usize, batch: usize, cancel_after: Option<usize>) -> Vec<UserEvent> {
        let mut events = Vec::new();
        let sent = std::cell::Cell::new(0usize);
        let cancelled = || cancel_after.is_some_and(|n| sent.get() >= n);
        let mut between = |_: &mut dyn FnMut(UserEvent)| {};
        let mut emit = |ev: UserEvent| {
            sent.set(sent.get() + 1);
            events.push(ev);
        };
        build_index(dir, ALL, 9, cap, batch, &cancelled, &mut between, &mut emit);
        events
    }

    fn index_dir(tag: &str, files: usize) -> PathBuf {
        let dir = temp_dir(tag);
        fs::create_dir_all(dir.join("a").join("deep")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(
            dir.join(".gitignore"),
            "ignored/
",
        )
        .unwrap();
        fs::create_dir_all(dir.join("ignored")).unwrap();
        fs::write(dir.join("ignored").join("x.txt"), "").unwrap();
        for i in 0..files {
            fs::write(dir.join("a").join("deep").join(format!("f{i}.txt")), "").unwrap();
        }
        dir
    }

    #[test]
    fn index_walks_everything_in_batches_with_relative_paths() {
        let dir = index_dir("index", 5);
        let events = index(&dir, 100, 2, None);
        let mut all = Vec::new();
        let mut last_done = false;
        for ev in &events {
            let UserEvent::IndexProgress {
                generation,
                paths,
                done,
                truncated,
            } = ev
            else {
                panic!("unexpected {ev:?}");
            };
            assert_eq!(*generation, 9);
            assert!(!truncated);
            assert!(paths.len() <= 2);
            all.extend(paths.iter().cloned());
            last_done = *done;
        }
        assert!(last_done);
        all.sort();
        assert_eq!(all.len(), 6, "{all:?}");
        assert!(all.contains(&".gitignore".to_owned()));
        assert!(all.contains(&"a/deep/f0.txt".to_owned()));
        assert!(
            !all.iter()
                .any(|p| p.starts_with("ignored") || p.starts_with(".git/"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_stops_at_the_cap_and_says_so() {
        let dir = index_dir("index-cap", 30);
        let events = index(&dir, 10, 4, None);
        let total: usize = events
            .iter()
            .map(|ev| match ev {
                UserEvent::IndexProgress { paths, .. } => paths.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(total, 10);
        assert!(matches!(
            events.last(),
            Some(UserEvent::IndexProgress {
                done: true,
                truncated: true,
                ..
            })
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelled_index_sends_nothing_more() {
        let dir = index_dir("index-cancel", 30);
        // Cancelled after the first batch: no final message.
        let events = index(&dir, 1_000, 4, Some(1));
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0],
            UserEvent::IndexProgress { done: false, .. }
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn listings_are_answered_while_indexing_and_a_new_index_cancels_the_old() {
        let dir = index_dir("index-worker", 3);
        let (tx, rx) = mpsc::channel();
        let worker = FsWorker::spawn_with(move |ev| {
            let _ = tx.send(ev);
        });
        worker.request(FsRequest::BuildIndex {
            generation: 1,
            root: dir.clone(),
            opts: ALL,
        });
        worker.request(FsRequest::ListDir {
            generation: 5,
            node: 0,
            path: dir.clone(),
            opts: ALL,
        });
        worker.request(FsRequest::BuildIndex {
            generation: 2,
            root: dir.clone(),
            opts: ALL,
        });
        let mut listed = false;
        let mut done_generations = Vec::new();
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
            match ev {
                UserEvent::DirListed { generation: 5, .. } => listed = true,
                UserEvent::IndexProgress {
                    generation,
                    done: true,
                    ..
                } => {
                    done_generations.push(generation);
                    if generation == 2 {
                        break;
                    }
                }
                _ => {}
            }
        }
        assert!(listed);
        // Generation 1 may have finished before 2 was asked for, but 2
        // always completes and nothing of 1 follows it.
        assert_eq!(done_generations.last(), Some(&2));
        worker.cancel_index();
        let _ = fs::remove_dir_all(&dir);
    }

    /// The Files filter and the quick search index at once (SPEC 32): each
    /// has its own worker, so neither cancels the other.
    #[test]
    fn two_indexes_run_at_once_and_dropping_one_keeps_the_other() {
        let dir = index_dir("index-two", 30);
        let (tx, rx) = mpsc::channel();
        let spawn = |tx: mpsc::Sender<UserEvent>| {
            FsWorker::spawn_with(move |ev| {
                let _ = tx.send(ev);
            })
        };
        let filter = spawn(tx.clone());
        let quick = spawn(tx);
        for (worker, generation) in [(&filter, 1), (&quick, 1 << 63)] {
            worker.request(FsRequest::BuildIndex {
                generation,
                root: dir.clone(),
                opts: ALL,
            });
        }
        let mut done = Vec::new();
        while done.len() < 2 {
            let ev = rx.recv_timeout(Duration::from_secs(5)).expect("progress");
            if let UserEvent::IndexProgress {
                generation,
                done: true,
                ..
            } = ev
            {
                done.push(generation);
            }
        }
        done.sort_unstable();
        assert_eq!(done, [1, 1 << 63]);
        drop(quick);
        assert_eq!(filter.wanted_index.load(Ordering::Acquire), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_folder_is_an_error() {
        let missing = temp_dir("missing").join("nope");
        assert!(list_dir(&missing, ALL).is_err());
    }

    #[test]
    fn worker_answers_with_dir_listed() {
        let dir = temp_dir("worker");
        fs::write(dir.join("a.txt"), "").unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = FsWorker::spawn_with(move |ev| {
            let _ = tx.send(ev);
        });
        worker.request(FsRequest::ListDir {
            generation: 7,
            node: 3,
            path: dir.clone(),
            opts: ALL,
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(UserEvent::DirListed {
                generation,
                node,
                entries,
                truncated,
            }) => {
                assert_eq!((generation, node, truncated), (7, 3, 0));
                assert_eq!(entries.expect("ok")[0].name, "a.txt");
            }
            Ok(other) => panic!("unexpected {other:?}"),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                panic!("no answer")
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_executes_crud_requests_and_emits_fs_op_done() {
        let dir = temp_dir("worker-crud");
        let (tx, rx) = mpsc::channel();
        let worker = FsWorker::spawn_with(move |ev| {
            let _ = tx.send(ev);
        });

        let file = dir.join("sub").join("hello.rs");
        worker.request(FsRequest::CreateFile {
            request: 1,
            path: file.clone(),
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(UserEvent::FsOpDone {
                request: 1,
                kind: super::super::ops::FsOpKind::CreateFile,
                result: Ok(out),
            }) => assert_eq!(out.path, file),
            other => panic!("unexpected {other:?}"),
        }

        let renamed = dir.join("sub").join("lib.rs");
        worker.request(FsRequest::RenamePath {
            request: 2,
            from: file.clone(),
            to: renamed.clone(),
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(UserEvent::FsOpDone {
                request: 2,
                kind: super::super::ops::FsOpKind::Rename,
                result: Ok(out),
            }) => {
                assert_eq!(out.path, renamed);
                assert_eq!(out.from.as_deref(), Some(file.as_path()));
            }
            other => panic!("unexpected {other:?}"),
        }

        worker.request(FsRequest::DeletePath {
            request: 3,
            path: renamed.clone(),
            to_trash: false,
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(UserEvent::FsOpDone {
                request: 3,
                kind: super::super::ops::FsOpKind::Delete { to_trash: false },
                result: Ok(_),
            }) => assert!(!renamed.exists()),
            other => panic!("unexpected {other:?}"),
        }

        let saved_path = dir.join("saved.rs");
        worker.request(FsRequest::WriteFile {
            request: 4,
            path: saved_path.clone(),
            bytes: b"fn main() {}\n".to_vec(),
            version: 7,
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(UserEvent::FileSaved {
                request: 4,
                path,
                version: 7,
                mtime,
                error: None,
            }) => {
                assert_eq!(path, saved_path);
                assert!(mtime.is_some());
                assert_eq!(fs::read(&saved_path).unwrap(), b"fn main() {}\n");
            }
            other => panic!("unexpected {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
