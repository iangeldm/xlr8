//! The one way xlr8 runs `git` (and `gh`) (SPEC 17): no prompt can hang
//! (`GIT_TERMINAL_PROMPT=0`, `SSH_ASKPASS_REQUIRE=never`, null stdin unless
//! a patch is piped in), a time limit and an optional cancel flag (both
//! kill the whole process tree), stdout and stderr drained on helper threads,
//! and every command logged in Git Output (redacted).
//!
//! The user's credential helper and SSH agent are inherited untouched: their
//! graphical dialogs keep working.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::output::{self, RunEnd};

/// Poll interval while waiting for the process.
const POLL_STEP: Duration = Duration::from_millis(10);

/// How long the pipes of an ended process may stay silent and open.
const PIPE_GRACE: Duration = Duration::from_secs(1);

/// Windows process creation flag that suppresses console window flashes.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Result of [`GitCmd::run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutput {
    pub end: RunEnd,
    pub stdout: Vec<u8>,
    /// Lossy UTF-8, redacted.
    pub stderr: String,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.end.success()
    }

    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

/// A command to run: `git` by default, `gh` with [`GitCmd::program`].
#[derive(Debug, Clone)]
pub struct GitCmd {
    program: OsString,
    cwd: PathBuf,
    args: Vec<OsString>,
    timeout: Duration,
    cancel: Option<Arc<AtomicBool>>,
    stdin: Option<Vec<u8>>,
    env: Vec<(OsString, OsString)>,
    optional_locks: bool,
}

impl GitCmd {
    /// `git` in `cwd`, 30 s limit, optional locks taken.
    pub fn new(cwd: &Path) -> Self {
        Self {
            program: OsString::from("git"),
            cwd: cwd.to_path_buf(),
            args: Vec::new(),
            timeout: Duration::from_secs(30),
            cancel: None,
            stdin: None,
            env: Vec::new(),
            optional_locks: true,
        }
    }

    /// Runs another program (`gh`) with the same environment and logging.
    pub fn program(mut self, program: impl AsRef<OsStr>) -> Self {
        self.program = program.as_ref().to_owned();
        self
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Setting the flag kills the process; the result is `Cancelled`.
    pub fn cancel(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cancel = Some(flag);
        self
    }

    /// Bytes written to stdin (a patch for `git apply`). Without it stdin is
    /// null.
    pub fn stdin(mut self, bytes: Vec<u8>) -> Self {
        self.stdin = Some(bytes);
        self
    }

    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    /// Reads (status, diff, log) skip optional locks so they never fight the
    /// user's own git over `index.lock` (`GIT_OPTIONAL_LOCKS=0`).
    pub fn read_only(mut self) -> Self {
        self.optional_locks = false;
        self
    }

    /// The command line as logged (before redaction): program and arguments,
    /// those with spaces quoted.
    pub fn display(&self) -> String {
        let mut line = self.program.to_string_lossy().into_owned();
        for arg in &self.args {
            let arg = arg.to_string_lossy();
            line.push(' ');
            if arg.is_empty() || arg.contains(char::is_whitespace) {
                line.push('"');
                line.push_str(&arg);
                line.push('"');
            } else {
                line.push_str(&arg);
            }
        }
        line
    }

    /// Argument list (for "Run in Terminal").
    pub fn arg_strings(&self) -> Vec<String> {
        std::iter::once(&self.program)
            .chain(&self.args)
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// Runs the command to the end, the time limit or a cancel, and logs it.
    pub fn run(self) -> GitOutput {
        let started = SystemTime::now();
        let result = self.execute();
        output::record(
            started,
            self.cwd.clone(),
            &self.display(),
            result.end.clone(),
            &result.stdout,
            &result.stderr,
        );
        if !result.success() {
            log::debug!(
                "{} in {}: {:?}",
                self.display(),
                self.cwd.display(),
                result.end
            );
        }
        result
    }

    fn build(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args)
            .current_dir(&self.cwd)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS_REQUIRE", "never")
            // Some answers are told by their message, in English.
            .env("LANGUAGE", "en")
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !self.optional_locks {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        for (key, value) in &self.env {
            cmd.env(key, value);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(unix)]
        {
            // Own process group: a kill reaches ssh and credential helpers too.
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd
    }

    fn execute(&self) -> GitOutput {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return GitOutput {
                end: RunEnd::Cancelled,
                stdout: Vec::new(),
                stderr: String::new(),
            };
        }
        let mut child = match self.build().spawn() {
            Ok(child) => child,
            Err(err) => {
                return GitOutput {
                    end: RunEnd::SpawnFailed(err.to_string()),
                    stdout: Vec::new(),
                    stderr: String::new(),
                };
            }
        };

        if let (Some(bytes), Some(mut pipe)) = (self.stdin.clone(), child.stdin.take()) {
            // Written on a thread: a big patch must not deadlock against a
            // full stdout pipe.
            thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            });
        }
        let stdout = child.stdout.take().map(drain);
        let stderr = child.stderr.take().map(drain);

        let deadline = Instant::now() + self.timeout;
        let end = loop {
            match child.try_wait() {
                Ok(Some(status)) => break RunEnd::Exited(status.code().unwrap_or(-1)),
                Ok(None) => {
                    if self
                        .cancel
                        .as_ref()
                        .is_some_and(|flag| flag.load(Ordering::Acquire))
                    {
                        kill_tree(&mut child);
                        break RunEnd::Cancelled;
                    }
                    if Instant::now() >= deadline {
                        kill_tree(&mut child);
                        break RunEnd::TimedOut;
                    }
                    thread::sleep(POLL_STEP);
                }
                Err(err) => {
                    kill_tree(&mut child);
                    break RunEnd::SpawnFailed(err.to_string());
                }
            }
        };

        let stdout = stdout.map(|rx| collect(&rx)).unwrap_or_default();
        let stderr = stderr.map(|rx| collect(&rx)).unwrap_or_default();
        let stderr = output::redact(&String::from_utf8_lossy(&stderr)).into_owned();
        GitOutput {
            end,
            stdout,
            stderr,
        }
    }
}

/// Reads `pipe` to its end on a thread, piece by piece.
pub(crate) fn drain(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = vec![0; 64 * 1024];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if tx.send(buf[..n].to_vec()).is_ok() => {}
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                _ => break,
            }
        }
    });
    rx
}

/// What an ended process wrote. Something it left running (a hook that
/// starts a server) may hold the pipe open: it is not waited for.
pub(crate) fn collect(rx: &Receiver<Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    while let Ok(piece) = rx.recv_timeout(PIPE_GRACE) {
        out.extend_from_slice(&piece);
    }
    out
}

/// Kills the process and its children (ssh, credential helpers), then reaps
/// it.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(child.id()) {
            // SAFETY: plain syscall; a negative pid targets the process group
            // created with `process_group(0)`, which only holds our command.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_available() -> bool {
        GitCmd::new(Path::new(".")).arg("--version").run().success()
    }

    #[test]
    fn what_a_hook_leaves_running_is_not_waited_for() {
        if !git_available() {
            return;
        }
        let started = Instant::now();
        let out = GitCmd::new(Path::new("."))
            .args(["-c", "alias.serve=!echo ready; sleep 20 &", "serve"])
            .run();
        assert_eq!(out.stdout_text().trim(), "ready", "{out:?}");
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn runs_git_and_logs_the_command() {
        if !git_available() {
            return;
        }
        let out = GitCmd::new(Path::new("."))
            .args(["--version"])
            .read_only()
            .run();
        assert!(out.success(), "{out:?}");
        assert!(out.stdout_text().starts_with("git version"));
        let logged = output::entries()
            .into_iter()
            .rev()
            .find(|e| e.command == "git --version")
            .expect("logged");
        assert_eq!(logged.end, RunEnd::Exited(0));
        assert!(logged.output.starts_with("git version"));
    }

    #[test]
    fn sets_the_no_prompt_environment() {
        if !git_available() {
            return;
        }
        // `git var` cannot print arbitrary variables; an alias through the
        // shell can, where `sh` exists (Git for Windows ships one).
        let out = GitCmd::new(Path::new("."))
            .args([
                "-c",
                "alias.envx=!echo $GIT_TERMINAL_PROMPT:$SSH_ASKPASS_REQUIRE",
                "envx",
            ])
            .run();
        if out.success() {
            assert_eq!(out.stdout_text().trim(), "0:never");
        }
    }

    #[test]
    fn failure_keeps_exit_code_and_stderr() {
        if !git_available() {
            return;
        }
        let dir = std::env::temp_dir();
        let out = GitCmd::new(&dir)
            .args(["rev-parse", "--verify", "xlr8-no-such-ref-^{commit}"])
            .run();
        assert!(
            matches!(out.end, RunEnd::Exited(code) if code != 0),
            "{out:?}"
        );
    }

    #[test]
    fn missing_program_is_a_spawn_failure() {
        let out = GitCmd::new(Path::new("."))
            .program("xlr8-definitely-not-a-program")
            .run();
        assert!(matches!(out.end, RunEnd::SpawnFailed(_)), "{out:?}");
    }

    fn sleeper() -> GitCmd {
        #[cfg(windows)]
        let cmd = GitCmd::new(Path::new("."))
            .program("ping")
            .args(["-n", "30", "127.0.0.1"]);
        #[cfg(not(windows))]
        let cmd = GitCmd::new(Path::new(".")).program("sleep").arg("30");
        cmd
    }

    #[test]
    fn time_limit_kills_the_process() {
        let started = Instant::now();
        let out = sleeper().timeout(Duration::from_millis(300)).run();
        assert_eq!(out.end, RunEnd::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn cancel_kills_the_process() {
        let flag = Arc::new(AtomicBool::new(false));
        let setter = Arc::clone(&flag);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            setter.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let out = sleeper().cancel(flag).run();
        assert_eq!(out.end, RunEnd::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn stdin_is_piped_when_given() {
        if !git_available() {
            return;
        }
        let out = GitCmd::new(Path::new("."))
            .args(["hash-object", "--stdin"])
            .stdin(b"hello\n".to_vec())
            .run();
        assert!(out.success(), "{out:?}");
        assert_eq!(
            out.stdout_text().trim(),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
    }

    #[test]
    fn display_quotes_arguments_with_spaces() {
        let cmd = GitCmd::new(Path::new(".")).args(["commit", "-m", "two words", ""]);
        assert_eq!(cmd.display(), r#"git commit -m "two words" """#);
        assert_eq!(cmd.arg_strings(), ["git", "commit", "-m", "two words", ""]);
    }
}
