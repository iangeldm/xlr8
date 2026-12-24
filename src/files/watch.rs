//! Bounded folder watcher of the file tree (SPEC 13).
//!
//! `notify`, non-recursive, on the tree's root and each expanded folder: at
//! most [`MAX_WATCHED_DIRS`], the most recently expanded ones (a recursive
//! watch of a big repo exhausts inotify's limits on Linux). The `fs-watch`
//! thread collects the folders whose entries changed and, once no event
//! came for [`DEBOUNCE`] (or [`MAX_WAIT`] after the first one), sends them
//! as [`UserEvent::FsChanged`]. The UI relists only those folders and asks
//! git for the changes again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use winit::event_loop::EventLoopProxy;

use super::MAX_WATCHED_DIRS;
use crate::event::UserEvent;
use crate::lsp::protocol::FileChangeType;

/// Quiet time after the last event before reporting.
pub const DEBOUNCE: Duration = Duration::from_millis(200);

/// A folder that keeps changing is reported at least this often.
const MAX_WAIT: Duration = Duration::from_secs(1);

enum Msg {
    /// The folders to watch now (replaces the previous set).
    Set(Vec<PathBuf>),
    Event(notify::Result<notify::Event>),
}

/// Handle of the `fs-watch` thread; dropping it ends the thread and the
/// watches.
pub struct DirWatcher {
    tx: mpsc::Sender<Msg>,
}

impl DirWatcher {
    /// Starts `fs-watch`. `None` (logged) when `notify` or the thread cannot
    /// start: the tree then refreshes on the git triggers only.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
        Self::spawn_with(move |event| proxy.send_event(event).is_ok())
    }

    pub(crate) fn spawn_with(send: impl Fn(UserEvent) -> bool + Send + 'static) -> Option<Self> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let events = tx.clone();
        let watcher = RecommendedWatcher::new(
            move |event| {
                let _ = events.send(Msg::Event(event));
            },
            notify::Config::default(),
        );
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(err) => {
                log::warn!(
                    "files: cannot start the folder watcher: {err}; refreshing on git triggers only"
                );
                return None;
            }
        };
        let spawned = std::thread::Builder::new()
            .name("fs-watch".into())
            .spawn(move || watch_loop(watcher, &rx, &send));
        if let Err(err) = spawned {
            log::warn!(
                "files: cannot start the fs-watch thread: {err}; refreshing on git triggers only"
            );
            return None;
        }
        Some(Self { tx })
    }

    /// Watches exactly `dirs` (at most [`MAX_WATCHED_DIRS`] are kept: the
    /// last ones).
    pub fn set(&self, dirs: Vec<PathBuf>) {
        let _ = self.tx.send(Msg::Set(dirs));
    }
}

fn watch_loop(
    mut watcher: RecommendedWatcher,
    rx: &mpsc::Receiver<Msg>,
    send: &dyn Fn(UserEvent) -> bool,
) {
    let mut watched: Vec<PathBuf> = Vec::new();
    let mut pending: BTreeSet<PathBuf> = BTreeSet::new();
    // The files behind them, and whether they appeared.
    let mut files: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut first: Option<Instant> = None;
    let mut last: Option<Instant> = None;
    loop {
        let deadline = match (first, last) {
            (Some(first), Some(last)) => Some((last + DEBOUNCE).min(first + MAX_WAIT)),
            _ => None,
        };
        let received = match deadline {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(deadline) => rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        };
        match received {
            Ok(Msg::Set(mut dirs)) => {
                if dirs.len() > MAX_WATCHED_DIRS {
                    dirs.drain(..dirs.len() - MAX_WATCHED_DIRS);
                }
                for dir in watched.iter().filter(|d| !dirs.contains(d)) {
                    let _ = watcher.unwatch(dir);
                }
                let mut now_watched = Vec::with_capacity(dirs.len());
                for dir in dirs {
                    if watched.contains(&dir) {
                        now_watched.push(dir);
                        continue;
                    }
                    match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                        Ok(()) => now_watched.push(dir),
                        Err(err) => log::warn!("files: cannot watch {}: {err}", dir.display()),
                    }
                }
                watched = now_watched;
                pending.retain(|d| watched.contains(d));
            }
            Ok(Msg::Event(Ok(event))) => {
                if matches!(event.kind, EventKind::Access(_)) {
                    continue;
                }
                let now = Instant::now();
                let appears = matches!(
                    event.kind,
                    EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
                );
                for path in &event.paths {
                    let dirs = affected_dirs(path, &watched);
                    if !dirs.is_empty() {
                        *files.entry(path.clone()).or_default() |= appears;
                    }
                    pending.extend(dirs);
                }
                if !pending.is_empty() {
                    first.get_or_insert(now);
                    last = Some(now);
                }
            }
            Ok(Msg::Event(Err(err))) => log::warn!("files: watcher error: {err}"),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let due = match (first, last) {
            (Some(first), Some(last)) => {
                let now = Instant::now();
                now >= last + DEBOUNCE || now >= first + MAX_WAIT
            }
            _ => false,
        };
        if due {
            first = None;
            last = None;
            let dirs: Vec<PathBuf> = std::mem::take(&mut pending).into_iter().collect();
            let files = std::mem::take(&mut files)
                .into_iter()
                .filter_map(|(path, appeared)| {
                    file_change(&path, appeared).map(|change| (path, change))
                })
                .collect();
            if !dirs.is_empty() && !send(UserEvent::FsChanged { dirs, files }) {
                break; // The event loop is gone.
            }
        }
    }
}

/// What happened to `path` in the end; `None` for a folder, whose files are
/// told one by one.
fn file_change(path: &Path, appeared: bool) -> Option<FileChangeType> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => None,
        Ok(_) if appeared => Some(FileChangeType::Created),
        Ok(_) => Some(FileChangeType::Changed),
        Err(_) => Some(FileChangeType::Deleted),
    }
}

/// The watched folders whose listing `path` changes: its parent, and the
/// path itself when it is a watched folder (deleted or renamed).
fn affected_dirs(path: &Path, watched: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(parent) = path.parent()
        && watched.iter().any(|w| w == parent)
    {
        dirs.push(parent.to_path_buf());
    }
    if watched.iter().any(|w| w == path) {
        dirs.push(path.to_path_buf());
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("xlr8-watch-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        // FSEvents reports canonical paths: on macOS the temp dir lives
        // under the `/var` -> `/private/var` symlink.
        fs::canonicalize(&dir).unwrap_or(dir)
    }

    /// Waits for the next `FsChanged` naming `dir` and a file. macOS may tell
    /// late that the folder itself was created, before it was watched: that
    /// one names no file.
    fn expect_change(
        rx: &mpsc::Receiver<UserEvent>,
        dir: &Path,
        what: &str,
    ) -> Vec<(PathBuf, FileChangeType)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if let Ok(UserEvent::FsChanged { dirs, files }) = rx.recv_timeout(left)
                && dirs.iter().any(|d| d == dir)
                && !files.is_empty()
            {
                return files;
            }
        }
        panic!("no FsChanged for {} after {what}", dir.display());
    }

    #[test]
    fn create_delete_and_rename_are_reported_per_folder() {
        let root = temp_dir("events");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let (tx, rx) = mpsc::channel();
        let Some(watcher) = DirWatcher::spawn_with(move |ev| tx.send(ev).is_ok()) else {
            eprintln!("notify unavailable here; skipped");
            return;
        };
        watcher.set(vec![root.clone(), sub.clone()]);
        // Let the watches settle.
        std::thread::sleep(Duration::from_millis(100));

        fs::write(sub.join("new.txt"), "x").unwrap();
        let files = expect_change(&rx, &sub, "create");
        assert_eq!(files, [(sub.join("new.txt"), FileChangeType::Created)]);
        fs::rename(sub.join("new.txt"), sub.join("renamed.txt")).unwrap();
        let files = expect_change(&rx, &sub, "rename");
        assert!(files.contains(&(sub.join("new.txt"), FileChangeType::Deleted)));
        assert!(files.contains(&(sub.join("renamed.txt"), FileChangeType::Created)));
        // Some systems tell the end of a write apart from its start.
        std::thread::sleep(DEBOUNCE * 2);
        while rx.try_recv().is_ok() {}
        fs::write(sub.join("renamed.txt"), "changed").unwrap();
        let files = expect_change(&rx, &sub, "write");
        assert_eq!(files, [(sub.join("renamed.txt"), FileChangeType::Changed)]);
        fs::remove_file(sub.join("renamed.txt")).unwrap();
        let files = expect_change(&rx, &sub, "delete");
        assert_eq!(files, [(sub.join("renamed.txt"), FileChangeType::Deleted)]);
        fs::write(root.join("top.txt"), "x").unwrap();
        expect_change(&rx, &root, "create at the root");

        // An unwatched folder is not reported.
        watcher.set(vec![root.clone()]);
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
        fs::write(sub.join("quiet.txt"), "x").unwrap();
        let deadline = Instant::now() + DEBOUNCE * 3;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if let Ok(UserEvent::FsChanged { dirs, .. }) = rx.recv_timeout(left) {
                assert!(!dirs.contains(&sub), "{dirs:?}");
            }
        }
        drop(watcher);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn affected_dirs_are_the_watched_parent_and_the_folder_itself() {
        let watched = vec![PathBuf::from("/r"), PathBuf::from("/r/a")];
        assert_eq!(
            affected_dirs(Path::new("/r/a/f.txt"), &watched),
            [PathBuf::from("/r/a")]
        );
        assert_eq!(
            affected_dirs(Path::new("/r/a"), &watched),
            [PathBuf::from("/r"), PathBuf::from("/r/a")]
        );
        assert!(affected_dirs(Path::new("/r/b/f.txt"), &watched).is_empty());
    }
}
