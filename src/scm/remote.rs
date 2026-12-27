//! Network operations of the Source Control panel (SPEC 17): fetch, pull,
//! push and sync. They run with the 300 s network limit and the operation's
//! cancel flag; a failure that looks like missing credentials becomes
//! [`ScmError::AuthRequired`] with the command, for «Run in Terminal».
//!
//! The user's credential helper and SSH agent work as in their terminal;
//! nothing here can prompt (`GIT_TERMINAL_PROMPT=0`, see `exec`).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::exec::GitCmd;
use super::ops::{LOCAL_TIMEOUT, NETWORK_TIMEOUT, ScmError, has_conflicts, run_cmd};
use super::output::RunEnd;

/// What a network command's stderr says when it lacked credentials (or a
/// host key) and could not ask for them.
pub fn is_auth_failure(stderr: &str) -> bool {
    const SIGNS: &[&str] = &[
        "Authentication failed",
        "could not read Username",
        "could not read Password",
        "terminal prompts disabled",
        "Permission denied (publickey",
        "Host key verification failed",
        "Invalid username or password",
        "HTTP Basic: Access denied",
        "The requested URL returned error: 401",
        "The requested URL returned error: 403",
        "fatal: Authentication",
    ];
    SIGNS.iter().any(|s| stderr.contains(s))
}

/// Runs a network `git <args>` in `repo`.
fn network(repo: &Path, args: &[&str], cancel: &Arc<AtomicBool>) -> Result<(), ScmError> {
    let cmd = GitCmd::new(repo)
        .args(args)
        .timeout(NETWORK_TIMEOUT)
        .cancel(Arc::clone(cancel));
    let command = cmd.arg_strings();
    match run_cmd(&cmd) {
        Err(ScmError::Git { stderr, .. }) if is_auth_failure(&stderr) => {
            Err(ScmError::AuthRequired { command })
        }
        other => other,
    }
}

fn read(repo: &Path, args: &[&str]) -> Option<String> {
    let out = GitCmd::new(repo)
        .args(args)
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run();
    (out.end == RunEnd::Exited(0)).then(|| out.stdout_text().trim().to_owned())
}

/// The checked-out branch (`None` when detached).
pub fn current_branch(repo: &Path) -> Option<String> {
    read(repo, &["symbolic-ref", "-q", "--short", "HEAD"]).filter(|b| !b.is_empty())
}

/// The current branch's upstream (`origin/main`).
pub fn upstream(repo: &Path) -> Option<String> {
    read(
        repo,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )
    .filter(|u| !u.is_empty())
}

/// `origin`, else the only remote.
pub fn default_remote(repo: &Path) -> Option<String> {
    let remotes: Vec<String> = read(repo, &["remote"])?
        .lines()
        .map(str::to_owned)
        .collect();
    if remotes.iter().any(|r| r == "origin") {
        return Some("origin".to_owned());
    }
    match remotes.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// The remote for a branch without upstream: `remote`, else the default.
fn remote_or_default(repo: &Path, remote: Option<&str>) -> Result<String, ScmError> {
    remote
        .map(str::to_owned)
        .or_else(|| default_remote(repo))
        .ok_or_else(|| ScmError::Git {
            code: -1,
            stderr: "No remote to use: add one, or choose it".to_owned(),
        })
}

/// `git fetch` of `remote` (the default when `None`), every remote with
/// `all`; `prune` drops remote branches that are gone.
pub fn fetch(
    repo: &Path,
    remote: Option<&str>,
    prune: bool,
    all: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<(), ScmError> {
    let mut args = vec!["fetch"];
    if prune {
        args.push("--prune");
    }
    if all {
        args.push("--all");
    } else if let Some(remote) = remote {
        args.push(remote);
    }
    network(repo, &args, cancel)
}

/// `git pull` (merge unless `rebase`; the user's `pull.rebase` wins when
/// set). Without upstream, from the branch of the same name on `remote`.
/// Conflicts answer [`ScmError::Conflicts`].
pub fn pull(
    repo: &Path,
    rebase: bool,
    remote: Option<&str>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), ScmError> {
    let mut args = vec!["pull".to_owned()];
    let (merges, upstream) = std::thread::scope(|scope| {
        let merges = || !rebase && read(repo, &["config", "--get", "pull.rebase"]).is_none();
        let spawned = std::thread::Builder::new().spawn_scoped(scope, merges);
        let upstream = upstream(repo);
        let answered = spawned.ok().and_then(|thread| thread.join().ok());
        (answered.unwrap_or_else(merges), upstream)
    });
    if rebase {
        args.push("--rebase".to_owned());
    } else if merges {
        // Unset: merge, instead of git refusing divergent branches.
        args.push("--no-rebase".to_owned());
    }
    if upstream.is_none() {
        let branch = current_branch(repo).ok_or_else(|| ScmError::Git {
            code: -1,
            stderr: "Pull needs a branch (HEAD is detached)".to_owned(),
        })?;
        args.push(remote_or_default(repo, remote)?);
        args.push(branch);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match network(repo, &args, cancel) {
        Err(ScmError::Git { .. }) if has_conflicts(repo) => Err(ScmError::Conflicts),
        other => other,
    }
}

/// `git push` (`--force-with-lease` when asked). Without upstream:
/// `git push -u <remote> <branch>`.
pub fn push(
    repo: &Path,
    force_with_lease: bool,
    remote: Option<&str>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), ScmError> {
    let mut args = vec!["push".to_owned()];
    if force_with_lease {
        args.push("--force-with-lease".to_owned());
    }
    if upstream(repo).is_none() {
        let branch = current_branch(repo).ok_or_else(|| ScmError::Git {
            code: -1,
            stderr: "Push needs a branch (HEAD is detached)".to_owned(),
        })?;
        args.push("-u".to_owned());
        args.push(remote_or_default(repo, remote)?);
        args.push(branch);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    network(repo, &args, cancel)
}

/// `git push --tags` to the upstream's remote (or the default one).
pub fn push_tags(repo: &Path, cancel: &Arc<AtomicBool>) -> Result<(), ScmError> {
    let remote = upstream(repo)
        .and_then(|u| u.split_once('/').map(|(r, _)| r.to_owned()))
        .or_else(|| default_remote(repo))
        .ok_or_else(|| ScmError::Git {
            code: -1,
            stderr: "No remote to push the tags to".to_owned(),
        })?;
    network(repo, &["push", &remote, "--tags"], cancel)
}

/// `git push -u <remote> <name>`.
pub fn publish_branch(
    repo: &Path,
    name: &str,
    remote: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<(), ScmError> {
    network(repo, &["push", "-u", remote, name], cancel)
}

/// Pull, then push if a commit is left to push.
pub fn sync(repo: &Path, cancel: &Arc<AtomicBool>) -> Result<(), ScmError> {
    pull(repo, false, None, cancel)?;
    // Where the push goes, which may not be where the pull comes from. When
    // git cannot tell, the push finds out.
    let left = read(repo, &["rev-list", "--count", "@{push}..HEAD"]);
    if left.as_deref() == Some("0") {
        return Ok(());
    }
    push(repo, false, None, cancel)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::scm::testutil::TempRepo;

    #[test]
    fn auth_failures_are_recognised() {
        assert!(is_auth_failure(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
        ));
        assert!(is_auth_failure(
            "git@github.com: Permission denied (publickey)."
        ));
        assert!(is_auth_failure("remote: HTTP Basic: Access denied"));
        assert!(!is_auth_failure(
            "error: failed to push some refs to 'origin'"
        ));
        assert!(!is_auth_failure(
            "fatal: unable to access: Could not resolve host"
        ));
    }

    /// A bare remote and two clones of it, each with the base commit.
    struct Pair {
        bare: PathBuf,
        a: TempRepo,
        b: TempRepo,
    }

    impl Drop for Pair {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.bare);
        }
    }

    fn pair(name: &str) -> Option<Pair> {
        let a = TempRepo::new(&format!("{name}-a"))?;
        let b = TempRepo::new(&format!("{name}-b"))?;
        let bare = a.path().with_extension("bare.git");
        let _ = std::fs::remove_dir_all(&bare);
        a.git(&[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            &bare.to_string_lossy(),
        ]);
        let url = bare.to_string_lossy().into_owned();
        a.write("f.txt", "base\n");
        a.commit_all("base");
        a.git(&["remote", "add", "origin", &url]);
        b.git(&["remote", "add", "origin", &url]);
        Some(Pair { bare, a, b })
    }

    fn no_cancel() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn counts(repo: &TempRepo) -> String {
        repo.git(&["rev-list", "--left-right", "--count", "@{upstream}...HEAD"])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn push_without_upstream_publishes_then_pull_and_sync_move_commits() {
        let Some(p) = pair("remote-sync") else {
            return;
        };
        let c = no_cancel();
        push(p.a.path(), false, None, &c).expect("first push sets the upstream");
        assert_eq!(upstream(p.a.path()).as_deref(), Some("origin/main"));

        // b gets main by pulling from origin without an upstream.
        pull(p.b.path(), false, Some("origin"), &c).expect("pull into b");
        p.b.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
        assert_eq!(counts(&p.b), "0 0");

        // One commit on each side: Sync leaves both with both.
        p.a.write("a.txt", "from a\n");
        p.a.commit_all("from a");
        push(p.a.path(), false, None, &c).expect("push a");
        p.b.write("b.txt", "from b\n");
        p.b.commit_all("from b");
        fetch(p.b.path(), None, false, false, &c).expect("fetch");
        assert_eq!(counts(&p.b), "1 1", "behind 1, ahead 1");
        sync(p.b.path(), &c).expect("sync");
        assert_eq!(counts(&p.b), "0 0");
        // With nothing left to push, only the pull talks to the remote.
        let pushes = || {
            let since = crate::scm::output::last_seq();
            sync(p.b.path(), &c).expect("sync");
            let commands = p.b.commands_since(since);
            commands.iter().filter(|c| c.contains("git push")).count()
        };
        assert_eq!(pushes(), 0);
        p.b.write("b.txt", "more from b\n");
        p.b.commit_all("more from b");
        assert_eq!(pushes(), 1);
        // What came from the upstream still has to go to the push remote.
        let fork = p.bare.with_extension("fork.git");
        let fork_url = fork.to_string_lossy().into_owned();
        let bare_url = p.bare.to_string_lossy().into_owned();
        let _ = std::fs::remove_dir_all(&fork);
        p.b.git(&["clone", "-q", "--bare", &bare_url, &fork_url]);
        p.b.git(&["remote", "add", "fork", &fork_url]);
        p.b.git(&["fetch", "-q", "fork"]);
        p.b.git(&["config", "remote.pushDefault", "fork"]);
        pull(p.a.path(), false, None, &c).expect("pull a");
        p.a.write("a.txt", "more from a\n");
        p.a.commit_all("more from a");
        push(p.a.path(), false, None, &c).expect("push a");
        assert_eq!(pushes(), 1, "the fork is behind");
        let _ = std::fs::remove_dir_all(&fork);
        let log = p.a.git(&["log", "--format=%s"]);
        assert!(log.contains("from a") && log.contains("from b"), "{log}");
    }

    #[test]
    fn force_with_lease_and_prune() {
        let Some(p) = pair("remote-force") else {
            return;
        };
        let c = no_cancel();
        push(p.a.path(), false, None, &c).expect("publish");
        p.a.git(&["commit", "-q", "--amend", "-m", "rewritten"]);
        assert!(push(p.a.path(), false, None, &c).is_err(), "rejected");
        push(p.a.path(), true, None, &c).expect("force with lease");

        // A remote branch deleted elsewhere goes with --prune.
        p.a.git(&["push", "-q", "origin", "main:gone"]);
        fetch(p.b.path(), Some("origin"), false, false, &c).expect("fetch");
        p.a.git(&["push", "-q", "origin", "--delete", "gone"]);
        fetch(p.b.path(), None, true, false, &c).expect("fetch --prune");
        assert!(!p.b.git(&["branch", "-r"]).contains("origin/gone"));
    }

    #[test]
    fn pull_conflicts_are_reported() {
        let Some(p) = pair("remote-conflict") else {
            return;
        };
        let c = no_cancel();
        push(p.a.path(), false, None, &c).expect("publish");
        pull(p.b.path(), false, Some("origin"), &c).expect("pull");
        p.b.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
        p.a.write("f.txt", "a side\n");
        p.a.commit_all("a");
        push(p.a.path(), false, None, &c).expect("push");
        p.b.write("f.txt", "b side\n");
        p.b.commit_all("b");
        let err = pull(p.b.path(), false, None, &c).expect_err("conflict");
        assert_eq!(err, ScmError::Conflicts);
    }

    #[test]
    fn tags_are_pushed() {
        let Some(p) = pair("remote-tags") else {
            return;
        };
        let c = no_cancel();
        push(p.a.path(), false, None, &c).expect("publish");
        p.a.git(&["tag", "-a", "v1", "-m", "one"]);
        push_tags(p.a.path(), &c).expect("push tags");
        let remote_tags = p.a.git(&["ls-remote", "--tags", "origin"]);
        assert!(remote_tags.contains("refs/tags/v1"), "{remote_tags}");
    }

    #[test]
    fn a_cancelled_fetch_stops() {
        let Some(p) = pair("remote-cancel") else {
            return;
        };
        let c = Arc::new(AtomicBool::new(true));
        let err = fetch(p.b.path(), None, false, false, &c).expect_err("cancelled");
        assert_eq!(err, ScmError::Cancelled);
    }
}
