//! Drives `xlr8 --bench workspace` (SPEC 35): the project search over 50 000
//! files, scrolling 10 000 results, replacing in 1 000 files, closing and
//! cycling it, plus the cost of splits and of a utility.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::App;
use crate::bench::{self, FrameStats};
use crate::bench_project::{ProjectBench, WorkspaceBenchReport};
use crate::project_search::{SearchStatus, WALKS_ENDED};
use crate::ui::sidebar::{SidebarSection, ToolsTab};
use crate::utilities::UtilityKind;

const SETTLE: Duration = Duration::from_secs(6);
const POLL: Duration = Duration::from_millis(2);
const TEN: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(1500);
const TIMEOUT: Duration = Duration::from_secs(120);
const CYCLES: usize = 10;
/// Files made for the replacement.
const REPLACE_FILES: usize = 1_000;
/// Steps of the scroll through the results.
const SCROLL_STEPS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Settle,
    /// The utility being drawn.
    Utility,
    Streaming,
    Scrolling(usize),
    Idle,
    Full(bool),
    Cancel,
    Cancelling,
    Replace,
    Replacing,
    Closing,
    Cycle(usize, bool),
    Done,
}

#[derive(Debug)]
pub(super) struct WorkspaceRun {
    data: ProjectBench,
    phase: Phase,
    pub(super) deadline: Option<Instant>,
    since: Instant,
    mark: usize,
    cycle_rss: u64,
    walks: usize,
    pub(super) report: WorkspaceBenchReport,
}

impl WorkspaceRun {
    pub(super) fn new(data: ProjectBench) -> Self {
        Self {
            data,
            phase: Phase::WaitFirstFrame,
            deadline: None,
            since: Instant::now(),
            mark: 0,
            cycle_rss: 0,
            walks: 0,
            report: WorkspaceBenchReport::default(),
        }
    }
}

impl App {
    fn ws_frames(&self) -> usize {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map_or(0, FrameStats::len)
    }

    fn ws_stats(&self, mark: usize) -> FrameStats {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map(|s| s.since(mark))
            .unwrap_or_default()
    }

    /// The bench's terminal moves to `root`.
    fn ws_folder(&mut self, root: &std::path::Path) {
        if let Some(tab) = self.tabs.active_mut() {
            tab.cwd = Some(root.to_path_buf());
            tab.project_root = Some(root.to_path_buf());
        }
    }

    /// Opens the search and runs `text` in it.
    fn ws_search(&mut self, text: &str) {
        self.open_tools(ToolsTab::Files);
        self.show_project_search(true);
        if let Some(search) = &mut self.sidebar.files.search {
            search.text.text = text.to_owned();
            search.text.cursor = text.len();
        }
        self.run_project_search();
    }

    fn ws_status(&self) -> Option<SearchStatus> {
        self.sidebar.files.search.as_ref().map(|s| s.status)
    }

    /// The time 16 windows take to be placed by splits.
    fn ws_split_cost() -> f64 {
        use crate::event::TabId;
        use crate::ui::layout::Rect;
        use crate::ui::split::{SplitAxis, SplitNode};
        let area = Rect::new(0.0, 0.0, 2560.0, 1440.0);
        let mut tree = SplitNode::Pane(TabId(1));
        for n in 2..=16 {
            tree.add_window(Some(TabId(n - 1)), TabId(n), area, 6.0, [160.0, 90.0]);
        }
        let _ = SplitAxis::Horizontal;
        let runs = 1_000;
        let start = Instant::now();
        for _ in 0..runs {
            let (mut panes, mut dividers) = (Vec::new(), Vec::new());
            tree.layout(area, 6.0, &|_| true, &mut panes, &mut dividers);
            std::hint::black_box((&panes, &dividers));
        }
        bench::ms(start.elapsed()) / f64::from(runs)
    }

    pub(super) fn bench_workspace_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.bench.as_ref().and_then(|b| b.workspace.as_ref()) else {
            return;
        };
        if run.deadline.is_some_and(|at| now < at) || run.phase == Phase::Done {
            return;
        }
        let (phase, mut mark, since, mut walks) = (run.phase, run.mark, run.since, run.walks);
        let data = run.data.clone();
        let mut report = run.report.clone();
        let mut cycle_rss = run.cycle_rss;
        if now.duration_since(since) > TIMEOUT && phase != Phase::WaitFirstFrame {
            log::error!("bench workspace: timed out in {phase:?}");
            self.finish_bench(event_loop);
            return;
        }
        let mut next = phase;
        let mut started = now;
        let mut wait = POLL;
        match phase {
            Phase::Done => return,
            Phase::WaitFirstFrame => {
                if self.first_frame.is_some() {
                    next = Phase::Settle;
                    wait = SETTLE;
                }
            }
            Phase::Settle => {
                self.ws_folder(&data.root);
                let sample = bench::sample_process_metrics();
                report.idle_rss_bytes = sample.rss_bytes;
                report.idle_threads = sample.threads;
                report.split_layout_ms = Self::ws_split_cost();
                started = Instant::now();
                mark = self.ws_frames();
                self.open_utility(UtilityKind::Hash);
                next = Phase::Utility;
            }
            Phase::Utility => {
                if self.ws_frames() > mark {
                    report.utility_on_screen_ms = bench::ms(now.duration_since(since));
                    self.prompt = super::Prompt::None;
                    mark = self.ws_frames();
                    started = Instant::now();
                    walks = WALKS_ENDED.load(Ordering::Relaxed);
                    self.ws_search("x");
                    next = Phase::Streaming;
                }
            }
            Phase::Streaming => {
                let has = self
                    .sidebar
                    .files
                    .search
                    .as_ref()
                    .is_some_and(|s| !s.files.is_empty());
                if has && report.first_results_ms == 0.0 {
                    report.first_results_ms = bench::ms(now.duration_since(since));
                }
                if matches!(
                    self.ws_status(),
                    Some(SearchStatus::Limited | SearchStatus::Done)
                ) {
                    report.search_frame_p99_ms = bench::ms(self.ws_stats(mark).p99());
                    mark = self.ws_frames();
                    next = Phase::Scrolling(0);
                }
            }
            Phase::Scrolling(step) => {
                wait = Duration::from_millis(8);
                if step < SCROLL_STEPS {
                    if let Some(search) = &mut self.sidebar.files.search {
                        let by = search.row_h.max(1.0) * 12.0;
                        search.scroll_by(by);
                    }
                    self.schedule_redraw();
                    next = Phase::Scrolling(step + 1);
                } else {
                    report.scroll_frame_p99_ms = bench::ms(self.ws_stats(mark).p99());
                    mark = self.ws_frames();
                    next = Phase::Idle;
                    wait = TEN;
                }
            }
            Phase::Idle => {
                report.open_idle_redraws = self.ws_frames() - mark;
                walks = WALKS_ENDED.load(Ordering::Relaxed);
                started = Instant::now();
                self.ws_search("zzzzzz");
                next = Phase::Full(false);
            }
            Phase::Full(warm) => {
                if matches!(self.ws_status(), Some(SearchStatus::Done)) {
                    if warm {
                        report.full_search_ms = bench::ms(now.duration_since(since));
                        next = Phase::Cancel;
                    } else {
                        walks = WALKS_ENDED.load(Ordering::Relaxed);
                        started = Instant::now();
                        self.run_project_search();
                        next = Phase::Full(true);
                    }
                }
            }
            Phase::Cancel => {
                // A walk that has started, and is stopped.
                walks = WALKS_ENDED.load(Ordering::Relaxed);
                self.run_project_search();
                started = Instant::now();
                wait = Duration::from_millis(30);
                next = Phase::Cancelling;
            }
            Phase::Cancelling => {
                // The clock of the cancel starts when Stop is pressed.
                let stopped = run_stopped(&mut self.sidebar.files.search);
                if stopped && let Some(run) = self.bench.as_mut().and_then(|b| b.workspace.as_mut())
                {
                    run.since = Instant::now();
                }
                if WALKS_ENDED.load(Ordering::Relaxed) > walks {
                    let since = self
                        .bench
                        .as_ref()
                        .and_then(|b| b.workspace.as_ref())
                        .map_or(since, |r| r.since);
                    report.cancel_ms = bench::ms(since.elapsed());
                    next = Phase::Replace;
                }
            }
            Phase::Replace => {
                let dir =
                    std::env::temp_dir().join(format!("xlr8-bench-replace-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                let made = std::fs::create_dir_all(&dir).is_ok()
                    && (0..REPLACE_FILES).all(|i| {
                        std::fs::write(dir.join(format!("r{i:04}.txt")), "needle\n").is_ok()
                    });
                if !made {
                    log::error!("bench workspace: cannot make the replace folder");
                    self.finish_bench(event_loop);
                    return;
                }
                self.ws_folder(&dir);
                if let Some(search) = &mut self.sidebar.files.search {
                    search.replace = Some(crate::ui::settings::controls::LineEdit::new("pin"));
                }
                started = Instant::now();
                self.ws_search("needle");
                next = Phase::Replacing;
                mark = usize::MAX;
            }
            Phase::Replacing => {
                let done = matches!(self.ws_status(), Some(SearchStatus::Done));
                if done && mark == usize::MAX {
                    mark = self.ws_frames();
                    report.replaced_files = self
                        .sidebar
                        .files
                        .search
                        .as_ref()
                        .map_or(0, |s| s.files.len());
                    self.replace_in_project(crate::project_search::Scope::All);
                } else if mark != usize::MAX
                    && self.sidebar.files.search.as_ref().is_some_and(|s| !s.busy)
                {
                    report.replace_frame_p99_ms = bench::ms(self.ws_stats(mark).p99());
                    let dir = std::env::temp_dir()
                        .join(format!("xlr8-bench-replace-{}", std::process::id()));
                    let first = std::fs::read_to_string(dir.join("r0000.txt")).unwrap_or_default();
                    if first.trim() != "pin" {
                        log::error!("bench workspace: the replacement did not write {first:?}");
                    }
                    let _ = std::fs::remove_dir_all(&dir);
                    self.ws_folder(&data.root);
                    self.close_panel(SidebarSection::Files);
                    next = Phase::Closing;
                    wait = TEN;
                }
            }
            Phase::Closing => {
                let sample = bench::sample_process_metrics();
                report.closed_rss_delta_bytes =
                    sample.rss_bytes as i64 - report.idle_rss_bytes as i64;
                report.search_io_running_after_close = self.search_io.running();
                if self.sidebar.files.search.is_some() {
                    log::error!("bench workspace: the search was not freed");
                }
                self.ws_search("x");
                next = Phase::Cycle(1, true);
                wait = PAUSE;
            }
            Phase::Cycle(n, true) => {
                self.close_panel(SidebarSection::Files);
                next = Phase::Cycle(n, false);
                wait = PAUSE;
            }
            Phase::Cycle(n, false) => {
                let rss = bench::sample_process_metrics().rss_bytes;
                if n == 2 {
                    cycle_rss = rss;
                }
                if n < CYCLES {
                    self.ws_search("x");
                    next = Phase::Cycle(n + 1, true);
                    wait = PAUSE;
                } else {
                    report.cycles_rss_growth_bytes = rss as i64 - cycle_rss as i64;
                    let _ = std::fs::remove_dir_all(&data.data_dir);
                    if let Some(run) = self.bench.as_mut().and_then(|b| b.workspace.as_mut()) {
                        run.report = report;
                        run.phase = Phase::Done;
                    }
                    self.finish_bench(event_loop);
                    return;
                }
            }
        }
        if let Some(run) = self.bench.as_mut().and_then(|b| b.workspace.as_mut()) {
            if next != run.phase {
                run.since = started;
            }
            run.phase = next;
            run.mark = mark;
            run.walks = walks;
            run.cycle_rss = cycle_rss;
            run.report = report;
            run.deadline = Some(now + wait);
        }
    }
}

/// Stops the search once, returning whether it did now.
fn run_stopped(search: &mut Option<Box<crate::project_search::ProjectSearch>>) -> bool {
    match search {
        Some(search) if search.status == SearchStatus::Running => {
            search.stop();
            true
        }
        _ => false,
    }
}
