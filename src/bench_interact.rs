//! `xlr8 --bench interact` (SPEC 43): what each interaction costs, in frames
//! and in CPU and GPU time. The project it works on, the CPU meters and the
//! report. The driver is `app/bench_interact.rs`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::bench;

/// How long an action is measured, from its first event.
pub const WINDOW: Duration = Duration::from_secs(1);
/// How long nothing is touched, for the figures at rest.
pub const IDLE: Duration = Duration::from_secs(30);
/// Measures of each action.
pub const REPEATS: usize = 5;
/// Threads named in the report.
const TOP_THREADS: usize = 3;

/// Small files at the root of the project, for the rows of Files.
const SMALL_FILES: usize = 30;
const BIG_LINES: usize = 10_000;
/// Lines the terminal prints before it is scrolled.
const LOG_LINES: usize = 3_000;

/// The kind of an action, which decides its limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    /// Clicks and hovers.
    Click,
    /// Opens a view: its first time is measured apart.
    View,
    /// Something moves in every frame: its limits are per frame.
    Continuous,
    /// An operation is running.
    Spinner,
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    HoverRows,
    SelectFile,
    SwitchTab,
    FoldSection,
    Palette,
    Settings,
    Stats,
    Extensions,
    ContextMenu,
    OpenFile,
    OpenDiff,
    HideSidebar,
    ShowSidebar,
    ScrollViewer,
    ScrollTerminal,
    DragDivider,
    Spinner,
    Idle,
}

impl Action {
    pub const ALL: [Self; 18] = [
        Self::HoverRows,
        Self::SelectFile,
        Self::OpenFile,
        Self::OpenDiff,
        Self::ScrollViewer,
        Self::ScrollTerminal,
        Self::DragDivider,
        Self::SwitchTab,
        Self::Palette,
        Self::Settings,
        Self::Stats,
        Self::Extensions,
        Self::ContextMenu,
        Self::HideSidebar,
        Self::ShowSidebar,
        Self::FoldSection,
        Self::Spinner,
        Self::Idle,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::HoverRows => "hover_rows",
            Self::SelectFile => "select_file",
            Self::SwitchTab => "switch_tab",
            Self::FoldSection => "fold_section",
            Self::Palette => "palette",
            Self::Settings => "settings",
            Self::Stats => "stats",
            Self::Extensions => "extensions",
            Self::ContextMenu => "context_menu",
            Self::OpenFile => "open_file",
            Self::OpenDiff => "open_diff",
            Self::HideSidebar => "hide_sidebar",
            Self::ShowSidebar => "show_sidebar",
            Self::ScrollViewer => "scroll_viewer",
            Self::ScrollTerminal => "scroll_terminal",
            Self::DragDivider => "drag_divider",
            Self::Spinner => "spinner",
            Self::Idle => "idle",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Self::HoverRows | Self::SelectFile | Self::SwitchTab | Self::FoldSection => {
                Group::Click
            }
            Self::Palette
            | Self::Settings
            | Self::Stats
            | Self::Extensions
            | Self::ContextMenu
            | Self::OpenFile
            | Self::OpenDiff
            | Self::HideSidebar
            | Self::ShowSidebar => Group::View,
            Self::ScrollViewer | Self::ScrollTerminal | Self::DragDivider => Group::Continuous,
            Self::Spinner => Group::Spinner,
            Self::Idle => Group::Idle,
        }
    }

    pub fn window(self) -> Duration {
        if self == Self::Idle { IDLE } else { WINDOW }
    }

    /// The measures of `actions`, in order; `true` for a first opening.
    pub fn plan(actions: &[Self]) -> Vec<(Self, bool)> {
        let mut plan = Vec::new();
        for &action in actions {
            if action.group() == Group::View {
                plan.push((action, true));
            }
            let repeats = if action == Self::Idle { 1 } else { REPEATS };
            plan.extend(std::iter::repeat_n((action, false), repeats));
        }
        plan
    }
}

/// The CPU a thread used.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThreadCpu {
    pub name: String,
    pub cpu_ms: f64,
}

/// One measure of an action, or the median of several.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Measure {
    pub frames: f64,
    /// Of the whole process.
    pub cpu_ms: f64,
    /// `null` when the adapter has no timestamps.
    pub gpu_ms: Option<f64>,
    /// Of the whole machine, as the meter of the status bar shows it.
    pub cpu_pct: f64,
    /// As Windows and Linux count it; `null` elsewhere.
    pub gpu_pct: Option<f64>,
    /// Of one core.
    pub core_pct: f64,
    pub cpu_ms_per_frame: f64,
    pub gpu_ms_per_frame: Option<f64>,
    /// Glyphs placed again, and the ones of them that had to be shaped.
    pub rebuilt_glyphs: f64,
    pub shaped_glyphs: f64,
    pub uploaded_bytes: f64,
    /// Passes of the event loop.
    pub wakeups: f64,
    /// The ones that used the most, first.
    pub threads: Vec<ThreadCpu>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionReport {
    pub group: Group,
    #[serde(flatten)]
    pub measure: Measure,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct InteractBenchReport {
    /// Whether the adapter measures the GPU: without it, `gpu_ms` is `null`.
    pub gpu_timestamps: bool,
    pub refresh_hz: f64,
    pub window_px: [u32; 2],
    /// The median of [`REPEATS`] measures.
    pub actions: BTreeMap<&'static str, ActionReport>,
    /// The first time each view opened: no limit applies.
    pub first: BTreeMap<&'static str, ActionReport>,
}

impl InteractBenchReport {
    pub fn add(&mut self, action: Action, first: bool, measures: &[Measure]) {
        let report = ActionReport {
            group: action.group(),
            measure: median(measures),
        };
        let into = if first {
            &mut self.first
        } else {
            &mut self.actions
        };
        into.insert(action.name(), report);
    }
}

fn middle(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or_default()
}

/// Each figure's median; the threads, by their mean.
pub fn median(measures: &[Measure]) -> Measure {
    let of = |f: fn(&Measure) -> f64| middle(measures.iter().map(f).collect());
    let maybe = |f: fn(&Measure) -> Option<f64>| {
        let values: Option<Vec<f64>> = measures.iter().map(f).collect();
        values.filter(|v| !v.is_empty()).map(middle)
    };
    let mut threads: BTreeMap<&str, f64> = BTreeMap::new();
    for thread in measures.iter().flat_map(|m| &m.threads) {
        *threads.entry(&thread.name).or_default() += thread.cpu_ms / measures.len() as f64;
    }
    Measure {
        frames: of(|m| m.frames),
        cpu_ms: of(|m| m.cpu_ms),
        gpu_ms: maybe(|m| m.gpu_ms),
        cpu_pct: of(|m| m.cpu_pct),
        gpu_pct: maybe(|m| m.gpu_pct),
        core_pct: of(|m| m.core_pct),
        cpu_ms_per_frame: of(|m| m.cpu_ms_per_frame),
        gpu_ms_per_frame: maybe(|m| m.gpu_ms_per_frame),
        rebuilt_glyphs: of(|m| m.rebuilt_glyphs),
        shaped_glyphs: of(|m| m.shaped_glyphs),
        uploaded_bytes: of(|m| m.uploaded_bytes),
        wakeups: of(|m| m.wakeups),
        threads: top(
            threads
                .into_iter()
                .map(|(name, cpu_ms)| ThreadCpu {
                    name: name.to_owned(),
                    cpu_ms,
                })
                .collect(),
            TOP_THREADS,
        ),
    }
}

fn top(mut threads: Vec<ThreadCpu>, count: usize) -> Vec<ThreadCpu> {
    threads.retain(|t| t.cpu_ms > 0.0);
    threads.sort_by(|a, b| b.cpu_ms.total_cmp(&a.cpu_ms));
    threads.truncate(count);
    threads
}

/// CPU time of the process and of each of its threads up to a moment.
#[derive(Debug, Clone, Default)]
pub struct CpuSample {
    process_ms: f64,
    /// By thread id.
    threads: BTreeMap<u64, ThreadCpu>,
    /// What reading the threads took, all of it on the thread that asks:
    /// tens of milliseconds, which are not of the measure that starts.
    own_ms: f64,
    own_thread: u64,
}

impl CpuSample {
    /// The CPU used since `before`: the process's, and every thread's.
    pub fn since(&self, before: &Self) -> (f64, Vec<ThreadCpu>) {
        let mut by_name: BTreeMap<&str, f64> = BTreeMap::new();
        for (id, thread) in &self.threads {
            let start = before.threads.get(id).map_or(0.0, |t| t.cpu_ms);
            let own = if *id == before.own_thread {
                before.own_ms
            } else {
                0.0
            };
            let start = start + own;
            *by_name.entry(&thread.name).or_default() += (thread.cpu_ms - start).max(0.0);
        }
        let process_ms = (self.process_ms - before.process_ms - before.own_ms).max(0.0);
        // A thread that ended in between is in neither sample's list.
        let ended = process_ms - by_name.values().sum::<f64>();
        if !by_name.is_empty() {
            by_name.insert("threads that ended", ended);
        }
        let threads = by_name
            .into_iter()
            .map(|(name, cpu_ms)| ThreadCpu {
                name: name.to_owned(),
                cpu_ms,
            })
            .collect();
        (process_ms, top(threads, usize::MAX))
    }
}

/// Reads [`CpuSample`]s. The clock of the process times moves in steps of
/// 15.6 ms on Windows, too long for one click: there it counts cycles.
#[derive(Debug, Clone, Copy)]
pub struct CpuMeter {
    #[cfg(windows)]
    cycles_per_ms: f64,
}

#[cfg(windows)]
impl CpuMeter {
    pub fn new() -> Self {
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let cycles = || {
            let mut cycles = 0_u64;
            // SAFETY: the pseudo-handle of this thread and a valid pointer.
            unsafe { QueryThreadCycleTime(GetCurrentThread(), &raw mut cycles) };
            cycles
        };
        // The best of several short spins: one of them runs without a pause.
        let rate = (0..5)
            .map(|_| {
                let (from, started) = (cycles(), std::time::Instant::now());
                while started.elapsed() < Duration::from_millis(5) {
                    std::hint::spin_loop();
                }
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                cycles().saturating_sub(from) as f64 / ms
            })
            .fold(0.0, f64::max);
        Self {
            cycles_per_ms: rate.max(1.0),
        }
    }

    /// `threads` also reads each one, which takes some milliseconds.
    pub fn sample(&self, threads: bool) -> CpuSample {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetCurrentThread, GetCurrentThreadId,
        };
        use windows_sys::Win32::System::WindowsProgramming::{
            QueryProcessCycleTime, QueryThreadCycleTime,
        };
        let own_cycles = || {
            let mut cycles = 0_u64;
            // SAFETY: the pseudo-handle of this thread and a valid pointer.
            unsafe { QueryThreadCycleTime(GetCurrentThread(), &raw mut cycles) };
            cycles as f64 / self.cycles_per_ms
        };
        let mut cycles = 0_u64;
        // SAFETY: the pseudo-handle of this process and a valid pointer.
        unsafe { QueryProcessCycleTime(GetCurrentProcess(), &raw mut cycles) };
        let mut sample = CpuSample {
            process_ms: cycles as f64 / self.cycles_per_ms,
            // SAFETY: no arguments, cannot fail.
            own_thread: u64::from(unsafe { GetCurrentThreadId() }),
            ..CpuSample::default()
        };
        if threads {
            let start = own_cycles();
            sample.threads = self.threads();
            if let Some(own) = sample.threads.get_mut(&sample.own_thread) {
                own.cpu_ms = start;
            }
            sample.own_ms = own_cycles() - start;
        }
        sample
    }

    fn threads(&self) -> BTreeMap<u64, ThreadCpu> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::Threading::{
            GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
        };
        use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

        let mut out = BTreeMap::new();
        let pid = std::process::id();
        // SAFETY: a snapshot of the system's threads, read with an entry of
        // its size; each handle is checked and closed, and the name that
        // `GetThreadDescription` allocates ends in zero and is freed.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE || snapshot == 0 {
                return out;
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut more = Thread32First(snapshot, &raw mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == pid {
                    let id = entry.th32ThreadID;
                    let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id);
                    if thread != 0 {
                        let mut cycles = 0_u64;
                        QueryThreadCycleTime(thread, &raw mut cycles);
                        let mut wide: *mut u16 = std::ptr::null_mut();
                        let mut name = String::new();
                        if GetThreadDescription(thread, &raw mut wide) >= 0 && !wide.is_null() {
                            let len = (0..).take_while(|&i| *wide.add(i) != 0).count();
                            name = String::from_utf16_lossy(std::slice::from_raw_parts(wide, len));
                            LocalFree(wide.cast());
                        }
                        CloseHandle(thread);
                        if name.is_empty() {
                            name = "unnamed (driver or system)".to_owned();
                        }
                        let cpu_ms = cycles as f64 / self.cycles_per_ms;
                        out.insert(u64::from(id), ThreadCpu { name, cpu_ms });
                    }
                }
                more = Thread32Next(snapshot, &raw mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        out
    }
}

#[cfg(not(windows))]
impl CpuMeter {
    pub fn new() -> Self {
        Self {}
    }

    /// `threads` also reads each one (Linux).
    pub fn sample(&self, threads: bool) -> CpuSample {
        CpuSample {
            process_ms: bench::sample_process_metrics().cpu_ms,
            threads: if threads {
                Self::threads()
            } else {
                BTreeMap::new()
            },
            // Cheap here: a few files of `/proc`.
            ..CpuSample::default()
        }
    }

    #[cfg(target_os = "linux")]
    fn threads() -> BTreeMap<u64, ThreadCpu> {
        let read = |entry: std::fs::DirEntry| {
            let id = entry.file_name().to_str()?.parse().ok()?;
            let name = std::fs::read_to_string(entry.path().join("comm")).ok()?;
            // The first number: nanoseconds on a CPU.
            let stat = std::fs::read_to_string(entry.path().join("schedstat")).ok()?;
            let ns: u64 = stat.split_whitespace().next()?.parse().ok()?;
            let thread = ThreadCpu {
                name: name.trim().to_owned(),
                cpu_ms: ns as f64 / 1e6,
            };
            Some((id, thread))
        };
        std::fs::read_dir("/proc/self/task")
            .map(|tasks| tasks.flatten().filter_map(read).collect())
            .unwrap_or_default()
    }

    #[cfg(not(target_os = "linux"))]
    fn threads() -> BTreeMap<u64, ThreadCpu> {
        BTreeMap::new()
    }
}

/// The generated project, removed on drop.
#[derive(Debug)]
pub struct InteractBench {
    base: PathBuf,
    pub data_dir: PathBuf,
    /// A repository with some changes.
    pub root: PathBuf,
    /// Stands for the user's folder: only logs of an AI agent, for Stats.
    pub home: PathBuf,
}

/// Sessions of the agent, and answers in each one.
const AI_SESSIONS: usize = 300;
const AI_ANSWERS: usize = 40;

/// Logs like the ones Claude Code leaves.
fn write_ai_logs(home: &Path) -> io::Result<()> {
    let dir = home.join(".claude").join("projects").join("bench");
    std::fs::create_dir_all(&dir)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    for session in 0..AI_SESSIONS {
        let day_secs = i64::try_from(session % 60).unwrap_or(0) * 86_400;
        let day = crate::localtime::date_string(now - day_secs, 0);
        let lines: String = (0..AI_ANSWERS)
            .map(|i| {
                let usage = r#""usage":{"input_tokens":100,"output_tokens":10}"#;
                format!(
                    r#"{{"type":"assistant","timestamp":"{day}T10:{i:02}:00Z","message":{{"id":"{session}-{i}","model":"bench","role":"assistant",{usage}}}}}"#
                ) + "\n"
            })
            .collect();
        std::fs::write(dir.join(format!("{session}.jsonl")), lines)?;
    }
    Ok(())
}

/// 10 000 lines of Rust.
pub const BIG_FILE: &str = "big.rs";
/// Changed in the working tree.
pub const DIFF_FILES: [&str; 2] = ["changed_a.rs", "changed_b.rs"];
/// What the terminal prints.
pub const LOG_FILE: &str = "log.txt";

impl Drop for InteractBench {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.base) {
            log::warn!("bench: cannot remove {}: {err}", self.base.display());
        }
    }
}

/// Everything in a new temporary folder: nothing of the user's.
pub fn prepare() -> io::Result<InteractBench> {
    let base = std::env::temp_dir().join(format!("xlr8-bench-interact-{}", std::process::id()));
    if base.exists() {
        std::fs::remove_dir_all(&base)?;
    }
    let data = InteractBench {
        data_dir: base.join("data"),
        root: base.join("project"),
        home: base.join("home"),
        base,
    };
    std::fs::create_dir_all(&data.data_dir)?;
    std::fs::create_dir_all(&data.root)?;
    write_ai_logs(&data.home)?;
    for i in 0..SMALL_FILES {
        std::fs::write(
            data.root.join(format!("a_note_{i:02}.txt")),
            format!("Note {i}\n").repeat(40),
        )?;
    }
    std::fs::write(
        data.root.join(BIG_FILE),
        bench::bench_source(BIG_LINES, None),
    )?;
    for name in DIFF_FILES {
        std::fs::write(data.root.join(name), bench::bench_source(2_000, None))?;
    }
    let log: String = (0..LOG_LINES)
        .map(|i| format!("{i:05} a line of output, long enough to look like one\n"))
        .collect();
    std::fs::write(data.root.join(LOG_FILE), log)?;
    bench::bench_commit(&data.root);
    for name in DIFF_FILES {
        std::fs::write(data.root.join(name), bench::bench_source(2_000, Some(7)))?;
    }
    for i in 0..SMALL_FILES / 2 {
        std::fs::write(data.root.join(format!("a_note_{i:02}.txt")), "Edited\n")?;
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_has_every_action_and_the_first_time_of_each_view() {
        let plan = Action::plan(&Action::ALL);
        for action in Action::ALL {
            let times = |first| plan.iter().filter(|p| **p == (action, first)).count();
            let expected = if action == Action::Idle { 1 } else { REPEATS };
            assert_eq!(times(false), expected, "{action:?}");
            assert_eq!(times(true), usize::from(action.group() == Group::View));
        }
        let mut names: Vec<_> = Action::ALL.iter().map(|a| a.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Action::ALL.len());
    }

    #[test]
    fn the_time_of_a_thread_that_ended_is_not_lost() {
        let sample = |process_ms, main| CpuSample {
            process_ms,
            threads: BTreeMap::from([(
                1,
                ThreadCpu {
                    name: "main".to_owned(),
                    cpu_ms: main,
                },
            )]),
            ..CpuSample::default()
        };
        let (process_ms, threads) = sample(110.0, 50.0).since(&sample(10.0, 20.0));
        assert_eq!(process_ms, 100.0);
        let threads: Vec<_> = threads
            .iter()
            .map(|t| (t.name.as_str(), t.cpu_ms))
            .collect();
        assert_eq!(threads, [("threads that ended", 70.0), ("main", 30.0)]);
    }

    #[test]
    fn reading_the_threads_is_not_part_of_the_measure() {
        let sample = |process_ms, main, own_ms| CpuSample {
            process_ms,
            threads: BTreeMap::from([(
                1,
                ThreadCpu {
                    name: "main".to_owned(),
                    cpu_ms: main,
                },
            )]),
            own_ms,
            own_thread: 1,
        };
        let before = sample(100.0, 80.0, 70.0);
        let (process_ms, threads) = sample(180.0, 155.0, 70.0).since(&before);
        assert_eq!(process_ms, 10.0);
        let main = threads.iter().find(|t| t.name == "main").map(|t| t.cpu_ms);
        assert_eq!(main, Some(5.0));
    }

    #[test]
    fn the_logs_of_the_agent_are_read_as_real_ones() {
        let home = std::env::temp_dir().join(format!("xlr8-bench-ai-{}", std::process::id()));
        write_ai_logs(&home).expect("logs");
        let stats = crate::history::ai_usage::scan_and_save_in(Some(home.clone()), None);
        std::fs::remove_dir_all(&home).expect("clean");
        let tokens = stats.total().tokens();
        assert!(
            tokens >= 110 * (AI_SESSIONS * AI_ANSWERS) as u64,
            "{tokens}"
        );
    }

    #[test]
    fn a_median_keeps_the_middle_and_the_busiest_threads() {
        let thread = |name: &str, cpu_ms| ThreadCpu {
            name: name.to_owned(),
            cpu_ms,
        };
        let measure = |cpu_ms, gpu_ms, threads| Measure {
            cpu_ms,
            gpu_ms,
            threads,
            ..Measure::default()
        };
        let out = median(&[
            measure(9.0, Some(1.0), vec![thread("main", 6.0), thread("a", 1.0)]),
            measure(1.0, Some(3.0), vec![thread("main", 3.0), thread("b", 5.0)]),
            measure(2.0, Some(2.0), vec![thread("c", 1.5), thread("d", 0.3)]),
        ]);
        assert_eq!((out.cpu_ms, out.gpu_ms), (2.0, Some(2.0)));
        let names: Vec<_> = out.threads.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["main", "b", "c"]);
        // One without timestamps: no figure at all.
        let some = measure(1.0, Some(1.0), Vec::new());
        assert_eq!(median(&[some, measure(1.0, None, Vec::new())]).gpu_ms, None);
    }

    #[test]
    fn the_cpu_meter_sees_the_work_of_a_thread() {
        let meter = CpuMeter::new();
        let before = meter.sample(true);
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_millis(60) {
            std::hint::spin_loop();
        }
        let (process, threads) = meter.sample(true).since(&before);
        assert!(process > 5.0, "{process}");
        if cfg!(any(windows, target_os = "linux")) {
            assert!(!threads.is_empty());
        }
    }
}
