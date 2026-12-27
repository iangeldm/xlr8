//! Drives `xlr8 --bench interact` (SPEC 43): each action goes through the
//! handlers of the mouse and the shortcuts, and is measured for one second.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::event_loop::ActiveEventLoop;

use super::{App, Prompt};
use crate::bench_interact::{
    Action, BIG_FILE, CpuMeter, CpuSample, DIFF_FILES, Group, InteractBench, InteractBenchReport,
    LOG_FILE, Measure,
};
use crate::bindings;
use crate::event::TabId;
use crate::files::diff::DiffMode;
use crate::renderer::{FrameWork, Renderer};
use crate::ui::layout::Rect;
use crate::ui::scm::ScmSection;
use crate::ui::sidebar::{SidebarSection, ToolsTab};
use crate::ui::state::WidgetId;
use crate::usage::Meter;

/// The shell starts and the cursor stops blinking.
const START: Duration = Duration::from_secs(6);
/// Between the steps that prepare the window.
const SETUP_PAUSE: Duration = Duration::from_millis(1500);
/// Before each measure: tooltips, fades and scrollbars end.
const SETTLE: Duration = Duration::from_millis(900);
/// Before the time at rest, the same as `--bench perf`.
const IDLE_SETTLE: Duration = Duration::from_secs(6);
/// Names of actions, with commas: only those are measured.
const ACTIONS_VAR: &str = "XLR8_BENCH_ACTIONS";
const SETUP_STEPS: u8 = 6;
/// Rows crossed by a hover, and the time on each one.
const HOVER_ROWS: usize = 10;
const HOVER_STEP: Duration = Duration::from_millis(50);
/// The next step of something continuous when no frame came.
const NO_FRAME: Duration = Duration::from_millis(16);
/// Steps of a drag or a scroll before it turns back.
const TURN: usize = 40;
/// A frame of something continuous sends at least this.
const MOVED_BYTES: u64 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Setup(u8),
    Prepare,
    Start,
    Measuring,
    Done,
}

/// What was read when the measure started.
#[derive(Debug, Clone, Default)]
struct Before {
    cpu: CpuSample,
    work: FrameWork,
    shaped: u64,
    at: Option<Instant>,
}

pub(super) struct InteractRun {
    data: InteractBench,
    phase: Phase,
    deadline: Option<Instant>,
    /// The next step of an action that takes several.
    step_at: Option<Instant>,
    steps: usize,
    plan: Vec<(Action, bool)>,
    /// Index in `plan`.
    at: usize,
    measures: Vec<Measure>,
    before: Before,
    frames: u32,
    wakeups: u32,
    /// Where a drag started.
    origin: [f32; 2],
    /// The terminals of the two sessions.
    terminals: Vec<TabId>,
    cpu: CpuMeter,
    usage: Meter,
    report: InteractBenchReport,
}

impl InteractRun {
    pub(super) fn new(data: InteractBench) -> Self {
        Self {
            data,
            phase: Phase::WaitFirstFrame,
            deadline: None,
            step_at: None,
            steps: 0,
            plan: Action::plan(&wanted_actions()),
            at: 0,
            measures: Vec::new(),
            before: Before::default(),
            frames: 0,
            wakeups: 0,
            origin: [0.0; 2],
            terminals: Vec::new(),
            cpu: CpuMeter::new(),
            usage: Meter::new(),
            report: InteractBenchReport::default(),
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        [self.deadline, self.step_at].into_iter().flatten().min()
    }

    pub(super) fn finished_report(&self) -> InteractBenchReport {
        self.report.clone()
    }

    fn action(&self) -> Option<(Action, bool)> {
        self.plan.get(self.at).copied()
    }
}

/// The actions of [`ACTIONS_VAR`], or all of them.
fn wanted_actions() -> Vec<Action> {
    let names = std::env::var(ACTIONS_VAR).unwrap_or_default();
    if names.is_empty() {
        return Action::ALL.to_vec();
    }
    let wanted = |a: &Action| names.split(',').any(|name| name == a.name());
    Action::ALL.into_iter().filter(wanted).collect()
}

/// Goes up to [`TURN`] and back, over and over.
fn there_and_back(step: usize) -> usize {
    let step = step % (2 * TURN);
    step.min(2 * TURN - step)
}

impl App {
    fn interact(&mut self) -> Option<&mut InteractRun> {
        self.bench.as_mut().and_then(|r| r.interact.as_mut())
    }

    /// The real pointer would get in the way of the bench's.
    pub(super) fn bench_ignores_pointer(&self) -> bool {
        self.bench
            .as_ref()
            .is_some_and(|r| r.interact.is_some() || r.scm.is_some())
    }

    /// The generated logs of the AI agents, and where their totals go.
    pub(super) fn bench_ai_logs(&self) -> Option<(PathBuf, PathBuf)> {
        let data = &self.bench.as_ref()?.interact.as_ref()?.data;
        Some((data.home.clone(), data.data_dir.join("ai_usage.json")))
    }

    /// After each `present`.
    pub(super) fn bench_interact_frame(&mut self) {
        let Some(run) = self.interact() else {
            return;
        };
        match run.phase {
            Phase::WaitFirstFrame => {
                run.phase = Phase::Setup(0);
                run.deadline = Some(Instant::now() + START);
            }
            Phase::Measuring => {
                run.frames += 1;
                // The next event comes as soon as this one shows.
                let continuous = run
                    .action()
                    .is_some_and(|(a, _)| a.group() == Group::Continuous);
                if continuous && run.step_at.is_some() {
                    self.interact_step();
                }
            }
            _ => {}
        }
    }

    /// From `about_to_wait`.
    pub(super) fn bench_interact_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.interact() else {
            return;
        };
        if run.phase == Phase::Measuring {
            run.wakeups += 1;
        }
        if run.deadline.is_none_or(|at| now < at) {
            if run.step_at.is_some_and(|at| now >= at) {
                self.interact_step();
            }
            return;
        }
        match run.phase {
            Phase::Setup(step) => {
                run.phase = if step + 1 < SETUP_STEPS {
                    Phase::Setup(step + 1)
                } else {
                    Phase::Prepare
                };
                run.deadline = Some(now + SETUP_PAUSE);
                self.interact_setup(step);
            }
            Phase::Prepare => {
                let Some((action, _)) = run.action() else {
                    run.phase = Phase::Done;
                    run.deadline = None;
                    self.finish_bench(event_loop);
                    return;
                };
                run.phase = Phase::Start;
                let settle = if action == Action::Idle {
                    IDLE_SETTLE
                } else {
                    SETTLE
                };
                run.deadline = Some(now + settle);
                self.interact_prepare(action);
            }
            Phase::Start => self.interact_start(event_loop),
            Phase::Measuring => self.interact_end(event_loop),
            Phase::WaitFirstFrame | Phase::Done => {}
        }
    }

    /// Two sessions, the project's files and changes, and a file and a diff
    /// next to a terminal with output.
    fn interact_setup(&mut self, step: u8) {
        let Some(run) = self.interact() else {
            return;
        };
        let root = run.data.root.clone();
        let home = run.data.home.clone();
        match step {
            0 => {
                self.home_dir = Some(home);
                if let Some(window) = &self.window {
                    window.set_maximized(true);
                }
                let profile = self.default_profile();
                let group = self.new_group();
                self.spawn_in_group(profile, group);
            }
            1 => {
                let terminals: Vec<TabId> = self.tabs.tabs().iter().map(|t| t.id).collect();
                for &id in &terminals {
                    self.send_command(id, &format!("cd \"{}\"", root.display()));
                }
                if let Some(run) = self.interact() {
                    run.terminals = terminals;
                }
                self.interact_terminal(0);
            }
            2 => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.cwd = Some(root.clone());
                    tab.project_root = Some(root);
                }
                if let Some(id) = self.tabs.active_id() {
                    let show = format!("git --no-pager show HEAD:{LOG_FILE}");
                    self.send_command(id, &show);
                }
                self.open_tools(ToolsTab::Files);
            }
            // The other benches never ask by themselves.
            3 => {
                self.git_worker.request_changes(root);
            }
            4 => self.open_file(root.join("a_note_00.txt")),
            _ => self.open_diff(root, DIFF_FILES[0].to_owned(), None, DiffMode::All, None),
        }
    }

    /// Shows the terminal of session `index`.
    fn interact_terminal(&mut self, index: usize) {
        let id = self
            .interact()
            .and_then(|r| r.terminals.get(index).copied());
        if let Some(id) = id
            && self.tabs.activate_id(id)
        {
            self.on_active_tab_changed();
        }
    }

    /// Leaves the window as it was before `action`.
    fn interact_prepare(&mut self, action: Action) {
        let Some(run) = self.interact() else {
            return;
        };
        let root = run.data.root.clone();
        let repeat = run.measures.len();
        match action {
            Action::HoverRows | Action::ContextMenu => self.open_tools(ToolsTab::Files),
            Action::OpenFile => self.open_file(root.join("a_note_00.txt")),
            Action::ScrollViewer => {
                self.open_file(root.join(BIG_FILE));
                self.viewer_scroll_to(0.0, false);
            }
            Action::OpenDiff => {
                self.open_diff(root, DIFF_FILES[0].to_owned(), None, DiffMode::All, None);
            }
            Action::FoldSection | Action::Spinner => self.open_tools(ToolsTab::Changes),
            Action::ScrollTerminal => self.interact_terminal(0),
            // Each one leaves the other session shown.
            Action::SwitchTab if repeat == 0 => self.interact_terminal(0),
            Action::HideSidebar | Action::ShowSidebar => {
                let shown = self.panel_visible(SidebarSection::Sessions);
                if shown != (action == Action::HideSidebar) {
                    self.toggle_panel(SidebarSection::Sessions);
                }
            }
            Action::Palette | Action::Settings if repeat == 0 => self.interact_terminal(0),
            _ => {}
        }
        // Over nothing.
        self.pointer_moved(PhysicalPosition::new(1.0, 1.0));
        self.schedule_redraw();
    }

    fn interact_start(&mut self, event_loop: &ActiveEventLoop) {
        let _ = self.renderer.as_mut().and_then(Renderer::take_gpu_ms);
        let work = self
            .renderer
            .as_ref()
            .map(Renderer::work)
            .unwrap_or_default();
        let shaped = self.text_cache.shaped_glyphs();
        let Some(run) = self.interact() else {
            return;
        };
        let Some((action, _)) = run.action() else {
            return;
        };
        run.usage.sample();
        let now = Instant::now();
        run.before = Before {
            cpu: run.cpu.sample(true),
            work,
            shaped,
            at: Some(now),
        };
        run.frames = 0;
        run.wakeups = 0;
        run.steps = 0;
        run.phase = Phase::Measuring;
        run.deadline = Some(now + action.window());
        run.step_at = None;
        self.interact_act(action, event_loop);
    }

    fn interact_act(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        let repeat = self.interact().map_or(0, |r| r.measures.len());
        match action {
            Action::HoverRows | Action::ScrollViewer | Action::ScrollTerminal => {
                self.interact_step();
            }
            Action::SelectFile => {
                let row = self.interact_rows().get(repeat % 2 + 1).copied();
                self.interact_click(row, event_loop);
            }
            Action::SwitchTab => {
                let other = self
                    .interact()
                    .and_then(|r| r.terminals.get((repeat + 1) % 2).copied())
                    .and_then(|id| self.interact_center(|hit| hit == WidgetId::SidebarTab(id)));
                self.interact_click(other, event_loop);
            }
            Action::FoldSection => {
                let header = WidgetId::ScmSectionHeader(ScmSection::Changes);
                let at = self.interact_center(|id| id == header);
                self.interact_click(at, event_loop);
            }
            Action::Palette => self.interact_shortcut(bindings::Action::OpenPalette, event_loop),
            Action::Settings => self.interact_shortcut(bindings::Action::OpenSettings, event_loop),
            Action::Stats => self.interact_shortcut(bindings::Action::OpenStats, event_loop),
            Action::Extensions => {
                self.interact_shortcut(bindings::Action::OpenExtensions, event_loop);
            }
            Action::HideSidebar | Action::ShowSidebar => {
                self.interact_shortcut(bindings::Action::ToggleSidebar, event_loop);
            }
            Action::ContextMenu => {
                if let Some(at) = self.interact_rows().first().copied() {
                    self.pointer_moved(at);
                    self.mouse_input(ElementState::Pressed, MouseButton::Right, event_loop);
                    self.mouse_input(ElementState::Released, MouseButton::Right, event_loop);
                }
                self.interact_check(matches!(self.prompt, Prompt::ContextMenu(_)));
            }
            Action::OpenFile | Action::OpenDiff => {
                let Some(root) = self.interact().map(|r| r.data.root.clone()) else {
                    return;
                };
                if action == Action::OpenFile {
                    self.open_file(root.join(BIG_FILE));
                } else {
                    self.open_diff(root, DIFF_FILES[1].to_owned(), None, DiffMode::All, None);
                }
            }
            Action::DragDivider => {
                let at = self.interact_gutter().map(center);
                self.interact_check(at.is_some());
                if let Some(at) = at {
                    if let Some(run) = self.interact() {
                        run.origin = [at.x as f32, at.y as f32];
                    }
                    self.pointer_moved(at);
                    self.mouse_input(ElementState::Pressed, MouseButton::Left, event_loop);
                    self.interact_step();
                }
            }
            Action::Spinner => self.bench_scm_busy(true),
            Action::Idle => {}
        }
    }

    /// One event of an action made of several.
    fn interact_step(&mut self) {
        let now = Instant::now();
        let Some(run) = self.interact() else {
            return;
        };
        let Some((action, _)) = run.action() else {
            return;
        };
        let step = run.steps;
        let origin = run.origin;
        run.steps += 1;
        run.step_at = Some(now + NO_FRAME);
        let up = (step / TURN).is_multiple_of(2);
        match action {
            Action::HoverRows => {
                run.step_at = (step + 1 < HOVER_ROWS).then_some(now + HOVER_STEP);
                let at = self.interact_rows().get(step).copied();
                self.interact_check(at.is_some());
                if let Some(at) = at {
                    self.pointer_moved(at);
                }
            }
            Action::ScrollViewer => {
                let area = self.active_tab().map(|t| t.view.layout().area);
                self.interact_wheel(area, if up { -1.0 } else { 1.0 });
            }
            Action::ScrollTerminal => {
                let id = self.tabs.active_id();
                let pane = self.mosaic.panes.iter().find(|p| Some(p.id) == id);
                let area = pane.map(|p| p.content);
                self.interact_wheel(area, if up { 1.0 } else { -1.0 });
            }
            Action::DragDivider => {
                let by = 3.0 * there_and_back(step + 1) as f64;
                let vertical = self.interact_gutter().is_none_or(|g| g.h > g.w);
                let (dx, dy) = if vertical { (by, 0.0) } else { (0.0, by) };
                self.pointer_moved(PhysicalPosition::new(
                    f64::from(origin[0]) + dx,
                    f64::from(origin[1]) + dy,
                ));
            }
            _ => run.step_at = None,
        }
    }

    /// The first divider; it stands between two windows side by side when it
    /// is taller than wide.
    fn interact_gutter(&self) -> Option<Rect> {
        let mut hits = self.ui_state.hits().iter();
        let hit = hits.find(|hit| matches!(hit.id, WidgetId::MosaicGutter(_)))?;
        Some(hit.rect)
    }

    /// The wheel over the middle of `area`, that of the focused window: the
    /// others do not scroll.
    fn interact_wheel(&mut self, area: Option<Rect>, lines: f32) {
        let at = area.map(center);
        self.interact_check(at.is_some());
        if let Some(at) = at {
            self.pointer.position = at;
            self.handle_wheel(MouseScrollDelta::LineDelta(0.0, lines));
        }
    }

    fn interact_shortcut(&mut self, action: bindings::Action, event_loop: &ActiveEventLoop) {
        let taken = self.perform(action, event_loop);
        self.interact_check(taken);
    }

    fn interact_click(&mut self, at: Option<PhysicalPosition<f64>>, event_loop: &ActiveEventLoop) {
        self.interact_check(at.is_some());
        let Some(at) = at else {
            return;
        };
        self.pointer_moved(at);
        self.mouse_input(ElementState::Pressed, MouseButton::Left, event_loop);
        self.mouse_input(ElementState::Released, MouseButton::Left, event_loop);
    }

    /// Says in the log that an action found nothing to act on.
    fn interact_check(&mut self, found: bool) {
        if !found && let Some((action, _)) = self.interact().and_then(|r| r.action()) {
            log::error!("bench interact: {} did nothing", action.name());
        }
    }

    /// The middle of the topmost widget that `wanted` accepts.
    fn interact_center(&self, wanted: impl Fn(WidgetId) -> bool) -> Option<PhysicalPosition<f64>> {
        let hit = self.ui_state.hits().iter().rev().find(|h| wanted(h.id))?;
        Some(center(hit.rect))
    }

    /// The rows of the small files.
    fn interact_rows(&self) -> Vec<PhysicalPosition<f64>> {
        let tree = self.sidebar.files.tree.as_ref();
        let small = |id: WidgetId| match (id, tree) {
            (WidgetId::FileRow(node), Some(tree)) => tree.relative_path(node).starts_with("a_note"),
            _ => false,
        };
        let hits = self.ui_state.hits().iter();
        hits.filter(|hit| small(hit.id))
            .map(|hit| center(hit.rect))
            .collect()
    }

    fn interact_end(&mut self, event_loop: &ActiveEventLoop) {
        let Some(run) = self.interact() else {
            return;
        };
        let Some((action, first)) = run.action() else {
            return;
        };
        let elapsed = run.before.at.map_or(action.window(), |at| at.elapsed());
        let cpu = run.cpu.sample(true);
        let gpu_pct = run.usage.sample().gpu_pct.map(f64::from);
        run.step_at = None;
        let (run_before, run_frames) = (run.before.work, run.frames);
        let gpu_ms = self.renderer.as_mut().and_then(Renderer::take_gpu_ms);
        let work = self
            .renderer
            .as_ref()
            .map(Renderer::work)
            .unwrap_or_default();
        let shaped = self.text_cache.shaped_glyphs();
        if matches!(
            action,
            Action::ScrollViewer | Action::ScrollTerminal | Action::DragDivider
        ) {
            // Frames that send nothing to the GPU moved nothing.
            let sent = work
                .uploaded_bytes
                .saturating_sub(run_before.uploaded_bytes);
            self.interact_check(sent > u64::from(run_frames) * MOVED_BYTES);
        }
        let size = self.renderer.as_ref().map(Renderer::surface_size);
        let hz = 1.0 / self.frame_interval.as_secs_f64();
        let Some(run) = self.interact() else {
            return;
        };
        let (cpu_ms, mut threads) = cpu.since(&run.before.cpu);
        threads.truncate(8);
        let core_pct = cpu_ms / (elapsed.as_secs_f64() * 1000.0) * 100.0;
        let frames = f64::from(run.frames);
        run.report.gpu_timestamps |= gpu_ms.is_some();
        run.report.refresh_hz = hz;
        run.report.window_px = size.unwrap_or_default();
        run.measures.push(Measure {
            frames,
            cpu_ms,
            gpu_ms,
            cpu_pct: core_pct / crate::usage::logical_cpus(),
            gpu_pct,
            core_pct,
            cpu_ms_per_frame: cpu_ms / frames.max(1.0),
            gpu_ms_per_frame: gpu_ms.map(|ms| ms / frames.max(1.0)),
            rebuilt_glyphs: work.glyphs.saturating_sub(run.before.work.glyphs) as f64,
            shaped_glyphs: shaped.saturating_sub(run.before.shaped) as f64,
            uploaded_bytes: work
                .uploaded_bytes
                .saturating_sub(run.before.work.uploaded_bytes) as f64,
            wakeups: f64::from(run.wakeups),
            threads,
        });
        log::info!(
            "bench interact: {}{} frames={frames} cpu={cpu_ms:.1} ms gpu={gpu_ms:.1?} ms",
            action.name(),
            if first { " (first)" } else { "" },
        );
        run.at += 1;
        if run.action() != Some((action, first)) {
            let measures = std::mem::take(&mut run.measures);
            run.report.add(action, first, &measures);
        }
        run.phase = Phase::Prepare;
        run.deadline = Some(Instant::now());
        self.interact_undo(action, event_loop);
    }

    fn interact_undo(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        match action {
            Action::Palette | Action::Stats | Action::Extensions | Action::ContextMenu => {
                self.prompt = Prompt::None;
            }
            Action::Settings => {
                self.close_settings();
            }
            Action::DragDivider => {
                self.mouse_input(ElementState::Released, MouseButton::Left, event_loop);
            }
            Action::Spinner => self.bench_scm_busy(false),
            _ => {}
        }
        self.schedule_redraw();
    }
}

fn center(rect: Rect) -> PhysicalPosition<f64> {
    PhysicalPosition::new(
        f64::from(rect.x + rect.w / 2.0),
        f64::from(rect.y + rect.h / 2.0),
    )
}
