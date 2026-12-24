//! The Alerts section of the Project tab (v1.10.0): what may be going wrong in
//! the project, from git and its `.env` files. Runs on `project-alerts`.
//! An alert names files and variables, never values.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::env;
use crate::scm::exec::GitCmd;

/// Each git command of a check.
const TIMEOUT: Duration = Duration::from_secs(5);
/// Files listed per kind; the rest are counted.
const PER_KIND: usize = 5;

/// Tokens of known services and private keys, as `git grep -E` reads them.
const SECRETS: [&str; 7] = [
    "AKIA[0-9A-Z]{16}",
    "gh[pousr]_[A-Za-z0-9]{36}",
    "sk-(ant|proj)-[A-Za-z0-9_-]{20}",
    "sk_live_[0-9A-Za-z]{24}",
    "xox[baprs]-[0-9A-Za-z-]{20}",
    "AIza[0-9A-Za-z_-]{35}",
    "-----BEGIN [A-Z ]*PRIVATE KEY-----",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Something is exposed or broken.
    Error,
    Warning,
}

/// What the alert's button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// Adds this line to the root's `.gitignore`.
    Ignore(String),
    /// Copies a command for the user to run.
    Copy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub level: Level,
    pub title: String,
    pub detail: String,
    /// What a click opens.
    pub path: Option<PathBuf>,
    pub fix: Option<Fix>,
}

/// Every alert of the project, the worst first.
pub fn check(cwd: &Path, root: &Path, chosen: Option<&Path>) -> Vec<Alert> {
    let mut out = Vec::new();
    if let Some(tracked) = list(root, &["ls-files", "-z"]) {
        in_git(root, &tracked, &mut out);
        conflicts(root, &mut out);
        not_ignored(cwd, root, &tracked, &mut out);
        secrets(root, &mut out);
    }
    missing(cwd, root, chosen, &mut out);
    out.sort_by_key(|a| a.level);
    out
}

/// Adds `line` to the `.gitignore` of `root`.
pub fn ignore(root: &Path, line: &str) -> Result<(), String> {
    let path = root.join(".gitignore");
    let failed = |e: std::io::Error| format!("Cannot write .gitignore: {e}");
    let mut text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(failed(e)),
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(eol);
    }
    text.push_str(line);
    text.push_str(eol);
    crate::files::ops::write_file_atomic(&path, text.as_bytes())
        .map(|_| ())
        .map_err(|e| format!("Cannot write .gitignore: {e}"))
}

/// The NUL-separated answer of a git command that only reads; `None` when it
/// failed (not a repository, no git).
fn list(root: &Path, args: &[&str]) -> Option<Vec<String>> {
    answer(GitCmd::new(root).args(args))
}

fn answer(command: GitCmd) -> Option<Vec<String>> {
    let out = command.timeout(TIMEOUT).read_only().run();
    out.success().then(|| {
        out.stdout
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    })
}

/// Whether the file `path` is a private key or a credentials file by name.
fn is_key(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let ends = [".p12", ".pfx", ".jks", ".keystore", ".ppk"];
    matches!(
        name.as_str(),
        "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | ".netrc" | ".pgpass"
    ) || ends.iter().any(|end| name.ends_with(end))
}

fn in_git(root: &Path, tracked: &[String], out: &mut Vec<Alert>) {
    let exposed = tracked
        .iter()
        .filter(|p| env::holds_values(Path::new(p)) || is_key(p));
    for path in exposed.take(PER_KIND) {
        out.push(Alert {
            level: Level::Error,
            title: format!("{path} is in git"),
            detail: "Stop tracking it and change its secrets".to_owned(),
            path: Some(root.join(path)),
            fix: Some(Fix::Copy(format!("git rm --cached \"{path}\""))),
        });
    }
}

fn conflicts(root: &Path, out: &mut Vec<Alert>) {
    // `mode hash stage\tpath`, up to three per file.
    let mut paths: Vec<String> = list(root, &["ls-files", "-u", "-z"])
        .unwrap_or_default()
        .iter()
        .filter_map(|line| line.split_once('\t'))
        .map(|(_, path)| path.to_owned())
        .collect();
    paths.dedup();
    if let Some(first) = paths.first() {
        out.push(Alert {
            level: Level::Error,
            title: match paths.len() {
                1 => format!("{first} has conflicts"),
                n => format!("{n} files have conflicts"),
            },
            detail: "Resolve them to commit".to_owned(),
            path: Some(root.join(first)),
            fix: None,
        });
    }
}

fn not_ignored(cwd: &Path, root: &Path, tracked: &[String], out: &mut Vec<Alert>) {
    let relative = |path: &Path| {
        let path = path.strip_prefix(root).ok()?;
        Some(path.to_string_lossy().replace('\\', "/"))
    };
    let files: Vec<String> = env::files(cwd, root)
        .iter()
        .filter(|path| env::holds_values(path))
        .filter_map(|path| relative(path))
        .filter(|path| !tracked.contains(path))
        .collect();
    if files.is_empty() {
        return;
    }
    // It fails when it ignores none of them.
    let asked = GitCmd::new(root)
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(files.join("\0").into_bytes());
    let ignored = answer(asked).unwrap_or_default();
    for path in files.iter().filter(|p| !ignored.contains(p)) {
        out.push(Alert {
            level: Level::Warning,
            title: format!("{path} is not ignored"),
            detail: "A commit could include it".to_owned(),
            path: Some(root.join(path)),
            fix: Some(Fix::Ignore(format!("/{path}"))),
        });
    }
}

fn secrets(root: &Path, out: &mut Vec<Alert>) {
    let mut args = vec!["grep", "-lzIE"];
    for pattern in SECRETS {
        args.extend(["-e", pattern]);
    }
    args.extend(["--", ":/"]);
    // Fails when nothing matches. The files of `in_git` are already there.
    let found = list(root, &args).unwrap_or_default();
    let found = found
        .iter()
        .filter(|p| !env::holds_values(Path::new(p)) && !is_key(p));
    for path in found.take(PER_KIND) {
        out.push(Alert {
            level: Level::Warning,
            title: format!("Possible secret in {path}"),
            detail: "It looks like a token or a private key".to_owned(),
            path: Some(root.join(path)),
            fix: None,
        });
    }
}

fn missing(cwd: &Path, root: &Path, chosen: Option<&Path>, out: &mut Vec<Alert>) {
    let view = env::view(cwd, root, chosen);
    let missing = view
        .entries
        .iter()
        .filter(|e| e.state == env::EnvKeyState::Missing)
        .count();
    if missing > 0
        && let Some(file) = view.file
    {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let s = if missing == 1 { "" } else { "s" };
        out.push(Alert {
            level: Level::Warning,
            title: format!("{missing} variable{s} missing in {name}"),
            detail: "See Environment".to_owned(),
            path: Some(file),
            fix: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> bool {
        GitCmd::new(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .run()
            .success()
    }

    #[test]
    fn exposed_files_are_found_and_ignoring_one_clears_it() {
        let dir = std::env::temp_dir().join(format!("xlr8-alerts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Not a repository: only the variables are compared.
        std::fs::write(dir.join(".env.example"), "A=\nB=\n").unwrap();
        std::fs::write(dir.join(".env"), "A=1\n").unwrap();
        let titles = |dir: &Path| -> Vec<String> {
            let alerts = check(dir, dir, None);
            alerts.into_iter().map(|a| a.title).collect()
        };
        // A temp folder inside a repository would change the answer.
        if git(&dir, &["rev-parse"]) || !git(&dir, &["init", "-q"]) {
            return;
        }
        assert_eq!(
            titles(&dir),
            [".env is not ignored", "1 variable missing in .env"]
        );
        ignore(&dir, "/.env").unwrap();
        assert_eq!(titles(&dir), ["1 variable missing in .env"]);

        let token = format!("ghp_{}", "a1".repeat(18));
        std::fs::write(dir.join("a.txt"), format!("t = {token}\n")).unwrap();
        std::fs::write(dir.join("id_rsa"), "x").unwrap();
        assert!(git(
            &dir,
            &["add", "-f", "a.txt", "id_rsa", ".env", ".env.example"]
        ));
        let alerts = check(&dir, &dir, None);
        let titles: Vec<&str> = alerts.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                ".env is in git",
                "id_rsa is in git",
                "Possible secret in a.txt",
                "1 variable missing in .env"
            ]
        );
        assert_eq!(alerts[0].level, Level::Error);
        assert!(!format!("{alerts:?}").contains(&token), "never a value");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
