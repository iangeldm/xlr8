//! The one way xlr8 runs `git` (and `gh`) (SPEC 17): no prompt can hang
//! (`GIT_TERMINAL_PROMPT=0`, `SSH_ASKPASS_REQUIRE=never`, null stdin unless
//! a patch is piped in), a time limit and an optional cancel flag (both
//! kill the whole process tree), stdout and stderr drained on helper threads,
//! and every command logged in Git Output (redacted).
//!
//! The user's credential helper and SSH agent are inherited untouched: their
//! graphical dialogs keep working.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::output::{self, RunEnd};

/// How often the cancel flag, the time limit and the end of a process that
/// left its pipes open are looked at.
const POLL_STEP: Duration = Duration::from_millis(10);

/// The first wait for a process that closed its pipes: it is about to end.
const EXIT_STEP: Duration = Duration::from_micros(200);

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

    /// The process, or the usual `git` if the one without launcher fails.
    fn spawn(&self) -> io::Result<Child> {
        #[cfg(windows)]
        if self.program == "git"
            && let Some(direct) = direct::git()
        {
            let mut cmd = self.build(direct.exe.as_os_str());
            cmd.env("PATH", &direct.path).env("MSYSTEM", direct.system);
            match cmd.spawn() {
                Ok(child) => return Ok(child),
                Err(err) => log::debug!("{}: {err}", direct.exe.display()),
            }
        }
        self.build(&self.program).spawn()
    }

    fn build(&self, program: &OsStr) -> Command {
        let mut cmd = Command::new(program);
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
        let mut child = match self.spawn() {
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
        let mut stdout = Pipe::new(child.stdout.take());
        let mut stderr = Pipe::new(child.stderr.take());
        let mut exit_step = EXIT_STEP;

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
                    // Its pipes close when it ends, unless a hook left
                    // something running with them.
                    if stdout.is_open() {
                        stdout.wait(POLL_STEP);
                    } else if stderr.is_open() {
                        stderr.wait(POLL_STEP);
                    } else {
                        thread::sleep(exit_step);
                        exit_step = (exit_step * 2).min(POLL_STEP);
                    }
                }
                Err(err) => {
                    kill_tree(&mut child);
                    break RunEnd::SpawnFailed(err.to_string());
                }
            }
        };

        let stdout = stdout.finish();
        let stderr = stderr.finish();
        let stderr = output::redact(&String::from_utf8_lossy(&stderr)).into_owned();
        GitOutput {
            end,
            stdout,
            stderr,
        }
    }
}

/// What a process writes to one of its pipes.
struct Pipe {
    /// `None` once closed.
    rx: Option<Receiver<Vec<u8>>>,
    bytes: Vec<u8>,
}

impl Pipe {
    fn new(pipe: Option<impl Read + Send + 'static>) -> Self {
        Self {
            rx: pipe.map(drain),
            bytes: Vec::new(),
        }
    }

    fn is_open(&self) -> bool {
        self.rx.is_some()
    }

    /// Waits until something is written or it closes, at most `limit`.
    fn wait(&mut self, limit: Duration) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.recv_timeout(limit) {
            Ok(piece) => self.bytes.extend_from_slice(&piece),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => self.rx = None,
        }
    }

    /// All of it, once the process ended.
    fn finish(mut self) -> Vec<u8> {
        if let Some(rx) = &self.rx {
            self.bytes.append(&mut collect(rx));
        }
        self.bytes
    }
}

/// Git for Windows without its launcher: the `git.exe` of the PATH only
/// prepares the environment and starts the real one, which doubles the time
/// of a short command.
#[cfg(windows)]
mod direct {
    use std::env;
    use std::ffi::{OsStr, OsString};
    use std::path::PathBuf;
    use std::sync::OnceLock;

    /// Where the real one is, and the `MSYSTEM` of each.
    const SYSTEMS: [(&str, &str); 3] = [
        ("mingw64", "MINGW64"),
        ("clangarm64", "CLANGARM64"),
        ("mingw32", "MINGW32"),
    ];

    #[derive(Debug, PartialEq, Eq)]
    pub(super) struct DirectGit {
        pub exe: PathBuf,
        /// The PATH the launcher would give it: hooks, filters and ssh are
        /// found in the same places.
        pub path: OsString,
        pub system: &'static str,
    }

    /// `None` with any other installation. Looked for once.
    pub(super) fn git() -> Option<&'static DirectGit> {
        static GIT: OnceLock<Option<DirectGit>> = OnceLock::new();
        GIT.get_or_init(|| {
            let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
            find(&env::var_os("PATH")?, home.as_deref())
        })
        .as_ref()
    }

    pub(super) fn find(path: &OsStr, home: Option<&OsStr>) -> Option<DirectGit> {
        let folder = env::split_paths(path)
            .find(|folder| folder.is_absolute() && folder.join("git.exe").is_file())?;
        let name = folder.file_name()?;
        if !name.eq_ignore_ascii_case("cmd") && !name.eq_ignore_ascii_case("bin") {
            return None;
        }
        let root = folder.parent()?;
        let (bin, system) = SYSTEMS
            .iter()
            .map(|(name, system)| (root.join(name).join("bin"), *system))
            .find(|(bin, _)| bin.join("git.exe").is_file())?;
        let own = [bin.clone(), root.join("usr").join("bin")];
        let home = home.map(|home| PathBuf::from(home).join("bin"));
        let path = env::join_paths(own.into_iter().chain(home).chain(env::split_paths(path)));
        Some(DirectGit {
            exe: bin.join("git.exe"),
            path: path.ok()?,
            system,
        })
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

    /// A repository with an identity, removed on drop.
    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("xlr8-exec-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("folder");
            let repo = Self(root);
            repo.git(&["init", "-q"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "user.email", "test@example.invalid"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo.git(&["config", "core.hooksPath", ".git/hooks"]);
            repo
        }

        fn git(&self, args: &[&str]) -> GitOutput {
            let out = GitCmd::new(&self.0).args(args).run();
            assert!(out.success(), "{args:?}: {out:?}");
            out
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).expect("write");
        }

        fn hook(&self, name: &str, script: &str) {
            let hooks = self.0.join(".git").join("hooks");
            std::fs::create_dir_all(&hooks).expect("hooks");
            let path = hooks.join(name);
            std::fs::write(&path, script).expect("hook");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(&path, mode).expect("mode");
            }
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_hook_and_a_filter_find_the_tools_of_git() {
        if !git_available() {
            return;
        }
        let repo = Repo::new("tools");
        repo.git(&["config", "filter.up.clean", "tr a-z A-Z"]);
        repo.write(".gitattributes", "*.txt filter=up\n");
        repo.write("a.txt", "hello\n");
        repo.hook(
            "pre-commit",
            "#!/bin/sh\necho x | sed s/x/ran/ > hook-ran\n",
        );
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "one"]);
        assert_eq!(repo.git(&["show", "HEAD:a.txt"]).stdout_text(), "HELLO\n");
        let ran = std::fs::read_to_string(repo.0.join("hook-ran")).expect("the hook ran");
        assert_eq!(ran, "ran\n");
    }

    #[test]
    fn a_hook_that_leaves_a_process_does_not_hold_the_commit() {
        if !git_available() {
            return;
        }
        let repo = Repo::new("left");
        repo.write("a", "a\n");
        repo.hook("post-commit", "#!/bin/sh\nsleep 20 &\n");
        repo.git(&["add", "-A"]);
        let started = Instant::now();
        repo.git(&["commit", "-q", "-m", "one"]);
        assert!(started.elapsed() < Duration::from_secs(15));
        repo.git(&["rev-parse", "--verify", "HEAD"]);
    }

    #[cfg(windows)]
    #[test]
    fn without_the_launcher_the_environment_is_the_same() {
        let Some(direct) = direct::git() else {
            return;
        };
        let ask = |mut cmd: Command| {
            let out = cmd.output().expect("git");
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
            lines.sort();
            lines
        };
        // The variables, where ssh is, and which `sh` runs the hooks.
        let script = "alias.envx=!env; command -v ssh sh";
        let cmd = GitCmd::new(Path::new(".")).args(["-c", script, "envx"]);
        let launcher = ask(cmd.build(OsStr::new("git")));
        let mut without = cmd.build(direct.exe.as_os_str());
        without
            .env("PATH", &direct.path)
            .env("MSYSTEM", direct.system);
        assert!(launcher.len() > 5, "{launcher:?}");
        assert_eq!(ask(without), launcher);
    }

    #[cfg(windows)]
    #[test]
    fn only_git_for_windows_goes_without_the_launcher() {
        let root = std::env::temp_dir().join(format!("xlr8-direct-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = |rel: &str| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, "").expect("write");
        };
        let find = |folder: &str| direct::find(root.join(folder).as_os_str(), None);
        file("full/cmd/git.exe");
        file("full/bin/git.exe");
        file("full/mingw64/bin/git.exe");
        file("arm/cmd/git.exe");
        file("arm/clangarm64/bin/git.exe");
        file("bare/cmd/git.exe");
        file("shims/git.exe");
        let full = find("full/cmd").expect("the one of mingw64");
        assert_eq!(full.exe, root.join("full/mingw64/bin/git.exe"));
        let folders: Vec<PathBuf> = std::env::split_paths(&full.path).collect();
        assert_eq!(
            folders,
            [
                root.join("full/mingw64/bin"),
                root.join("full/usr/bin"),
                root.join("full/cmd")
            ]
        );
        assert_eq!(find("full/bin").map(|git| git.exe), Some(full.exe));
        assert_eq!(find("arm/cmd").map(|git| git.system), Some("CLANGARM64"));
        // Without the real one, or in the PATH by itself, the usual `git`.
        assert_eq!(find("bare/cmd"), None);
        assert_eq!(find("shims"), None);
        assert_eq!(find("full/mingw64/bin"), None);
        assert_eq!(find("nothing"), None);
        let _ = std::fs::remove_dir_all(&root);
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
