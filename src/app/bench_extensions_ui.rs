//! Drives `xlr8 --bench extensions` (SPEC 42): with every extension off,
//! turns each one on, uses it and turns it off, with a sample at each step,
//! and then does it all again [`CYCLES`] times.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::{App, Prompt, bench_ssh_ui};
use crate::bench;
use crate::bench_api;
use crate::bench_extensions::{
    CYCLES, ExtensionReport, ExtensionsBench, ExtensionsBenchReport, RUST_FILE, SCRIPT_FILE, Sample,
};
use crate::bench_remote::{self, Client};
use crate::event::TabId;
use crate::extensions::{ExtensionId, ExtensionSet, threads, usage};
use crate::lsp::protocol::{LspLanguage, ServerState};
use crate::ui::api::window::Run;
use crate::ui::sidebar::ToolsTab;
use crate::ui::viewer::TabView;
use crate::utilities::UtilityKind;

/// After the first frame, for the shell and the background work of the start.
const FIRST_SETTLE: Duration = Duration::from_secs(8);
/// Between a change and its sample.
const SETTLE: Duration = Duration::from_secs(2);
/// WebView2 gives its memory back little by little.
const PANEL_SETTLE: Duration = Duration::from_secs(10);
/// What each sample looks at.
const WINDOW: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);
const WARM_FRAMES: usize = 300;
/// Gives up on using an extension, or on its end.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Off,
    On,
    InUse,
    /// The browser, with its panel closed.
    PanelClosed,
    /// And open again.
    Reopened,
    OffAgain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    FirstFrame,
    /// Frames until the driver has what it allocates only once.
    Warm(usize),
    Settle(Stage),
    Measure(Stage),
    /// It was asked for something and has to answer.
    Using,
    Ending,
    /// Off again in a cycle.
    Rest,
    Done,
}

/// How the use of an extension goes.
enum Use {
    Waiting,
    Ready,
    Missing(String),
}

pub(super) struct ExtensionsRun {
    data: ExtensionsBench,
    phase: Phase,
    pub(super) deadline: Option<Instant>,
    /// When the phase began, and the CPU time then.
    since: Instant,
    cpu_ms: f64,
    /// Frames drawn since the phase began.
    pub(super) redraws: usize,
    /// The ones to measure, and which one it is at.
    ids: Vec<ExtensionId>,
    index: usize,
    /// 0 with the samples, then up to [`CYCLES`].
    cycle: usize,
    report: Vec<ExtensionReport>,
    client: Option<Client>,
    /// The utilities opened so far.
    opened: usize,
    /// What the page had answered when its panel closed.
    page_requests: usize,
}

impl ExtensionsRun {
    pub(super) fn new(data: ExtensionsBench, which: ExtensionSet) -> Self {
        let ids = ExtensionId::ALL.iter().copied();
        Self {
            data,
            ids: ids.filter(|&id| which.contains(id)).collect(),
            phase: Phase::FirstFrame,
            deadline: None,
            since: Instant::now(),
            cpu_ms: 0.0,
            redraws: 0,
            index: 0,
            cycle: 0,
            report: Vec::new(),
            client: None,
            opened: 0,
            page_requests: 0,
        }
    }

    pub(super) fn finished_report(&self) -> ExtensionsBenchReport {
        ExtensionsBenchReport {
            extensions: self.report.clone(),
        }
    }

    fn ssh_dir(&self) -> PathBuf {
        self.data.project.join("home")
    }
}

impl App {
    /// Called from `about_to_wait`.
    pub(super) fn bench_extensions_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(mut run) = self.bench.as_mut().and_then(|b| b.extensions.take()) else {
            return;
        };
        if run.phase != Phase::Done && run.deadline.is_none_or(|at| now >= at) {
            self.bench_extensions_step(&mut run, now);
        }
        // The last one ended: only once.
        let done = run.phase == Phase::Done && run.deadline.take().is_some();
        if done {
            run.data.remove();
        }
        if let Some(bench) = &mut self.bench {
            bench.extensions = Some(run);
        }
        if done {
            self.finish_bench(event_loop);
        }
    }

    fn bench_extensions_step(&mut self, run: &mut ExtensionsRun, now: Instant) {
        let Some(&id) = run.ids.get(run.index) else {
            run.phase = Phase::Done;
            return;
        };
        let late = now.duration_since(run.since) > TIMEOUT;
        let (next, wait) = match run.phase {
            Phase::Done => return,
            Phase::FirstFrame if self.first_frame.is_none() => (Phase::FirstFrame, POLL),
            Phase::FirstFrame => (Phase::Warm(0), FIRST_SETTLE),
            Phase::Warm(WARM_FRAMES) => (Phase::Settle(Stage::Off), SETTLE),
            Phase::Warm(frames) => {
                self.schedule_redraw();
                (Phase::Warm(frames + 1), POLL)
            }
            Phase::Settle(stage) => (Phase::Measure(stage), WINDOW),
            Phase::Measure(stage) => {
                let sample = self.bench_extension_sample(id, run, now);
                log::info!("bench extensions: {} {stage:?} {sample:?}", id.spec().key);
                match stage {
                    Stage::Off => {
                        run.report.push(ExtensionReport {
                            key: id.spec().key,
                            off: sample,
                            ..ExtensionReport::default()
                        });
                        self.set_extension(id, true);
                        (Phase::Settle(Stage::On), SETTLE)
                    }
                    Stage::On => {
                        run.last().on_unused = sample;
                        self.bench_extension_use(id, run);
                        (Phase::Using, POLL)
                    }
                    Stage::InUse => {
                        run.last().in_use = Some(sample);
                        if id == ExtensionId::Browser {
                            run.page_requests = run.data.page_requests.load(Ordering::Relaxed);
                            self.close_browser_panel();
                            (Phase::Settle(Stage::PanelClosed), PANEL_SETTLE)
                        } else {
                            self.bench_extension_end(id, run);
                            (Phase::Ending, POLL)
                        }
                    }
                    Stage::PanelClosed => {
                        run.last().panel_closed = Some(sample);
                        self.open_tools(ToolsTab::Browser);
                        (Phase::Settle(Stage::Reopened), SETTLE)
                    }
                    Stage::Reopened => {
                        let requests = run.data.page_requests.load(Ordering::Relaxed);
                        run.last().page_reloaded = Some(requests != run.page_requests);
                        self.bench_extension_end(id, run);
                        (Phase::Ending, POLL)
                    }
                    Stage::OffAgain => {
                        run.last().off_again = sample;
                        run.cycle = 1;
                        self.bench_extension_cycle(id, run)
                    }
                }
            }
            Phase::Using => {
                let mut state = self.bench_extension_state(id, run);
                if late && matches!(state, Use::Waiting) {
                    state = Use::Missing(format!("{} did not answer", id.spec().name));
                }
                match state {
                    Use::Waiting => (Phase::Using, POLL),
                    Use::Ready if run.cycle == 0 => (Phase::Settle(Stage::InUse), SETTLE),
                    Use::Ready => {
                        self.bench_extension_end(id, run);
                        (Phase::Ending, POLL)
                    }
                    Use::Missing(what) => {
                        log::error!("bench extensions: {what}");
                        run.last().missing = Some(what);
                        self.bench_extension_end(id, run);
                        (Phase::Ending, POLL)
                    }
                }
            }
            Phase::Ending => {
                let ended = !self.extension_on(id) && threads::live(id) == 0;
                if !ended && !late {
                    (Phase::Ending, POLL)
                } else {
                    if !ended {
                        log::error!("bench extensions: {} does not end", id.spec().key);
                    }
                    self.bench_extension_tidy();
                    match run.cycle {
                        0 => (Phase::Settle(Stage::OffAgain), SETTLE),
                        _ => (Phase::Rest, SETTLE),
                    }
                }
            }
            Phase::Rest => {
                let rss = bench::sample_process_metrics().rss_bytes;
                run.last().cycles_rss_bytes.push(rss);
                run.cycle += 1;
                self.bench_extension_cycle(id, run)
            }
        };
        if next != run.phase {
            run.since = now;
            run.redraws = 0;
            run.cpu_ms = bench::sample_process_metrics().cpu_ms;
        }
        run.phase = next;
        run.deadline = Some(now + wait);
    }

    /// Starts the cycle that `run` says, or goes on with the next extension.
    fn bench_extension_cycle(
        &mut self,
        id: ExtensionId,
        run: &mut ExtensionsRun,
    ) -> (Phase, Duration) {
        let report = run.last();
        if report.missing.is_none() && run.cycle <= CYCLES {
            self.set_extension(id, true);
            self.bench_extension_use(id, run);
            return (Phase::Using, POLL);
        }
        let report = run.last();
        if let [_, second, .., last] = report.cycles_rss_bytes[..] {
            report.cycles_rss_growth_bytes = Some(last as i64 - second as i64);
        }
        run.cycle = 0;
        run.index += 1;
        (Phase::Settle(Stage::Off), SETTLE)
    }

    fn bench_extension_sample(&self, id: ExtensionId, run: &ExtensionsRun, now: Instant) -> Sample {
        let process = bench::sample_process_metrics();
        let window_ms = bench::ms(now.duration_since(run.since)).max(1.0);
        // Not while it measures: this one lists every process.
        let measured = usage::measure(self.extensions_known());
        let of = measured.of(id);
        Sample {
            rss_bytes: process.rss_bytes,
            threads: process.threads,
            own_threads: of.threads,
            processes: of.processes.len(),
            processes_rss_bytes: of.processes.iter().filter_map(|p| p.rss_bytes).sum(),
            cpu_pct: (process.cpu_ms - run.cpu_ms).max(0.0) / window_ms * 100.0,
            redraws: run.redraws,
        }
    }

    /// Asks `id` for the most usual thing it does.
    fn bench_extension_use(&mut self, id: ExtensionId, run: &mut ExtensionsRun) {
        match id {
            // Their windows open once the panel has read its files.
            ExtensionId::Api => self.api_open_panel(),
            ExtensionId::Sql => {
                #[cfg(feature = "sql")]
                self.sql_open_panel();
            }
            ExtensionId::Browser => self.open_url_in_panel(run.data.page.clone()),
            ExtensionId::Remote => {
                if let Some((book, key)) = bench_remote::paired_book()
                    && let Some(port) = self.remote_bench_server(book)
                {
                    let origin = crate::remote::WEB_ORIGIN.to_owned();
                    run.client = bench_remote::connect(port, origin, &key).ok();
                }
            }
            ExtensionId::Ssh => {
                let dir = run.ssh_dir();
                if let Some((sh, bash)) = bench_ssh_ui::shells()
                    && bench_ssh_ui::prepare(&dir).is_ok()
                {
                    let (profile, launch) = bench_ssh_ui::launch(&dir, &sh, &bash, true);
                    self.ssh_bench_spawn(profile, launch);
                }
            }
            ExtensionId::LanguageServers => self.open_file(run.data.project.join(RUST_FILE)),
            ExtensionId::Linters => self.open_file(run.data.project.join(SCRIPT_FILE)),
            ExtensionId::AiCommit => self.ai_ask_key_status(),
            ExtensionId::Utilities => run.opened = 0,
        }
    }

    /// Whether what [`Self::bench_extension_use`] asked for is there.
    fn bench_extension_state(&mut self, id: ExtensionId, run: &mut ExtensionsRun) -> Use {
        let ready = match id {
            ExtensionId::Api => {
                let window = self.api_active();
                let state = window.and_then(|tab| Some((tab, self.bench_api_run(tab)?)));
                match state {
                    Some((_, Run::Done(_))) => true,
                    Some((tab, sent)) => {
                        if sent.in_flight().is_none() {
                            self.api_send(tab);
                        }
                        false
                    }
                    None => {
                        if self.sidebar.api.rows.len() >= bench_api::ENDPOINTS {
                            self.api_open_endpoint(&run.data.api.big);
                        }
                        false
                    }
                }
            }
            #[cfg(feature = "sql")]
            ExtensionId::Sql => self.bench_sql_done(),
            #[cfg(not(feature = "sql"))]
            ExtensionId::Sql => true,
            ExtensionId::Browser => {
                if let Some(why) = &self.browser.unavailable {
                    return Use::Missing(why.clone());
                }
                self.web.is_some() && !self.browser.page.loading
            }
            ExtensionId::Remote => run.client.as_ref().is_some_and(Client::connected),
            ExtensionId::Ssh => match self.bench_ssh_tab() {
                Some(tab) => self.ssh_bench_ready(tab),
                // Its tab may not be there yet.
                None if bench_ssh_ui::shells().is_some() => false,
                None => return Use::Missing("sh".to_owned()),
            },
            ExtensionId::LanguageServers => {
                let down = |state: &ServerState| {
                    !matches!(state, ServerState::Starting | ServerState::Ready)
                };
                if self.lsp_statuses.values().any(|(_, state)| down(state)) {
                    return Use::Missing("rust-analyzer".to_owned());
                }
                self.lsp_is_language_ready(LspLanguage::Rust)
            }
            ExtensionId::Linters => return self.bench_linter_state(),
            ExtensionId::AiCommit => self.ai_key_status.is_some(),
            ExtensionId::Utilities => {
                if let Some(&kind) = UtilityKind::ALL.get(run.opened) {
                    self.open_utility(kind);
                    run.opened += 1;
                    false
                } else {
                    true
                }
            }
        };
        if ready { Use::Ready } else { Use::Waiting }
    }

    fn bench_api_run(&self, tab: TabId) -> Option<&Run> {
        match &self.tabs.get(tab)?.view {
            TabView::Api(window) => Some(&window.run),
            _ => None,
        }
    }

    #[cfg(feature = "sql")]
    fn bench_sql_done(&mut self) -> bool {
        use crate::ui::sql::window::Target;
        let tab = self.sql_active().and_then(|tab| self.tabs.get(tab));
        if let Some(tab) = tab {
            return match &tab.view {
                TabView::Sql(window) => window.result.is_some() && !window.running(),
                _ => false,
            };
        }
        if self.sql.state.as_ref().is_some_and(|s| s.loaded) {
            let first = Target::Saved(format!("{:016x}", 0));
            self.sql_open_window(first, "SELECT * FROM big".to_owned());
            if let Some(tab) = self.sql_active() {
                self.sql_run(tab, true);
            }
        }
        false
    }

    fn bench_ssh_tab(&self) -> Option<TabId> {
        let mut tabs = self.tabs.tabs().iter();
        Some(tabs.find(|t| t.profile.ssh.is_some())?.id)
    }

    /// Runs Biome once the file is open, and waits for it.
    fn bench_linter_state(&mut self) -> Use {
        let Some(view) = self.active_file_view() else {
            return Use::Waiting;
        };
        if !view.is_loaded() || view.cli_linting {
            return Use::Waiting;
        }
        if view.cli_lint_request == 0 {
            self.editor_run_linter();
            return Use::Waiting;
        }
        match view.cli_diagnostics.is_empty() {
            true => Use::Missing("Biome".to_owned()),
            false => Use::Ready,
        }
    }

    /// Turns `id` off as its switch does, with everything it has open.
    fn bench_extension_end(&mut self, id: ExtensionId, run: &mut ExtensionsRun) {
        run.client = None;
        self.turn_extension_off(id);
    }

    /// Closes what is left: the windows that belong to the terminal and to
    /// the editor, not to the extension.
    fn bench_extension_tidy(&mut self) {
        let left = |tab: &&crate::tabs::Tab| {
            matches!(tab.view, TabView::File(_)) || tab.profile.ssh.is_some()
        };
        let left: Vec<TabId> = self.tabs.tabs().iter().filter(left).map(|t| t.id).collect();
        self.pending_force_closes.extend(left);
        self.close_panel(crate::ui::sidebar::SidebarSection::Files);
        self.prompt = Prompt::None;
        self.schedule_redraw();
    }
}

impl ExtensionsRun {
    /// The report of the extension that is measured.
    fn last(&mut self) -> &mut ExtensionReport {
        if self.report.is_empty() {
            self.report.push(ExtensionReport::default());
        }
        let last = self.report.len() - 1;
        &mut self.report[last]
    }
}
