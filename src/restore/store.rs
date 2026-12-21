//! The `session-store` thread (SPEC 14): it owns `session.json` and the
//! `session/<key>.ansi` files.
//!
//! The UI thread only sends small metadata ([`SessionMeta`]) when something
//! changes; each reader thread sends [`StoreRequest::OutputDirty`] when its
//! tab printed something (one in flight per tab, at most one per second).
//! Writes are scheduled with [`JsonWriter`]: 2 s after the last change and
//! never more than `session.max_save_delay_secs` apart.
//!
//! When a write is due, the thread snapshots the tabs whose output changed:
//! it locks the tab's `Term` for chunks of [`CHUNK_ROWS`] rows, copies the
//! cells and releases the lock, then converts them to ANSI outside it.
//! Lines already in the scrollback never change until a resize reflows them,
//! so they are converted once and kept in a [`TabOutputCache`]; the visible
//! screen is converted again every time.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Cell;

use super::model::{
    self, BlockSnapshot, LayoutSnapshot, SESSION_VERSION, SessionFile, TabSnapshot, ViewSnapshot,
    WindowSnapshot,
};
use super::snapshot::{AnsiLine, TabOutputCache, line_to_ansi, push_row};
use crate::config::init::write_atomic;
use crate::event::TabId;
use crate::persist::{DEBOUNCE, JsonWriter};
use crate::shell::record::{AbsLine, CommandState};
use crate::shell::tracker::LineCounter;

/// Rows copied per `Term` lock.
pub const CHUNK_ROWS: usize = 1_000;
/// Most cells copied per `Term` lock: a wide grid gets fewer rows per
/// chunk, so the lock stays under 2 ms (cloning a cell takes ~20 ns).
pub const CHUNK_CELLS: usize = 64_000;

/// Added to every absolute line inside the store. Narrowing the window
/// reflows the scrollback into more rows while the cursor keeps its
/// absolute line, so the oldest rows can fall below line 0 for a while;
/// with this origin they still have a line number.
const ORIGIN: u64 = 1 << 40;

/// `abs` (a record's line) in the store's numbering.
fn shifted(abs: AbsLine) -> AbsLine {
    AbsLine(abs.0 + ORIGIN)
}

/// What the UI thread knows about the session. Sent whenever it may have
/// changed; the store ignores an unchanged one.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionMeta {
    /// The SQL client's query windows (SPEC 37).
    pub sql_windows: Vec<model::SqlWindowSnapshot>,
    pub window: WindowSnapshot,
    pub layout: LayoutSnapshot,
    /// Index in `tabs`.
    pub active_tab: usize,
    /// In visual order.
    pub tabs: Vec<TabMeta>,
    pub limits: StoreLimits,
}

/// `session.*` settings the store applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreLimits {
    pub max_lines_per_tab: usize,
    pub max_save_delay: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabMeta {
    pub tab: TabId,
    pub key: String,
    pub profile: String,
    pub custom_title: Option<String>,
    pub osc_title: Option<String>,
    pub cwd: Option<PathBuf>,
    pub view: Option<ViewSnapshot>,
    /// Only for SSH tabs: see [`TabSnapshot::remote_cwd`].
    pub remote_cwd: Option<String>,
    pub blocks: Vec<BlockMeta>,
    /// Name of its group (v0.17.0).
    pub group: Option<String>,
}

/// A command record with its lines still as [`AbsLine`]s: only the store
/// knows which line of the `.ansi` file each one became.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockMeta {
    pub command: Option<String>,
    pub cwd: Option<PathBuf>,
    pub started_at: SystemTime,
    pub finished_at: Option<SystemTime>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub state: CommandState,
    /// Stopped with Ctrl+C by the safe close.
    pub interrupted_on_close: bool,
    pub prompt: AbsLine,
    pub output: AbsLine,
    /// `None` while running: up to the end of the output.
    pub end: Option<AbsLine>,
}

pub enum StoreRequest {
    /// Current metadata (from the UI thread when something changed).
    Meta(Box<SessionMeta>),
    /// The output of a tab changed (from its reader thread).
    OutputDirty {
        tab: TabId,
        source: Arc<dyn TermOutput>,
        pending: Arc<AtomicBool>,
    },
    /// The tab's grid was reflowed to a new width.
    Resized { tab: TabId },
    /// The tab is gone; its `.ansi` is deleted at the next save.
    TabClosed { tab: TabId },
    /// Final save: every tab, `clean_shutdown: true`; answers `Saved`.
    Final,
    /// Deletes the saved session; answers `Cleared`.
    Clear,
}

/// What the store reports to the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreEvent {
    Saved,
    Cleared,
}

/// The rows of a tab's main screen, read under its lock.
pub trait TermOutput: Send + Sync {
    /// Locks the grid, describes it, and appends to `rows` the cells of the
    /// rows from `from` (or the oldest one still in the grid) up to `until`
    /// (or the end of the history when `None`), at most `max` of them, one
    /// row after another (`columns` cells each). Copies nothing on the
    /// alternate screen. The buffer is reused between reads: no allocation
    /// under the lock once it has grown.
    fn read(
        &self,
        from: AbsLine,
        until: Option<AbsLine>,
        max: usize,
        rows: &mut Vec<Cell>,
    ) -> GridInfo;
}

/// The grid when it was read, in the store's numbering (absolute lines
/// plus [`ORIGIN`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridInfo {
    pub columns: usize,
    /// Oldest line in the scrollback.
    pub top: AbsLine,
    /// First line of the visible screen (end of the history).
    pub screen: AbsLine,
    /// After the last line of the screen.
    pub bottom: AbsLine,
    /// The first row copied (`rows` may be empty).
    pub first: AbsLine,
    pub alt_screen: bool,
}

/// A tab's `Term` and its line counter (for absolute lines).
pub struct OutputSource<T> {
    pub term: Arc<FairMutex<Term<T>>>,
    pub counter: Arc<Mutex<LineCounter>>,
}

impl<T: Send> TermOutput for OutputSource<T> {
    fn read(
        &self,
        from: AbsLine,
        until: Option<AbsLine>,
        max: usize,
        rows: &mut Vec<Cell>,
    ) -> GridInfo {
        let term = self.term.lock();
        let lines_to_history = ORIGIN
            + self
                .counter
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .lines_to_history_now(&term);
        let grid = term.grid();
        let screen = AbsLine(lines_to_history);
        let top = AbsLine(lines_to_history.saturating_sub(grid.history_size() as u64));
        let bottom = AbsLine(lines_to_history + grid.screen_lines() as u64);
        let first = from.max(top);
        let alt_screen = term.mode().contains(TermMode::ALT_SCREEN);
        let info = GridInfo {
            columns: grid.columns(),
            top,
            screen,
            bottom,
            first,
            alt_screen,
        };
        if alt_screen {
            return info;
        }
        let end = until
            .unwrap_or(screen)
            .min(bottom)
            .min(AbsLine(first.0.saturating_add(max as u64)));
        let columns = grid.columns();
        for abs in first.0..end.0 {
            let row = &grid[Line((abs as i64 - lines_to_history as i64) as i32)];
            rows.extend_from_slice(&row[..Column(columns)]);
        }
        info
    }
}

/// Given to each reader thread: reports new output once at a time.
#[derive(Clone)]
pub struct OutputSink {
    tx: Sender<StoreRequest>,
    pending: Arc<AtomicBool>,
}

impl std::fmt::Debug for OutputSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutputSink").finish_non_exhaustive()
    }
}

impl OutputSink {
    /// An `OutputDirty` is in flight (the store clears it on receipt).
    pub fn is_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    pub fn output_dirty(&self, tab: TabId, source: Arc<dyn TermOutput>) {
        if self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.tx.send(StoreRequest::OutputDirty {
            tab,
            source,
            pending: Arc::clone(&self.pending),
        });
    }

    pub fn resized(&self, tab: TabId) {
        let _ = self.tx.send(StoreRequest::Resized { tab });
    }
}

/// Where the store writes.
#[derive(Debug, Clone)]
pub struct StoreConfig {
    pub session_file: PathBuf,
    pub session_dir: PathBuf,
}

/// Handle to the `session-store` thread.
pub struct SessionStore {
    tx: Sender<StoreRequest>,
    handle: Option<JoinHandle<()>>,
}

impl SessionStore {
    /// Starts the thread; `on_event` runs on it (it wakes the event loop).
    pub fn spawn(
        config: StoreConfig,
        on_event: impl Fn(StoreEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("session-store".into())
            .spawn(move || Store::new(config).run(&rx, &on_event))?;
        Ok(Self {
            tx,
            handle: Some(handle),
        })
    }

    pub fn send(&self, request: StoreRequest) {
        if self.tx.send(request).is_err() {
            log::warn!("session: the session-store thread is gone");
        }
    }

    /// A sink for a new tab's reader thread.
    pub fn sink(&self) -> OutputSink {
        OutputSink {
            tx: self.tx.clone(),
            pending: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Drop for SessionStore {
    fn drop(&mut self) {
        // The readers hold senders too: the thread ends when they are gone.
        // Never wait for it here (a reader may outlive the window).
        self.handle.take();
    }
}

/// The output written for a tab: what its blocks are mapped against.
#[derive(Debug, Clone)]
struct WrittenOutput {
    /// Physical line where each line of the `.ansi` file starts.
    starts: Vec<AbsLine>,
}

impl WrittenOutput {
    /// Line of the file that holds `abs`; `None` before the first one.
    fn line_of(&self, abs: AbsLine) -> Option<u32> {
        let after = self.starts.partition_point(|&s| s <= abs);
        (after > 0).then(|| (after - 1) as u32)
    }

    fn lines(&self) -> u32 {
        self.starts.len() as u32
    }
}

struct TabOutput {
    source: Arc<dyn TermOutput>,
    cache: Option<TabOutputCache>,
    /// Output changed since the last write of its `.ansi`.
    dirty: bool,
    resized: bool,
    written: Option<WrittenOutput>,
}

struct Store {
    config: StoreConfig,
    writer: JsonWriter,
    meta: Option<SessionMeta>,
    outputs: HashMap<TabId, TabOutput>,
    /// Closed tabs: a late `OutputDirty` from their reader is ignored (it
    /// would keep their `Term` alive).
    closed: HashSet<TabId>,
    /// After a clear or a limits change: rewrite every `.ansi`.
    rewrite_all: bool,
    /// Reused row buffer.
    rows: Vec<Cell>,
}

impl Store {
    fn new(config: StoreConfig) -> Self {
        Self {
            config,
            writer: JsonWriter::with_timing(DEBOUNCE, Duration::from_secs(10)),
            meta: None,
            outputs: HashMap::new(),
            closed: HashSet::new(),
            rewrite_all: true,
            rows: Vec::new(),
        }
    }

    fn run(mut self, rx: &Receiver<StoreRequest>, on_event: &dyn Fn(StoreEvent)) {
        loop {
            let request = match self.writer.next_due() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(request) => Some(request),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(request) => Some(request),
                    Err(_) => break,
                },
            };
            if let Some(request) = request
                && let Some(event) = self.handle(request, Instant::now())
            {
                on_event(event);
            }
            if !self.writer.due(Instant::now()).is_empty() {
                self.save(false);
            }
        }
    }

    fn mark(&mut self, now: Instant) {
        self.writer.mark_dirty(&self.config.session_file, now);
    }

    fn handle(&mut self, request: StoreRequest, now: Instant) -> Option<StoreEvent> {
        match request {
            StoreRequest::Meta(meta) => {
                if self.meta.as_ref() == Some(&*meta) {
                    return None;
                }
                let limits = meta.limits;
                if self.meta.as_ref().is_none_or(|m| m.limits != limits) {
                    self.writer.set_timing(DEBOUNCE, limits.max_save_delay);
                    if self
                        .meta
                        .as_ref()
                        .is_some_and(|m| m.limits.max_lines_per_tab != limits.max_lines_per_tab)
                    {
                        for output in self.outputs.values_mut() {
                            output.cache = None;
                        }
                        self.rewrite_all = true;
                    }
                }
                self.meta = Some(*meta);
                self.mark(now);
            }
            StoreRequest::OutputDirty {
                tab,
                source,
                pending,
            } => {
                pending.store(false, Ordering::Release);
                if self.closed.contains(&tab) {
                    return None;
                }
                let output = self.outputs.entry(tab).or_insert_with(|| TabOutput {
                    source: Arc::clone(&source),
                    cache: None,
                    dirty: true,
                    resized: false,
                    written: None,
                });
                output.source = source;
                output.dirty = true;
                self.mark(now);
            }
            StoreRequest::Resized { tab } => {
                if let Some(output) = self.outputs.get_mut(&tab) {
                    output.resized = true;
                    output.dirty = true;
                    self.mark(now);
                }
            }
            StoreRequest::TabClosed { tab } => {
                self.outputs.remove(&tab);
                self.closed.insert(tab);
                self.mark(now);
            }
            StoreRequest::Final => {
                self.rewrite_all = true;
                self.save(true);
                return Some(StoreEvent::Saved);
            }
            StoreRequest::Clear => {
                self.clear();
                return Some(StoreEvent::Cleared);
            }
        }
        None
    }

    /// Deletes `session.json`, `session.corrupt.json` and `session/`. The
    /// next change saves everything again.
    fn clear(&mut self) {
        self.writer.cancel(&self.config.session_file);
        let corrupt = self
            .config
            .session_file
            .with_file_name(model::CORRUPT_FILE_NAME);
        for file in [&self.config.session_file, &corrupt] {
            if let Err(err) = std::fs::remove_file(file)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("session: cannot delete {}: {err}", file.display());
            }
        }
        if let Err(err) = std::fs::remove_dir_all(&self.config.session_dir)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!(
                "session: cannot delete {}: {err}",
                self.config.session_dir.display()
            );
        }
        for output in self.outputs.values_mut() {
            output.written = None;
        }
        self.rewrite_all = true;
        log::info!("session: saved session cleared");
    }

    /// Writes the dirty `.ansi` files (every one with `all`) and then
    /// `session.json`.
    fn save(&mut self, clean_shutdown: bool) {
        let Some(meta) = self.meta.take() else {
            // Nothing known yet: drop the pending write.
            self.writer.cancel(&self.config.session_file);
            return;
        };
        let max_lines = meta.limits.max_lines_per_tab;
        let started = Instant::now();
        let mut tabs = Vec::with_capacity(meta.tabs.len());
        for tab in &meta.tabs {
            let written = self.save_output(tab, max_lines);
            tabs.push(tab_snapshot(tab, written.as_ref()));
        }
        let file = SessionFile {
            version: SESSION_VERSION,
            saved_at: SystemTime::now(),
            clean_shutdown,
            window: meta.window.clone(),
            layout: meta.layout.clone(),
            active_tab: meta.active_tab.min(meta.tabs.len().saturating_sub(1)),
            tabs,
            sql_windows: meta.sql_windows.clone(),
        };
        let path = self.config.session_file.clone();
        if let Err(err) = self.writer.write(&path, &model::to_json(&file)) {
            log::warn!("session: cannot write {}: {err}", path.display());
        }
        self.delete_orphans(&meta, max_lines);
        self.rewrite_all = false;
        log::debug!(
            "session: saved {} tabs in {:?}",
            meta.tabs.len(),
            started.elapsed()
        );
        self.meta = Some(meta);
    }

    /// Snapshots and writes the `.ansi` of `tab` if needed; returns what
    /// the file holds now.
    fn save_output(&mut self, tab: &TabMeta, max_lines: usize) -> Option<WrittenOutput> {
        let output = self.outputs.get_mut(&tab.tab)?;
        if max_lines == 0 {
            output.written = None;
            output.cache = None;
            return None;
        }
        if !(output.dirty || self.rewrite_all) {
            return output.written.clone();
        }
        let path = model::is_valid_key(&tab.key)
            .then(|| self.config.session_dir.join(format!("{}.ansi", tab.key)))?;
        let Some((text, written)) = snapshot_output(output, max_lines, &mut self.rows) else {
            // Alternate screen: the main screen cannot be read; keep the file.
            return output.written.clone();
        };
        let result = std::fs::create_dir_all(&self.config.session_dir)
            .and_then(|()| write_atomic(&path, text.as_bytes()));
        match result {
            Ok(()) => {
                output.dirty = false;
                output.written = Some(written);
            }
            Err(err) => log::warn!("session: cannot write {}: {err}", path.display()),
        }
        output.written.clone()
    }

    /// Deletes the `.ansi` files of tabs that no longer exist.
    fn delete_orphans(&self, meta: &SessionMeta, max_lines: usize) {
        let Ok(entries) = std::fs::read_dir(&self.config.session_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let stale_tmp = name.ends_with(".ansi.tmp");
            let Some(key) = name.strip_suffix(".ansi") else {
                if stale_tmp {
                    let _ = std::fs::remove_file(entry.path());
                }
                continue;
            };
            let alive = max_lines > 0
                && meta
                    .tabs
                    .iter()
                    .any(|t| t.key == key && self.outputs.contains_key(&t.tab));
            if !alive
                && model::is_valid_key(key)
                && let Err(err) = std::fs::remove_file(entry.path())
            {
                log::warn!("session: cannot delete {}: {err}", entry.path().display());
            }
        }
    }
}

/// Converts the tab's main screen: the scrollback incrementally (cached),
/// the visible screen fresh. `None` on the alternate screen when a file
/// was already written (it is kept as it is).
fn snapshot_output(
    output: &mut TabOutput,
    max_lines: usize,
    rows: &mut Vec<Cell>,
) -> Option<(String, WrittenOutput)> {
    // A resize between chunks restarts once; a second one gives up until
    // the next save.
    for _ in 0..2 {
        if let Some(result) = try_snapshot(output, max_lines, rows) {
            return result;
        }
    }
    None
}

/// `None`: the width changed while reading; try again.
fn try_snapshot(
    output: &mut TabOutput,
    max_lines: usize,
    rows: &mut Vec<Cell>,
) -> Option<Option<(String, WrittenOutput)>> {
    let mut info = output.source.read(AbsLine(0), Some(AbsLine(0)), 0, rows);
    if info.alt_screen {
        if output.written.is_some() {
            return Some(None);
        }
        // Never written: what the cache has is better than nothing.
        let cache = output
            .cache
            .get_or_insert_with(|| TabOutputCache::new(info.columns));
        let text = file_text(cache.lines.iter(), max_lines);
        let starts: Vec<AbsLine> = cache.starts.iter().copied().collect();
        let skip = starts.len().saturating_sub(max_lines);
        return Some(Some((
            text,
            WrittenOutput {
                starts: starts[skip..].to_vec(),
            },
        )));
    }
    if output.resized
        || output
            .cache
            .as_ref()
            .is_none_or(|c| c.columns != info.columns)
    {
        output.cache = Some(TabOutputCache::new(info.columns));
        output.resized = false;
    }
    let cache = output.cache.as_mut()?;
    // Lines evicted from the scrollback (or cleared with `CSI 3 J`) are
    // gone from the grid: drop them.
    while cache.starts.front().is_some_and(|&s| s < info.top) {
        cache.starts.pop_front();
        cache.lines.pop_front();
    }
    if cache.end_abs > info.screen {
        *cache = TabOutputCache::new(info.columns);
    }
    if cache.lines.is_empty() {
        cache.first_abs = info.top;
    }

    // History: whole logical lines, chunk by chunk.
    let mut line: Vec<Cell> = Vec::new();
    let mut line_start = cache.end_abs.max(info.top);
    let mut next = line_start;
    let mut out = String::new();
    while next < info.screen {
        rows.clear();
        let chunk = output.source.read(
            next,
            Some(info.screen),
            CHUNK_ROWS.min(CHUNK_CELLS / info.columns.max(1)).max(1),
            rows,
        );
        if chunk.columns != cache.columns || chunk.alt_screen {
            output.resized = true;
            return None;
        }
        if chunk.first > next {
            // Evicted while converting: restart the line at the oldest row.
            line.clear();
            line_start = chunk.first;
        }
        if rows.is_empty() {
            break;
        }
        let mut abs = chunk.first;
        for row in rows.chunks(chunk.columns.max(1)) {
            abs = AbsLine(abs.0 + 1);
            if !push_row(&mut line, row) {
                out.clear();
                line_to_ansi(&line, &mut out);
                cache.push(line_start, abs, AnsiLine::from(out.as_str()), max_lines);
                line.clear();
                line_start = abs;
            }
        }
        next = abs;
        info = chunk;
    }

    // The visible screen (and a line that started in the history and goes
    // on in it), under one lock.
    rows.clear();
    let screen_info = output
        .source
        .read(cache.end_abs, Some(AbsLine(u64::MAX)), usize::MAX, rows);
    if screen_info.columns != cache.columns || screen_info.alt_screen {
        output.resized = true;
        return None;
    }
    let mut screen_lines: Vec<(AbsLine, String)> = Vec::new();
    let mut line_start = screen_info.first;
    let mut abs = screen_info.first;
    line.clear();
    for row in rows.chunks(screen_info.columns.max(1)) {
        abs = AbsLine(abs.0 + 1);
        if !push_row(&mut line, row) || abs == screen_info.bottom {
            let mut text = String::new();
            line_to_ansi(&line, &mut text);
            screen_lines.push((line_start, text));
            line.clear();
            line_start = abs;
        }
    }
    // Empty lines below the last output.
    while screen_lines.last().is_some_and(|(_, t)| t == "\x1b[0m") {
        screen_lines.pop();
    }

    let total = cache.lines.len() + screen_lines.len();
    let skip = total.saturating_sub(max_lines);
    let cached = cache.lines.iter().zip(cache.starts.iter());
    let fresh = screen_lines.iter().map(|(s, t)| (t.as_str(), s));
    let mut text = String::new();
    let mut starts = Vec::with_capacity(total - skip);
    for (line, &start) in cached.map(|(l, s)| (&**l, s)).chain(fresh).skip(skip) {
        text.push_str(line);
        text.push_str("\r\n");
        starts.push(start);
    }
    Some(Some((text, WrittenOutput { starts })))
}

/// `--bench session` (SPEC 14): one tab's snapshot, timed.
pub struct BenchSnapshot {
    output: TabOutput,
    rows: Vec<Cell>,
}

impl BenchSnapshot {
    pub fn new(source: Arc<dyn TermOutput>) -> Self {
        Self {
            output: TabOutput {
                source,
                cache: None,
                dirty: true,
                resized: false,
                written: None,
            },
            rows: Vec::new(),
        }
    }

    /// Converts the tab as a save would (incrementally after the first
    /// call); returns the time and the lines it holds.
    pub fn run(&mut self, max_lines: usize) -> (Duration, usize) {
        let started = Instant::now();
        let lines = snapshot_output(&mut self.output, max_lines, &mut self.rows)
            .map_or(0, |(_, written)| written.starts.len());
        (started.elapsed(), lines)
    }
}

/// The last `max_lines` of `lines`, each followed by `\r\n`.
fn file_text<'a>(lines: impl ExactSizeIterator<Item = &'a AnsiLine>, max_lines: usize) -> String {
    let skip = lines.len().saturating_sub(max_lines);
    let mut text = String::new();
    for line in lines.skip(skip) {
        text.push_str(line);
        text.push_str("\r\n");
    }
    text
}

/// The tab as saved: its blocks mapped to lines of the `.ansi` file
/// (blocks whose prompt fell out of it are not saved).
fn tab_snapshot(tab: &TabMeta, written: Option<&WrittenOutput>) -> TabSnapshot {
    let blocks = tab
        .blocks
        .iter()
        .filter_map(|block| {
            let (prompt_line, output_start, end_line) = match written {
                Some(w) if w.lines() > 0 => {
                    let last = w.lines() - 1;
                    let prompt = w.line_of(shifted(block.prompt))?;
                    let output = w.line_of(shifted(block.output)).unwrap_or(prompt).min(last);
                    let end = match block.end {
                        Some(end) => w.line_of(shifted(end)).unwrap_or(output).min(last),
                        None => last,
                    };
                    (prompt.min(last), output, end.max(output))
                }
                // No output saved: the blocks keep their records only.
                _ => (0, 0, 0),
            };
            Some(BlockSnapshot {
                command: block.command.clone(),
                cwd: block.cwd.clone(),
                started_at: block.started_at,
                finished_at: block.finished_at,
                duration_ms: block.duration_ms,
                exit_code: block.exit_code,
                state: block.state,
                interrupted_on_close: block.interrupted_on_close,
                prompt_line,
                output_start,
                end_line,
            })
        })
        .collect();
    TabSnapshot {
        key: tab.key.clone(),
        profile: tab.profile.clone(),
        custom_title: tab.custom_title.clone(),
        osc_title: tab.osc_title.clone(),
        cwd: tab.cwd.clone(),
        view: tab.view.clone(),
        remote_cwd: tab.remote_cwd.clone(),
        output_lines: written.map_or(0, WrittenOutput::lines),
        blocks,
        group: tab.group.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::temp_dir;
    use crate::restore::model::LoadOutcome;
    use crate::session::TermSize;
    use crate::shell::tracker::LineTracker;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;
    use std::path::Path;

    /// A `Term` fed like the reader thread feeds it.
    struct Fake {
        source: Arc<OutputSource<VoidListener>>,
        parser: Processor,
    }

    impl Fake {
        fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
            let config = Config {
                scrolling_history: scrollback,
                ..Config::default()
            };
            let term = Term::new(config, &TermSize { cols, rows }, VoidListener);
            Self {
                source: Arc::new(OutputSource {
                    term: Arc::new(FairMutex::new(term)),
                    counter: Arc::new(Mutex::new(LineCounter::default())),
                }),
                parser: Processor::new(),
            }
        }

        fn feed(&mut self, bytes: &[u8]) {
            let mut term = self.source.term.lock();
            let mut counter = self.source.counter.lock().unwrap();
            let mut tracker = LineTracker::new(&mut term, &mut counter);
            self.parser.advance(&mut tracker, bytes);
        }

        fn cursor(&self) -> AbsLine {
            let mut term = self.source.term.lock();
            let mut counter = self.source.counter.lock().unwrap();
            LineTracker::new(&mut term, &mut counter).cursor_line()
        }

        fn output(&self) -> TabOutput {
            TabOutput {
                source: Arc::clone(&self.source) as _,
                cache: None,
                dirty: true,
                resized: false,
                written: None,
            }
        }
    }

    fn lines(text: &str) -> Vec<&str> {
        text.split_terminator("\r\n").collect()
    }

    fn plain(text: &str) -> Vec<String> {
        lines(text)
            .iter()
            .map(|l| l.trim_end_matches("\x1b[0m").to_owned())
            .collect()
    }

    #[test]
    fn snapshot_of_history_and_screen() {
        let mut fake = Fake::new(20, 5, 100);
        for i in 0..12 {
            fake.feed(format!("line {i}\r\n").as_bytes());
        }
        fake.feed(b"\x1b[31mred\x1b[0m $ ");
        let mut output = fake.output();
        let mut rows = Vec::new();
        let (text, written) = snapshot_output(&mut output, 5_000, &mut rows).expect("snapshot");
        let mut expected: Vec<String> = (0..12).map(|i| format!("line {i}")).collect();
        expected.push("\x1b[0;31mred\x1b[0m $".to_owned());
        assert_eq!(plain(&text), expected);
        assert_eq!(written.lines(), 13);
        assert_eq!(written.starts[0], shifted(AbsLine(0)));
        assert_eq!(written.line_of(shifted(fake.cursor())), Some(12));
        // The scrollback (8 lines: 13 printed, 5 on screen) is cached.
        assert_eq!(output.cache.as_ref().unwrap().lines.len(), 8);
    }

    #[test]
    fn incremental_snapshot_converts_only_new_lines() {
        let mut fake = Fake::new(20, 4, 1_000);
        for i in 0..50 {
            fake.feed(format!("a{i}\r\n").as_bytes());
        }
        let mut output = fake.output();
        let mut rows = Vec::new();
        snapshot_output(&mut output, 5_000, &mut rows).expect("first");
        let first: Vec<AnsiLine> = output
            .cache
            .as_ref()
            .unwrap()
            .lines
            .iter()
            .cloned()
            .collect();
        for i in 50..60 {
            fake.feed(format!("a{i}\r\n").as_bytes());
        }
        let (text, _) = snapshot_output(&mut output, 5_000, &mut rows).expect("second");
        let cache = output.cache.as_ref().unwrap();
        // The lines converted the first time are the same allocations.
        for (old, new) in first.iter().zip(cache.lines.iter()) {
            assert!(Arc::ptr_eq(old, new));
        }
        assert_eq!(
            plain(&text),
            (0..60).map(|i| format!("a{i}")).collect::<Vec<_>>()
        );
    }

    #[test]
    fn wrapped_lines_are_joined_across_chunks_and_screen() {
        let mut fake = Fake::new(10, 3, 5_000);
        let long = "x".repeat(25);
        for _ in 0..(CHUNK_ROWS / 3 + 5) {
            fake.feed(format!("{long}\r\n").as_bytes());
        }
        fake.feed(long.as_bytes());
        let mut output = fake.output();
        let mut rows = Vec::new();
        let (text, written) = snapshot_output(&mut output, 5_000, &mut rows).expect("snapshot");
        let all = plain(&text);
        assert_eq!(all.len(), CHUNK_ROWS / 3 + 6);
        assert!(all.iter().all(|l| *l == long), "{:?}", &all[..3]);
        // Each logical line took three rows.
        assert_eq!(written.starts[1], shifted(AbsLine(3)));
    }

    #[test]
    fn keeps_the_last_max_lines() {
        let mut fake = Fake::new(20, 4, 1_000);
        for i in 0..100 {
            fake.feed(format!("n{i}\r\n").as_bytes());
        }
        fake.feed(b"end");
        let mut output = fake.output();
        let mut rows = Vec::new();
        let (text, written) = snapshot_output(&mut output, 10, &mut rows).expect("snapshot");
        let mut expected: Vec<String> = (91..100).map(|i| format!("n{i}")).collect();
        expected.push("end".to_owned());
        assert_eq!(plain(&text), expected);
        assert_eq!(written.starts[0], shifted(AbsLine(91)));
    }

    #[test]
    fn resize_invalidates_the_cache() {
        let mut fake = Fake::new(20, 4, 1_000);
        for i in 0..10 {
            fake.feed(format!("{i}{}\r\n", "y".repeat(15)).as_bytes());
        }
        let mut output = fake.output();
        let mut rows = Vec::new();
        snapshot_output(&mut output, 5_000, &mut rows).expect("first");
        fake.source
            .term
            .lock()
            .resize(TermSize { cols: 8, rows: 4 });
        output.resized = true;
        let (text, _) = snapshot_output(&mut output, 5_000, &mut rows).expect("after resize");
        assert_eq!(output.cache.as_ref().unwrap().columns, 8);
        assert_eq!(
            plain(&text),
            (0..10)
                .map(|i| format!("{i}{}", "y".repeat(15)))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn alternate_screen_keeps_the_written_file() {
        let mut fake = Fake::new(20, 4, 1_000);
        fake.feed(b"before\r\n$ vim");
        let mut output = fake.output();
        let mut rows = Vec::new();
        let (_, written) = snapshot_output(&mut output, 5_000, &mut rows).expect("snapshot");
        output.written = Some(written);
        fake.feed(b"\x1b[?1049hTUI");
        assert!(snapshot_output(&mut output, 5_000, &mut rows).is_none());
    }

    #[test]
    fn scrollback_cleared_drops_cached_lines() {
        let mut fake = Fake::new(20, 3, 1_000);
        for i in 0..10 {
            fake.feed(format!("c{i}\r\n").as_bytes());
        }
        let mut output = fake.output();
        let mut rows = Vec::new();
        snapshot_output(&mut output, 5_000, &mut rows).expect("first");
        fake.feed(b"\x1b[3J\x1b[H\x1b[2Jfresh");
        let (text, _) = snapshot_output(&mut output, 5_000, &mut rows).expect("second");
        let all = plain(&text);
        assert!(!all.iter().any(|l| l == "c0"), "{all:?}");
        assert_eq!(all.last().map(String::as_str), Some("fresh"));
    }

    fn meta(tabs: Vec<TabMeta>, max_lines: usize) -> SessionMeta {
        SessionMeta {
            sql_windows: Vec::new(),
            window: WindowSnapshot::default(),
            layout: LayoutSnapshot::default(),
            active_tab: 0,
            tabs,
            limits: StoreLimits {
                max_lines_per_tab: max_lines,
                max_save_delay: Duration::from_secs(10),
            },
        }
    }

    fn tab_meta(tab: u64, key: &str, blocks: Vec<BlockMeta>) -> TabMeta {
        TabMeta {
            remote_cwd: None,
            tab: TabId(tab),
            key: key.to_owned(),
            profile: "bash".to_owned(),
            custom_title: None,
            osc_title: None,
            cwd: Some(PathBuf::from("/tmp")),
            view: None,
            blocks,
            group: None,
        }
    }

    fn block(prompt: u64, output: u64, end: Option<u64>, state: CommandState) -> BlockMeta {
        BlockMeta {
            command: Some("ls".to_owned()),
            cwd: None,
            started_at: SystemTime::UNIX_EPOCH,
            finished_at: None,
            duration_ms: None,
            exit_code: None,
            state,
            interrupted_on_close: false,
            prompt: AbsLine(prompt),
            output: AbsLine(output),
            end: end.map(AbsLine),
        }
    }

    fn store_in(tag: &str) -> (Store, PathBuf) {
        let dir = temp_dir(tag);
        let store = Store::new(StoreConfig {
            session_file: dir.join("session.json"),
            session_dir: dir.join("session"),
        });
        (store, dir)
    }

    fn dirty(store: &mut Store, tab: u64, fake: &Fake) {
        let pending = Arc::new(AtomicBool::new(true));
        store.handle(
            StoreRequest::OutputDirty {
                tab: TabId(tab),
                source: Arc::clone(&fake.source) as _,
                pending: Arc::clone(&pending),
            },
            Instant::now(),
        );
        assert!(!pending.load(Ordering::Acquire), "cleared on receipt");
    }

    fn loaded(dir: &Path) -> SessionFile {
        match model::load(&dir.join("session.json")) {
            LoadOutcome::Loaded(file) => *file,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn saves_files_maps_blocks_and_deletes_orphans() {
        let (mut store, dir) = store_in("session-store-save");
        let mut fake = Fake::new(30, 5, 1_000);
        fake.feed(b"$ ls\r\na\r\nb\r\n$ sleep 9\r\n");
        dirty(&mut store, 1, &fake);
        let key = "00000000000000aa";
        let blocks = vec![
            block(0, 1, Some(3), CommandState::Succeeded),
            block(3, 4, None, CommandState::Running),
        ];
        store.handle(
            StoreRequest::Meta(Box::new(meta(vec![tab_meta(1, key, blocks)], 5_000))),
            Instant::now(),
        );
        std::fs::create_dir_all(dir.join("session")).unwrap();
        let orphan = dir.join("session").join("00000000000000bb.ansi");
        std::fs::write(&orphan, "old").unwrap();
        store.save(false);

        let file = loaded(&dir);
        assert!(!file.clean_shutdown);
        let tab = &file.tabs[0];
        assert_eq!(tab.output_lines, 4);
        assert_eq!(
            (
                tab.blocks[0].prompt_line,
                tab.blocks[0].output_start,
                tab.blocks[0].end_line
            ),
            (0, 1, 3)
        );
        // Running: up to the last line.
        assert_eq!((tab.blocks[1].prompt_line, tab.blocks[1].end_line), (3, 3));
        let ansi =
            std::fs::read_to_string(dir.join("session").join(format!("{key}.ansi"))).unwrap();
        assert_eq!(plain(&ansi), ["$ ls", "a", "b", "$ sleep 9"]);
        assert!(!orphan.exists());

        // Final: clean shutdown, `Saved`.
        assert_eq!(
            store.handle(StoreRequest::Final, Instant::now()),
            Some(StoreEvent::Saved)
        );
        assert!(loaded(&dir).clean_shutdown);

        // Closing the tab deletes its file at the next save, and a late
        // report from its reader is ignored.
        store.handle(StoreRequest::TabClosed { tab: TabId(1) }, Instant::now());
        dirty(&mut store, 1, &fake);
        assert!(store.outputs.is_empty());
        store.handle(
            StoreRequest::Meta(Box::new(meta(Vec::new(), 5_000))),
            Instant::now(),
        );
        store.save(false);
        assert!(!dir.join("session").join(format!("{key}.ansi")).exists());
        assert!(loaded(&dir).tabs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zero_lines_saves_no_output() {
        let (mut store, dir) = store_in("session-store-zero");
        let mut fake = Fake::new(30, 5, 1_000);
        fake.feed(b"$ ls\r\nsecret\r\n");
        dirty(&mut store, 1, &fake);
        let key = "00000000000000cc";
        store.handle(
            StoreRequest::Meta(Box::new(meta(
                vec![tab_meta(
                    1,
                    key,
                    vec![block(0, 1, Some(2), CommandState::Succeeded)],
                )],
                0,
            ))),
            Instant::now(),
        );
        store.save(false);
        let file = loaded(&dir);
        assert_eq!(file.tabs[0].output_lines, 0);
        assert_eq!(file.tabs[0].blocks.len(), 1);
        assert!(!dir.join("session").join(format!("{key}.ansi")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_deletes_everything_and_drops_the_pending_write() {
        let (mut store, dir) = store_in("session-store-clear");
        let mut fake = Fake::new(30, 5, 1_000);
        fake.feed(b"hello\r\n");
        dirty(&mut store, 1, &fake);
        store.handle(
            StoreRequest::Meta(Box::new(meta(
                vec![tab_meta(1, "00000000000000dd", Vec::new())],
                5_000,
            ))),
            Instant::now(),
        );
        store.save(false);
        std::fs::write(dir.join(model::CORRUPT_FILE_NAME), "x").unwrap();
        // A change after the save, still pending when the clear arrives.
        dirty(&mut store, 1, &fake);
        assert_eq!(
            store.handle(StoreRequest::Clear, Instant::now()),
            Some(StoreEvent::Cleared)
        );
        assert!(!dir.join("session.json").exists());
        assert!(!dir.join(model::CORRUPT_FILE_NAME).exists());
        assert!(!dir.join("session").exists());
        assert!(store.writer.next_due().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unchanged_meta_schedules_nothing() {
        let (mut store, dir) = store_in("session-store-meta");
        let m = meta(vec![tab_meta(1, "00000000000000ee", Vec::new())], 5_000);
        store.handle(StoreRequest::Meta(Box::new(m.clone())), Instant::now());
        store.save(false);
        assert!(store.writer.next_due().is_none());
        store.handle(StoreRequest::Meta(Box::new(m)), Instant::now());
        assert!(store.writer.next_due().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sink_sends_one_output_dirty_at_a_time() {
        let (tx, rx) = mpsc::channel();
        let sink = OutputSink {
            tx,
            pending: Arc::new(AtomicBool::new(false)),
        };
        let fake = Fake::new(10, 3, 10);
        sink.output_dirty(TabId(1), Arc::clone(&fake.source) as _);
        sink.output_dirty(TabId(1), Arc::clone(&fake.source) as _);
        assert!(sink.is_pending());
        let mut got = rx.try_iter();
        let Some(StoreRequest::OutputDirty { pending, .. }) = got.next() else {
            panic!("expected OutputDirty");
        };
        assert!(got.next().is_none());
        pending.store(false, Ordering::Release);
        assert!(!sink.is_pending());
    }
}
