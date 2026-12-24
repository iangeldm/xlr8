//! `history-store` thread (SPEC 09): loads `history.json` and `stats.json`
//! at startup and keeps them saved.
//!
//! Mirror pattern: the UI thread applies every change to its own
//! [`History`]/[`Stats`] and sends the same [`StoreEvent`] here, where a
//! second copy is updated, serialized and written with a [`JsonWriter`]
//! (debounced, atomic). The UI thread never serializes nor touches the disk.
//!
//! Before writing, a file changed by someone else (`--import-settings` with
//! xlr8 open) is read back and the changes not yet saved are replayed on top
//! of it: the history merges with the external file, the statistics adopt
//! it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::stats::Stats;
use super::{FinishedCommand, History, unix_secs};
use crate::persist::JsonWriter;

/// Changes mirrored from the UI thread.
#[derive(Debug, Clone)]
pub enum StoreEvent {
    Record(FinishedCommand),
    ActiveTime { day: String, secs: u64 },
    SetMaxEntries(usize),
    ClearHistory,
    ResetStats,
    Shutdown,
}

/// What the store hands to the UI thread: at startup, and again when it
/// adopted a file changed outside xlr8.
pub struct Loaded {
    pub history: History,
    pub stats: Stats,
    /// User-facing problems (corrupt files), shown as toasts.
    pub warnings: Vec<String>,
}

/// Where the files live and how long writes wait.
#[derive(Debug, Clone)]
pub struct StoreConfig {
    pub history_file: PathBuf,
    pub stats_file: PathBuf,
    pub max_entries: usize,
    pub debounce: Duration,
    pub max_delay: Duration,
}

impl StoreConfig {
    pub fn new(history_file: PathBuf, stats_file: PathBuf, max_entries: usize) -> Self {
        Self {
            history_file,
            stats_file,
            max_entries,
            debounce: crate::persist::DEBOUNCE,
            max_delay: crate::persist::MAX_DELAY,
        }
    }
}

/// Handle of the `history-store` thread.
pub struct HistoryStore {
    tx: Sender<StoreEvent>,
    done: Receiver<()>,
    handle: Option<JoinHandle<()>>,
}

impl HistoryStore {
    /// Starts the thread. `on_loaded` runs on it with the loaded data (and
    /// again after adopting an externally changed file).
    pub fn spawn(config: StoreConfig, on_loaded: impl FnMut(Loaded) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("history-store".to_owned())
            .spawn(move || {
                Store::load(config, on_loaded).run(&rx);
                let _ = done_tx.send(());
            });
        let handle = match handle {
            Ok(h) => Some(h),
            Err(err) => {
                log::error!("history: cannot start the store thread: {err}");
                None
            }
        };
        Self { tx, done, handle }
    }

    /// Mirrors a change (non-blocking).
    pub fn send(&self, event: StoreEvent) {
        if self.tx.send(event).is_err() {
            log::warn!("history: store thread is gone; change not saved");
        }
    }

    /// Flushes every pending write, waiting at most `timeout`.
    pub fn shutdown(&mut self, timeout: Duration) {
        let Some(handle) = self.handle.take() else {
            return;
        };
        let _ = self.tx.send(StoreEvent::Shutdown);
        match self.done.recv_timeout(timeout) {
            Ok(()) => {
                let _ = handle.join();
            }
            Err(_) => log::warn!("history: store flush took longer than {timeout:?}; giving up"),
        }
    }
}

/// A history change waiting to be saved (replayed over an external file).
#[derive(Debug, Clone)]
enum HistoryOp {
    Record(FinishedCommand),
    SetMax(usize),
}

/// A statistics change waiting to be saved.
#[derive(Debug, Clone)]
enum StatsOp {
    Record(FinishedCommand),
    Active { day: String, secs: u64 },
}

struct Store<F> {
    config: StoreConfig,
    history: History,
    stats: Stats,
    writer: JsonWriter,
    history_ops: Vec<HistoryOp>,
    stats_ops: Vec<StatsOp>,
    on_loaded: F,
}

impl<F: FnMut(Loaded)> Store<F> {
    fn load(config: StoreConfig, mut on_loaded: F) -> Self {
        let mut warnings = Vec::new();
        let mut writer = JsonWriter::with_timing(config.debounce, config.max_delay);
        let max = config.max_entries;
        let history = read_or_quarantine(&config.history_file, &mut warnings, |t| {
            History::from_json(t, max)
        });
        // One that could not be read is read again before writing over it.
        match &history {
            Ok(_) => writer.note_read(&config.history_file),
            Err(_) => writer.note_unread(&config.history_file),
        }
        let history = history.ok().flatten().unwrap_or_else(|| History::new(max));
        let stats = read_or_quarantine(&config.stats_file, &mut warnings, Stats::from_json);
        match &stats {
            Ok(_) => writer.note_read(&config.stats_file),
            Err(_) => writer.note_unread(&config.stats_file),
        }
        let stats = stats.ok().flatten().unwrap_or_default();
        on_loaded(Loaded {
            history: history.clone(),
            stats: stats.clone(),
            warnings,
        });
        Self {
            config,
            history,
            stats,
            writer,
            history_ops: Vec::new(),
            stats_ops: Vec::new(),
            on_loaded,
        }
    }

    fn run(mut self, rx: &Receiver<StoreEvent>) {
        loop {
            let event = match self.writer.next_due() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(event) => Some(event),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => Some(StoreEvent::Shutdown),
                },
                None => Some(rx.recv().unwrap_or(StoreEvent::Shutdown)),
            };
            match event {
                Some(StoreEvent::Shutdown) => {
                    self.flush(&self.writer.pending_paths());
                    return;
                }
                Some(event) => self.apply(event),
                None => {}
            }
            let due = self.writer.due(Instant::now());
            self.flush(&due);
        }
    }

    fn apply(&mut self, event: StoreEvent) {
        let now = Instant::now();
        match event {
            StoreEvent::Record(cmd) => {
                if self.history.record(&cmd) {
                    self.history_ops.push(HistoryOp::Record(cmd.clone()));
                    self.writer.mark_dirty(&self.config.history_file, now);
                }
                self.stats.record(&cmd);
                self.stats_ops.push(StatsOp::Record(cmd));
                self.writer.mark_dirty(&self.config.stats_file, now);
            }
            StoreEvent::ActiveTime { day, secs } => {
                self.stats.add_active_time(&day, secs);
                self.stats_ops.push(StatsOp::Active { day, secs });
                self.writer.mark_dirty(&self.config.stats_file, now);
            }
            StoreEvent::SetMaxEntries(max) => {
                self.config.max_entries = max;
                let before = self.history.len();
                self.history
                    .set_max_entries(max, unix_secs(SystemTime::now()));
                self.history_ops.push(HistoryOp::SetMax(max));
                if self.history.len() != before {
                    self.writer.mark_dirty(&self.config.history_file, now);
                }
            }
            // Privacy actions are saved right away, external changes
            // included: clearing must win.
            StoreEvent::ClearHistory => {
                self.history.clear();
                self.history_ops.clear();
                self.write_history();
            }
            StoreEvent::ResetStats => {
                self.stats = Stats::default();
                self.stats_ops.clear();
                self.write_stats();
            }
            StoreEvent::Shutdown => {}
        }
    }

    fn flush(&mut self, paths: &[PathBuf]) {
        let mut adopted = false;
        for path in paths {
            if *path == self.config.history_file {
                match self.reload_history_if_changed() {
                    Ok(reloaded) => {
                        adopted |= reloaded;
                        self.write_history();
                    }
                    Err(_) => self.writer.postpone(path),
                }
            } else if *path == self.config.stats_file {
                match self.reload_stats_if_changed() {
                    Ok(reloaded) => {
                        adopted |= reloaded;
                        self.write_stats();
                    }
                    Err(_) => self.writer.postpone(path),
                }
            }
        }
        if adopted {
            (self.on_loaded)(Loaded {
                history: self.history.clone(),
                stats: self.stats.clone(),
                warnings: Vec::new(),
            });
        }
    }

    /// External `history.json`: start from it and replay the unsaved
    /// changes (a merge of both).
    fn reload_history_if_changed(&mut self) -> std::io::Result<bool> {
        let path = self.config.history_file.clone();
        if !self.writer.externally_modified(&path) {
            return Ok(false);
        }
        log::info!("history: {} changed outside xlr8; merging", path.display());
        let max = self.config.max_entries;
        let mut warnings = Vec::new();
        let mut history = read_or_quarantine(&path, &mut warnings, |t| History::from_json(t, max))?
            .unwrap_or_else(|| History::new(max));
        for warning in warnings {
            log::warn!("history: {warning}");
        }
        for op in &self.history_ops {
            match op {
                HistoryOp::Record(cmd) => {
                    history.record(cmd);
                }
                HistoryOp::SetMax(n) => history.set_max_entries(*n, unix_secs(SystemTime::now())),
            }
        }
        self.history = history;
        Ok(true)
    }

    /// External `stats.json`: adopt it and replay the unsaved changes.
    fn reload_stats_if_changed(&mut self) -> std::io::Result<bool> {
        let path = self.config.stats_file.clone();
        if !self.writer.externally_modified(&path) {
            return Ok(false);
        }
        log::info!(
            "history: {} changed outside xlr8; adopting it",
            path.display()
        );
        let mut warnings = Vec::new();
        let mut stats =
            read_or_quarantine(&path, &mut warnings, Stats::from_json)?.unwrap_or_default();
        for warning in warnings {
            log::warn!("history: {warning}");
        }
        for op in &self.stats_ops {
            match op {
                StatsOp::Record(cmd) => stats.record(cmd),
                StatsOp::Active { day, secs } => stats.add_active_time(day, *secs),
            }
        }
        self.stats = stats;
        Ok(true)
    }

    fn write_history(&mut self) {
        let text = self.history.to_json();
        let path = self.config.history_file.clone();
        match self.writer.write(&path, &text) {
            Ok(()) => self.history_ops.clear(),
            Err(err) => log::warn!("history: cannot write {}: {err}", path.display()),
        }
    }

    fn write_stats(&mut self) {
        self.stats.trim(SystemTime::now());
        let text = self.stats.to_json();
        let path = self.config.stats_file.clone();
        match self.writer.write(&path, &text) {
            Ok(()) => self.stats_ops.clear(),
            Err(err) => log::warn!("history: cannot write {}: {err}", path.display()),
        }
    }
}

/// Reads and parses `path`. Missing → `None`. Unreadable as JSON or of an
/// unknown version → renamed to `<stem>.corrupt-<unix_ts>.json`, a warning,
/// and `None` (start empty). An error: it is there, but cannot be read now.
fn read_or_quarantine<T, E: std::fmt::Display>(
    path: &Path,
    warnings: &mut Vec<String>,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> std::io::Result<Option<T>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            quarantine(path, &format!("not UTF-8 ({err})"), warnings);
            return Ok(None);
        }
        Err(err) => {
            log::warn!("history: cannot read {}: {err}", path.display());
            return Err(err);
        }
    };
    match parse(&text) {
        Ok(value) => Ok(Some(value)),
        Err(err) => {
            quarantine(path, &err.to_string(), warnings);
            Ok(None)
        }
    }
}

fn quarantine(path: &Path, reason: &str, warnings: &mut Vec<String>) {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let stem = path
        .file_stem()
        .map_or_else(|| "file".to_owned(), |s| s.to_string_lossy().into_owned());
    let target = path.with_file_name(format!(
        "{stem}.corrupt-{}.json",
        unix_secs(SystemTime::now())
    ));
    let moved = target
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match std::fs::rename(path, &target) {
        Ok(()) => {
            log::warn!("history: {name}: {reason}; moved to {}", target.display());
            warnings.push(format!(
                "{name} could not be read ({reason}); it was renamed to {moved} and xlr8 started with an empty one"
            ));
        }
        Err(err) => {
            log::warn!("history: {name}: {reason}; cannot rename it: {err}");
            warnings.push(format!(
                "{name} could not be read ({reason}); xlr8 started with an empty one"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::temp_dir;
    use crate::shell::record::CommandState;

    fn config(dir: &Path, debounce_ms: u64) -> StoreConfig {
        StoreConfig {
            history_file: dir.join("history.json"),
            stats_file: dir.join("stats.json"),
            max_entries: 1000,
            debounce: Duration::from_millis(debounce_ms),
            max_delay: Duration::from_millis(debounce_ms * 10),
        }
    }

    fn finished(text: &str, ok: bool) -> FinishedCommand {
        FinishedCommand {
            command: Some(text.to_owned()),
            private: false,
            cwd: None,
            project: None,
            state: if ok {
                CommandState::Succeeded
            } else {
                CommandState::Failed
            },
            exit_code: Some(if ok { 0 } else { 1 }),
            duration: Some(Duration::from_millis(5)),
            finished_at: SystemTime::now(),
        }
    }

    fn spawn(cfg: StoreConfig) -> (HistoryStore, Receiver<Loaded>) {
        let (tx, rx) = mpsc::channel();
        let store = HistoryStore::spawn(cfg, move |loaded| {
            let _ = tx.send(loaded);
        });
        (store, rx)
    }

    fn read_history(dir: &Path) -> History {
        let text = std::fs::read_to_string(dir.join("history.json")).expect("history.json");
        History::from_json(&text, 1000).expect("parse")
    }

    fn read_stats(dir: &Path) -> Stats {
        let text = std::fs::read_to_string(dir.join("stats.json")).expect("stats.json");
        Stats::from_json(&text).expect("parse")
    }

    #[test]
    fn starts_empty_and_flushes_on_shutdown() {
        let dir = temp_dir("store-flush");
        let (mut store, rx) = spawn(config(&dir, 60_000));
        let loaded = rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        assert!(loaded.history.is_empty());
        assert!(loaded.warnings.is_empty());
        store.send(StoreEvent::Record(finished("ls", true)));
        store.send(StoreEvent::Record(finished("ls", true)));
        store.send(StoreEvent::Record(finished("lss", false)));
        // Today: older days fall out of the 365-day retention when saving.
        let today = crate::localtime::local_date(SystemTime::now());
        store.send(StoreEvent::ActiveTime {
            day: today.clone(),
            secs: 30,
        });
        store.shutdown(Duration::from_secs(5));

        let history = read_history(&dir);
        assert_eq!(history.len(), 1);
        assert_eq!(history.get("ls").expect("ls").count, 2);
        let stats = read_stats(&dir);
        assert_eq!(stats.totals.executed, 3);
        assert_eq!(stats.totals.failed, 1);
        assert_eq!(stats.days[&today].active_secs, 30);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_after_the_debounce() {
        let dir = temp_dir("store-debounce");
        let (mut store, rx) = spawn(config(&dir, 50));
        rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        store.send(StoreEvent::Record(finished("git status", true)));
        let file = dir.join("history.json");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(read_history(&dir).get("git status").is_some());
        store.shutdown(Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_existing_files() {
        let dir = temp_dir("store-load");
        let mut h = History::new(1000);
        h.record(&finished("cargo test", true));
        std::fs::write(dir.join("history.json"), h.to_json()).expect("write");
        let (mut store, rx) = spawn(config(&dir, 60_000));
        let loaded = rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        assert_eq!(loaded.history.get("cargo test").expect("entry").count, 1);
        store.shutdown(Duration::from_secs(5));
        // Nothing changed: nothing written.
        assert!(!dir.join("stats.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_history_that_cannot_be_read_yet_is_not_lost() {
        let dir = temp_dir("store-locked");
        let path = dir.join("history.json");
        let mut h = History::new(1000);
        h.record(&finished("cargo test", true));
        std::fs::write(&path, h.to_json()).expect("write");
        // Another program has it, for a moment.
        #[cfg(windows)]
        let lock = {
            use std::os::windows::fs::OpenOptionsExt;
            let mut open = std::fs::OpenOptions::new();
            open.read(true).share_mode(0).open(&path).expect("lock")
        };
        #[cfg(unix)]
        let allow = |mode: u32| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
        };
        #[cfg(unix)]
        allow(0o000);
        let (mut store, rx) = spawn(config(&dir, 60_000));
        rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        #[cfg(windows)]
        drop(lock);
        #[cfg(unix)]
        allow(0o600);
        store.send(StoreEvent::Record(finished("local", true)));
        store.shutdown(Duration::from_secs(5));

        let history = read_history(&dir);
        assert!(history.get("cargo test").is_some());
        assert!(history.get("local").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_files_are_quarantined() {
        let dir = temp_dir("store-corrupt");
        std::fs::write(dir.join("history.json"), "{ not json").expect("write");
        std::fs::write(dir.join("stats.json"), r#"{"version": 99}"#).expect("write");
        let (mut store, rx) = spawn(config(&dir, 60_000));
        let loaded = rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        store.shutdown(Duration::from_secs(5));
        assert!(loaded.history.is_empty());
        assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
        assert!(loaded.warnings[0].contains("history.json"));
        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("list")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!names.iter().any(|n| n == "history.json"), "{names:?}");
        assert!(
            names
                .iter()
                .any(|n| n.starts_with("history.corrupt-") && n.ends_with(".json"))
        );
        assert!(names.iter().any(|n| n.starts_with("stats.corrupt-")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_and_reset_write_immediately() {
        let dir = temp_dir("store-clear");
        let (mut store, rx) = spawn(config(&dir, 60_000));
        rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        store.send(StoreEvent::Record(finished("ls", true)));
        store.send(StoreEvent::ClearHistory);
        store.send(StoreEvent::ResetStats);
        // Without shutdown: the files must already be there, empty.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(dir.join("history.json").exists() && dir.join("stats.json").exists())
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(read_history(&dir).is_empty());
        assert!(read_stats(&dir).is_empty());
        store.shutdown(Duration::from_secs(5));
        // The pending "ls" was discarded by the clear.
        assert!(read_history(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_max_entries_trims_the_file() {
        let dir = temp_dir("store-max");
        let mut h = History::new(1000);
        for i in 0..300 {
            h.record(&finished(&format!("c{i}"), true));
        }
        std::fs::write(dir.join("history.json"), h.to_json()).expect("write");
        let (mut store, rx) = spawn(config(&dir, 60_000));
        rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        store.send(StoreEvent::SetMaxEntries(100));
        store.shutdown(Duration::from_secs(5));
        assert_eq!(read_history(&dir).len(), 100);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_changes_are_merged_and_adopted() {
        let dir = temp_dir("store-external");
        let (mut store, rx) = spawn(config(&dir, 60_000));
        rx.recv_timeout(Duration::from_secs(5)).expect("loaded");

        // Someone (an import) writes both files while xlr8 runs.
        let mut imported = History::new(1000);
        imported.record(&finished("imported", true));
        std::fs::write(dir.join("history.json"), imported.to_json()).expect("write");
        let mut stats = Stats::default();
        stats.totals.executed = 100;
        std::fs::write(dir.join("stats.json"), stats.to_json()).expect("write");

        store.send(StoreEvent::Record(finished("local", true)));
        store.shutdown(Duration::from_secs(5));

        let history = read_history(&dir);
        assert!(history.get("imported").is_some());
        assert!(history.get("local").is_some());
        assert_eq!(read_stats(&dir).totals.executed, 101);
        // The UI got the adopted data too.
        let reloaded = rx.recv_timeout(Duration::from_secs(5)).expect("reloaded");
        assert!(reloaded.history.get("imported").is_some());
        assert_eq!(reloaded.stats.totals.executed, 101);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
