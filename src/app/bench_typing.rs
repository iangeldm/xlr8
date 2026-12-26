//! The code phase of `xlr8 --bench typing` (SPEC 40): the same keys as the
//! input editor's, typed into a 10 000-line `.tsx` opened in Files, with its
//! language server running, and then 10 s without touching anything. Then the
//! same again in the editable diff of that file, with pauses that let the
//! diff be computed.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::{App, TYPING_KEY_GAP, TypingPhase};
use crate::bench::{self, BenchKey, CodeTypingReport, DiffTypingReport, FrameStats, TypingProject};
use crate::files::diff::DiffMode;
use crate::lsp::protocol::ServerState;

/// Longest wait for the file and its language server.
const OPEN_TIMEOUT: Duration = Duration::from_secs(45);
/// Pause between looks at whether they are ready.
const OPEN_POLL: Duration = Duration::from_millis(250);
/// How long without a server starting means that there is none.
const NO_SERVER: Duration = Duration::from_secs(5);
/// Pause once ready: the first diagnostics and highlights arrive.
const OPEN_SETTLE: Duration = Duration::from_secs(4);
/// Pause after the last key, so its timers fire and the server answers before
/// the idle window.
const IDLE_SETTLE: Duration = Duration::from_secs(10);
/// Length of the idle window.
const IDLE_WINDOW: Duration = Duration::from_secs(10);
/// A space goes in after this many characters, and a line after ten words.
const WORD: usize = 7;
/// In the diff, a pause after this many keys: its result arrives then.
const DIFF_PAUSE_KEYS: usize = 25;
const DIFF_PAUSE: Duration = Duration::from_millis(900);

/// What was measured in one editor.
#[derive(Default)]
struct Area {
    keys: FrameStats,
    /// Start of the idle window and the CPU time spent until then.
    idle: Option<(Instant, f64)>,
    idle_frames: u32,
    idle_cpu_pct: f64,
}

impl Area {
    /// `None` when nothing was typed in it.
    fn report(&self, server_ready: bool) -> Option<CodeTypingReport> {
        (self.keys.len() > 0).then(|| CodeTypingReport {
            key_to_present_ms_mean: bench::ms(self.keys.mean()),
            key_to_present_ms_p99: bench::ms(self.keys.p99()),
            key_to_present_ms_max: bench::ms(self.keys.max()),
            server_ready,
            idle_redraws: self.idle_frames,
            idle_cpu_pct: self.idle_cpu_pct,
        })
    }
}

/// What the code phase measured.
#[derive(Default)]
pub struct CodeRun {
    project: Option<TypingProject>,
    /// When the file or its diff was asked for.
    opened: Option<Instant>,
    ready: bool,
    server_ready: bool,
    typed: usize,
    file: Area,
    diff: Area,
    /// The diff's turn.
    in_diff: bool,
    /// Taking in a computed diff, until its frame is on screen.
    arriving: Option<Duration>,
    /// The same with that frame, for every diff that arrived.
    arrivals: FrameStats,
}

impl CodeRun {
    fn area(&mut self) -> &mut Area {
        if self.in_diff {
            &mut self.diff
        } else {
            &mut self.file
        }
    }

    /// `None` when the phase did not run.
    pub fn report(&self) -> Option<CodeTypingReport> {
        self.file.report(self.server_ready)
    }

    /// `None` when the phase of the diff did not run.
    pub fn diff_report(&self) -> Option<DiffTypingReport> {
        Some(DiffTypingReport {
            typing: self.diff.report(self.server_ready)?,
            arrivals: self.arrivals.len(),
            arrival_ms_max: bench::ms(self.arrivals.max()),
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

    /// The file is measured: opens its diff, or ends without one.
    fn bench_code_diff(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let root = self.typing_run().and_then(|run| {
            if run.code.in_diff {
                return None;
            }
            let root = run.code.project.as_ref()?.root.clone();
            run.code.in_diff = true;
            run.code.ready = false;
            run.code.opened = Some(now);
            run.phase = TypingPhase::CodeOpen;
            run.next = 0;
            run.deadline = Some(now + OPEN_POLL);
            Some(root)
        });
        let Some(root) = root else {
            self.finish_bench(event_loop);
            return;
        };
        log::info!("bench: code file done, opening its diff");
        self.open_diff(root, "big.tsx".to_owned(), None, DiffMode::All, None);
        self.schedule_redraw();
    }

    /// A computed diff was taken in, which took `spent`.
    pub(super) fn bench_code_diff_arrived(&mut self, spent: Duration) {
        if let Some(run) = self.typing_run()
            && run.phase == TypingPhase::Code
            && run.code.in_diff
        {
            run.code.arriving = Some(spent);
        }
    }

    /// After each `present` of the code phase; `frame` is what it took.
    pub(super) fn bench_code_frame(&mut self, now: Instant, frame: Option<Duration>) {
        let Some(run) = self.typing_run() else {
            return;
        };
        let in_diff = run.code.in_diff;
        let next = run.next;
        if let Some(spent) = run.code.arriving.take() {
            run.code.arrivals.push(spent + frame.unwrap_or_default());
        }
        let area = run.code.area();
        if area.idle.is_some() {
            area.idle_frames += 1;
        }
        if let Some((at, _)) = run.pending.take() {
            area.keys.push(now.saturating_duration_since(at));
            let pause = if in_diff && next.is_multiple_of(DIFF_PAUSE_KEYS) {
                DIFF_PAUSE
            } else {
                TYPING_KEY_GAP
            };
            run.deadline = Some(now + pause);
        }
    }

    /// Once the deadline of the code phase passes.
    pub(super) fn bench_code_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let loaded = match self.active_tab().and_then(|t| t.view.diff()) {
            Some(diff) => diff.model.is_some() && diff.live_editor().is_some(),
            None => self.active_file_view().is_some_and(|v| v.is_loaded()),
        };
        let server = self
            .lsp_statuses
            .values()
            .any(|(_, state)| *state == ServerState::Ready);
        let starting = self
            .lsp_statuses
            .values()
            .any(|(_, state)| *state == ServerState::Starting);
        let Some(run) = self.typing_run() else {
            return;
        };
        match run.phase {
            TypingPhase::CodeOpen if run.code.ready => {
                run.phase = TypingPhase::Code;
                run.deadline = Some(now);
                let in_diff = run.code.in_diff;
                log::info!("bench: typing in the code file");
                // A blank line in the body of a function, among colors. In
                // the diff, one above those typed in the file.
                let line = bench::TYPING_CODE_LINES / 2 + 3;
                if in_diff {
                    self.edit_diff(Some(line - 801));
                } else if let Some(view) = self.active_file_view_mut() {
                    view.go_to_line(line);
                }
                if let Some(view) = self.active_file_view_mut()
                    && let Some(buf) = &mut view.buffer
                {
                    buf.move_end(false);
                }
                self.bench_code_newline();
            }
            TypingPhase::CodeOpen => {
                let open_for = run
                    .code
                    .opened
                    .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
                let late = open_for > OPEN_TIMEOUT;
                let no_server = !starting && open_for > NO_SERVER;
                run.code.server_ready = server;
                run.code.ready = loaded && (server || late || no_server);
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
            TypingPhase::CodeIdle => {
                let area = run.code.area();
                match area.idle {
                    None => {
                        area.idle = Some((now, bench::sample_process_metrics().cpu_ms));
                        run.deadline = Some(now + IDLE_WINDOW);
                    }
                    Some((since, cpu)) => {
                        let wall = now.saturating_duration_since(since);
                        let used = bench::sample_process_metrics().cpu_ms - cpu;
                        area.idle_cpu_pct = used / bench::ms(wall).max(1.0) * 100.0;
                        area.idle = None;
                        self.bench_code_diff(now, event_loop);
                    }
                }
            }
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
