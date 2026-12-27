//! Temporary git repositories for the SPEC 17 tests.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A fresh repo (branch `main`, a test identity, no signing, no hooks from
/// the user's template) removed on drop.
pub struct TempRepo {
    dir: PathBuf,
}

impl TempRepo {
    /// `None` when `git` is not installed (the test is skipped).
    pub fn new(name: &str) -> Option<Self> {
        let ok = Command::new("git")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return None;
        }
        let dir = std::env::temp_dir().join(format!(
            "xlr8-scm-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create repo dir");
        let repo = Self { dir };
        repo.git(&["init", "-q", "-b", "main", "--template="]);
        for (key, value) in [
            ("user.name", "xlr8 test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            repo.git(&["config", key, value]);
        }
        Some(repo)
    }

    /// Another one in the same state.
    pub fn copy(&self) -> Self {
        fn copy_dir(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).expect("create dir");
            for entry in std::fs::read_dir(from).expect("read dir") {
                let from = entry.expect("entry").path();
                let to = to.join(from.file_name().expect("name"));
                if from.is_dir() {
                    copy_dir(&from, &to);
                } else {
                    std::fs::copy(&from, &to).expect("copy file");
                }
            }
        }
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = self.dir.with_extension(format!("copy{n}"));
        copy_dir(&self.dir, &dir);
        Self { dir }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// Runs git in the repo and panics when it fails; returns stdout.
    pub fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create dirs");
        }
        std::fs::write(path, text).expect("write file");
    }

    pub fn remove(&self, rel: &str) {
        std::fs::remove_file(self.dir.join(rel)).expect("remove file");
    }

    pub fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    /// The commands that the app ran in its folders after the entry `since`
    /// of the Git output.
    pub fn commands_since(&self, since: u64) -> Vec<String> {
        let name = self.dir.file_name().expect("name");
        super::output::entries()
            .into_iter()
            .filter(|e| e.seq > since && e.dir.components().any(|c| c.as_os_str() == name))
            .map(|e| e.command)
            .collect()
    }

    /// `git diff --cached --name-only`, sorted.
    pub fn staged(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .git(&[
                "-c",
                "core.quotepath=false",
                "diff",
                "--cached",
                "--name-only",
            ])
            .lines()
            .map(str::to_owned)
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
