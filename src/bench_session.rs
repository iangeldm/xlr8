//! `xlr8 --bench session` (SPEC 14).
//!
//! The run has two parts. With the window: xlr8 starts restoring a
//! synthetic session of [`TABS`] tabs × [`LINES`] colored lines (in a temp
//! folder, never the user's), while the active tab dumps the 100 MB bench
//! file and the `session-store` thread saves every second: that gives the
//! first frame with the restore and the frame times during the saves.
//! Without the window, at the end: the full and the incremental snapshot of
//! [`TABS`] real `Term`s, the longest `Term` lock of a snapshot, and the
//! reader's throughput (VT parsing) with and without the port scanner.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Config;
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::vte::ansi::Processor;
use serde::Serialize;

use crate::bench::ms;
use crate::event::TabId;
use crate::ports::PortScanner;
use crate::restore::model::{
    LayoutSnapshot, SESSION_VERSION, SessionFile, TabSnapshot, WindowSnapshot, to_json,
};
use crate::restore::store::{BenchSnapshot, GridInfo, OutputSource, TermOutput};
use crate::session::TermSize;
use crate::shell::record::AbsLine;
use crate::shell::tracker::{LineCounter, LineTracker};

/// Restored tabs.
pub const TABS: usize = 10;
/// Lines of output of each restored tab (`session.max_lines_per_tab`).
pub const LINES: usize = 5_000;
/// Lines added before the incremental snapshot.
pub const NEW_LINES: usize = 100;
/// Grid of the headless `Term`s.
const SIZE: TermSize = TermSize {
    cols: 160,
    rows: 50,
};
/// Bytes per reader read (as `pty-reader`).
const READ: usize = 64 * 1024;

/// `--bench session` results, in milliseconds and MB/s.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SessionBenchReport {
    /// Full snapshot of 10 tabs × 5 000 colored lines.
    pub snapshot_10x5k_ms: f64,
    /// 100 new lines in one tab.
    pub snapshot_incremental_ms: f64,
    /// Longest `Term` lock held by a snapshot (one chunk or the screen).
    pub lock_max_ms: f64,
    /// Startup restoring those 10 tabs until the first frame.
    pub restore_first_frame_ms: f64,
    /// UI frames while the session is saved every second and one tab
    /// prints continuously.
    pub ui_frame_p99_during_save_ms: f64,
    /// The reader's VT parsing of the 100 MB file, with the port scanner.
    pub throughput_with_scanner_mb_s: f64,
    pub throughput_without_scanner_mb_s: f64,
}

/// The synthetic session in a temp folder, removed on drop.
#[derive(Debug)]
pub struct BenchSession {
    pub root: PathBuf,
    pub file: SessionFile,
}

impl BenchSession {
    pub fn session_dir(&self) -> PathBuf {
        self.root.join("session")
    }

    pub fn session_file(&self) -> PathBuf {
        self.root.join("session.json")
    }
}

impl Drop for BenchSession {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// [`LINES`] colored lines like the throughput bench's, as a saved
/// `.ansi` file holds them.
fn tab_output(salt: u64) -> String {
    let mut text = String::new();
    let mut line = Vec::new();
    let mut rng = crate::bench::Lcg::seeded(salt);
    for _ in 0..LINES {
        line.clear();
        crate::bench::push_line(&mut rng, &mut line);
        text.push_str(&String::from_utf8_lossy(&line));
    }
    text
}

/// Writes the synthetic session (`session.json` and the `.ansi` files)
/// with tabs of `profile`.
pub fn prepare(profile: &str) -> io::Result<BenchSession> {
    let root = std::env::temp_dir().join(format!("xlr8-bench-session-{}", std::process::id()));
    let dir = root.join("session");
    std::fs::create_dir_all(&dir)?;
    let mut tabs = Vec::with_capacity(TABS);
    for i in 0..TABS {
        let key = format!("{:016x}", 0xbe0c_0000_u64 + i as u64);
        std::fs::write(dir.join(format!("{key}.ansi")), tab_output(i as u64))?;
        tabs.push(TabSnapshot {
            remote_cwd: None,
            key,
            profile: profile.to_owned(),
            custom_title: Some(format!("restored {}", i + 1)),
            osc_title: None,
            cwd: None,
            view: None,
            output_lines: LINES as u32,
            blocks: Vec::new(),
            group: None,
        });
    }
    let file = SessionFile {
        sql_windows: Vec::new(),
        version: SESSION_VERSION,
        saved_at: SystemTime::now(),
        clean_shutdown: true,
        window: WindowSnapshot::default(),
        layout: LayoutSnapshot::default(),
        active_tab: 0,
        tabs,
    };
    std::fs::write(root.join("session.json"), to_json(&file))?;
    Ok(BenchSession { root, file })
}

/// Times every `read` of a [`TermOutput`]: it holds the `Term` lock.
struct Timed {
    inner: Arc<dyn TermOutput>,
    longest: Arc<Mutex<Duration>>,
}

impl TermOutput for Timed {
    fn read(
        &self,
        from: AbsLine,
        until: Option<AbsLine>,
        max: usize,
        rows: &mut Vec<Cell>,
    ) -> GridInfo {
        let started = Instant::now();
        let info = self.inner.read(from, until, max, rows);
        let took = started.elapsed();
        let mut longest = self.longest.lock().unwrap_or_else(|e| e.into_inner());
        *longest = (*longest).max(took);
        info
    }
}

/// A `Term` fed like the reader feeds it.
struct Tab {
    source: Arc<OutputSource<VoidListener>>,
    parser: Processor,
}

impl Tab {
    fn new() -> Self {
        let config = Config {
            scrolling_history: 10_000,
            ..Config::default()
        };
        Self {
            source: Arc::new(OutputSource {
                term: Arc::new(FairMutex::new(Term::new(config, &SIZE, VoidListener))),
                counter: Arc::new(Mutex::new(LineCounter::default())),
            }),
            parser: Processor::new(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        let mut term = self.source.term.lock();
        let mut counter = self
            .source
            .counter
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut tracker = LineTracker::new(&mut term, &mut counter);
        self.parser.advance(&mut tracker, bytes);
    }
}

/// Snapshot timings with real `Term`s.
fn snapshots(report: &mut SessionBenchReport) {
    let longest = Arc::new(Mutex::new(Duration::ZERO));
    let mut tabs: Vec<Tab> = (0..TABS).map(|_| Tab::new()).collect();
    let mut snaps: Vec<BenchSnapshot> = tabs
        .iter_mut()
        .enumerate()
        .map(|(i, tab)| {
            tab.feed(tab_output(i as u64).as_bytes());
            BenchSnapshot::new(Arc::new(Timed {
                inner: Arc::clone(&tab.source) as Arc<dyn TermOutput>,
                longest: Arc::clone(&longest),
            }))
        })
        .collect();
    let mut full = Duration::ZERO;
    for snap in &mut snaps {
        let (took, lines) = snap.run(LINES);
        log::info!("bench: snapshot of {lines} lines in {took:?}");
        full += took;
    }
    // 100 new lines in one tab, then the incremental snapshot.
    let mut more = String::new();
    let mut line = Vec::new();
    let mut rng = crate::bench::Lcg::seeded(99);
    for _ in 0..NEW_LINES {
        line.clear();
        crate::bench::push_line(&mut rng, &mut line);
        more.push_str(&String::from_utf8_lossy(&line));
    }
    tabs[0].feed(more.as_bytes());
    let (incremental, _) = snaps[0].run(LINES);
    report.snapshot_10x5k_ms = ms(full);
    report.snapshot_incremental_ms = ms(incremental);
    report.lock_max_ms = ms(*longest.lock().unwrap_or_else(|e| e.into_inner()));
}

/// The reader's work on `file` (VT parsing through the line tracker, then
/// the port scanner when `scanner`), in MB/s.
fn throughput(file: &Path, scanner: bool) -> io::Result<f64> {
    let mut tab = Tab::new();
    let enabled = Arc::new(AtomicBool::new(true));
    let mut ports = scanner.then(|| PortScanner::new(TabId(1), enabled, Box::new(|_, _, _| {})));
    let mut input = File::open(file)?;
    let mut buf = vec![0u8; READ];
    let mut bytes = 0u64;
    let started = Instant::now();
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        tab.feed(&buf[..n]);
        if let Some(ports) = &mut ports {
            ports.feed(&buf[..n]);
        }
        bytes += n as u64;
    }
    let seconds = started.elapsed().as_secs_f64();
    Ok(if seconds > 0.0 {
        bytes as f64 / 1e6 / seconds
    } else {
        0.0
    })
}

/// The headless part (after the window closed): snapshots and throughput.
/// `restore_first_frame_ms` and `ui_frame_p99_during_save_ms` come from
/// the window part.
pub fn measure(file: &Path, report: &mut SessionBenchReport) {
    snapshots(report);
    // Twice each, alternating, best run kept: less noise from the cache.
    let mut with = 0.0f64;
    let mut without = 0.0f64;
    for _ in 0..2 {
        match (throughput(file, false), throughput(file, true)) {
            (Ok(a), Ok(b)) => {
                without = without.max(a);
                with = with.max(b);
            }
            (Err(err), _) | (_, Err(err)) => {
                log::error!("bench: cannot read {}: {err}", file.display());
                return;
            }
        }
    }
    report.throughput_without_scanner_mb_s = without;
    report.throughput_with_scanner_mb_s = with;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_session_reads_back() {
        let session = prepare("pwsh").expect("prepare");
        match crate::restore::model::load(&session.session_file()) {
            crate::restore::model::LoadOutcome::Loaded(file) => {
                assert_eq!(file.tabs.len(), TABS);
                let ansi = file.tabs[0]
                    .ansi_file(&session.session_dir())
                    .expect("valid key");
                let text = std::fs::read_to_string(ansi).expect("ansi");
                assert_eq!(text.matches("\r\n").count(), LINES);
            }
            other => panic!("{other:?}"),
        }
        let root = session.root.clone();
        drop(session);
        assert!(!root.exists());
    }

    #[test]
    fn snapshot_measures_are_filled() {
        let mut report = SessionBenchReport::default();
        snapshots(&mut report);
        assert!(report.snapshot_10x5k_ms > 0.0);
        assert!(report.snapshot_incremental_ms > 0.0);
        assert!(report.lock_max_ms > 0.0);
        assert!(report.snapshot_incremental_ms < report.snapshot_10x5k_ms);
    }
}
