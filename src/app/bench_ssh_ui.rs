//! Drives `xlr8 --bench ssh` (SPEC 36) without a server: 200 generated hosts
//! in a temporary home, and a fake `ssh` that runs the remote command with
//! the local `sh`. Measures the config read, the profile menu, the time to
//! the first remote prompt, frames with four SSH tabs printing and the
//! memory once they are closed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use portable_pty::CommandBuilder;
use winit::event_loop::ActiveEventLoop;

use super::tabs_ui::SpawnSlot;
use super::{App, Prompt};
use crate::bench::{self, FrameStats, SshBenchReport};
use crate::event::TabId;
use crate::session::Launch;
use crate::shell::profiles::Profile;
use crate::ssh::session::SshLaunch;
use crate::ssh::{SshTarget, bootstrap, command, config_file};

const SETTLE: Duration = Duration::from_secs(6);
const POLL: Duration = Duration::from_millis(2);
const TEN: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(500);
const FLOOD: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(60);
const HOSTS: usize = 200;
const TABS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Settle,
    /// The same shell without `ssh`, for comparison.
    Local,
    /// The comparison tab closes: a close shuts the open menu.
    LocalClosed,
    Menu,
    Boot,
    MoreTabs,
    Flood,
    Closing,
    Done,
}

#[derive(Debug)]
pub(super) struct SshRun {
    phase: Phase,
    pub(super) deadline: Option<Instant>,
    since: Instant,
    mark: usize,
    idle_rss: u64,
    dir: PathBuf,
    tabs: Vec<TabId>,
    pub(super) report: SshBenchReport,
}

impl SshRun {
    pub(super) fn new() -> Self {
        Self {
            phase: Phase::WaitFirstFrame,
            deadline: None,
            since: Instant::now(),
            mark: 0,
            idle_rss: 0,
            dir: std::env::temp_dir().join(format!("xlr8-bench-ssh-{}", std::process::id())),
            tabs: Vec::new(),
            report: SshBenchReport::default(),
        }
    }
}

/// A home with 200 hosts in `~/.ssh/config` and three `Include`s, and the
/// fake `ssh`.
pub(super) fn prepare(dir: &Path) -> std::io::Result<()> {
    let ssh = dir.join(".ssh");
    std::fs::create_dir_all(&ssh)?;
    let mut main = "Include one two three\n".to_owned();
    let mut included = [String::new(), String::new(), String::new()];
    for i in 0..HOSTS {
        let block = format!(
            "Host box{i:03}\n  HostName 10.0.0.{}\n  User bench\n",
            i % 250
        );
        match i % 4 {
            0 => main.push_str(&block),
            n => included[n - 1].push_str(&block),
        }
    }
    std::fs::write(ssh.join("config"), main)?;
    for (name, text) in ["one", "two", "three"].iter().zip(included) {
        std::fs::write(ssh.join(name), text)?;
    }
    std::fs::write(
        dir.join("fake-ssh.sh"),
        "for a; do last=$a; done\nexec /bin/sh -c \"$last\"\n",
    )
}

/// `sh` and the POSIX path of `bash`: Git Bash's on Windows.
pub(super) fn shells() -> Option<(PathBuf, String)> {
    #[cfg(windows)]
    {
        let found = crate::shell::detect::detect(&crate::shell::detect::RealSystem)
            .into_iter()
            .find(|p| p.name == "Git Bash")?;
        let sh = found.command.with_file_name("sh.exe");
        sh.is_file().then(|| (sh, "/usr/bin/bash".to_owned()))
    }
    #[cfg(not(windows))]
    {
        let bash = ["/bin/bash", "/usr/bin/bash"]
            .into_iter()
            .find(|path| Path::new(path).is_file())?;
        Some((PathBuf::from("/bin/sh"), bash.to_owned()))
    }
}

fn posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A tab whose «host» is this machine; `integrate` with the bootstrap, else
/// the bare shell to compare with.
pub(super) fn launch(dir: &Path, sh: &Path, bash: &str, integrate: bool) -> (Profile, Launch) {
    let target = SshTarget {
        host: "bench".to_owned(),
        ..SshTarget::default()
    };
    let remote = Some(if integrate {
        bootstrap::command(None, false)
    } else {
        "exec \"$SHELL\" -l".to_owned()
    });
    let mut cmd = CommandBuilder::new(sh);
    cmd.arg(posix(&dir.join("fake-ssh.sh")));
    cmd.args(command::args(&target, remote.as_deref()));
    cmd.env("TERM", "xterm-256color");
    cmd.env("HOME", posix(dir));
    cmd.env("SHELL", bash);
    cmd.env_remove("ZDOTDIR");
    cmd.cwd(dir);
    let profile = Profile {
        ssh: Some(Box::new(target.clone())),
        ..Profile::detected("bench", sh.to_path_buf())
    };
    let launch = Launch {
        nonce: if integrate {
            crate::shell::integration::new_nonce()
        } else {
            String::new()
        },
        ssh: Some(Box::new(SshLaunch {
            profile: "bench".to_owned(),
            target,
            integrate,
            program: Some(posix(sh)),
        })),
        ..Launch::classic(cmd)
    };
    (profile, launch)
}

impl App {
    pub(super) fn ssh_bench_spawn(&mut self, profile: Profile, launch: Launch) -> TabId {
        let slot = SpawnSlot {
            index: self.tabs.tabs().len(),
            custom_title: None,
        };
        self.spawn_launch_at(profile, launch, slot)
    }

    /// Whether the tab is up and its shell reported a prompt.
    pub(super) fn ssh_bench_ready(&self, id: TabId) -> bool {
        self.tabs.get(id).is_some_and(|tab| {
            tab.session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_integrated()
        })
    }

    /// Whether the bare shell of the comparison drew its prompt.
    fn ssh_bench_prompted(&self, id: TabId) -> bool {
        self.tabs.get(id).is_some_and(|tab| {
            crate::ssh::auth::cursor_line(&tab.session.term().lock())
                .trim_end()
                .ends_with('$')
        })
    }

    fn ssh_bench_frames(&self) -> usize {
        self.renderer
            .as_ref()
            .and_then(crate::renderer::Renderer::stats)
            .map_or(0, FrameStats::len)
    }

    pub(super) fn bench_ssh_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(mut run) = self.bench.as_mut().and_then(|b| b.ssh.take()) else {
            return;
        };
        if run.phase == Phase::Done || run.deadline.is_some_and(|at| now < at) {
            if let Some(bench) = &mut self.bench {
                bench.ssh = Some(run);
            }
            return;
        }
        let elapsed = now.duration_since(run.since);
        let phase = run.phase;
        let mut wait = POLL;
        let shell = shells();
        let timed_out = elapsed > TIMEOUT && phase != Phase::WaitFirstFrame;
        match phase {
            _ if timed_out => {
                log::error!("bench ssh: timed out in {phase:?}");
                run.phase = Phase::Done;
            }
            Phase::Done => {}
            Phase::WaitFirstFrame => {
                if self.first_frame.is_some() {
                    run.phase = Phase::Settle;
                    wait = SETTLE;
                }
            }
            Phase::Settle => {
                run.idle_rss = bench::sample_process_metrics().rss_bytes;
                if let Err(err) = prepare(&run.dir) {
                    log::error!("bench ssh: cannot prepare {}: {err}", run.dir.display());
                    run.phase = Phase::Done;
                } else {
                    let started = Instant::now();
                    let hosts = config_file::read_hosts(&run.dir);
                    run.report.ssh_config_parse_ms = bench::ms(started.elapsed());
                    run.report.hosts = hosts.len();
                    // Again with the files already in the system's cache,
                    // as a real `~/.ssh/config` is.
                    let started = Instant::now();
                    std::hint::black_box(config_file::read_hosts(&run.dir));
                    run.report.ssh_config_parse_cached_ms = bench::ms(started.elapsed());
                    if let Some((sh, bash)) = &shell {
                        let (profile, launch) = launch(&run.dir, sh, bash, false);
                        run.tabs = vec![self.ssh_bench_spawn(profile, launch)];
                        run.phase = Phase::Local;
                    } else {
                        run.report.skipped = Some("no sh: the SSH tabs were not run".to_owned());
                        self.home_dir = Some(run.dir.clone());
                        self.open_profile_menu(None);
                        run.phase = Phase::Menu;
                    }
                }
            }
            Phase::Local => {
                if let Some(&id) = run.tabs.first()
                    && self.ssh_bench_prompted(id)
                {
                    run.report.local_shell_ms = bench::ms(elapsed);
                    self.pending_force_closes.push(id);
                    run.tabs.clear();
                    run.phase = Phase::LocalClosed;
                    wait = PAUSE;
                }
            }
            Phase::LocalClosed => {
                self.home_dir = Some(run.dir.clone());
                self.open_profile_menu(None);
                run.phase = Phase::Menu;
            }
            Phase::Menu => {
                let shown = matches!(&self.prompt, Prompt::ProfileMenu(menu)
                    if menu.profiles.iter().filter(|p| p.ssh.is_some()).count() >= HOSTS);
                if shown && run.mark == 0 {
                    run.mark = self.ssh_bench_frames();
                    self.schedule_redraw();
                } else if shown && self.ssh_bench_frames() > run.mark {
                    run.report.profile_menu_open_ms = bench::ms(elapsed);
                    self.prompt = Prompt::None;
                    self.schedule_redraw();
                    if let Some((sh, bash)) = &shell {
                        let (profile, launch) = launch(&run.dir, sh, bash, true);
                        run.tabs = vec![self.ssh_bench_spawn(profile, launch)];
                        run.phase = Phase::Boot;
                    } else {
                        run.phase = Phase::Done;
                    }
                }
            }
            Phase::Boot => {
                if let Some(&id) = run.tabs.first()
                    && self.ssh_bench_ready(id)
                {
                    run.report.ssh_boot_ms = bench::ms(elapsed);
                    if let Some((sh, bash)) = &shell {
                        for _ in 1..TABS {
                            let (profile, launch) = launch(&run.dir, sh, bash, true);
                            run.tabs.push(self.ssh_bench_spawn(profile, launch));
                        }
                    }
                    run.phase = Phase::MoreTabs;
                }
            }
            Phase::MoreTabs => {
                if run.tabs.iter().all(|&id| self.ssh_bench_ready(id)) {
                    run.mark = self.ssh_bench_frames();
                    for &id in &run.tabs {
                        if let Some(tab) = self.tabs.get(id) {
                            tab.session.write(b"seq 1 2000000\r");
                        }
                    }
                    run.phase = Phase::Flood;
                    wait = FLOOD;
                }
            }
            Phase::Flood => {
                let stats = self
                    .renderer
                    .as_ref()
                    .and_then(crate::renderer::Renderer::stats)
                    .map(|s| s.since(run.mark))
                    .unwrap_or_default();
                run.report.ssh_frame_p99_ms = bench::ms(stats.p99());
                run.report.flood_frames = self.ssh_bench_frames() - run.mark;
                self.pending_force_closes.append(&mut run.tabs);
                run.phase = Phase::Closing;
                wait = TEN;
            }
            Phase::Closing => {
                let rss = bench::sample_process_metrics().rss_bytes;
                run.report.idle_rss_bytes = run.idle_rss;
                run.report.ssh_rss_after_close_bytes = rss;
                run.report.rss_delta_bytes = rss as i64 - run.idle_rss as i64;
                run.phase = Phase::Done;
            }
        }
        if run.phase != phase {
            run.since = Instant::now();
        }
        run.deadline = Some(now + wait);
        let done = run.phase == Phase::Done;
        if done {
            let _ = std::fs::remove_dir_all(&run.dir);
        }
        if let Some(bench) = &mut self.bench {
            bench.ssh = Some(run);
        }
        if done {
            self.finish_bench(event_loop);
        }
    }
}
