//! Debounced atomic JSON writing (SPEC 09), reused by SPEC 13 for
//! `session.json`.
//!
//! [`JsonWriter`] has no thread of its own: it lives in the thread that owns
//! the data (the `history-store` thread here) and tells it *when* each file
//! is due. The owner serializes only then, so a burst of changes costs one
//! serialization, and it can check [`JsonWriter::externally_modified`] right
//! before writing. The UI thread never serializes nor writes.
//!
//! Per path: the first change starts the clock, every change pushes the
//! write [`DEBOUNCE`] later, and a file never waits more than [`MAX_DELAY`]
//! under continuous changes.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::config::init::write_atomic;

/// Quiet time after the last change before writing.
pub const DEBOUNCE: Duration = Duration::from_secs(2);
/// Longest delay after the first unsaved change.
pub const MAX_DELAY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
struct Pending {
    first: Instant,
    last: Instant,
}

/// Debounce schedule and atomic writes, one pending write per path.
#[derive(Debug)]
pub struct JsonWriter {
    pending: HashMap<PathBuf, Pending>,
    /// `mtime` of each file after our last read or write (`None`: it did not
    /// exist).
    known_mtime: HashMap<PathBuf, Option<SystemTime>>,
    debounce: Duration,
    max_delay: Duration,
}

impl Default for JsonWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonWriter {
    pub fn new() -> Self {
        Self::with_timing(DEBOUNCE, MAX_DELAY)
    }

    pub fn with_timing(debounce: Duration, max_delay: Duration) -> Self {
        Self {
            pending: HashMap::new(),
            known_mtime: HashMap::new(),
            debounce,
            max_delay,
        }
    }

    /// Changes the timing of future deadlines (hot config reload, SPEC 14).
    pub fn set_timing(&mut self, debounce: Duration, max_delay: Duration) {
        self.debounce = debounce;
        self.max_delay = max_delay;
    }

    /// Drops the pending write of `path` (SPEC 14: the saved session was
    /// cleared, so the change before it must not write it again).
    pub fn cancel(&mut self, path: &Path) {
        self.pending.remove(path);
    }

    /// `path` changed at `now`: (re)schedules its write. Changes to the same
    /// path coalesce into one write.
    pub fn mark_dirty(&mut self, path: &Path, now: Instant) {
        self.pending
            .entry(path.to_path_buf())
            .and_modify(|p| p.last = now)
            .or_insert(Pending {
                first: now,
                last: now,
            });
    }

    #[cfg(test)]
    pub fn is_pending(&self, path: &Path) -> bool {
        self.pending.contains_key(path)
    }

    fn deadline(&self, p: &Pending) -> Instant {
        (p.last + self.debounce).min(p.first + self.max_delay)
    }

    /// Earliest moment a pending write is due.
    pub fn next_due(&self) -> Option<Instant> {
        self.pending.values().map(|p| self.deadline(p)).min()
    }

    /// Paths whose write is due at `now`.
    pub fn due(&self, now: Instant) -> Vec<PathBuf> {
        self.pending
            .iter()
            .filter(|(_, p)| self.deadline(p) <= now)
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Every path with a pending write (flush on shutdown).
    pub fn pending_paths(&self) -> Vec<PathBuf> {
        self.pending.keys().cloned().collect()
    }

    /// Remembers the current `mtime` of `path` (after reading it).
    pub fn note_read(&mut self, path: &Path) {
        self.known_mtime.insert(path.to_path_buf(), mtime(path));
    }

    /// Whether `path` changed on disk since our last read or write (for
    /// example `--import-settings` while xlr8 runs). A path never read nor
    /// written counts as unchanged.
    pub fn externally_modified(&self, path: &Path) -> bool {
        match self.known_mtime.get(path) {
            Some(known) => mtime(path) != *known,
            None => false,
        }
    }

    /// Writes `contents` atomically (creating the parent directory), clears
    /// the pending write and remembers the new `mtime`. On error the write
    /// is tried again after the usual wait.
    pub fn write(&mut self, path: &Path, contents: &str) -> io::Result<()> {
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| write_atomic(path, contents.as_bytes()));
        match written {
            Ok(()) => {
                self.pending.remove(path);
                self.note_read(path);
            }
            Err(_) => self.postpone(path),
        }
        written
    }

    /// Starts the wait of a pending write over.
    pub fn postpone(&mut self, path: &Path) {
        if self.pending.remove(path).is_some() {
            self.mark_dirty(path, Instant::now());
        }
    }

    /// Forgets what is known of `path`: if it exists, it counts as changed.
    pub fn note_unread(&mut self, path: &Path) {
        self.known_mtime.insert(path.to_path_buf(), None);
    }
}

/// Modification time of `path`; `None` when it does not exist or the OS
/// cannot tell.
fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "xlr8-test-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn debounce_moves_with_each_change() {
        let mut w = JsonWriter::new();
        let p = Path::new("a.json");
        let t0 = Instant::now();
        assert!(w.next_due().is_none());
        w.mark_dirty(p, t0);
        assert_eq!(w.next_due(), Some(t0 + 2 * S));
        w.mark_dirty(p, t0 + S);
        assert_eq!(w.next_due(), Some(t0 + 3 * S));
        assert!(w.due(t0 + 2 * S).is_empty());
        assert_eq!(w.due(t0 + 3 * S), vec![p.to_path_buf()]);
    }

    #[test]
    fn continuous_changes_wait_at_most_max_delay() {
        let mut w = JsonWriter::new();
        let p = Path::new("a.json");
        let t0 = Instant::now();
        for i in 0..40 {
            w.mark_dirty(p, t0 + i * S);
        }
        assert_eq!(w.next_due(), Some(t0 + 30 * S));
        assert_eq!(w.due(t0 + 30 * S).len(), 1);
    }

    #[test]
    fn paths_are_independent() {
        let mut w = JsonWriter::new();
        let t0 = Instant::now();
        w.mark_dirty(Path::new("a.json"), t0);
        w.mark_dirty(Path::new("b.json"), t0 + 5 * S);
        assert_eq!(w.next_due(), Some(t0 + 2 * S));
        assert_eq!(w.due(t0 + 3 * S), vec![PathBuf::from("a.json")]);
        assert_eq!(w.pending_paths().len(), 2);
    }

    #[test]
    fn a_failed_write_waits_before_the_next_try() {
        let dir = temp_dir("json-writer-fails");
        // A folder where the file goes: it cannot be replaced.
        let path = dir.join("x.json");
        std::fs::create_dir_all(path.join("inside")).expect("folder");
        let mut w = JsonWriter::new();
        let Some(long_ago) = Instant::now().checked_sub(60 * S) else {
            return;
        };
        w.mark_dirty(&path, long_ago);
        assert_eq!(w.due(Instant::now()).len(), 1);
        assert!(w.write(&path, "{}").is_err());
        assert!(w.is_pending(&path));
        assert!(w.due(Instant::now()).is_empty(), "it would never rest");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_is_atomic_and_tracks_external_changes() {
        let dir = temp_dir("json-writer");
        let path = dir.join("nested").join("x.json");
        let mut w = JsonWriter::new();
        // Never read nor written: not "external".
        assert!(!w.externally_modified(&path));
        w.note_read(&path);
        assert!(!w.externally_modified(&path));

        w.mark_dirty(&path, Instant::now());
        w.write(&path, "{\"a\": 1}").expect("write");
        assert!(!w.is_pending(&path));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "{\"a\": 1}");
        assert!(!w.externally_modified(&path));
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        assert!(!Path::new(&tmp).exists());

        // Someone else rewrites the file.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, "{\"a\": 2}").expect("external write");
        let _ = std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now() + Duration::from_secs(5)));
        assert!(w.externally_modified(&path));
        w.note_read(&path);
        assert!(!w.externally_modified(&path));

        std::fs::remove_file(&path).expect("remove");
        assert!(w.externally_modified(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
