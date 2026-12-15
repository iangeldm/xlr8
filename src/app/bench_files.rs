//! `xlr8 --bench files` (SPEC 13): drives the real UI through the file
//! tree, the filter's index, the viewer and a large diff of the synthetic
//! repository, timing each step with the frames it takes, and ends showing
//! a test image to check the image pass by eye (SPEC 23).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::App;
use crate::bench::{self, FilesBenchReport, FilesRepo, FrameStats};
use crate::files::diff::DiffMode;
use crate::media::{DecodedImage, ImageId};
use crate::ui::layout::Rect;
use crate::ui::primitives::UiDrawList;
use crate::ui::viewer::TabView;

/// Pause before the first step, so the shell's startup settles.
const SETTLE: Duration = Duration::from_secs(1);
/// The whole bench gives up after this.
const TIMEOUT: Duration = Duration::from_secs(180);
/// Lines scrolled per frame in the scroll step.
const SCROLL_STEP: f32 = 10.0;
/// How long the test image stays on screen.
const IMAGE_SHOWN: Duration = Duration::from_secs(3);
/// Size of the test image.
const IMAGE_SIZE: (u32, u32) = (640, 480);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Settle,
    Tree,
    Index,
    /// Waits for the grammars (loaded in the background meanwhile).
    WaitGrammars,
    Open,
    Scroll,
    Diff,
    Image,
    Done,
}

/// State of `--bench files`.
pub struct FilesRun {
    repo: FilesRepo,
    phase: Phase,
    started: Instant,
    /// Start of the step being timed.
    step: Instant,
    grammars: Arc<AtomicBool>,
    index_frames: FrameStats,
    scroll_frames: FrameStats,
    /// The test image, once uploaded.
    image: Option<ImageId>,
    pub report: FilesBenchReport,
}

impl FilesRun {
    pub fn new(repo: FilesRepo) -> Self {
        let now = Instant::now();
        Self {
            repo,
            phase: Phase::Settle,
            started: now,
            step: now,
            grammars: Arc::new(AtomicBool::new(false)),
            index_frames: FrameStats::default(),
            scroll_frames: FrameStats::default(),
            image: None,
            report: FilesBenchReport::default(),
        }
    }

    /// Draws the test image centered, over everything.
    pub fn draw_image(&self, ui: &mut UiDrawList, viewport: Rect) {
        let Some(id) = self.image else {
            return;
        };
        let size = [IMAGE_SIZE.0 as f32, IMAGE_SIZE.1 as f32];
        let pos = [
            viewport.x + (viewport.w - size[0]) * 0.5,
            viewport.y + (viewport.h - size[1]) * 0.5,
        ];
        ui.push_image(id, pos, size, [0.0; 4], false, [8.0, 1.0]);
    }

    /// The report with the frame statistics filled in.
    pub fn finished_report(&self) -> FilesBenchReport {
        let mut report = self.report.clone();
        report.ui_frame_p99_during_index_ms = bench::ms(self.index_frames.p99());
        report.scroll_frame_p99_ms = bench::ms(self.scroll_frames.p99());
        report
    }
}

impl App {
    fn files_run(&mut self) -> Option<&mut FilesRun> {
        self.bench.as_mut().and_then(|r| r.files.as_mut())
    }

    /// From `about_to_wait`: starts the first step once settled and keeps
    /// frames coming while a step is measured.
    pub(super) fn bench_files_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.files_run() else {
            return;
        };
        if now.saturating_duration_since(run.started) > TIMEOUT && run.phase != Phase::Done {
            log::warn!("bench: files bench timed out in {:?}", run.phase);
            run.phase = Phase::Done;
            self.finish_bench(event_loop);
            return;
        }
        match run.phase {
            Phase::Settle if now.saturating_duration_since(run.started) >= SETTLE => {
                // The grammars load meanwhile on `highlight-worker` (the open step excludes them).
                let flag = Arc::clone(&run.grammars);
                let root = run.repo.root.clone();
                run.phase = Phase::Tree;
                run.step = Instant::now();
                log::info!("bench: opening Files on {}", root.display());
                self.highlight_worker
                    .get_or_insert_with(|| {
                        crate::files::highlight::HighlightWorker::spawn(self.proxy.clone())
                    })
                    .request(crate::files::highlight::HighlightRequest::Warm(flag));
                if let Some(tab) = self.active_tab_mut() {
                    tab.cwd = Some(root);
                }
                self.toggle_files();
            }
            Phase::WaitGrammars if run.grammars.load(Ordering::Acquire) => {
                let file = run.repo.big_file.clone();
                run.phase = Phase::Open;
                run.step = Instant::now();
                self.open_file(file);
            }
            Phase::Image if now.saturating_duration_since(run.step) >= IMAGE_SHOWN => {
                run.phase = Phase::Done;
                self.finish_bench(event_loop);
                return;
            }
            Phase::Settle | Phase::Done => return,
            _ => {}
        }
        self.schedule_redraw();
    }

    /// After each `present`: checks whether the step being timed is done
    /// and records the frame. `frame` is the time from `RedrawRequested`
    /// to the end of the `present`.
    pub(super) fn bench_files_frame(&mut self, frame: Option<Duration>) {
        let Some(phase) = self
            .bench
            .as_ref()
            .and_then(|r| r.files.as_ref())
            .map(|r| r.phase)
        else {
            return;
        };
        let now = Instant::now();
        match phase {
            Phase::Tree => {
                if self.sidebar.files.rows.is_empty() {
                    return;
                }
                let filter = "file1".to_owned();
                let Some(run) = self.files_run() else {
                    return;
                };
                run.report.tree_first_rows_ms = bench::ms(now - run.step);
                run.phase = Phase::Index;
                run.step = Instant::now();
                log::info!("bench: tree up; indexing for the filter");
                *self.sidebar.active_filter_mut() = filter;
                self.files_filter_changed();
            }
            Phase::Index => {
                let done = self.sidebar.files.index.as_ref().is_some_and(|i| i.done);
                let Some(run) = self.files_run() else {
                    return;
                };
                if let Some(frame) = frame {
                    run.index_frames.push(frame);
                }
                if !done {
                    return;
                }
                run.report.index_50k_ms = bench::ms(now - run.step);
                run.phase = Phase::WaitGrammars;
                log::info!("bench: index done; opening the big file");
                self.sidebar.active_filter_mut().clear();
                self.files_filter_changed();
            }
            Phase::Open => {
                let loaded = self
                    .active_tab()
                    .and_then(|t| t.view.file())
                    .is_some_and(|v| v.is_loaded() || v.error.is_some());
                if !loaded {
                    return;
                }
                let Some(run) = self.files_run() else {
                    return;
                };
                run.report.open_10k_lines_ms = bench::ms(now - run.step);
                run.phase = Phase::Scroll;
                log::info!("bench: file open; scrolling it");
            }
            Phase::Scroll => {
                let (scroll, max) = self
                    .active_tab()
                    .map_or((0.0, 0.0), |t| (t.view.scroll(), t.view.max_scroll()));
                let Some(run) = self.files_run() else {
                    return;
                };
                if let Some(frame) = frame {
                    run.scroll_frames.push(frame);
                }
                if scroll < max {
                    self.viewer_scroll_to(scroll + SCROLL_STEP, false);
                    return;
                }
                let root = run.repo.root.clone();
                let rel = run.repo.diff_file.to_owned();
                run.phase = Phase::Diff;
                run.step = Instant::now();
                log::info!("bench: scrolled; diffing {rel}");
                self.open_diff(root, rel, None, DiffMode::All, None);
            }
            Phase::Diff => {
                let ready = self.active_tab().is_some_and(|t| match &t.view {
                    TabView::Diff(v) => v.model.is_some() || v.error.is_some(),
                    _ => false,
                });
                if !ready {
                    return;
                }
                let id = self.upload_test_image();
                if let Some(run) = self.files_run() {
                    run.image = id;
                    run.phase = Phase::Image;
                    run.step = Instant::now();
                }
            }
            Phase::Settle | Phase::WaitGrammars | Phase::Image | Phase::Done => {}
        }
        self.schedule_redraw();
    }

    /// Uploads [`test_image`] and logs the video memory it takes.
    fn upload_test_image(&mut self) -> Option<ImageId> {
        let renderer = self.renderer.as_mut()?;
        let id = ImageId::next();
        if !renderer.upload_image(id, &test_image()) {
            return None;
        }
        log::info!(
            "bench: showing the test image ({} bytes of video memory)",
            renderer.image_bytes()
        );
        Some(id)
    }

    /// `DiffReady` during the diff step: the diff's time is up to here
    /// (the frame that shows it comes after).
    pub(super) fn bench_files_diff_ready(&mut self) {
        if let Some(run) = self.files_run()
            && run.phase == Phase::Diff
        {
            run.report.diff_large_ms = bench::ms(run.step.elapsed());
        }
    }
}

/// Color bars that fade from opaque at the top to transparent at the bottom,
/// inside a white frame: shows the channel order, the blending and the edges.
fn test_image() -> DecodedImage {
    const BARS: [[u32; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
    let (width, height) = IMAGE_SIZE;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let edge = x == 0 || y == 0 || x == width - 1 || y == height - 1;
            let (color, alpha) = if edge {
                ([255; 3], 255)
            } else {
                let bar = BARS[(x * 4 / width) as usize];
                (bar, 255 - y * 255 / height)
            };
            // Premultiplied.
            pixels.extend(color.map(|c| (c * alpha / 255) as u8));
            pixels.push(alpha as u8);
        }
    }
    DecodedImage {
        width,
        height,
        pixels: pixels.into(),
    }
}
