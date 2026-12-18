//! The phases of `xlr8 --bench remote` (SPEC 29), one after the other in the
//! real window: idle samples, the 100 MB dump without a client, with a fast
//! one and with one that stops reading, the echo of 500 keys, and what is
//! left after stopping.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::App;
use crate::bench::{self, FrameStats};
use crate::bench_remote::{self, Client, Command, Dump, RemoteBenchReport, Sample};
use crate::session::{Launch, TermSession};
use crate::shell::profiles::Profile;
use crate::tabs::Tab;

const SETTLE: Duration = Duration::from_secs(6);
const IDLE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The first dump (started with the window) runs: no client.
    DumpAlone,
    Settle,
    IdleOff,
    IdleOn,
    Connecting,
    IdleWatching,
    DumpFast,
    Reconnecting,
    DumpBlocked,
    ShellStarting,
    Echo,
    IdleStopped,
}

pub struct RemoteRun {
    phase: Phase,
    pub deadline: Option<Instant>,
    client: Option<Client>,
    key: Vec<u8>,
    port: u16,
    /// Frames recorded when the phase began.
    mark: usize,
    started: Option<Instant>,
    pub report: RemoteBenchReport,
    pub finished: bool,
}

impl RemoteRun {
    pub fn new() -> Self {
        Self {
            phase: Phase::DumpAlone,
            deadline: None,
            client: None,
            key: Vec::new(),
            port: 0,
            mark: 0,
            started: None,
            report: RemoteBenchReport::default(),
            finished: false,
        }
    }
}

impl App {
    fn remote_run_state(&mut self) -> Option<&mut RemoteRun> {
        self.bench.as_mut().and_then(|r| r.remote.as_mut())
    }

    fn frames_since(&self, mark: usize) -> FrameStats {
        self.renderer
            .as_ref()
            .and_then(|r| r.stats())
            .map_or_else(FrameStats::default, |s| s.since(mark))
    }

    fn frame_count(&self) -> usize {
        self.renderer
            .as_ref()
            .and_then(|r| r.stats())
            .map_or(0, FrameStats::len)
    }

    fn remote_sample(&mut self) -> Sample {
        let mark = self.remote_run_state().map_or(0, |r| r.mark);
        let redraws = self.frame_count().saturating_sub(mark);
        let process = bench::sample_process_metrics();
        Sample {
            threads: process.threads,
            rss_bytes: process.rss_bytes,
            redraws,
        }
    }

    /// Moves to `phase`, to be looked at in `after`.
    fn remote_phase(&mut self, phase: Phase, after: Duration) {
        let mark = self.frame_count();
        if let Some(run) = self.remote_run_state() {
            run.phase = phase;
            run.mark = mark;
            run.deadline = Some(Instant::now() + after);
        }
    }

    /// Replaces the active tab with one running `launch`.
    fn remote_bench_tab(&mut self, launch: Launch, profile: Profile) -> Option<u64> {
        let old = self.tabs.active_id();
        let id = self.tabs.allocate_id();
        let size = self.current_term_size();
        let session =
            match TermSession::spawn(id, launch, size, self.proxy.clone(), &self.settings.config) {
                Ok(session) => session,
                Err(err) => {
                    log::error!("bench remote: cannot start a terminal: {err}");
                    return None;
                }
            };
        let mut tab = Tab::new(id, session, profile, None);
        tab.group = self.current_group();
        self.tabs.push_and_activate(tab);
        if let Some(old) = old
            && let Some((mut gone, _)) = self.tabs.close(old)
        {
            gone.session.kill();
        }
        self.tidy_groups();
        self.relayout();
        Some(id.0)
    }

    fn remote_dump(&mut self, phase: Phase, file: PathBuf) {
        let launch = Launch::classic(bench::command(&file));
        let profile = Profile::detected("bench", PathBuf::from("bench"));
        let Some(tab) = self.remote_bench_tab(launch, profile) else {
            return;
        };
        let mark = self.frame_count();
        if let Some(run) = self.remote_run_state() {
            run.phase = phase;
            run.mark = mark;
            run.started = Some(Instant::now());
            run.deadline = None;
            if let Some(client) = &run.client {
                client.send(Command::Block(false));
                client.send(Command::Open(tab));
                if phase == Phase::DumpBlocked {
                    // Lets the snapshot request go out before going deaf.
                    std::thread::sleep(Duration::from_millis(100));
                    client.send(Command::Block(true));
                }
            }
        }
    }

    /// A dump's sentinel arrived. `false` when this is not `--bench remote`.
    pub(super) fn bench_remote_dump_done(&mut self) -> bool {
        let Some((phase, mark, started, file)) = self.bench.as_ref().and_then(|b| {
            let run = b.remote.as_ref()?;
            let started = run.started.or(b.started)?;
            Some((run.phase, run.mark, started, b.file.clone()?))
        }) else {
            return false;
        };
        let dump = Dump {
            mb_per_s: bench::BENCH_BYTES as f64 / 1e6 / started.elapsed().as_secs_f64(),
            frame_p99_ms: bench::ms(self.frames_since(mark).p99()),
        };
        log::info!("bench remote: {phase:?} {:.3} MB/s", dump.mb_per_s);
        match phase {
            Phase::DumpAlone => {
                if let Some(run) = self.remote_run_state() {
                    run.report.dump_without_client = dump;
                }
                // A quiet shell for the idle samples.
                let launch = self.startup_launch();
                self.remote_bench_tab(launch.0, launch.2);
                self.remote_phase(Phase::Settle, SETTLE);
            }
            Phase::DumpFast => {
                if let Some(run) = self.remote_run_state() {
                    run.report.dump_fast_client = dump;
                }
                self.remote_dump(Phase::DumpBlocked, file);
            }
            Phase::DumpBlocked => {
                if let Some(run) = self.remote_run_state() {
                    run.report.dump_blocked_client = dump;
                    if let Some(client) = &run.client {
                        client.send(Command::Block(false));
                    }
                }
                let launch = self.startup_launch();
                if self.remote_bench_tab(launch.0, launch.2).is_some() {
                    // The server drops a client that stopped reading: the
                    // echo uses a new one.
                    let origin = crate::remote::WEB_ORIGIN.to_owned();
                    if let Some(run) = self.remote_run_state() {
                        run.client = bench_remote::connect(run.port, origin, &run.key).ok();
                    }
                    self.remote_phase(Phase::Reconnecting, SETTLE);
                }
            }
            _ => {}
        }
        true
    }

    /// Called from `about_to_wait`. Returns when to run again.
    pub(super) fn bench_remote_tick(
        &mut self,
        now: Instant,
        event_loop: &ActiveEventLoop,
    ) -> Option<Instant> {
        let (phase, deadline) = {
            let run = self.bench.as_ref()?.remote.as_ref()?;
            (run.phase, run.deadline?)
        };
        if now < deadline {
            return Some(deadline);
        }
        let tab = self.tabs.active_id().map_or(0, |id| id.0);
        match phase {
            Phase::DumpAlone | Phase::DumpFast | Phase::DumpBlocked => {}
            Phase::Settle => self.remote_phase(Phase::IdleOff, IDLE),
            Phase::IdleOff => {
                let sample = self.remote_sample();
                let Some((book, key)) = bench_remote::paired_book() else {
                    log::error!("bench remote: cannot make a key");
                    event_loop.exit();
                    return None;
                };
                let port = self.remote_bench_server(book);
                let run = self.remote_run_state()?;
                run.report.off = sample;
                run.key = key;
                match port {
                    Some(port) => run.port = port,
                    None => {
                        event_loop.exit();
                        return None;
                    }
                }
                self.remote_phase(Phase::IdleOn, IDLE);
            }
            Phase::IdleOn => {
                let sample = self.remote_sample();
                let run = self.remote_run_state()?;
                run.report.on_idle = sample;
                let origin = crate::remote::WEB_ORIGIN.to_owned();
                run.client = bench_remote::connect(run.port, origin, &run.key).ok();
                self.remote_phase(Phase::Connecting, POLL);
            }
            Phase::Connecting => {
                let run = self.remote_run_state()?;
                if run.client.as_ref().is_some_and(Client::connected) {
                    if let Some(client) = &run.client {
                        client.send(Command::Open(tab));
                    }
                    self.remote_phase(Phase::IdleWatching, IDLE);
                } else {
                    run.deadline = Some(now + POLL);
                }
            }
            Phase::IdleWatching => {
                let sample = self.remote_sample();
                self.remote_run_state()?.report.watching_idle = sample;
                let file = self.bench.as_ref()?.file.clone()?;
                self.remote_dump(Phase::DumpFast, file);
            }
            Phase::Reconnecting => {
                let run = self.remote_run_state()?;
                if run.client.as_ref().is_some_and(Client::connected) {
                    self.remote_phase(Phase::ShellStarting, POLL);
                } else {
                    run.deadline = Some(now + POLL);
                }
            }
            Phase::ShellStarting => {
                let run = self.remote_run_state()?;
                if let Some(client) = &run.client {
                    client.send(Command::Open(tab));
                    client.send(Command::Echo(tab));
                }
                self.remote_phase(Phase::Echo, POLL);
            }
            Phase::Echo => {
                let run = self.remote_run_state()?;
                match run.client.as_ref().and_then(Client::take_echo) {
                    Some(mut times) => {
                        times.sort_unstable();
                        let p99 = times
                            .get(times.len().saturating_sub(1) * 99 / 100)
                            .copied()
                            .unwrap_or_default();
                        run.report.echo_ms_p99 = bench::ms(p99);
                        log::info!(
                            "bench remote: {} bytes received",
                            run.client.as_ref().map_or(0, Client::received)
                        );
                        run.client = None;
                        self.remote = None;
                        self.remote_phase(Phase::IdleStopped, IDLE);
                    }
                    None => run.deadline = Some(now + POLL),
                }
            }
            Phase::IdleStopped => {
                let sample = self.remote_sample();
                let run = self.remote_run_state()?;
                run.report.stopped = sample;
                run.deadline = None;
                run.finished = true;
                self.finish_bench(event_loop);
            }
        }
        self.bench.as_ref()?.remote.as_ref()?.deadline
    }
}
