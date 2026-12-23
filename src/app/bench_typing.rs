//! The code phase of `xlr8 --bench typing` (SPEC 40): the same keys as the
//! input editor's, typed into a 10 000-line `.tsx` opened in Files, with its
//! language server running, and then 10 s without touching anything.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::{App, TYPING_KEY_GAP, TypingPhase};
use crate::bench::{self, BenchKey, CodeTypingReport, FrameStats, TypingProject};
use crate::lsp::protocol::ServerState;

/// Longest wait for the file and its language server.
const OPEN_TIMEOUT: Duration = Duration::from_secs(45);
/// Pause between looks at whether they are ready.
const OPEN_POLL: Duration = Duration::from_millis(250);
/// Pause once ready: the first diagnostics and highlights arrive.
const OPEN_SETTLE: Duration = Duration::from_secs(4);
/// Pause after the last key, so its timers fire before the idle window.
const IDLE_SETTLE: Duration = Duration::from_secs(5);
/// Length of the idle window.
const IDLE_WINDOW: Duration = Duration::from_secs(10);
/// A space goes in after this many characters, and a line after ten words.
const WORD: usize = 7;

/// What the code phase measured.
#[derive(Default)]
pub struct CodeRun {
    project: Option<TypingProject>,
    /// When the file was asked for.
    opened: Option<Instant>,
    ready: bool,
    server_ready: bool,
    typed: usize,
    keys: FrameStats,
    /// Start of the idle window and the CPU time spent until then.
    idle: Option<(Instant, f64)>,
    idle_frames: u32,
    idle_cpu_pct: f64,
}

impl CodeRun {
    /// `None` when the phase did not run.
    pub fn report(&self) -> Option<CodeTypingReport> {
        (self.keys.len() > 0).then(|| CodeTypingReport {
            key_to_present_ms_mean: bench::ms(self.keys.mean()),
            key_to_present_ms_p99: bench::ms(self.keys.p99()),
            key_to_present_ms_max: bench::ms(self.keys.max()),
            server_ready: self.server_ready,
            idle_redraws: self.idle_frames,
            idle_cpu_pct: self.idle_cpu_pct,
        })
    }
}

impl App {
    fn typing_run(&mut self) -> Option<&mut super::TypingRun> {
        self.bench.as_mut().and_then(|r| r.typing.as_mut())
    }

    /// Classic mode is done: writes the project and opens its file.
    pub(super) fn bench_code_open(&mut self, event_loop: &ActiveEventLoop) {
        let project = match bench::prepare_typing_project() {
            Ok(project) => project,
            Err(err) => {
                log::warn!("bench: cannot write the code file: {err}");
                self.finish_bench(event_loop);
                return;
            }
        };
        log::info!("bench: classic mode done, opening the code file");
        let file = project.file.clone();
        if let Some(run) = self.typing_run() {
            let now = Instant::now();
            run.phase = TypingPhase::CodeOpen;
            run.next = 0;
            run.deadline = Some(now + OPEN_POLL);
            run.code.project = Some(project);
            run.code.opened = Some(now);
        }
        self.open_file(file);
        self.schedule_redraw();
    }

    /// After each `present` of the code phase.
    pub(super) fn bench_code_frame(&mut self, now: Instant) {
        let Some(run) = self.typing_run() else {
            return;
        };
        if run.code.idle.is_some() {
            run.code.idle_frames += 1;
        }
        if let Some((at, _)) = run.pending.take() {
            run.code.keys.push(now.saturating_duration_since(at));
            run.deadline = Some(now + TYPING_KEY_GAP);
        }
    }

    /// Once the deadline of the code phase passes.
    pub(super) fn bench_code_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let loaded = self.active_file_view().is_some_and(|v| v.is_loaded());
        let server = self
            .lsp_statuses
            .values()
            .any(|(_, state)| *state == ServerState::Ready);
        let Some(run) = self.typing_run() else {
            return;
        };
        match run.phase {
            TypingPhase::CodeOpen if run.code.ready => {
                run.phase = TypingPhase::Code;
                run.deadline = Some(now);
                log::info!("bench: typing in the code file");
                // A blank line in the body of a function, among colors.
                if let Some(view) = self.active_file_view_mut() {
                    view.go_to_line(bench::TYPING_CODE_LINES / 2 + 3);
                    if let Some(buf) = &mut view.buffer {
                        buf.move_end(false);
                    }
                }
                self.bench_code_newline();
            }
            TypingPhase::CodeOpen => {
                let late = run
                    .code
                    .opened
                    .is_some_and(|at| now.saturating_duration_since(at) > OPEN_TIMEOUT);
                run.code.server_ready = server;
                run.code.ready = loaded && (server || late);
                run.deadline = Some(
                    now + if run.code.ready {
                        OPEN_SETTLE
                    } else {
                        OPEN_POLL
                    },
                );
                if late && !loaded {
                    self.finish_bench(event_loop);
                }
            }
            TypingPhase::Code => self.bench_code_key(now),
            TypingPhase::CodeIdle => match run.code.idle {
                None => {
                    run.code.idle = Some((now, bench::sample_process_metrics().cpu_ms));
                    run.deadline = Some(now + IDLE_WINDOW);
                }
                Some((since, cpu)) => {
                    let wall = now.saturating_duration_since(since);
                    let used = bench::sample_process_metrics().cpu_ms - cpu;
                    run.code.idle_cpu_pct = used / bench::ms(wall).max(1.0) * 100.0;
                    self.finish_bench(event_loop);
                }
            },
            _ => {}
        }
    }

    fn bench_code_newline(&mut self) {
        let opts = self.editor_options();
        let edited = self
            .active_file_view_mut()
            .and_then(|v| v.buffer.as_mut())
            .map(|b| b.insert_newline(opts));
        if let Some(line) = edited {
            self.note_active_buffer_edited(line);
        }
    }

    /// Types the next key: words of [`WORD`] letters, ten to a line.
    fn bench_code_key(&mut self, now: Instant) {
        let Some(run) = self.typing_run() else {
            return;
        };
        if run.pending.is_some() {
            return;
        }
        let Some(&key) = run.keys.get(run.next) else {
            run.phase = TypingPhase::CodeIdle;
            run.deadline = Some(now + IDLE_SETTLE);
            log::info!("bench: code typed, idling");
            return;
        };
        run.next += 1;
        run.code.typed += 1;
        let typed = run.code.typed;
        run.pending = Some((Instant::now(), true));
        match key {
            BenchKey::Backspace => {
                let opts = self.editor_options();
                let edited = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| b.backspace(opts));
                if let Some(line) = edited {
                    self.note_active_buffer_edited(line);
                    if self
                        .active_file_view()
                        .is_some_and(|v| v.completion.is_some())
                    {
                        self.editor_refresh_completion(true);
                    }
                }
            }
            BenchKey::Char(_) if typed.is_multiple_of(WORD * 10) => self.bench_code_newline(),
            BenchKey::Char(_) if typed.is_multiple_of(WORD) => self.editor_type_text(" "),
            BenchKey::Char(c) => self.editor_type_text(c.encode_utf8(&mut [0; 4])),
        }
        self.schedule_redraw();
    }
}
