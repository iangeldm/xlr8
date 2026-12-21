//! SSH tabs over a real PTY with a fake `ssh`: a script that ignores the
//! options and runs the remote command with the local `/bin/sh`, as `sshd`
//! would hand it to the login shell. A test whose shell is not installed
//! passes with a message.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use portable_pty::CommandBuilder;

use super::session::{SshLaunch, SshState};
use super::{SshTarget, bootstrap, command};
use crate::config::Config;
use crate::event::{TabId, UserEvent};
use crate::session::{Launch, TermSession, TermSize};
use crate::shell::integration::new_nonce;
use crate::shell::live_tests::{TempDir, detected, shell_path};
use crate::shell::record::{CommandRecord, CommandState};

const TIMEOUT: Duration = Duration::from_secs(30);

/// The host's login shell and `ssh`, faked.
struct Host {
    /// `HOME` on the "host".
    home: TempDir,
    /// `TMPDIR` there: the bootstrap's files go here.
    tmp: TempDir,
    sh: PathBuf,
    login: PathBuf,
}

impl Host {
    /// `shell` is a detected profile's name; `None`: not installed.
    fn new(shell: &str) -> Option<Self> {
        let name = match shell {
            "bash" if cfg!(windows) => "Git Bash",
            name => name,
        };
        let login = detected(name)?.command;
        // `sh` next to Git's bash on Windows.
        let sh = if cfg!(windows) {
            let bash = detected("Git Bash")?.command;
            bash.with_file_name("sh.exe")
        } else {
            PathBuf::from("/bin/sh")
        };
        if !sh.is_file() {
            eprintln!("skipped: no sh");
            return None;
        }
        let home = TempDir::new("ssh-home");
        let tmp = TempDir::new("ssh-tmp");
        std::fs::write(
            home.0.join("fake-ssh.sh"),
            "for a; do last=$a; done\nexec /bin/sh -c \"$last\"\n",
        )
        .expect("fake ssh");
        Some(Self {
            home,
            tmp,
            sh,
            login,
        })
    }

    fn connect(&self, remote_cwd: Option<&str>, integrate: bool) -> Tab {
        let (tx, rx) = channel();
        let session = TermSession::spawn(
            TabId(1),
            self.launch(remote_cwd, integrate),
            TermSize {
                cols: 120,
                rows: 30,
            },
            tx,
            &Config::default(),
        )
        .expect("fake ssh starts");
        Tab { session, rx }
    }

    fn launch(&self, remote_cwd: Option<&str>, integrate: bool) -> Launch {
        let target = SshTarget {
            host: "api".to_owned(),
            remote_cwd: remote_cwd.map(str::to_owned),
            ..SshTarget::default()
        };
        let remote = if integrate {
            Some(bootstrap::command(remote_cwd, false))
        } else {
            command::classic_command(remote_cwd)
        };
        let mut cmd = CommandBuilder::new(&self.sh);
        cmd.arg(shell_path(&self.home.0.join("fake-ssh.sh")));
        cmd.args(command::args(&target, remote.as_deref()));
        cmd.env("TERM", "xterm-256color");
        cmd.env("HOME", shell_path(&self.home.0));
        cmd.env("TMPDIR", shell_path(&self.tmp.0));
        // As `sshd` sets it: a POSIX path without `.exe`.
        let login = if cfg!(windows) {
            format!(
                "/usr/bin/{}",
                self.login
                    .file_stem()
                    .expect("shell name")
                    .to_string_lossy()
            )
        } else {
            shell_path(&self.login)
        };
        cmd.env("SHELL", login);
        cmd.cwd(&self.home.0);
        Launch {
            nonce: if integrate {
                new_nonce()
            } else {
                String::new()
            },
            ssh: Some(Box::new(SshLaunch {
                profile: "api".to_owned(),
                target,
                integrate,
                // The fake one is the command itself.
                program: Some(shell_path(&self.sh)),
            })),
            ..Launch::classic(cmd)
        }
    }
}

struct Tab {
    session: TermSession,
    rx: Receiver<UserEvent>,
}

impl Tab {
    fn state(&self) -> SshState {
        self.session.ssh().expect("an SSH session").state()
    }

    fn records(&self) -> Vec<CommandRecord> {
        let log = self.session.command_log().lock().expect("log");
        log.records().iter().cloned().collect()
    }

    fn screen(&self) -> String {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};
        let term = self.session.term().lock();
        (0..term.screen_lines() as i32)
            .map(|line| {
                let row = &term.grid()[Line(line)];
                let text: String = (0..term.columns()).map(|c| row[Column(c)].c).collect();
                format!("{}\n", text.trim_end())
            })
            .collect()
    }

    fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what} ({:?})\nrecords: {:#?}\nscreen:\n{}",
                self.state(),
                self.records(),
                self.screen()
            );
            let _ = self.rx.recv_timeout(Duration::from_millis(50));
            while self.rx.try_recv().is_ok() {}
            self.session.ack_output();
            self.session.ack_command_log();
        }
    }

    fn run(&self, line: &str) -> CommandRecord {
        let before = self.records().last().map(|r| r.id);
        self.session.write(format!("{line}\r").as_bytes());
        self.wait(line, |tab| {
            tab.records()
                .last()
                .is_some_and(|r| Some(r.id) != before && r.state != CommandState::Running)
        });
        self.records().pop().expect("a record")
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.session.kill();
    }
}

/// Blocks with their text and exit code, the remote cwd and no leftovers.
fn check(shell: &str, exit7: &str) {
    let Some(host) = Host::new(shell) else {
        return;
    };
    let tab = host.connect(None, true);
    tab.wait("the remote prompt", |tab| {
        tab.session
            .command_log()
            .lock()
            .expect("log")
            .is_integrated()
    });
    assert_eq!(tab.state(), SshState::Open);
    let left: Vec<_> = std::fs::read_dir(&host.tmp.0)
        .expect("tmp")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert!(left.is_empty(), "left on the host: {left:?}");

    let ok = tab.run("echo hi");
    assert_eq!(
        (ok.command.as_deref(), ok.exit_code),
        (Some("echo hi"), Some(0))
    );
    let failed = tab.run(exit7);
    assert_eq!(failed.exit_code, Some(7));

    std::fs::create_dir_all(host.home.0.join("sub dir")).expect("dir");
    tab.run("cd 'sub dir'");
    tab.wait("the remote cwd", |tab| {
        tab.session
            .remote_cwd()
            .is_some_and(|cwd| cwd.path.ends_with("/sub dir"))
    });
    assert_eq!(tab.session.cwd(), None, "nothing local sees it");
}

#[test]
fn bash_over_ssh() {
    check("bash", "bash -c 'exit 7'");
}

#[test]
fn zsh_over_ssh() {
    check("zsh", "zsh -c 'exit 7'");
}

#[test]
fn fish_over_ssh() {
    check("fish", "fish -c 'exit 7'");
}

#[test]
fn starts_in_the_remote_directory() {
    let Some(host) = Host::new("bash") else {
        return;
    };
    let dir = host.home.0.join("it's here");
    std::fs::create_dir_all(&dir).expect("dir");
    let tab = host.connect(Some("~/it's here"), true);
    tab.wait("the remote cwd", |tab| {
        tab.session
            .remote_cwd()
            .is_some_and(|cwd| cwd.path.ends_with("/it's here"))
    });
}

/// A "host" that cannot run the bootstrap, as a Windows one.
#[test]
fn a_host_without_sh_fails_to_boot() {
    let Some(host) = Host::new("bash") else {
        return;
    };
    std::fs::write(
        Path::new(&host.home.0).join("fake-ssh.sh"),
        "echo \"'exec' is not recognized\"\nexit 1\n",
    )
    .expect("fake ssh");
    let tab = host.connect(None, true);
    tab.wait("the failure", |tab| tab.state() == SshState::BootFailed);
}

/// A dropped connection keeps the output; reconnecting runs on the same grid
/// and blocks.
#[test]
fn reconnects_in_the_same_tab() {
    let Some(host) = Host::new("bash") else {
        return;
    };
    let mut tab = host.connect(None, true);
    let ready = |tab: &Tab| tab.state() == SshState::Open;
    tab.wait("the connection", ready);
    tab.run("echo before-the-drop");
    // `exit` with ssh's own code: the connection was lost.
    tab.session.write(b"exit 255\r");
    tab.wait("the drop", |tab| {
        tab.state() == SshState::Closed { code: 255 }
    });

    let (tx, rx) = channel();
    tab.session
        .reconnect(host.launch(None, true), tx, Config::default());
    let deadline = Instant::now() + TIMEOUT;
    tab.session = loop {
        match rx.recv_timeout(deadline - Instant::now()) {
            Ok(UserEvent::SshReconnected { session, .. }) => break *session.expect("connects"),
            Ok(_) => {}
            Err(err) => panic!("no new session: {err}"),
        }
    };
    tab.rx = rx;
    tab.wait("the new connection", ready);
    tab.run("echo after");
    let commands: Vec<_> = tab
        .records()
        .into_iter()
        .filter_map(|r| r.command)
        .collect();
    assert!(
        commands.iter().any(|c| c == "echo before-the-drop")
            && commands.iter().any(|c| c == "echo after"),
        "{commands:?}"
    );
}

/// A restored tab launches nothing until it reconnects.
#[test]
fn a_restored_tab_launches_nothing() {
    let Some(host) = Host::new("bash") else {
        return;
    };
    let (tx, rx) = channel();
    let launch = Launch {
        disconnected: true,
        ..host.launch(None, true)
    };
    let session = TermSession::spawn(
        TabId(1),
        launch,
        TermSize { cols: 80, rows: 24 },
        tx,
        &Config::default(),
    )
    .expect("no process to start");
    assert!(session.has_exited() && session.shell_pid().is_none());
    let tab = Tab { session, rx };
    assert_eq!(tab.state(), SshState::Restored);
}
