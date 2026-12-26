//! `xlr8 --bench perf` (SPEC 20): measures startup, PTY resizes, idle
//! RAM/private memory/threads/CPU/redraws over a 30 s window, executable size,
//! Tab completion latency (uncached and cached) on a 500-entry directory and
//! the right-click to menu latency in Files, Changes and the editor (SPEC 22).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton};
use winit::event_loop::ActiveEventLoop;

use super::{App, Prompt};
use crate::bench::{self, PerfMetrics};
use crate::editor::CompletionProvider;
use crate::media::{DecodedImage, ImageId};
use crate::ui::sidebar::SidebarSection;
use crate::ui::state::WidgetId;

/// Wait after the first frame so the shell finishes starting up and the 5 s
/// cursor-blink idle timer expires before the quiet idle window begins.
const SETTLE: Duration = Duration::from_secs(6);
/// Length of the quiet idle measurement window: in a short one, a tick of
/// the process clock (15.6 ms on Windows) is already 0.3 points (SPEC 43).
const IDLE_WINDOW: Duration = Duration::from_secs(30);
/// Additional tabs opened after the 1-tab idle sample (1 + 9 = 10 tabs total).
const EXTRA_TABS: usize = 9;
/// Safety timeout waiting for the 9 additional tabs to finish spawning.
const TEN_TABS_SPAWN_TIMEOUT: Duration = Duration::from_secs(15);
/// Stabilization delay after all 10 tabs are open before sampling memory.
const TEN_TABS_SETTLE: Duration = Duration::from_secs(2);
/// Upper bound waiting for `suggest-worker` to answer the uncached Tab query.
const TAB_TIMEOUT: Duration = Duration::from_secs(5);
/// Number of directories and regular files in the synthetic Tab directory
/// (250 + 250 = 500 entries).
const TAB_DIRS: usize = 250;
const TAB_FILES: usize = 250;
/// Iterations for the cached Tab completion micro-measurement.
const TAB_CACHED_ITERS: u32 = 20;
/// Wait for a panel or a file to load before clicking on it.
const MENU_SETTLE: Duration = Duration::from_millis(1500);
/// Upper bound waiting for the frame with the menu.
const MENU_TIMEOUT: Duration = Duration::from_secs(2);
/// Dimensions of each synthetic RGBA texture in the VRAM budget probe (4 MiB).
const VRAM_PROBE_SIDE: u32 = 1024;
/// Textures uploaded in batch 1 (160 MiB) and batch 2 (120 MiB): 280 MiB total
/// exceeds the 256 MiB `VRAM_BUDGET`, exercising eviction of hidden textures.
const VRAM_PROBE_BATCH_1: usize = 40;
const VRAM_PROBE_BATCH_2: usize = 30;

/// Where `context_menu_open` right-clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuSurface {
    Files,
    Changes,
    Text,
}

impl MenuSurface {
    fn next(self) -> Option<Self> {
        match self {
            Self::Files => Some(Self::Changes),
            Self::Changes => Some(Self::Text),
            Self::Text => None,
        }
    }

    fn accepts(self, id: WidgetId) -> bool {
        match self {
            Self::Files => matches!(id, WidgetId::FileRow(_)),
            Self::Changes => matches!(id, WidgetId::ScmFile(_)),
            Self::Text => id == WidgetId::ViewerText,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Settle,
    Idle,
    TenTabsSpawning,
    TenTabsSettle,
    TabUncached,
    /// The surface is loading; at the deadline it gets a right click.
    MenuSetup(MenuSurface),
    /// Waiting for the frame that shows its menu.
    MenuWait(MenuSurface),
    /// Uploading synthetic RGBA textures across frames to verify `VRAM_BUDGET`
    /// eviction and clean release (SPEC 23/25).
    VramProbeBatch1,
    VramProbeBatch2,
    /// Everything measured: write the report.
    Finish,
    Done,
}

/// State of `xlr8 --bench perf`.
pub struct PerfRun {
    phase: Phase,
    deadline: Option<Instant>,
    idle_started: Option<Instant>,
    idle_start_cpu_ms: f64,
    idle_redraws: u32,
    tab_dir: Option<PathBuf>,
    tab_started: Option<Instant>,
    clicked: Option<Instant>,
    vram_ids: Vec<ImageId>,
    pub report: PerfMetrics,
}

impl PerfRun {
    pub fn new() -> Self {
        Self {
            phase: Phase::WaitFirstFrame,
            deadline: None,
            idle_started: None,
            idle_start_cpu_ms: 0.0,
            idle_redraws: 0,
            tab_dir: None,
            tab_started: None,
            clicked: None,
            vram_ids: Vec::new(),
            report: PerfMetrics::default(),
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn finished_report(&self) -> PerfMetrics {
        self.report.clone()
    }

    /// Moves on from `surface`: to the next one, or to the report.
    fn after_menu(&mut self, surface: MenuSurface, now: Instant) {
        match surface.next() {
            Some(next) => {
                self.phase = Phase::MenuSetup(next);
                self.deadline = Some(now);
                self.clicked = None;
            }
            None => {
                self.phase = Phase::VramProbeBatch1;
                self.deadline = Some(now);
            }
        }
    }

    fn cleanup_tab_dir(&mut self) {
        if let Some(dir) = self.tab_dir.take() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

impl Drop for PerfRun {
    fn drop(&mut self) {
        self.cleanup_tab_dir();
    }
}

/// Creates a temporary directory with 250 subdirectories and 250 files.
fn prepare_tab_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("xlr8-bench-perf-tab-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    for i in 0..TAB_DIRS {
        std::fs::create_dir(dir.join(format!("dir_{i:03}")))?;
    }
    for i in 0..TAB_FILES {
        std::fs::write(dir.join(format!("file_{i:03}.txt")), b"")?;
    }
    Ok(dir)
}

impl App {
    fn perf_run(&mut self) -> Option<&mut PerfRun> {
        self.bench.as_mut().and_then(|r| r.perf.as_mut())
    }

    /// Called after each presented frame.
    pub(super) fn bench_perf_frame(&mut self, now: Instant) {
        let menu_shown = matches!(self.prompt, Prompt::ContextMenu(_));
        let Some(run) = self.perf_run() else {
            return;
        };
        match run.phase {
            Phase::WaitFirstFrame => {
                run.phase = Phase::Settle;
                run.deadline = Some(now + SETTLE);
            }
            Phase::Idle => {
                run.idle_redraws = run.idle_redraws.saturating_add(1);
            }
            Phase::MenuWait(surface) if menu_shown => {
                let ms = run.clicked.map_or(0.0, |t| bench::ms(t.elapsed()));
                log::info!("bench perf: context_menu_open {surface:?}={ms:.2} ms");
                run.report.context_menu_open_ms = run.report.context_menu_open_ms.max(ms);
                run.after_menu(surface, now);
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            Phase::Settle
            | Phase::TenTabsSpawning
            | Phase::TenTabsSettle
            | Phase::TabUncached
            | Phase::MenuSetup(_)
            | Phase::MenuWait(_)
            | Phase::VramProbeBatch1
            | Phase::VramProbeBatch2
            | Phase::Finish
            | Phase::Done => {}
        }
    }

    /// Called from `about_to_wait`: advances the perf phases when their
    /// deadlines pass without causing extra redraws during `Idle`.
    pub(super) fn bench_perf_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some((phase, due)) = self
            .bench
            .as_ref()
            .and_then(|r| r.perf.as_ref())
            .map(|p| (p.phase, p.deadline.is_some_and(|d| now >= d)))
        else {
            return;
        };
        if !due {
            return;
        }
        match phase {
            Phase::Settle => {
                let resizes = self.tabs.active().map_or(0, |t| t.session.resize_count());
                let sample = bench::sample_process_metrics();
                if let Some(run) = self.perf_run() {
                    run.report.startup_pty_resizes = resizes;
                    run.idle_start_cpu_ms = sample.cpu_ms;
                    run.idle_started = Some(now);
                    run.idle_redraws = 0;
                    run.phase = Phase::Idle;
                    run.deadline = Some(now + IDLE_WINDOW);
                }
                log::info!(
                    "bench perf: settled ({resizes} PTY resizes), measuring {} s idle…",
                    IDLE_WINDOW.as_secs()
                );
            }
            Phase::Idle => {
                let sample = bench::sample_process_metrics();
                let first_frame_ms = self.first_frame.map_or(0.0, bench::ms);
                let binary_bytes = bench::current_binary_bytes();
                let (idle_cpu_ms, idle_cpu_pct, idle_redraws) = {
                    let Some(run) = self.perf_run() else {
                        return;
                    };
                    let elapsed_ms = run
                        .idle_started
                        .map_or(IDLE_WINDOW.as_secs_f64() * 1000.0, |t| {
                            now.saturating_duration_since(t).as_secs_f64() * 1000.0
                        });
                    let cpu_ms = (sample.cpu_ms - run.idle_start_cpu_ms).max(0.0);
                    let cpu_pct = if elapsed_ms > 0.0 {
                        (cpu_ms / elapsed_ms) * 100.0
                    } else {
                        0.0
                    };
                    run.report.binary_bytes = binary_bytes;
                    run.report.first_frame_ms = first_frame_ms;
                    run.report.idle_rss_bytes = sample.rss_bytes;
                    run.report.idle_private_bytes = sample.private_bytes;
                    run.report.idle_threads = sample.threads;
                    run.report.idle_cpu_ms = cpu_ms;
                    run.report.idle_cpu_pct = cpu_pct;
                    run.report.idle_redraws = run.idle_redraws;
                    run.report.rss_steps = bench::rss_steps();
                    (cpu_ms, cpu_pct, run.idle_redraws)
                };
                log::info!(
                    "bench perf: idle done — rss={:.2} MiB, private={:.2} MiB, threads={}, cpu={:.2} ms ({:.3}%), redraws={}",
                    sample.rss_bytes as f64 / (1024.0 * 1024.0),
                    sample.private_bytes as f64 / (1024.0 * 1024.0),
                    sample.threads,
                    idle_cpu_ms,
                    idle_cpu_pct,
                    idle_redraws,
                );
                self.start_perf_ten_tabs(now);
            }
            Phase::TenTabsSpawning => {
                log::warn!(
                    "bench perf: timed out waiting for 10 tabs ({} open); settling anyway",
                    self.tabs.len()
                );
                if let Some(run) = self.perf_run() {
                    run.phase = Phase::TenTabsSettle;
                    run.deadline = Some(now + TEN_TABS_SETTLE);
                }
            }
            Phase::TenTabsSettle => {
                let sample = bench::sample_process_metrics();
                if let Some(run) = self.perf_run() {
                    run.report.idle_10_tabs_rss_bytes = sample.rss_bytes;
                    run.report.idle_10_tabs_private_bytes = sample.private_bytes;
                }
                log::info!(
                    "bench perf: 10 tabs idle ({} open) — rss={:.2} MiB, private={:.2} MiB",
                    self.tabs.len(),
                    sample.rss_bytes as f64 / (1024.0 * 1024.0),
                    sample.private_bytes as f64 / (1024.0 * 1024.0),
                );
                self.start_perf_tab_bench(event_loop);
            }
            Phase::TabUncached => {
                log::warn!("bench perf: timed out waiting for uncached Tab listing");
                self.start_perf_menus(now);
            }
            Phase::MenuSetup(surface) => self.perf_menu_step(surface, now, event_loop),
            Phase::MenuWait(surface) => {
                log::warn!("bench perf: no menu frame on {surface:?}");
                if let Some(run) = self.perf_run() {
                    run.after_menu(surface, now);
                }
            }
            Phase::VramProbeBatch1 => self.perf_vram_batch_1(now),
            Phase::VramProbeBatch2 => self.perf_vram_batch_2(now),
            Phase::Finish => {
                let vram = self
                    .renderer
                    .as_ref()
                    .map_or(0, crate::renderer::Renderer::image_bytes);
                if let Some(run) = self.perf_run() {
                    run.report.image_vram_bytes = vram;
                    run.deadline = None;
                    run.phase = Phase::Done;
                    run.cleanup_tab_dir();
                }
                self.finish_bench(event_loop);
            }
            Phase::WaitFirstFrame | Phase::Done => {}
        }
    }

    fn start_perf_ten_tabs(&mut self, now: Instant) {
        let profile = self.default_profile();
        if let Some(run) = self.perf_run() {
            run.phase = Phase::TenTabsSpawning;
            run.deadline = Some(now + TEN_TABS_SPAWN_TIMEOUT);
        }
        log::info!("bench perf: spawning {EXTRA_TABS} additional tabs…");
        for _ in 0..EXTRA_TABS {
            self.spawn_tab(profile.clone());
        }
    }

    /// Called from `UserEvent::TabSpawned` once a new tab has been added.
    pub(super) fn bench_perf_on_tab_spawned(&mut self, now: Instant) {
        let waiting = self
            .bench
            .as_ref()
            .and_then(|r| r.perf.as_ref())
            .is_some_and(|p| p.phase == Phase::TenTabsSpawning);
        if waiting
            && self.tabs.len() > EXTRA_TABS
            && let Some(run) = self.perf_run()
        {
            run.phase = Phase::TenTabsSettle;
            run.deadline = Some(now + TEN_TABS_SETTLE);
        }
    }

    fn start_perf_tab_bench(&mut self, event_loop: &ActiveEventLoop) {
        let dir = match prepare_tab_dir() {
            Ok(dir) => dir,
            Err(err) => {
                log::error!("bench perf: cannot prepare Tab dir: {err}");
                if let Some(run) = self.perf_run() {
                    run.deadline = None;
                    run.phase = Phase::Done;
                }
                self.finish_bench(event_loop);
                return;
            }
        };
        if let Some(tab) = self.tabs.active_mut() {
            tab.cwd = Some(dir.clone());
            tab.editor.clear();
            tab.editor.insert_str("cd ");
        }
        self.completion = None;
        let started = Instant::now();
        if let Some(run) = self.perf_run() {
            run.tab_dir = Some(dir);
            run.tab_started = Some(started);
            run.phase = Phase::TabUncached;
            run.deadline = Some(started + TAB_TIMEOUT);
        }
        self.tab_complete();
        // If the listing was somehow already cached, finish right away.
        if self.completion.is_some() {
            self.finish_perf_tab_bench();
        }
    }

    /// Turns the Tab directory into a repository (so Changes has rows) and
    /// starts the menu measurements.
    fn start_perf_menus(&mut self, now: Instant) {
        self.completion = None;
        let dir = self
            .bench
            .as_ref()
            .and_then(|r| r.perf.as_ref())
            .and_then(|p| p.tab_dir.clone());
        if let Some(dir) = dir {
            if let Err(err) = std::fs::write(dir.join("file_000.txt"), "one\ntwo\nthree\n") {
                log::warn!("bench perf: cannot write the editor file: {err}");
            }
            // Bench only: a blocking `git init` before anything is measured.
            let init = std::process::Command::new("git")
                .args(["init", "--quiet"])
                .current_dir(&dir)
                .status();
            if let Err(err) = init {
                log::warn!("bench perf: no git, Changes menu not measured: {err}");
            }
        }
        if let Some(run) = self.perf_run() {
            run.phase = Phase::MenuSetup(MenuSurface::Files);
            run.deadline = Some(now);
            run.clicked = None;
        }
    }

    /// First visit: shows the surface and waits. Second: right-clicks it.
    fn perf_menu_step(&mut self, surface: MenuSurface, now: Instant, event_loop: &ActiveEventLoop) {
        let Some((prepared, dir)) = self.perf_run().map(|run| {
            let prepared = run.clicked.is_some();
            (prepared, run.tab_dir.clone())
        }) else {
            return;
        };
        if !prepared {
            match surface {
                MenuSurface::Files => self.toggle_panel(SidebarSection::Files),
                MenuSurface::Changes => self.toggle_panel(SidebarSection::Changes),
                MenuSurface::Text => {
                    if let Some(dir) = dir {
                        self.open_file(dir.join("file_000.txt"));
                    }
                }
            }
            if let Some(run) = self.perf_run() {
                run.clicked = Some(now);
                run.deadline = Some(now + MENU_SETTLE);
            }
            self.schedule_redraw();
            return;
        }
        let at = self
            .ui_state
            .hits()
            .iter()
            .find(|hit| surface.accepts(hit.id))
            .map(|hit| {
                PhysicalPosition::new(
                    f64::from(hit.rect.x + hit.rect.w / 2.0),
                    f64::from(hit.rect.y + hit.rect.h / 2.0),
                )
            });
        let Some(at) = at else {
            log::warn!(
                "bench perf: nothing to right-click on {surface:?} ({} hits: {:?}, cwd {:?})",
                self.ui_state.hits().len(),
                self.renderer.as_ref().map(|r| r.surface_size()),
                self.tabs.active().and_then(|t| t.cwd.clone())
            );
            if let Some(run) = self.perf_run() {
                run.after_menu(surface, now);
            }
            return;
        };
        self.pointer.position = at;
        if let Some(run) = self.perf_run() {
            run.phase = Phase::MenuWait(surface);
            run.clicked = Some(Instant::now());
            run.deadline = Some(now + MENU_TIMEOUT);
        }
        self.mouse_input(ElementState::Pressed, MouseButton::Right, event_loop);
    }

    /// Uploads batch 1 (160 MiB) of synthetic textures and presents one frame
    /// so `Budget::frame` advances before batch 2 triggers eviction.
    fn perf_vram_batch_1(&mut self, now: Instant) {
        let image = DecodedImage {
            width: VRAM_PROBE_SIDE,
            height: VRAM_PROBE_SIDE,
            pixels: vec![0x80; (VRAM_PROBE_SIDE as usize) * (VRAM_PROBE_SIDE as usize) * 4].into(),
        };
        let mut ids = Vec::with_capacity(VRAM_PROBE_BATCH_1 + VRAM_PROBE_BATCH_2);
        if let Some(renderer) = self.renderer.as_mut() {
            for _ in 0..VRAM_PROBE_BATCH_1 {
                let id = ImageId::next();
                if renderer.upload_image(id, &image) {
                    ids.push(id);
                }
            }
        }
        let peak = self
            .renderer
            .as_ref()
            .map_or(0, crate::renderer::Renderer::image_bytes);
        if let Some(run) = self.perf_run() {
            run.vram_ids.extend(ids);
            run.report.image_vram_peak_bytes = run.report.image_vram_peak_bytes.max(peak);
            run.phase = Phase::VramProbeBatch2;
            run.deadline = Some(now + Duration::from_millis(50));
        }
        self.schedule_redraw();
    }

    /// Uploads batch 2 (120 MiB; 280 MiB total > 256 MiB budget), records the
    /// capped peak `Renderer::image_bytes()`, then frees every probe texture.
    fn perf_vram_batch_2(&mut self, now: Instant) {
        let image = DecodedImage {
            width: VRAM_PROBE_SIDE,
            height: VRAM_PROBE_SIDE,
            pixels: vec![0x40; (VRAM_PROBE_SIDE as usize) * (VRAM_PROBE_SIDE as usize) * 4].into(),
        };
        let mut ids = Vec::with_capacity(VRAM_PROBE_BATCH_2);
        if let Some(renderer) = self.renderer.as_mut() {
            for _ in 0..VRAM_PROBE_BATCH_2 {
                let id = ImageId::next();
                if renderer.upload_image(id, &image) {
                    ids.push(id);
                }
            }
        }
        let peak = self
            .renderer
            .as_ref()
            .map_or(0, crate::renderer::Renderer::image_bytes);
        let all_ids = if let Some(run) = self.perf_run() {
            run.vram_ids.extend(ids);
            run.report.image_vram_peak_bytes = run.report.image_vram_peak_bytes.max(peak);
            std::mem::take(&mut run.vram_ids)
        } else {
            Vec::new()
        };
        if let Some(renderer) = self.renderer.as_mut() {
            for id in all_ids {
                renderer.free_image(id);
            }
        }
        let after = self
            .renderer
            .as_ref()
            .map_or(0, crate::renderer::Renderer::image_bytes);
        log::info!(
            "bench perf: image_vram peak={:.2} MiB (budget {:.0} MiB), after_free={after} B",
            peak as f64 / (1024.0 * 1024.0),
            crate::renderer::VRAM_BUDGET as f64 / (1024.0 * 1024.0),
        );
        if let Some(run) = self.perf_run() {
            run.phase = Phase::Finish;
            run.deadline = Some(now);
        }
    }

    /// Called from `UserEvent::SuggestCacheUpdated { path }` after the app's
    /// own cache-update handler has run.
    pub(super) fn bench_perf_on_cache_updated(&mut self, path: &Path) {
        let matches = self
            .bench
            .as_ref()
            .and_then(|r| r.perf.as_ref())
            .is_some_and(|p| {
                p.phase == Phase::TabUncached && p.tab_dir.as_deref().is_some_and(|dir| dir == path)
            });
        if !matches {
            return;
        }
        if self.completion.is_none() {
            log::info!(
                "bench perf: first Tab missed cache and popup did not auto-open (requires 2nd Tab)"
            );
        }
        self.finish_perf_tab_bench();
    }

    fn finish_perf_tab_bench(&mut self) {
        let uncached_ms = self
            .bench
            .as_ref()
            .and_then(|r| r.perf.as_ref())
            .and_then(|p| p.tab_started)
            .map_or(0.0, |t| bench::ms(t.elapsed()));
        let cached_us = self.tabs.active().map_or(0.0, |tab| {
            let snapshot = Self::editor_snapshot(tab);
            let started = Instant::now();
            for _ in 0..TAB_CACHED_ITERS {
                let items = self.suggest.completions(&snapshot);
                std::hint::black_box(items);
            }
            started.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(TAB_CACHED_ITERS)
        });
        log::info!("bench perf: Tab uncached={uncached_ms:.2} ms, cached={cached_us:.1} us");
        if let Some(run) = self.perf_run() {
            run.report.tab_uncached_ms = uncached_ms;
            run.report.tab_cached_us = cached_us;
        }
        self.start_perf_menus(Instant::now());
    }
}
