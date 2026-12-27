//! The state of a `--bench` run and what drives it frame by frame.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Scroll;
use winit::event_loop::ActiveEventLoop;

use crate::bench::{self, BENCH_BYTES, BenchKey, BenchKind, BenchReport, FrameStats};
use crate::blocks::InputMode;
use crate::event::UserEvent;
use crate::suggest::worker::{SuggestWorker, WorkerEvent};
use crate::ui::settings::worker::SettingsJob;

#[cfg(feature = "sql")]
use super::bench_sql_ui;
use super::{
    App, bench_api_ui, bench_extensions_ui, bench_files, bench_interact, bench_perf,
    bench_project_ui, bench_remote_ui, bench_scm, bench_ssh_ui, bench_typing, bench_workspace_ui,
};

/// State of an `xlr8 --bench` run.
pub struct BenchRun {
    pub(super) kind: BenchKind,
    /// File dumped through the PTY (`None` in `--bench typing`).
    pub(super) file: Option<PathBuf>,
    /// When the dump command (or the shell, in `--bench typing`) was spawned.
    pub(super) started: Option<Instant>,
    /// `Some` in `--bench typing`.
    pub(super) typing: Option<TypingRun>,
    /// `Some` in `--bench files`.
    pub(super) files: Option<bench_files::FilesRun>,
    /// `Some` in `--bench session`: the synthetic session (SPEC 14).
    pub(super) session: Option<crate::bench_session::BenchSession>,
    /// `Some` in `--bench perf` (SPEC 20).
    pub(super) perf: Option<bench_perf::PerfRun>,
    pub(super) api: Option<bench_api_ui::ApiRun>,
    pub(super) project: Option<bench_project_ui::ProjectRun>,
    /// `--bench workspace` (SPEC 35).
    pub(super) workspace: Option<bench_workspace_ui::WorkspaceRun>,
    /// `--bench sql` (SPEC 37).
    #[cfg(feature = "sql")]
    pub(super) sql: Option<bench_sql_ui::SqlRun>,
    /// `--bench ssh` (SPEC 36).
    pub(super) ssh: Option<bench_ssh_ui::SshRun>,
    /// `--bench extensions` (SPEC 42).
    pub(super) extensions: Option<bench_extensions_ui::ExtensionsRun>,
    /// Where its connections are.
    #[cfg(feature = "sql")]
    pub(super) sql_config: Option<PathBuf>,
    /// `--bench interact` (SPEC 43).
    pub(super) interact: Option<bench_interact::InteractRun>,
    /// `--bench scm` (SPEC 43).
    pub(super) scm: Option<bench_scm::ScmRun>,
    /// `--bench remote` (SPEC 29).
    pub(super) remote: Option<bench_remote_ui::RemoteRun>,
}

impl BenchRun {
    pub fn new(kind: BenchKind, file: Option<PathBuf>) -> Self {
        Self {
            kind,
            file,
            started: None,
            typing: (kind == BenchKind::Typing).then(TypingRun::new),
            files: None,
            session: None,
            perf: (kind == BenchKind::Perf).then(bench_perf::PerfRun::new),
            remote: (kind == BenchKind::Remote).then(bench_remote_ui::RemoteRun::new),
            api: None,
            project: None,
            workspace: None,
            #[cfg(feature = "sql")]
            sql: None,
            ssh: (kind == BenchKind::Ssh).then(bench_ssh_ui::SshRun::new),
            extensions: None,
            interact: None,
            scm: None,
            #[cfg(feature = "sql")]
            sql_config: None,
        }
    }

    /// `--bench project` (SPEC 32): the generated project.
    pub fn with_project(mut self, data: crate::bench_project::ProjectBench) -> Self {
        self.project = Some(bench_project_ui::ProjectRun::new(data));
        self
    }

    /// `--bench sql` (SPEC 37): the generated database.
    #[cfg(feature = "sql")]
    pub fn with_sql(mut self, data: crate::bench_sql::SqlBench) -> Self {
        self.sql = Some(bench_sql_ui::SqlRun::new(data));
        self
    }

    /// `--bench extensions` (SPEC 42): what each one is used on.
    pub fn with_extensions(
        mut self,
        data: crate::bench_extensions::ExtensionsBench,
        which: crate::extensions::ExtensionSet,
    ) -> Self {
        #[cfg(feature = "sql")]
        {
            self.sql_config = Some(data.sql.config_dir());
        }
        self.extensions = Some(bench_extensions_ui::ExtensionsRun::new(data, which));
        self
    }

    /// `--bench scm` (SPEC 43): the generated repository.
    pub fn with_scm(mut self, data: crate::bench_scm::ScmBench) -> Self {
        self.scm = Some(bench_scm::ScmRun::new(data));
        self
    }

    /// `--bench interact` (SPEC 43): the generated project.
    pub fn with_interact(mut self, data: crate::bench_interact::InteractBench) -> Self {
        self.interact = Some(bench_interact::InteractRun::new(data));
        self
    }

    /// `--bench workspace` (SPEC 35): the generated project.
    pub fn with_workspace(mut self, data: crate::bench_project::ProjectBench) -> Self {
        self.workspace = Some(bench_workspace_ui::WorkspaceRun::new(data));
        self
    }

    /// The frames of a viewer window are timed by hand: no terminal grid
    /// starts them.
    pub(super) fn times_viewer_frames(&self) -> bool {
        #[cfg(feature = "sql")]
        if self.sql.is_some() {
            return true;
        }
        self.api.is_some()
    }

    /// `--bench session`: the synthetic session it restores.
    /// `--bench api` (SPEC 28): the generated project and server.
    pub fn with_api(mut self, data: crate::bench_api::ApiBench) -> Self {
        self.api = Some(bench_api_ui::ApiRun::new(data));
        self
    }

    pub fn with_session(mut self, session: crate::bench_session::BenchSession) -> Self {
        self.session = Some(session);
        self
    }

    /// `--bench files`: the synthetic repository to drive.
    pub fn with_files_repo(mut self, repo: bench::FilesRepo) -> Self {
        self.files = Some(bench_files::FilesRun::new(repo));
        self
    }

    /// Whether the active tab is forced to classic mode: always in the
    /// dump benches, in the classic phase of `--bench typing`, never in
    /// `--bench perf`, `--bench extensions` or `--bench interact`.
    pub(super) fn forces_classic(&self) -> bool {
        if matches!(
            self.kind,
            BenchKind::Perf | BenchKind::Extensions | BenchKind::Interact | BenchKind::Scm
        ) {
            return false;
        }
        self.typing
            .as_ref()
            .is_none_or(|t| t.phase == TypingPhase::Classic)
    }
}

/// Pause before each `--bench typing` phase, so the shell's startup output
/// and the resize to classic mode settle first.
pub(super) const TYPING_SETTLE: Duration = Duration::from_secs(1);

/// Pause between a key's frame and the next key in `--bench typing`. Longer
/// than any refresh interval, so frame pacing never delays a key (as with
/// real typing) and the latency reflects xlr8's work, not the pacing.
pub(super) const TYPING_KEY_GAP: Duration = Duration::from_millis(20);

/// How long `--bench typing` waits for the input editor (shell integration
/// and blocks on) before measuring only classic mode.
pub(super) const TYPING_EDITOR_TIMEOUT: Duration = Duration::from_secs(15);

/// Phase of `--bench typing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypingPhase {
    /// Waiting for the shell prompt to bring up the input editor.
    WaitEditor,
    /// Keys go to the input editor.
    Editor,
    /// Keys go through the PTY and the shell echoes them.
    Classic,
    /// Waiting for the code file and its language server (SPEC 40).
    CodeOpen,
    /// Keys go to the code editor of Files.
    Code,
    /// Nothing is touched: counts frames and CPU.
    CodeIdle,
}

/// State of `xlr8 --bench typing`: keys are injected one at a time, the
/// next one after the previous one is on screen.
pub(super) struct TypingRun {
    pub(super) phase: TypingPhase,
    pub(super) keys: Vec<BenchKey>,
    /// Index of the next key to inject in this phase.
    pub(super) next: usize,
    /// Arrival of the injected key not yet presented, and whether it is
    /// already in the state the next frame draws (in classic mode, once the
    /// shell's echo was parsed).
    pub(super) pending: Option<(Instant, bool)>,
    /// When `about_to_wait` acts next: the editor timeout while waiting for
    /// it, the next key afterwards.
    pub(super) deadline: Option<Instant>,
    pub(super) editor: FrameStats,
    pub(super) classic: FrameStats,
    /// The code editor of Files (SPEC 40).
    pub(super) code: bench_typing::CodeRun,
}

impl TypingRun {
    pub(super) fn new() -> Self {
        Self {
            phase: TypingPhase::WaitEditor,
            keys: bench::typing_keys(),
            next: 0,
            pending: None,
            deadline: Some(Instant::now() + TYPING_EDITOR_TIMEOUT),
            editor: FrameStats::default(),
            classic: FrameStats::default(),
            code: bench_typing::CodeRun::default(),
        }
    }
}

impl App {
    /// Runs after every `present`: records the first frame and drives
    /// `--bench typing`.
    pub(super) fn after_present(&mut self, event_loop: &ActiveEventLoop) {
        let own = std::mem::take(&mut self.usage_frame);
        self.usage_monitor.note_frame(own);
        // The browser's native view follows the panel drawn (SPEC 14).
        self.sync_webview();
        let now = Instant::now();
        if self.first_frame.is_none() {
            let first = bench::since_process_start();
            log::debug!("first frame after {:.1} ms", bench::ms(first));
            self.first_frame = Some(first);
            bench::note_rss(bench::RssStep::FirstFrame);
            // Deferred background indexing & suggestions start right after the
            // first frame so they never delay startup (SPEC 20).
            self.command_index.start_indexing();
            self.start_update_check();
            self.finish_extensions_update();
            // Only a chosen code theme costs a read at startup (SPEC 22).
            if !self
                .settings
                .config
                .code_editor
                .theme
                .eq_ignore_ascii_case(crate::config::code_theme::DEFAULT_CODE_THEME)
                && let Some(worker) = &self.settings_worker
            {
                worker.send(SettingsJob::LoadCodeThemes);
            }
            if self
                .bench
                .as_ref()
                .is_none_or(|b| matches!(b.kind, BenchKind::Perf | BenchKind::Interact))
            {
                let proxy = self.proxy.clone();
                let worker = SuggestWorker::spawn(move |event| {
                    let event = match event {
                        WorkerEvent::CacheUpdated(path) => UserEvent::SuggestCacheUpdated { path },
                        WorkerEvent::CommandChecked(_) => UserEvent::CommandPathChecked,
                        WorkerEvent::ProjectRoot { cwd, root } => {
                            UserEvent::ProjectRootResolved { cwd, root }
                        }
                    };
                    let _ = proxy.send_event(event);
                });
                self.command_index.connect_paths(&worker);
                self.suggest.set_worker(worker);
                if let Some(cwd) = self.tabs.active().and_then(|t| t.cwd.clone()) {
                    self.suggest.preload(&cwd);
                }
            }
            for restore in std::mem::take(&mut self.deferred_restore) {
                self.spawn_restored(restore);
            }
        }
        let frame = self.last_frame.map(|t| now.saturating_duration_since(t));
        self.bench_files_frame(frame);
        self.bench_perf_frame(now);
        self.bench_interact_frame();
        self.bench_scm_frame();
        if let Some(run) = self.bench.as_mut().and_then(|b| b.extensions.as_mut()) {
            run.redraws += 1;
        }
        let mode = self.active_input_mode();
        let Some(typing) = self.bench.as_mut().and_then(|r| r.typing.as_mut()) else {
            return;
        };
        match typing.phase {
            TypingPhase::CodeOpen | TypingPhase::Code | TypingPhase::CodeIdle => {
                self.bench_code_frame(now, frame);
            }
            TypingPhase::WaitEditor => {
                if mode == InputMode::Editor {
                    log::info!("bench: input editor up, measuring it");
                    typing.phase = TypingPhase::Editor;
                    typing.deadline = Some(now + TYPING_SETTLE);
                }
            }
            TypingPhase::Editor | TypingPhase::Classic => {
                let Some((at, true)) = typing.pending else {
                    return;
                };
                typing.pending = None;
                let latency = now.saturating_duration_since(at);
                let phase = typing.phase;
                if phase == TypingPhase::Editor {
                    typing.editor.push(latency);
                } else {
                    typing.classic.push(latency);
                }
                if typing.next < typing.keys.len() {
                    typing.deadline = Some(now + TYPING_KEY_GAP);
                } else if phase == TypingPhase::Editor {
                    log::info!("bench: editor done, measuring classic mode");
                    typing.phase = TypingPhase::Classic;
                    typing.next = 0;
                    typing.deadline = Some(now + TYPING_SETTLE);
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.clear();
                    }
                    self.schedule_redraw();
                } else {
                    self.bench_code_open(event_loop);
                }
            }
        }
    }

    /// `--bench typing`, from `about_to_wait`: once the deadline passes,
    /// gives up on the editor (no shell integration, or blocks off) or
    /// injects the next key into the input editor or the PTY. The key's
    /// arrival here is the start of the measured latency.
    pub(super) fn bench_typing_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(typing) = self.bench.as_mut().and_then(|r| r.typing.as_mut()) else {
            return;
        };
        if typing.deadline.is_none_or(|d| now < d) {
            return;
        }
        typing.deadline = None;
        if matches!(
            typing.phase,
            TypingPhase::CodeOpen | TypingPhase::Code | TypingPhase::CodeIdle
        ) {
            self.bench_code_tick(now, event_loop);
            return;
        }
        if typing.phase == TypingPhase::WaitEditor {
            log::warn!(
                "bench: no input editor after {} s (shell integration or blocks off), measuring classic mode only",
                TYPING_EDITOR_TIMEOUT.as_secs()
            );
            typing.phase = TypingPhase::Classic;
            typing.deadline = Some(now + TYPING_SETTLE);
            self.schedule_redraw();
            return;
        }
        if typing.pending.is_some() {
            return;
        }
        let at = Instant::now();
        let Some(&key) = typing.keys.get(typing.next) else {
            return;
        };
        typing.next += 1;
        let phase = typing.phase;
        typing.pending = Some((at, phase == TypingPhase::Editor));
        if phase == TypingPhase::Editor {
            if let Some(tab) = self.tabs.active_mut() {
                match key {
                    BenchKey::Char(c) => tab.editor.insert_str(c.encode_utf8(&mut [0; 4])),
                    BenchKey::Backspace => {
                        tab.editor.backspace();
                    }
                }
            }
            self.schedule_redraw();
        } else {
            let Some(session) = self.active_session() else {
                return;
            };
            match key {
                BenchKey::Char(c) => session.write(c.encode_utf8(&mut [0; 4]).as_bytes()),
                BenchKey::Backspace => session.write(b"\x7f"),
            }
            self.scroll_viewport(Scroll::Bottom);
        }
    }

    /// Ends `--bench`: writes the report, logs it and exits.
    pub(super) fn finish_bench(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(run), Some(renderer), Some(tab)) =
            (&self.bench, &self.renderer, self.tabs.active())
        else {
            return;
        };
        let seconds = run.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
        let empty = FrameStats::default();
        let stats = renderer.stats().unwrap_or(&empty);
        let (adapter, backend) = renderer.adapter();
        let size = tab.session.size();
        let raster = renderer.raster_stats();
        let bytes = if run.file.is_some() { BENCH_BYTES } else { 0 };
        let report = BenchReport {
            kind: run.kind,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            os: std::env::consts::OS.to_owned(),
            adapter: adapter.to_owned(),
            backend,
            present_mode: format!("{:?}", renderer.present_mode()),
            grid: [size.cols, size.rows],
            bytes,
            seconds,
            mb_per_s: if seconds > 0.0 {
                bytes as f64 / 1e6 / seconds
            } else {
                0.0
            },
            frames: stats.len(),
            frame_mean_ms: bench::ms(stats.mean()),
            frame_p99_ms: bench::ms(stats.p99()),
            frame_max_ms: bench::ms(stats.max()),
            builtin_box_drawing: self.settings.config.font.builtin_box_drawing,
            raster_builtin_us: raster.builtin.mean_us(),
            raster_font_us: raster.font.mean_us(),
            first_frame_ms: self.first_frame.map_or(0.0, bench::ms),
            key_to_present_editor_ms_mean: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.editor.mean())),
            key_to_present_editor_ms_p99: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.editor.p99())),
            key_to_present_classic_ms_mean: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.classic.mean())),
            key_to_present_classic_ms_p99: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.classic.p99())),
            code: run.typing.as_ref().and_then(|t| t.code.report()),
            diff: run.typing.as_ref().and_then(|t| t.code.diff_report()),
            files: run
                .files
                .as_ref()
                .map(bench_files::FilesRun::finished_report),
            session: run
                .session
                .as_ref()
                .zip(run.file.as_deref())
                .map(|(_, file)| {
                    let mut session = crate::bench_session::SessionBenchReport {
                        restore_first_frame_ms: self.first_frame.map_or(0.0, bench::ms),
                        ui_frame_p99_during_save_ms: bench::ms(stats.p99()),
                        ..Default::default()
                    };
                    log::info!("bench: snapshots and scanner throughput (no window)…");
                    crate::bench_session::measure(file, &mut session);
                    session
                }),
            perf: run.perf.as_ref().map(bench_perf::PerfRun::finished_report),
            api: run.api.as_ref().map(|a| a.report.clone()),
            project: run.project.as_ref().map(|p| p.report.clone()),
            workspace: run.workspace.as_ref().map(|p| p.report.clone()),
            #[cfg(feature = "sql")]
            sql: run.sql.as_ref().map(|p| p.report.clone()),
            ssh: run.ssh.as_ref().map(|s| s.report.clone()),
            extensions: run.extensions.as_ref().map(|r| r.finished_report()),
            interact: run
                .interact
                .as_ref()
                .map(bench_interact::InteractRun::finished_report),
            scm: run.scm.as_ref().map(bench_scm::ScmRun::finished_report),
            remote: run.remote.as_ref().map(|r| r.report.clone()),
        };
        match report.write() {
            Ok(path) => log::info!("bench report written to {}", path.display()),
            Err(err) => log::error!("failed to write bench report: {err}"),
        }
        match serde_json::to_string(&report) {
            Ok(json) => log::info!("bench: {json}"),
            Err(err) => log::error!("failed to serialize bench report: {err}"),
        }
        for tab in self.tabs.tabs_mut() {
            tab.session.kill();
        }
        event_loop.exit();
    }
}
