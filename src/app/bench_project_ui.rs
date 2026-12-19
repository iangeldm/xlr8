//! Drives `xlr8 --bench project` (SPEC 32): the quick search over 50 000
//! files, then the Project tab open, idle, folded, minimized, closed and
//! cycled.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::{App, Prompt};
use crate::bench::{self, FrameStats};
use crate::bench_project::{ProjectBench, ProjectBenchReport};
use crate::project::ports;
use crate::ui::palette::PaletteMode;
use crate::ui::project::Section;
use crate::ui::sidebar::{SidebarSection, ToolsTab};

/// Wait after the first frame so the shell settles.
const SETTLE: Duration = Duration::from_secs(6);
/// Between two checks.
const POLL: Duration = Duration::from_millis(1);
/// Between two typed keys.
const KEY: Duration = Duration::from_millis(30);
const PAUSE: Duration = Duration::from_millis(1500);
/// The windows of the spec.
const TEN: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(90);
/// Keys typed with the whole index, one query after another.
const QUERIES: [&str; 6] = [
    "file42", "dir0123", "d4f7.txt", "package", "nomatch", "makefile",
];
const SCANS: usize = 10;
const CYCLES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Settle,
    Modal,
    Results,
    Indexed,
    /// Query and key being typed.
    Type(usize, usize),
    Typed,
    TabOpening,
    Idle,
    Folded,
    Minimized,
    Closing,
    /// Cycle number; the panel is open when `true`.
    Cycle(usize, bool),
    Done,
}

#[derive(Debug)]
pub(super) struct ProjectRun {
    data: ProjectBench,
    phase: Phase,
    pub(super) deadline: Option<Instant>,
    since: Instant,
    /// Frames drawn (or scans made) when the current measure began.
    mark: usize,
    cycle_rss: u64,
    pub(super) report: ProjectBenchReport,
}

impl ProjectRun {
    pub(super) fn new(data: ProjectBench) -> Self {
        Self {
            data,
            phase: Phase::WaitFirstFrame,
            deadline: None,
            since: Instant::now(),
            mark: 0,
            cycle_rss: 0,
            report: ProjectBenchReport::default(),
        }
    }
}

impl App {
    fn project_frames(&self) -> usize {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map_or(0, FrameStats::len)
    }

    fn project_frames_since(&self, mark: usize) -> FrameStats {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map(|s| s.since(mark))
            .unwrap_or_default()
    }

    /// The bench's terminal, moved to the generated project.
    fn bench_project_folder(&mut self, run: &ProjectBench) {
        if let Some(tab) = self.tabs.active_mut() {
            tab.cwd = Some(run.root.clone());
            tab.project_root = Some(run.root.clone());
        }
    }

    pub(super) fn bench_project_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.bench.as_ref().and_then(|b| b.project.as_ref()) else {
            return;
        };
        if run.deadline.is_some_and(|at| now < at) {
            return;
        }
        let (phase, mut mark, since) = (run.phase, run.mark, run.since);
        let data = run.data.clone();
        let mut report = run.report.clone();
        let mut cycle_rss = run.cycle_rss;
        if phase == Phase::Done {
            return;
        }
        if now.duration_since(since) > TIMEOUT && phase != Phase::WaitFirstFrame {
            log::error!("bench project: timed out in {phase:?}");
            self.finish_bench(event_loop);
            return;
        }
        let mut next = phase;
        // When the next phase's clock starts, if not at this tick.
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
                self.bench_project_folder(&data);
                let sample = bench::sample_process_metrics();
                report.idle_rss_bytes = sample.rss_bytes;
                report.idle_threads = sample.threads;
                mark = self.project_frames();
                next = Phase::Modal;
                // The sample above is not part of the opening.
                started = Instant::now();
                self.open_palette(PaletteMode::Files);
                self.palette_type("file4");
            }
            Phase::Modal => {
                if self.project_frames() > mark {
                    report.modal_on_screen_ms = bench::ms(now.duration_since(since));
                    next = Phase::Results;
                    // `first_results_ms` counts from the opening too.
                    mark = now.duration_since(since).as_micros() as usize;
                }
            }
            Phase::Results => {
                if matches!(&self.prompt, Prompt::Palette(p) if !p.filtered.is_empty()) {
                    let before = Duration::from_micros(mark as u64);
                    report.first_results_ms = bench::ms(before + now.duration_since(since));
                    next = Phase::Indexed;
                }
            }
            Phase::Indexed => {
                if let Prompt::Palette(p) = &self.prompt
                    && let Some(index) = p.index.as_ref().filter(|i| i.done)
                {
                    report.indexed_files = index.paths.len();
                    mark = self.project_frames();
                    next = Phase::Type(0, 0);
                    wait = PAUSE;
                }
            }
            Phase::Type(query, key) => {
                wait = KEY;
                match QUERIES.get(query) {
                    Some(text) => {
                        if let Some(c) = text.chars().nth(key) {
                            self.palette_type(&c.to_string());
                            next = Phase::Type(query, key + 1);
                        } else {
                            if let Prompt::Palette(p) = &mut self.prompt {
                                p.query.clear();
                                p.refilter();
                                self.schedule_redraw();
                            }
                            next = Phase::Type(query + 1, 0);
                        }
                    }
                    None => next = Phase::Typed,
                }
            }
            Phase::Typed => {
                let frames = self.project_frames_since(mark);
                report.typing_frame_p99_ms = bench::ms(frames.p99());
                report.typing_frame_max_ms = bench::ms(frames.max());
                // Closing drops the index and its walk.
                self.prompt = Prompt::None;
                self.schedule_redraw();
                mark = self.project_frames();
                next = Phase::TabOpening;
                wait = PAUSE;
                self.open_tools(ToolsTab::Project);
            }
            Phase::TabOpening => {
                report.tab_open_frame_max_ms = bench::ms(self.project_frames_since(mark).max());
                mark = self.project_frames();
                next = Phase::Idle;
                wait = TEN;
            }
            Phase::Idle => {
                report.open_idle_redraws = self.project_frames() - mark;
                let cpu = bench::sample_process_metrics().cpu_ms;
                for _ in 0..SCANS {
                    if let Ok(snapshot) = ports::scan() {
                        std::hint::black_box(ports::rows(&snapshot, &Default::default(), false));
                    }
                }
                let spent = bench::sample_process_metrics().cpu_ms - cpu;
                report.port_scan_cpu_ms = spent / SCANS as f64;
                self.sidebar.project.toggle(Section::Ports);
                mark = super::project_ports::scans_made();
                next = Phase::Folded;
                wait = TEN;
            }
            Phase::Folded => {
                report.folded_scans = super::project_ports::scans_made() - mark;
                self.sidebar.project.toggle(Section::Ports);
                if let Some(window) = &self.window {
                    window.set_minimized(true);
                }
                mark = super::project_ports::scans_made();
                next = Phase::Minimized;
                wait = TEN;
            }
            Phase::Minimized => {
                // One scan may have been on its way when it minimized.
                report.minimized_scans =
                    (super::project_ports::scans_made() - mark).saturating_sub(1);
                if let Some(window) = &self.window {
                    window.set_minimized(false);
                }
                self.close_panel(SidebarSection::Files);
                next = Phase::Closing;
                wait = TEN;
            }
            Phase::Closing => {
                let sample = bench::sample_process_metrics();
                report.closed_rss_delta_bytes =
                    sample.rss_bytes as i64 - report.idle_rss_bytes as i64;
                report.project_io_running_after_close = self.project_io.running();
                if self.project.is_some() {
                    log::error!("bench project: the tab's state was not freed");
                }
                self.open_tools(ToolsTab::Project);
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
                    self.open_tools(ToolsTab::Project);
                    next = Phase::Cycle(n + 1, true);
                    wait = PAUSE;
                } else {
                    report.cycles_rss_growth_bytes = rss as i64 - cycle_rss as i64;
                    let _ = std::fs::remove_dir_all(&data.data_dir);
                    if let Some(run) = self.bench.as_mut().and_then(|b| b.project.as_mut()) {
                        run.report = report;
                        run.phase = Phase::Done;
                    }
                    self.finish_bench(event_loop);
                    return;
                }
            }
        }
        if let Some(run) = self.bench.as_mut().and_then(|b| b.project.as_mut()) {
            if next != run.phase {
                run.since = started;
            }
            run.phase = next;
            run.mark = mark;
            run.cycle_rss = cycle_rss;
            run.report = report;
            run.deadline = Some(now + wait);
        }
    }
}
