//! Drives `xlr8 --bench api` (SPEC 28): idle sample, a 200 endpoint project,
//! 50 small requests, a 5 MB JSON answer shown and scrolled, then everything
//! closed and measured again.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::App;
use crate::bench::{self, FrameStats};
use crate::bench_api::{ApiBench, ApiBenchReport, ENDPOINTS, SMALL_REQUESTS};
use crate::ui::api::window::Run;
use crate::ui::sidebar::SidebarSection;
use crate::ui::viewer::TabView;

/// Wait after the first frame so the shell settles.
const SETTLE: Duration = Duration::from_secs(6);
/// Wait after something appears before measuring it.
const PAUSE: Duration = Duration::from_millis(1500);
/// Between two checks or two scroll steps.
const STEP: Duration = Duration::from_millis(16);
const SCROLL_STEPS: usize = 200;
const SCROLL_LINES: f32 = 700.0;
const IDLE_WINDOW: Duration = Duration::from_secs(5);
/// Wait after closing everything (the spec's 10 s).
const CLOSED_WAIT: Duration = Duration::from_secs(10);
/// Gives up on a step.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Settle,
    Tree,
    TreeShown,
    Small(usize),
    Big,
    BigShown,
    Scroll(usize),
    IdleSettle,
    Idle,
    Closing,
    /// The report is written; the loop is ending.
    Done,
}

#[derive(Debug)]
pub(super) struct ApiRun {
    data: ApiBench,
    phase: Phase,
    pub(super) deadline: Option<Instant>,
    since: Instant,
    /// Frames drawn when the current measure began.
    mark: usize,
    pub(super) report: ApiBenchReport,
}

impl ApiRun {
    pub(super) fn new(data: ApiBench) -> Self {
        Self {
            data,
            phase: Phase::WaitFirstFrame,
            deadline: None,
            since: Instant::now(),
            mark: 0,
            report: ApiBenchReport::default(),
        }
    }
}

impl App {
    fn bench_frames(&self) -> usize {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map_or(0, FrameStats::len)
    }

    fn bench_frames_since(&self, mark: usize) -> FrameStats {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map(|s| s.since(mark))
            .unwrap_or_default()
    }

    fn bench_api_window(&self) -> Option<(crate::event::TabId, &Run)> {
        let id = self.api_active()?;
        match &self.tabs.get(id)?.view {
            TabView::Api(w) => Some((id, &w.run)),
            _ => None,
        }
    }

    pub(super) fn bench_api_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.bench.as_mut().and_then(|b| b.api.as_mut()) else {
            return;
        };
        if run.deadline.is_some_and(|at| now < at) {
            return;
        }
        if run.phase == Phase::WaitFirstFrame {
            if self.first_frame.is_some() {
                run.phase = Phase::Settle;
                run.deadline = Some(now + SETTLE);
            } else {
                run.deadline = Some(now + STEP);
            }
            return;
        }
        let (phase, mark, since) = (run.phase, run.mark, run.since);
        let data = run.data.clone();
        let timed_out = now.duration_since(since) > TIMEOUT && phase != Phase::Settle;
        if timed_out {
            log::error!("bench api: timed out in {phase:?}");
            self.finish_bench(event_loop);
            return;
        }
        let mut next = phase;
        let mut wait = STEP;
        let mut report = run.report.clone();
        let mut new_mark = mark;
        match phase {
            Phase::WaitFirstFrame | Phase::Done => return,
            Phase::Settle => {
                let sample = bench::sample_process_metrics();
                report.idle_rss_bytes = sample.rss_bytes;
                report.idle_threads = sample.threads;
                new_mark = self.bench_frames();
                self.api_open_panel();
                next = Phase::Tree;
            }
            Phase::Tree => {
                if self.sidebar.api.rows.len() >= ENDPOINTS {
                    report.tree_endpoints = self
                        .api
                        .as_ref()
                        .and_then(|s| s.current_project())
                        .map_or(0, |p| p.project.endpoint_ids().len());
                    next = Phase::TreeShown;
                    wait = PAUSE;
                }
            }
            Phase::TreeShown => {
                report.tree_frame_max_ms = bench::ms(self.bench_frames_since(mark).max());
                self.api_open_endpoint(&data.small);
                next = Phase::Small(0);
                wait = PAUSE;
            }
            Phase::Small(sent) => match self.bench_api_window() {
                Some((_, run)) if run.in_flight().is_some() => {}
                Some((tab, _)) if sent < SMALL_REQUESTS => {
                    self.api_send(tab);
                    next = Phase::Small(sent + 1);
                }
                _ => {
                    report.small_requests = sent;
                    self.api_open_endpoint(&data.big);
                    next = Phase::Big;
                    wait = PAUSE;
                }
            },
            Phase::Big => {
                new_mark = self.bench_frames();
                if let Some((tab, _)) = self.bench_api_window() {
                    self.api_send(tab);
                    next = Phase::BigShown;
                }
            }
            Phase::BigShown => {
                if let Some((_, Run::Done(info))) = self.bench_api_window() {
                    report.big_response_bytes = info.size;
                    next = Phase::Scroll(0);
                    wait = PAUSE;
                }
            }
            Phase::Scroll(step) => {
                if let Some(id) = self.api_active()
                    && let Some(tab) = self.tabs.get_mut(id)
                    && let TabView::Api(w) = &mut tab.view
                {
                    let max = w.response.max_scroll_line();
                    w.response.scroll_line = (step as f32 * SCROLL_LINES).min(max);
                }
                self.request_highlights(now);
                self.schedule_redraw();
                if step < SCROLL_STEPS {
                    next = Phase::Scroll(step + 1);
                } else {
                    let frames = self.bench_frames_since(mark);
                    report.api_json_frame_p99_ms = bench::ms(frames.p99());
                    report.api_json_frame_max_ms = bench::ms(frames.max());
                    next = Phase::IdleSettle;
                    wait = SETTLE;
                }
            }
            Phase::IdleSettle => {
                new_mark = self.bench_frames();
                next = Phase::Idle;
                wait = IDLE_WINDOW;
            }
            Phase::Idle => {
                report.open_idle_redraws = self.bench_frames() - mark;
                let windows: Vec<_> = self
                    .tabs
                    .tabs()
                    .iter()
                    .filter(|t| matches!(t.view, TabView::Api(_)))
                    .map(|t| t.id)
                    .collect();
                self.pending_force_closes.extend(windows);
                self.close_panel(SidebarSection::Files);
                next = Phase::Closing;
                wait = CLOSED_WAIT;
            }
            Phase::Closing => {
                let sample = bench::sample_process_metrics();
                report.closed_rss_bytes = sample.rss_bytes;
                report.closed_rss_delta_bytes =
                    sample.rss_bytes as i64 - report.idle_rss_bytes as i64;
                report.closed_threads = sample.threads;
                report.closed_api_threads =
                    crate::extensions::threads::live(crate::extensions::ExtensionId::Api);
                if self.api.is_some() {
                    log::error!("bench api: the client was not freed");
                }
                let _ = std::fs::remove_dir_all(&data.data_dir);
                if let Some(run) = self.bench.as_mut().and_then(|b| b.api.as_mut()) {
                    run.report = report;
                    run.phase = Phase::Done;
                }
                self.finish_bench(event_loop);
                return;
            }
        }
        if let Some(run) = self.bench.as_mut().and_then(|b| b.api.as_mut()) {
            if next != run.phase {
                run.since = now;
            }
            run.phase = next;
            run.mark = new_mark;
            run.report = report;
            run.deadline = Some(now + wait);
        }
    }
}
