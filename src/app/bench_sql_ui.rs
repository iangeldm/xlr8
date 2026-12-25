//! Drives `xlr8 --bench sql` (SPEC 37): the panel, the tree, a query of a
//! million rows, scrolling its results, an export, and closing everything.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::App;
use crate::bench::{self, FrameStats};
use crate::bench_sql::{BIG_ROWS, SqlBench, SqlBenchReport};
use crate::event::TabId;
use crate::sql::engine::SchemaPath;
use crate::ui::sidebar::{SidebarSection, ToolsTab};
use crate::ui::sql::panel::{Group, Node};
use crate::ui::sql::window::{RunStatus, Target};
use crate::ui::viewer::TabView;

/// Wait after the first frame so the shell settles.
const SETTLE: Duration = Duration::from_secs(6);
const POLL: Duration = Duration::from_millis(1);
const PAUSE: Duration = Duration::from_millis(500);
const TEN: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(90);
/// Frames of the scroll from top to bottom.
const SCROLL_STEPS: usize = 300;
const STEP: Duration = Duration::from_millis(8);
const CYCLES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Settle,
    Panel,
    Tree,
    Rows,
    Scroll(usize),
    Quiet,
    Export,
    Postgres,
    Closing,
    /// Cycle number; waiting for its rows when `true`.
    Cycle(usize, bool),
    Done,
}

#[derive(Debug)]
pub(super) struct SqlRun {
    pub(super) data: SqlBench,
    phase: Phase,
    pub(super) deadline: Option<Instant>,
    since: Instant,
    /// Frames drawn when the current measure began.
    mark: usize,
    cycle_rss: u64,
    export_rss: u64,
    export_peak: u64,
    pub(super) report: SqlBenchReport,
}

impl SqlRun {
    pub(super) fn new(data: SqlBench) -> Self {
        Self {
            data,
            phase: Phase::WaitFirstFrame,
            deadline: None,
            since: Instant::now(),
            mark: 0,
            cycle_rss: 0,
            export_rss: 0,
            export_peak: 0,
            report: SqlBenchReport::default(),
        }
    }
}

const QUERY: &str = "SELECT * FROM big";

impl App {
    fn sql_frames(&self) -> usize {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map_or(0, FrameStats::len)
    }

    fn sql_frames_since(&self, mark: usize) -> FrameStats {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map(|s| s.since(mark))
            .unwrap_or_default()
    }

    /// The bench's query window: its tab, whether its rows are in and the
    /// bytes they take.
    fn sql_bench_window(&self) -> Option<(TabId, bool, u64)> {
        self.tabs.tabs().iter().find_map(|t| match &t.view {
            TabView::Sql(w) => Some((
                t.id,
                matches!(w.status, RunStatus::Done(_)),
                w.result.as_ref().map_or(0, |r| r.memory_bytes() as u64),
            )),
            _ => None,
        })
    }

    fn sql_bench_open(&mut self, connection: &str, sql: &str) {
        self.sql_open_window(Target::Saved(connection.to_owned()), sql.to_owned());
        if let Some(tab) = self.sql_active() {
            self.sql_run(tab, true);
        }
    }

    pub(super) fn bench_sql_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.bench.as_ref().and_then(|b| b.sql.as_ref()) else {
            return;
        };
        if run.deadline.is_some_and(|at| now < at) {
            return;
        }
        let (phase, mut mark, since) = (run.phase, run.mark, run.since);
        let data = run.data.clone();
        let mut report = run.report.clone();
        let (mut cycle_rss, mut export_rss, mut export_peak) =
            (run.cycle_rss, run.export_rss, run.export_peak);
        if phase == Phase::Done {
            return;
        }
        if now.duration_since(since) > TIMEOUT && phase != Phase::WaitFirstFrame {
            log::error!(
                "bench sql: timed out in {phase:?}, frames {} mark {mark}",
                self.sql_frames()
            );
            self.finish_bench(event_loop);
            return;
        }
        let elapsed = bench::ms(now.duration_since(since));
        let sqlite = format!("{:016x}", 0);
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
                let sample = bench::sample_process_metrics();
                report.idle_rss_bytes = sample.rss_bytes;
                report.idle_threads = sample.threads;
                mark = self.sql_frames();
                next = Phase::Panel;
                started = Instant::now();
                self.sql_open_panel();
            }
            Phase::Panel => {
                if !self.sidebar.sql.rows.is_empty() && self.sql_frames() > mark {
                    report.sql_panel_open_ms = elapsed;
                    next = Phase::Tree;
                    wait = PAUSE;
                }
            }
            Phase::Tree => {
                let tree = self.sidebar.sql.trees.get(&sqlite);
                match tree.and_then(|t| t.nodes.get(&SchemaPath::Root)) {
                    None => {
                        started = Instant::now();
                        self.sql_bench_expand(&sqlite);
                    }
                    Some(Node::Loaded(_)) if self.sql_frames() > mark => {
                        report.sql_tree_expand_ms = elapsed;
                        next = Phase::Rows;
                        wait = PAUSE;
                    }
                    // Still loading: the clock keeps its start.
                    Some(_) => started = since,
                }
                if matches!(next, Phase::Tree) && started == now {
                    mark = self.sql_frames();
                }
                if matches!(next, Phase::Rows) {
                    mark = usize::MAX;
                }
            }
            Phase::Rows => {
                if mark == usize::MAX {
                    mark = self.sql_frames();
                    started = Instant::now();
                    self.sql_bench_open(&sqlite, QUERY);
                } else if let Some((_, true, bytes)) = self.sql_bench_window()
                    && self.sql_frames() > mark
                {
                    report.sql_first_rows_ms = elapsed;
                    report.sql_load_10k_ms = elapsed;
                    report.sql_result_bytes = bytes;
                    mark = self.sql_frames();
                    next = Phase::Scroll(0);
                    wait = PAUSE;
                } else {
                    started = since;
                }
            }
            Phase::Scroll(step) => {
                wait = STEP;
                if step == 0 {
                    mark = self.sql_frames();
                }
                let rows = self.settings.config.sql.max_rows as f32;
                if let Some((tab, ..)) = self.sql_bench_window()
                    && let Some(t) = self.tabs.get_mut(tab)
                    && let TabView::Sql(w) = &mut t.view
                {
                    w.grid_focus = true;
                    let row_h = w.grid.area.h.max(1.0) / 20.0;
                    w.grid.scroll_by(0.0, rows * row_h / SCROLL_STEPS as f32);
                }
                self.schedule_redraw();
                next = if step + 1 < SCROLL_STEPS {
                    Phase::Scroll(step + 1)
                } else {
                    report.sql_frame_p99_ms = bench::ms(self.sql_frames_since(mark).p99());
                    wait = PAUSE * 4;
                    Phase::Quiet
                };
            }
            Phase::Quiet => {
                if mark != usize::MAX {
                    // First tick: let the scroll's last frame pass.
                    mark = usize::MAX;
                    wait = PAUSE;
                } else if report.sql_idle_redraws == 0 && export_rss == 0 {
                    export_rss = 1;
                    report.sql_idle_redraws = self.sql_frames();
                    wait = TEN;
                } else {
                    report.sql_idle_redraws = self.sql_frames() - report.sql_idle_redraws;
                    export_rss = bench::sample_process_metrics().rss_bytes;
                    export_peak = export_rss;
                    let out = data.data_dir.join("export.csv");
                    let key = self.sql_bench_window().and_then(|(tab, ..)| {
                        match &self.tabs.get(tab)?.view {
                            TabView::Sql(w) => Some(w.key),
                            _ => None,
                        }
                    });
                    if let Some(key) = key {
                        started = Instant::now();
                        self.sql_start_export(key, out);
                    }
                    next = Phase::Export;
                }
            }
            Phase::Export => {
                export_peak = export_peak.max(bench::sample_process_metrics().rss_bytes);
                wait = Duration::from_millis(20);
                let done =
                    self.sql_bench_window()
                        .and_then(|(tab, ..)| match &self.tabs.get(tab)?.view {
                            TabView::Sql(w) => w.export.done.as_ref().map(|d| d.0),
                            _ => None,
                        });
                if let Some(rows) = done {
                    if rows != BIG_ROWS {
                        log::error!("bench sql: exported {rows} rows");
                    }
                    report.sql_export_csv_rows_per_s = rows as f64 / (elapsed / 1000.0);
                    report.sql_export_peak_rss_delta = export_peak as i64 - export_rss as i64;
                    next = Phase::Postgres;
                } else {
                    started = since;
                }
            }
            Phase::Postgres => {
                report.postgres = self.sql_bench_postgres();
                if let Some((tab, ..)) = self.sql_bench_window() {
                    self.pending_force_closes.push(tab);
                }
                self.close_panel(SidebarSection::Files);
                self.schedule_redraw();
                next = Phase::Closing;
                wait = TEN;
            }
            Phase::Closing => {
                let sample = bench::sample_process_metrics();
                report.sql_rss_after_close_bytes =
                    sample.rss_bytes as i64 - report.idle_rss_bytes as i64;
                report.sql_threads_after_close =
                    crate::extensions::threads::live(crate::extensions::ExtensionId::Sql);
                self.open_tools(ToolsTab::Sql);
                next = Phase::Cycle(1, false);
                wait = PAUSE;
            }
            Phase::Cycle(n, false) => {
                if self.sql.state.as_ref().is_some_and(|s| s.loaded) {
                    self.sql_bench_open(&sqlite, QUERY);
                    next = Phase::Cycle(n, true);
                    wait = PAUSE;
                }
            }
            Phase::Cycle(n, true) => {
                if let Some((tab, true, _)) = self.sql_bench_window() {
                    self.pending_force_closes.push(tab);
                    self.schedule_redraw();
                    let rss = bench::sample_process_metrics().rss_bytes;
                    if n == 2 {
                        cycle_rss = rss;
                    }
                    wait = PAUSE;
                    if n < CYCLES {
                        next = Phase::Cycle(n + 1, false);
                    } else {
                        report.sql_cycles_rss_growth_bytes = rss as i64 - cycle_rss as i64;
                        let _ = std::fs::remove_dir_all(&data.data_dir);
                        if let Some(run) = self.bench.as_mut().and_then(|b| b.sql.as_mut()) {
                            run.report = report;
                            run.phase = Phase::Done;
                        }
                        self.finish_bench(event_loop);
                        return;
                    }
                } else {
                    started = since;
                }
            }
        }
        if let Some(run) = self.bench.as_mut().and_then(|b| b.sql.as_mut()) {
            run.since = if next != run.phase || started != now {
                started
            } else {
                run.since
            };
            run.phase = next;
            run.mark = mark;
            run.cycle_rss = cycle_rss;
            run.export_rss = export_rss;
            run.export_peak = export_peak;
            run.report = report;
            run.deadline = Some(now + wait);
        }
    }

    /// Opens the database's node and its «Tables» group.
    fn sql_bench_expand(&mut self, id: &str) {
        self.sidebar
            .sql
            .trees
            .entry(id.to_owned())
            .or_default()
            .groups
            .insert((None, Group::Tables));
        self.sql_load_level(id, SchemaPath::Root);
    }

    /// The PostgreSQL part, timed off the UI: only with `XLR8_BENCH_PG`.
    fn sql_bench_postgres(&self) -> String {
        let Ok(url) = std::env::var("XLR8_BENCH_PG") else {
            return "skipped".to_owned();
        };
        crate::bench_sql::postgres(&url).unwrap_or_else(|err| format!("failed: {err}"))
    }
}
