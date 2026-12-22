//! Integration tests with real shells over a real PTY, without a window
//! (the session reports through an `mpsc` channel). A test whose shell is
//! not installed prints a message and passes.
//!
//! The tests wait for marks with generous timeouts, never with fixed sleeps.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::event::{TabId, UserEvent};
use crate::session::{Launch, TermSession, TermSize};
use crate::shell::detect::{self, RealSystem};
use crate::shell::integration::{build_command, new_nonce};
use crate::shell::profiles::Profile;
use crate::shell::record::{CommandRecord, CommandState};

/// Shell startup (profile scripts, PSReadLine) on a slow CI runner.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// One command. Only keeps a broken test from hanging: a loaded machine
/// echoes a typed line for longer than any tight limit.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// A temporary directory removed on drop.
pub(crate) struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("xlr8-live-{tag}-{}", new_nonce()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        // The shell reports the long, canonical form of the path.
        let dir = canonical(&dir);
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `path` canonicalized, without the `\\?\` prefix on Windows.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = full.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned())
}

/// Same directory, ignoring case on Windows and a trailing separator.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let text = canonical(p)
            .to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_owned();
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    norm(a) == norm(b)
}

/// A shell running in a PTY with the xlr8 integration.
pub(crate) struct Live {
    pub session: TermSession,
    rx: Receiver<UserEvent>,
    /// `PtyExited` arrived.
    exited: std::cell::Cell<bool>,
    /// Holds the data directory with the scripts.
    _data: TempDir,
}

impl Live {
    /// Starts `profile` integrated (the test fails if it is not), in
    /// `start_dir`, with `env` added, and waits for its first prompt.
    pub fn start(profile: &Profile, env: &[(&str, &str)], start_dir: &Path) -> Self {
        Self::start_with_blocks(profile, env, start_dir, false)
    }

    /// Starts `profile` integrated with `blocks_enabled` controlling `XLR8_BLOCKS=1`.
    pub fn start_with_blocks(
        profile: &Profile,
        env: &[(&str, &str)],
        start_dir: &Path,
        blocks_enabled: bool,
    ) -> Self {
        let live = Self::spawn(profile, env, start_dir, true, blocks_enabled);
        live.wait("the first prompt", START_TIMEOUT, |live| {
            live.with_log(|log| log.is_integrated())
        });
        live
    }

    /// Starts `profile` with or without the integration, without waiting.
    fn spawn(
        profile: &Profile,
        env: &[(&str, &str)],
        start_dir: &Path,
        integrate: bool,
        blocks_enabled: bool,
    ) -> Self {
        let data = TempDir::new("data");
        let nonce = new_nonce();
        let mut profile = profile.clone();
        if !integrate {
            profile.integration = crate::config::IntegrationMode::Off;
        }
        for (key, value) in env {
            profile
                .env
                .insert((*key).to_owned(), Some((*value).to_owned()));
        }
        let (command, integrated) = build_command(
            &profile,
            Some(&data.0),
            &nonce,
            Some(start_dir),
            blocks_enabled,
        );
        assert_eq!(integrated, integrate, "{} integration", profile.name);
        let (tx, rx) = channel();
        let session = TermSession::spawn(
            TabId(1),
            Launch {
                command,
                nonce,
                cwd: Some(start_dir.to_path_buf()),
                save: None,
                prelude: None,
                ports: None,
                ssh: None,
                disconnected: false,
            },
            TermSize {
                cols: 120,
                rows: 30,
            },
            tx,
            &Config::default(),
        )
        .expect("shell starts");
        Self {
            session,
            rx,
            exited: std::cell::Cell::new(false),
            _data: data,
        }
    }

    /// Whether `text` is on the visible screen.
    pub fn shows(&self, text: &str) -> bool {
        self.screen().contains(text)
    }

    pub fn with_log<T>(&self, f: impl FnOnce(&crate::shell::record::CommandLog) -> T) -> T {
        let log = self
            .session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&log)
    }

    pub fn records(&self) -> Vec<CommandRecord> {
        self.with_log(|log| log.records().iter().cloned().collect())
    }

    /// Polls `done` until it holds or `timeout` passes (then panics with the
    /// screen contents).
    pub fn wait(&self, what: &str, timeout: Duration, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + timeout;
        loop {
            if done(self) {
                return;
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out waiting for {what}\nrecords: {:#?}\nscreen:\n{}",
                    self.records(),
                    self.screen()
                );
            }
            // Wakes on output; the timeout only bounds the poll.
            let first = self.rx.recv_timeout(Duration::from_millis(50)).ok();
            for event in first.into_iter().chain(self.rx.try_iter()) {
                if matches!(event, UserEvent::PtyExited(_)) {
                    self.exited.set(true);
                }
            }
            self.session.ack_output();
            self.session.ack_command_log();
        }
    }

    /// Waits until the running process printed `needle` (ignoring ASCII
    /// case), so it is known to be running. `needle` must not be part of the
    /// typed line, which the shell echoes.
    pub fn wait_output(&self, needle: &str) {
        let needle = needle.to_ascii_lowercase();
        self.wait(
            &format!("{needle:?} in the output"),
            COMMAND_TIMEOUT,
            |live| live.screen().to_ascii_lowercase().contains(&needle),
        );
    }

    /// Lets the shell run for `duration`, handling its output.
    pub fn pump(&self, duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            let _ = self.rx.recv_timeout(Duration::from_millis(20));
            self.session.ack_output();
            self.session.ack_command_log();
        }
    }

    /// The visible screen as text, for failure messages.
    pub fn screen(&self) -> String {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};
        let term = self.session.term().lock();
        let mut text = String::new();
        for line in 0..term.screen_lines() as i32 {
            let row = &term.grid()[Line(line)];
            let mut row_text: String = (0..term.columns()).map(|col| row[Column(col)].c).collect();
            row_text.truncate(row_text.trim_end().len());
            text.push_str(&row_text);
            text.push('\n');
        }
        text
    }

    /// Types `line` and Enter.
    pub fn type_line(&self, line: &str) {
        self.session.write(line.as_bytes());
        self.session.write(b"\r");
    }

    /// Types `line` and waits until it produced a finished record.
    pub fn run(&self, line: &str) -> CommandRecord {
        let before = self.with_log(|log| log.records().back().map(|r| r.id));
        self.type_line(line);
        self.wait(&format!("`{line}` to finish"), COMMAND_TIMEOUT, |live| {
            live.with_log(|log| {
                log.records()
                    .back()
                    .is_some_and(|r| Some(r.id) != before && r.state != CommandState::Running)
            })
        });
        // The next prompt (and its OSC 7) follows the D mark.
        let last = self.records().pop().expect("a record");
        self.wait("the next prompt", COMMAND_TIMEOUT, |_| true);
        last
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.session.kill();
    }
}

/// A detected profile by name, or `None` with a message (test skipped).
pub(crate) fn detected(name: &str) -> Option<Profile> {
    let found = detect::detect(&RealSystem)
        .into_iter()
        .find(|p| p.name == name);
    if found.is_none() {
        skip(name);
    }
    found
}

/// A test whose shell is missing passes with a message, unless CI lists
/// the shell in `XLR8_REQUIRE_SHELLS` (comma-separated): then it fails, so
/// the CI cannot skip it silently.
fn skip(name: &str) {
    let required = std::env::var("XLR8_REQUIRE_SHELLS").unwrap_or_default();
    if required.split(',').any(|shell| shell.trim() == name) {
        panic!("{name} is required (XLR8_REQUIRE_SHELLS) but not installed");
    }
    eprintln!("skipped: shell profile {name:?} not installed");
}

/// `pwsh` on any OS.
fn pwsh() -> Option<Profile> {
    if cfg!(windows) {
        return detected("PowerShell");
    }
    let found =
        detect::find_in_path(&RealSystem, "pwsh").map(|path| Profile::detected("pwsh", path));
    if found.is_none() {
        skip("pwsh");
    }
    found
}

/// Command lines and their expected exit codes; then `cd`, an empty line
/// and one more command.
fn check_powershell(profile: &Profile) {
    let home = TempDir::new("home");
    let target = TempDir::new("cd");
    let live = Live::start(profile, &[], &home.0);
    assert!(same_dir(&live.session.cwd().expect("initial cwd"), &home.0));

    let hi = live.run("Write-Output hi");
    assert_eq!(hi.command.as_deref(), Some("Write-Output hi"));
    assert_eq!((hi.exit_code, hi.state), (Some(0), CommandState::Succeeded));

    let fail = if cfg!(windows) {
        "cmd /c exit 3"
    } else {
        "sh -c 'exit 3'"
    };
    let failed = live.run(fail);
    assert_eq!(failed.command.as_deref(), Some(fail));
    assert_eq!(
        (failed.exit_code, failed.state),
        (Some(3), CommandState::Failed)
    );

    let cmdlet = live.run("Get-Item ./does-not-exist");
    assert_eq!(
        (cmdlet.exit_code, cmdlet.state),
        (Some(1), CommandState::Failed)
    );

    let cd = format!(
        "Set-Location '{}'",
        target.0.to_string_lossy().replace('\'', "''")
    );
    let moved = live.run(&cd);
    assert_eq!(moved.command.as_deref(), Some(cd.as_str()));
    assert_eq!(moved.exit_code, Some(0));
    live.wait("the cwd to change", COMMAND_TIMEOUT, |live| {
        live.session
            .cwd()
            .is_some_and(|cwd| same_dir(&cwd, &target.0))
    });

    // An empty line creates no record.
    live.type_line("");
    let done = live.run("Write-Output 'a;b\\c'");
    assert_eq!(done.command.as_deref(), Some("Write-Output 'a;b\\c'"));
    assert!(same_dir(done.cwd.as_deref().expect("cwd"), &target.0));
    let texts: Vec<_> = live
        .records()
        .iter()
        .map(|r| r.command.clone().unwrap_or_default())
        .collect();
    assert_eq!(
        texts,
        [
            "Write-Output hi",
            fail,
            "Get-Item ./does-not-exist",
            cd.as_str(),
            "Write-Output 'a;b\\c'"
        ]
    );
    // Output starts on the line after the prompt.
    assert!(hi.lines.output > hi.lines.prompt);
}

#[test]
fn pwsh_integration() {
    if let Some(profile) = pwsh() {
        check_powershell(&profile);
    }
}

#[cfg(windows)]
#[test]
fn windows_powershell_integration() {
    if let Some(profile) = detected("Windows PowerShell") {
        check_powershell(&profile);
    }
}

/// `bash` on Unix; Git Bash on Windows.
fn bash() -> Option<Profile> {
    detected(if cfg!(windows) { "Git Bash" } else { "bash" })
}

/// A path as a POSIX shell on this OS takes it: `C:/Users/...` for Git
/// Bash.
pub(crate) fn shell_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `true`, `false`, `exit7` (a command that exits with 7), `cd`, an empty
/// line and a command whose
/// text has `;`, `\` and quotes, in a POSIX-like shell.
pub(crate) fn check_posix(profile: &Profile, exit7: &str) {
    let home = TempDir::new("home");
    let target = TempDir::new("cd");
    let live = Live::start(profile, &[], &home.0);

    let ok = live.run("true");
    assert_eq!(ok.command.as_deref(), Some("true"));
    assert_eq!((ok.exit_code, ok.state), (Some(0), CommandState::Succeeded));

    let failed = live.run("false");
    assert_eq!(failed.command.as_deref(), Some("false"));
    assert_eq!(
        (failed.exit_code, failed.state),
        (Some(1), CommandState::Failed)
    );

    let sub = live.run(exit7);
    assert_eq!(sub.command.as_deref(), Some(exit7));
    assert_eq!((sub.exit_code, sub.state), (Some(7), CommandState::Failed));

    let cd = format!("cd '{}'", shell_path(&target.0));
    let moved = live.run(&cd);
    assert_eq!(moved.command.as_deref(), Some(cd.as_str()));
    assert_eq!(moved.exit_code, Some(0));
    live.wait("the cwd to change", COMMAND_TIMEOUT, |live| {
        live.session
            .cwd()
            .is_some_and(|cwd| same_dir(&cwd, &target.0))
    });

    // Git Bash reports the Windows path (`pwd -W`), not `/c/...`.
    let cwd = live.session.cwd().expect("cwd");
    if cfg!(windows) {
        assert_eq!(cwd.to_string_lossy().chars().nth(1), Some(':'), "{cwd:?}");
    }

    live.type_line("");
    let text = r#"echo 'a;b\c' "d"; true"#;
    let last = live.run(text);
    assert_eq!(last.command.as_deref(), Some(text));
    assert_eq!(last.exit_code, Some(0));
    assert!(same_dir(last.cwd.as_deref().expect("cwd"), &target.0));
    let texts: Vec<_> = live
        .records()
        .iter()
        .map(|r| r.command.clone().unwrap_or_default())
        .collect();
    assert_eq!(texts, ["true", "false", exit7, cd.as_str(), text]);
    assert!(ok.lines.output > ok.lines.prompt);
}

#[test]
fn bash_integration() {
    if let Some(profile) = bash() {
        // macOS's bash 3.2 records no block for a line that is only a
        // subshell (known issue, docs/ROADMAP.md).
        let exit7 = if cfg!(target_os = "macos") {
            "sh -c 'exit 7'"
        } else {
            "(exit 7)"
        };
        check_posix(&profile, exit7);
        check_bash_dotfiles(&profile);
    }
}

/// `.bashrc` in a plain interactive bash; `.bash_profile` where bash is a
/// login shell (macOS, Git Bash).
fn check_bash_dotfiles(profile: &Profile) {
    let login = cfg!(any(windows, target_os = "macos"));
    let check = if login {
        r#"[ "$XLR8_T_PROFILE" = 1 ]"#
    } else {
        r#"[ "$XLR8_T_RC" = 1 ]"#
    };
    check_dotfiles(
        profile,
        &[
            (".bashrc", "export XLR8_T_RC=1\n"),
            (".bash_profile", "export XLR8_T_PROFILE=1\n"),
        ],
        &[],
        &[
            check,
            r#"[ -z "${XLR8_NONCE-}" ] && [ -z "${XLR8_BASH_LOGIN-}" ]"#,
        ],
    );
}

/// Hash of a file's bytes, `None` if it cannot be read.
fn file_hash(path: &Path) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let bytes = std::fs::read(path).ok()?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    Some(hasher.finish())
}

/// Starts `profile` with `HOME` at a temporary directory holding `files`
/// (path relative to it, content), runs each check (a command that must
/// exit 0) and verifies that no file changed.
pub(crate) fn check_dotfiles(
    profile: &Profile,
    files: &[(&str, &str)],
    env: &[(&str, &str)],
    checks: &[&str],
) {
    let home = TempDir::new("dothome");
    for (name, content) in files {
        let path = home.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("dotfile dir");
        }
        std::fs::write(&path, content).expect("write dotfile");
    }
    let hashes = |home: &Path| -> Vec<Option<u64>> {
        files
            .iter()
            .map(|(name, _)| file_hash(&home.join(name)))
            .collect()
    };
    let before = hashes(&home.0);
    // `{home}` in a value is the temporary home.
    let home_text = home.0.to_string_lossy().into_owned();
    let env: Vec<(&str, String)> = env
        .iter()
        .map(|(key, value)| (*key, value.replace("{home}", &home_text)))
        .collect();
    let mut all_env = vec![("HOME", home_text.as_str())];
    all_env.extend(env.iter().map(|(key, value)| (*key, value.as_str())));
    {
        let live = Live::start(profile, &all_env, &home.0);
        for check in checks {
            let record = live.run(check);
            assert_eq!(
                record.exit_code,
                Some(0),
                "`{check}` failed\nscreen:\n{}",
                live.screen()
            );
        }
    }
    assert_eq!(hashes(&home.0), before, "a dotfile changed");
}

#[test]
fn zsh_integration() {
    let Some(profile) = detected("zsh") else {
        return;
    };
    check_posix(&profile, "(exit 7)");
    let mut checks = vec![
        r#"[ "$XLR8_T_ENV$XLR8_T_RC" = 11 ]"#,
        // ZDOTDIR is the user's again, and nothing of xlr8 is exported.
        r#"[ -z "${ZDOTDIR-}" ] && [ -z "${XLR8_USER_ZDOTDIR-}" ] && [ -z "${XLR8_NONCE-}" ]"#,
    ];
    if cfg!(target_os = "macos") {
        // A login shell on macOS also reads .zprofile and .zlogin.
        checks.push(r#"[ "$XLR8_T_PROFILE$XLR8_T_LOGIN" = 11 ]"#);
    }
    check_dotfiles(
        &profile,
        &[
            (".zshenv", "export XLR8_T_ENV=1\n"),
            (".zprofile", "export XLR8_T_PROFILE=1\n"),
            (".zshrc", "export XLR8_T_RC=1\nPS1='mine> '\n"),
            (".zlogin", "export XLR8_T_LOGIN=1\n"),
        ],
        &[],
        &checks,
    );
}

#[test]
fn fish_integration() {
    let Some(profile) = detected("fish") else {
        return;
    };
    check_posix(&profile, "sh -c 'exit 7'");
    check_dotfiles(
        &profile,
        &[(
            ".config/fish/config.fish",
            "set -gx XLR8_T_RC 1\nfunction fish_prompt; echo -n 'mine> '; end\n",
        )],
        &[("XDG_CONFIG_HOME", "{home}/.config")],
        &[
            r#"test "$XLR8_T_RC" = 1"#,
            r#"functions -q __xlr8_user_prompt; and not set -q XLR8_NONCE"#,
        ],
    );
}

/// The `$PROFILE` of pwsh: a temporary one on Unix (`HOME` and
/// `XDG_CONFIG_HOME` move it). On Windows it lives in the Documents known
/// folder, which no variable moves: the user's own profile files, if any,
/// must stay unchanged.
#[test]
fn pwsh_profile_untouched() {
    let Some(profile) = pwsh() else {
        return;
    };
    let checks = [
        r#"if (-not (Test-Path Variable:global:__xlr8_loaded)) { throw 'check failed' }"#,
        r#"if ($env:XLR8_NONCE) { throw 'check failed' }"#,
    ];
    if cfg!(windows) {
        let documents = dirs::document_dir().unwrap_or_default();
        let files = [
            documents.join(r"PowerShell\Microsoft.PowerShell_profile.ps1"),
            documents.join(r"PowerShell\profile.ps1"),
        ];
        let before: Vec<_> = files.iter().map(|f| file_hash(f)).collect();
        let home = TempDir::new("pwsh");
        {
            let live = Live::start(&profile, &[], &home.0);
            for check in checks {
                assert_eq!(live.run(check).exit_code, Some(0), "{check}");
            }
        }
        let after: Vec<_> = files.iter().map(|f| file_hash(f)).collect();
        assert_eq!(before, after, "the user's $PROFILE changed");
        return;
    }
    let mut all_checks = vec![r#"if ($env:XLR8_T_RC -ne '1') { throw 'check failed' }"#];
    all_checks.extend(checks);
    check_dotfiles(
        &profile,
        &[(
            ".config/powershell/Microsoft.PowerShell_profile.ps1",
            "$env:XLR8_T_RC = '1'\nfunction prompt { 'mine> ' }\n",
        )],
        &[("XDG_CONFIG_HOME", "{home}/.config")],
        &all_checks,
    );
}

// --- PTY behavior ----------------------------------------------------------

/// The shells the PTY tests use: pwsh everywhere, plus bash (Git Bash on
/// Windows).
fn pty_shells() -> Vec<Profile> {
    pwsh().into_iter().chain(bash()).collect()
}

fn is_pwsh(profile: &Profile) -> bool {
    use crate::shell::profiles::ShellKind;
    matches!(profile.kind(), ShellKind::Pwsh | ShellKind::PowerShell)
}

#[test]
fn pty_resize_reaches_the_shell() {
    for profile in pty_shells() {
        let home = TempDir::new("resize");
        let mut live = Live::start(&profile, &[], &home.0);
        live.session.resize(TermSize {
            cols: 100,
            rows: 40,
        });
        // Let the shell process SIGWINCH and finish redrawing its prompt
        // before sending input; Git Bash can also drop a key while resizing.
        live.pump(Duration::from_millis(150));
        live.run("true");
        let check = if is_pwsh(&profile) {
            "$s = $Host.UI.RawUI.WindowSize; if ($s.Width -ne 100 -or $s.Height -ne 40) { throw \"size $($s.Width)x$($s.Height)\" }"
        } else {
            r#"[ "$(stty size)" = "40 100" ]"#
        };
        let record = live.run(check);
        assert_eq!(
            record.exit_code,
            Some(0),
            "{}: resize not seen\nscreen:\n{}",
            profile.name,
            live.screen()
        );
    }
}

/// A process that runs for ~30 s, and a text it prints once it is running
/// that the typed line does not hold.
fn long_command() -> (&'static str, &'static str) {
    if cfg!(windows) {
        // `sleep` is Start-Sleep in pwsh: a cmdlet stopped by Ctrl+C leaves
        // no exit code. ping is a native process, in Git Bash too.
        ("ping -n 30 127.0.0.1", "TTL=")
    } else {
        ("sh -c 'echo XLR8-$((1+1)); exec sleep 30'", "XLR8-2")
    }
}

#[test]
fn pty_ctrl_c_interrupts_the_command() {
    for profile in pty_shells() {
        let home = TempDir::new("ctrlc");
        let live = Live::start(&profile, &[], &home.0);
        let (command, printed) = long_command();
        live.type_line(command);
        // The C mark comes before the process starts: only its own output
        // shows that Ctrl+C will reach it, not just the shell.
        live.wait_output(printed);
        press_ctrl_c(&live.session);
        live.wait("the command to stop", COMMAND_TIMEOUT, |live| {
            live.with_log(|log| log.current().is_none())
        });
        let record = live.records().pop().expect("a record");
        assert_eq!(record.command.as_deref(), Some(command));
        assert_eq!(
            record.state,
            CommandState::Interrupted,
            "{}: exit {:?}\nscreen:\n{}",
            profile.name,
            record.exit_code,
            live.screen()
        );
    }
}

/// How long the first Ctrl+C gets before the second one.
const SECOND_CTRL_C: Duration = Duration::from_secs(5);

/// The safe close's Ctrl+C (SPEC 14) stops a continuous `ping`.
#[test]
fn close_interrupt_stops_ping() {
    for profile in pty_shells() {
        let home = TempDir::new("close-ping");
        let live = Live::start(&profile, &[], &home.0);
        let command = if cfg!(windows) {
            "ping -t 127.0.0.1"
        } else {
            "ping 127.0.0.1"
        };
        live.type_line(command);
        // Its first reply: ping is running and handles Ctrl+C.
        live.wait_output("ttl=");
        // Like the close: one more Ctrl+C, only one, when the first did not
        // stop it. Repeating it would also interrupt the prompt that reports
        // the end.
        live.session.interrupt();
        let second = Instant::now() + SECOND_CTRL_C;
        let sent = std::cell::Cell::new(false);
        live.wait("ping to stop", COMMAND_TIMEOUT, |live| {
            let stopped = live.with_log(|log| log.current().is_none());
            if !stopped && !sent.get() && Instant::now() >= second {
                live.session.interrupt();
                sent.set(true);
            }
            stopped
        });
        let record = live.records().pop().expect("a record");
        assert_eq!(record.command.as_deref(), Some(command));
        // Windows reports the interrupt; Unix `ping` exits 0 after its
        // statistics (the close saves it as interrupted either way).
        if cfg!(windows) {
            assert_eq!(
                record.state,
                CommandState::Interrupted,
                "{}: exit {:?}\nscreen:\n{}",
                profile.name,
                record.exit_code,
                live.screen()
            );
        }
    }
}

/// Ctrl+C as the keyboard sends it: `0x03`, or under ConPTY's
/// win32-input-mode the key records (Ctrl down, C down/up, Ctrl up) that
/// ConPTY turns into `CTRL_C_EVENT`.
fn press_ctrl_c(session: &TermSession) {
    #[cfg(windows)]
    if session.keyboard_mode().win32_input {
        use crate::input::win32::{LEFT_CTRL_PRESSED, Win32Key, encode_win32};
        let key = |vk, scan, unicode, down, ctrl_state| Win32Key {
            vk,
            scan,
            unicode,
            down,
            ctrl_state,
            repeat: 1,
        };
        for record in [
            key(0x11, 0x1d, 0, true, LEFT_CTRL_PRESSED),
            key(0x43, 0x2e, 3, true, LEFT_CTRL_PRESSED),
            key(0x43, 0x2e, 3, false, LEFT_CTRL_PRESSED),
            key(0x11, 0x1d, 0, false, 0),
        ] {
            session.write(&encode_win32(&record));
        }
        return;
    }
    session.write(&[0x03]);
}

#[test]
fn pty_exit_reports_pty_exited() {
    for profile in pty_shells() {
        let home = TempDir::new("exit");
        let live = Live::start(&profile, &[], &home.0);
        live.type_line("exit 3");
        live.wait("PtyExited", COMMAND_TIMEOUT, |live| live.exited.get());
    }
}

/// Longest wait for a killed process; well below the child's own 60 s.
const EXIT_TIMEOUT: Duration = Duration::from_secs(20);

/// A running process to wait for. On Windows it holds a handle opened while
/// the process runs, so a reused PID cannot be taken for it.
struct Process {
    pid: u32,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl Process {
    #[cfg(windows)]
    fn open(pid: u32) -> Self {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        // SAFETY: no pointers; the handle is closed on drop.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(handle != 0, "process {pid} is not running");
        Self { pid, handle }
    }

    #[cfg(unix)]
    fn open(pid: u32) -> Self {
        let process = Self { pid };
        assert!(process.alive(), "process {pid} is not running");
        process
    }

    #[cfg(unix)]
    fn alive(&self) -> bool {
        // Signal 0 only checks; ESRCH means gone.
        // SAFETY: kill with signal 0 sends nothing.
        unsafe { libc::kill(self.pid as libc::pid_t, 0) == 0 }
    }

    /// Waits for the process to end; `false` if it is still running.
    #[cfg(windows)]
    fn wait_exit(&self) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        let millis = EXIT_TIMEOUT.as_millis() as u32;
        // SAFETY: `handle` is open until drop.
        unsafe { WaitForSingleObject(self.handle, millis) == WAIT_OBJECT_0 }
    }

    /// Waits for the process to end; `false` if it is still running.
    #[cfg(unix)]
    fn wait_exit(&self) -> bool {
        let deadline = Instant::now() + EXIT_TIMEOUT;
        while self.alive() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

#[cfg(windows)]
impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
    }
}

fn read_pid(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[test]
fn pty_close_leaves_no_orphans() {
    let profile = if cfg!(windows) { pwsh() } else { bash() };
    let Some(profile) = profile else {
        return;
    };
    let home = TempDir::new("orphans");
    let shell_pid = home.0.join("shell.pid");
    let child_pid = home.0.join("child.pid");
    let quote = |path: &Path| path.to_string_lossy().replace('\'', "''");
    let (save_shell, run_child) = if cfg!(windows) {
        (
            format!("$PID | Set-Content '{}'", quote(&shell_pid)),
            format!(
                "$p = Start-Process ping.exe -ArgumentList '-n','60','127.0.0.1' -NoNewWindow -PassThru; $p.Id | Set-Content '{}'; $p.WaitForExit()",
                quote(&child_pid)
            ),
        )
    } else {
        (
            format!("echo $$ > '{}'", shell_path(&shell_pid)),
            format!(
                r#"sh -c 'echo $$ > "{}"; exec sleep 60'"#,
                shell_path(&child_pid)
            ),
        )
    };
    let (shell, child) = {
        let live = Live::start(&profile, &[], &home.0);
        live.run(&save_shell);
        live.type_line(&run_child);
        live.wait("the child to start", COMMAND_TIMEOUT, |_| {
            read_pid(&child_pid).is_some()
        });
        // A process closed while it is still attaching to the console never
        // gets the close event: wait for `ping`'s first reply.
        if cfg!(windows) {
            live.wait_output("ttl=");
        }
        let shell = Process::open(read_pid(&shell_pid).expect("shell pid"));
        let child = Process::open(read_pid(&child_pid).expect("child pid"));
        (shell, child)
        // Dropping `live` closes the session: kill + PTY closed.
    };
    assert!(
        shell.wait_exit(),
        "the shell ({}) is still running",
        shell.pid
    );
    assert!(
        child.wait_exit(),
        "the child ({}) is still running",
        child.pid
    );
}

// --- Overhead ---------------------------------------------------------------

/// Commands per measured round.
const OVERHEAD_COMMANDS: usize = 50;

/// A command with no effect, and a command that prints `XLR8-<n>-DONE`
/// without that text appearing in the typed line.
fn overhead_commands(profile: &Profile) -> (&'static str, fn(u32) -> String) {
    use crate::shell::profiles::ShellKind;
    match profile.kind() {
        ShellKind::Pwsh | ShellKind::PowerShell => ("$null = 1", |n| {
            format!("Write-Output \"XLR8-$({n}-1+1)-DONE\"")
        }),
        ShellKind::Fish => ("true", |n| format!("echo XLR8-(math {n}-1+1)-DONE")),
        _ => ("true", |n| format!("echo XLR8-$(({n}-1+1))-DONE")),
    }
}

/// The login flags `build_command` implies for `profile` on this OS.
fn login_args(profile: &Profile) -> Vec<String> {
    use crate::shell::profiles::ShellKind;
    let mac = cfg!(target_os = "macos");
    let args: &[&str] = match profile.kind() {
        ShellKind::Pwsh | ShellKind::PowerShell if cfg!(unix) => &["-Login"],
        ShellKind::Bash if mac || cfg!(windows) => &["--login", "-i"],
        ShellKind::Zsh | ShellKind::Fish if mac => &["-l"],
        _ => &[],
    };
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// Mean time per prompt over `OVERHEAD_COMMANDS` no-op commands typed in
/// one go, until the sentinel after them is on screen; best of `rounds`.
fn time_per_prompt(profile: &Profile, integrate: bool, rounds: u32) -> Duration {
    // A minimal home: the user's own prompt (Git Bash's runs `git` on every
    // prompt) would bury the difference in its noise.
    let home = TempDir::new("overhead");
    for (name, content) in [
        (".bashrc", "PS1='$ '\n"),
        (".bash_profile", "PS1='$ '\n"),
        (".zshrc", "PS1='$ '\n"),
        (
            ".config/fish/config.fish",
            "function fish_prompt; echo -n '$ '; end\n",
        ),
    ] {
        let path = home.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("dir");
        }
        std::fs::write(path, content).expect("dotfile");
    }
    let home_text = home.0.to_string_lossy().into_owned();
    let env = [("HOME", home_text.as_str()), ("XDG_CONFIG_HOME", "")];
    let mut profile = profile.clone();
    if !integrate {
        // Same startup files as the integrated launch, so only the script
        // differs: login where xlr8 makes the shell a login shell.
        profile.args = login_args(&profile);
    }
    let xdg = format!("{home_text}/.config");
    let env = [env[0], ("XDG_CONFIG_HOME", xdg.as_str())];
    let live = Live::spawn(&profile, &env, &home.0, integrate, false);
    let (noop, sentinel) = overhead_commands(&profile);
    // Startup: wait for the shell to answer at all.
    live.type_line(&sentinel(1));
    live.wait("the shell to start", START_TIMEOUT, |live| {
        live.shows("XLR8-1-DONE")
    });
    let mut best = Duration::MAX;
    for round in 0..rounds {
        let marker = round + 2;
        let mut input = String::new();
        for _ in 0..OVERHEAD_COMMANDS {
            input.push_str(noop);
            input.push('\r');
        }
        input.push_str(&sentinel(marker));
        input.push('\r');
        let started = Instant::now();
        live.session.write(input.as_bytes());
        let done = format!("XLR8-{marker}-DONE");
        live.wait("the round to finish", Duration::from_secs(120), |live| {
            live.shows(&done)
        });
        best = best.min(started.elapsed());
    }
    best / (OVERHEAD_COMMANDS as u32 + 1)
}

/// SPEC 05 budget: the integration adds < 5 ms per prompt on average.
/// Run with `cargo test --release -- --ignored shell_integration_overhead
/// --nocapture`.
#[test]
#[ignore]
fn shell_integration_overhead() {
    let mut shells: Vec<Profile> = pwsh().into_iter().collect();
    for name in ["Windows PowerShell", "Git Bash", "bash", "zsh", "fish"] {
        if let Some(found) = detect::detect(&RealSystem)
            .into_iter()
            .find(|p| p.name == name)
        {
            shells.push(found);
        }
    }
    let mut over_budget = Vec::new();
    for profile in &shells {
        let without = time_per_prompt(profile, false, 5);
        let with = time_per_prompt(profile, true, 5);
        let diff = with.as_secs_f64() * 1000.0 - without.as_secs_f64() * 1000.0;
        println!(
            "overhead {:<20} without {:>7.2} ms  with {:>7.2} ms  diff {:>+6.2} ms",
            profile.name,
            without.as_secs_f64() * 1000.0,
            with.as_secs_f64() * 1000.0,
            diff
        );
        if diff >= 5.0 {
            over_budget.push(profile.name.clone());
        }
    }
    assert!(
        over_budget.is_empty(),
        "over 5 ms per prompt: {over_budget:?}"
    );
}

fn check_blocks_minimal_prompt(profile: &Profile) {
    let home = TempDir::new("blocks-prompt");
    let sentinel = "XLR8_CUSTOM_PROMPT_SENTINEL>";
    for (name, content) in [
        (".bashrc", format!("PS1='{sentinel} '\n")),
        (".bash_profile", format!("PS1='{sentinel} '\n")),
        (".zshrc", format!("PS1='{sentinel} '\n")),
        (
            ".config/fish/config.fish",
            format!("function fish_prompt; echo -n '{sentinel} '; end\n"),
        ),
    ] {
        let path = home.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("dir");
        }
        std::fs::write(path, content).expect("dotfile");
    }
    let home_text = home.0.to_string_lossy().into_owned();
    let xdg = format!("{home_text}/.config");
    let env = [
        ("HOME", home_text.as_str()),
        ("XDG_CONFIG_HOME", xdg.as_str()),
    ];

    let live = Live::start_with_blocks(profile, &env, &home.0, true);
    let check_env = if is_pwsh(profile) {
        r#"if ($env:XLR8_BLOCKS) { throw 'XLR8_BLOCKS leaked' }"#
    } else if profile.kind() == crate::shell::profiles::ShellKind::Fish {
        "not set -q XLR8_BLOCKS"
    } else {
        r#"[ -z "${XLR8_BLOCKS-}" ]"#
    };
    let rec = live.run(check_env);
    assert_eq!(
        rec.exit_code,
        Some(0),
        "{}: XLR8_BLOCKS leaked to child\nscreen:\n{}",
        profile.name,
        live.screen()
    );
    assert!(
        !live.shows(sentinel),
        "{}: custom prompt should be suppressed in blocks mode\nscreen:\n{}",
        profile.name,
        live.screen()
    );
    assert!(
        live.session
            .cwd()
            .is_some_and(|cwd| same_dir(&cwd, &home.0)),
        "{}: OSC 7 cwd missing in blocks mode",
        profile.name
    );
}

#[test]
fn blocks_minimal_prompt_pwsh() {
    if let Some(profile) = pwsh() {
        check_blocks_minimal_prompt(&profile);
    }
}

#[cfg(windows)]
#[test]
fn blocks_minimal_prompt_windows_powershell() {
    if let Some(profile) = detected("Windows PowerShell") {
        check_blocks_minimal_prompt(&profile);
    }
}

#[test]
fn blocks_minimal_prompt_bash() {
    if let Some(profile) = bash() {
        check_blocks_minimal_prompt(&profile);
    }
}

#[test]
fn blocks_minimal_prompt_zsh() {
    if let Some(profile) = detected("zsh") {
        check_blocks_minimal_prompt(&profile);
    }
}

#[test]
fn blocks_minimal_prompt_fish() {
    if let Some(profile) = detected("fish") {
        check_blocks_minimal_prompt(&profile);
    }
}

/// Git Bash loses the first key after a console resize about half the time
/// (`echo` ran as `cho`); the editor's NUL guard keeps the command whole.
#[test]
fn bash_first_command_after_resize() {
    let Some(profile) = bash() else {
        return;
    };
    let home = TempDir::new("resize");
    for _ in 0..3 {
        let mut live = Live::start_with_blocks(&profile, &[], &home.0, true);
        live.pump(Duration::from_millis(1000));
        live.session.resize(TermSize { cols: 90, rows: 25 });
        live.pump(Duration::from_millis(500));
        let mut bytes = crate::editor::format_for_pty("echo hola", false, profile.kind());
        crate::editor::guard_after_resize(&mut bytes, profile.kind(), live.session.take_resized());
        live.session.write(&bytes);
        live.wait("`echo hola` to finish", COMMAND_TIMEOUT, |live| {
            live.with_log(|log| {
                log.records()
                    .back()
                    .is_some_and(|r| r.state != CommandState::Running)
            })
        });
        let record = live.records().pop().expect("a record");
        assert_eq!(record.command.as_deref(), Some("echo hola"));
        assert_eq!(record.exit_code, Some(0));
    }
}
