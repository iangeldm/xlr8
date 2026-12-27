//! Write operations of the Source Control panel (SPEC 17), run one at a time
//! on the threads of `ScmWorker` with the git CLI (hooks, signing and credential helpers
//! behave as in the user's terminal).

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::Queue;
use super::exec::{GitCmd, GitOutput};
use super::output::RunEnd;
use super::patch::{HunkAction, HunkRange, apply_hunk};
use super::remote;
use crate::files::ops::write_file_atomic;
use crate::git::{ChangeKind, RefreshScope};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Time limit of a local operation.
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);

/// Time limit of a network operation (fetch, pull, push, clone, publish).
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);

/// Time limit of a commit: hooks (linters, tests) may take a while.
pub const COMMIT_TIMEOUT: Duration = Duration::from_secs(300);

/// Wait before the one retry when another git holds `index.lock`.
pub const INDEX_LOCK_RETRY: Duration = Duration::from_millis(500);

/// A write operation on a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScmOp {
    /// Paths relative to the repo root.
    Stage(Vec<PathBuf>),
    Unstage(Vec<PathBuf>),
    /// Stage, unstage or discard one hunk of `path` (see [`super::patch`]).
    Hunk {
        path: PathBuf,
        hunk: HunkRange,
        action: HunkAction,
    },
    /// Reverts the working tree changes of these paths to the index;
    /// untracked ones are deleted for good.
    Discard(Vec<PathBuf>),
    StageAll,
    UnstageAll,
    /// Every working tree change reverted, every untracked file deleted.
    DiscardAll,
    /// «Add to .gitignore»: appends each path, anchored to the root.
    Ignore(Vec<PathBuf>),
    /// `git commit` with `message` (read from stdin, so it is kept as
    /// typed); `amend` with an empty message keeps the last one
    /// (`--no-edit`); `stage_all` runs `git add -A` first (smart commit).
    Commit {
        message: String,
        amend: bool,
        stage_all: bool,
    },
    AddRemote {
        name: String,
        url: String,
    },
    RemoveRemote {
        name: String,
    },
    RenameRemote {
        from: String,
        to: String,
    },
    /// `git fetch` of `remote` (the default when `None`), `--all`,
    /// `--prune`.
    Fetch {
        remote: Option<String>,
        prune: bool,
        all: bool,
    },
    /// `remote`: only used without an upstream.
    Pull {
        rebase: bool,
        remote: Option<String>,
    },
    /// `remote`: only used without an upstream (then `push -u`).
    Push {
        force_with_lease: bool,
        remote: Option<String>,
    },
    /// Pull, then push.
    Sync,
    /// Switch to `target`: a local branch, a remote one (a local branch
    /// tracking it is created, `git switch --track`), a tag or a commit
    /// (detached HEAD). `mode` says what happens to local changes.
    Checkout {
        target: String,
        mode: CheckoutMode,
    },
    /// `git switch -c` (or `git branch` without `checkout`) at `from` (HEAD
    /// when `None`).
    CreateBranch {
        name: String,
        from: Option<String>,
        checkout: bool,
    },
    /// `git merge --no-edit <branch>` into the current branch.
    Merge {
        branch: String,
    },
    /// `git rebase <onto>` of the current branch.
    Rebase {
        onto: String,
    },
    /// Continue the merge (`git commit --no-edit`) or rebase (`git rebase
    /// --continue`) in progress, with `GIT_EDITOR=true`.
    Continue,
    /// `git merge --abort` or `git rebase --abort`.
    Abort,
    /// Accept one side of a conflicted file (`git checkout --ours/--theirs`
    /// and `git add`).
    TakeSide {
        path: PathBuf,
        side: ConflictSide,
    },
    /// `git add` of conflicted files the user resolved.
    MarkResolved(Vec<PathBuf>),
    /// `git stash push` (untracked files too with `include_untracked`).
    StashPush {
        message: Option<String>,
        include_untracked: bool,
    },
    /// `git stash apply` (or `pop`) of `stash@{index}`; conflicts answer
    /// [`ScmError::Conflicts`] (a pop then keeps the entry).
    StashApply {
        index: u32,
        pop: bool,
    },
    /// `git stash drop stash@{index}`.
    StashDrop {
        index: u32,
    },
    /// The files of `stash@{index}` (answers [`ScmReply::StashFiles`]).
    StashFiles {
        index: u32,
    },
    /// `git init` in `dir` (the request's repo is that folder too).
    Init {
        dir: PathBuf,
    },
    /// `git clone <url>` into a new folder of `dest` (answers
    /// [`ScmReply::Cloned`]).
    Clone {
        url: String,
        dest: PathBuf,
    },
    /// `gh repo create` of the repo, with `origin` and a push.
    Publish {
        name: String,
        description: Option<String>,
        private: bool,
    },
    /// One page of the commit graph: `count` commits after `skip`, lanes
    /// going on from `lanes` (answers [`ScmReply::Graph`]).
    GraphPage {
        scope: super::graph::GraphScope,
        /// The current branch has an upstream (from RepoInfo).
        has_upstream: bool,
        skip: usize,
        count: usize,
        lanes: super::graph::LaneState,
    },
    /// The files commit `hash` changed (first parent; `merge` adds `-m
    /// --first-parent`); answers [`ScmReply::CommitFiles`].
    CommitFiles {
        hash: String,
        merge: bool,
    },
    /// `git tag <name>` at HEAD; with a message, an annotated tag
    /// (`-a -m`).
    CreateTag {
        name: String,
        message: Option<String>,
    },
    /// `git tag -d <name>` (local only).
    DeleteTag {
        name: String,
    },
    /// `git push --tags` to the default remote.
    PushTags,
    /// `git branch -m from to`.
    RenameBranch {
        from: String,
        to: String,
    },
    /// `git branch -d` (`-D` with `force`). Without `force`, a branch that
    /// is not merged answers [`ScmError::NotFullyMerged`].
    DeleteBranch {
        name: String,
        force: bool,
    },
    /// `git push -u <remote> <name>`: the branch gets its upstream.
    PublishBranch {
        name: String,
        remote: String,
    },
    /// `git reset --soft HEAD~1` (the first commit: HEAD is deleted, the
    /// index stays). Unless `confirmed`, a commit already on a remote branch
    /// answers [`ScmReply::ConfirmUndoPublished`] and changes nothing.
    UndoLastCommit {
        confirmed: bool,
    },
}

impl ScmOp {
    /// The thread that runs it. A clone writes in no repository there is.
    pub fn queue(&self) -> Queue {
        match self {
            Self::Push { .. }
            | Self::Fetch { .. }
            | Self::Publish { .. }
            | Self::PublishBranch { .. }
            | Self::PushTags
            | Self::Clone { .. } => Queue::Network,
            Self::GraphPage { .. } | Self::CommitFiles { .. } | Self::StashFiles { .. } => {
                Queue::Read
            }
            _ => Queue::Index,
        }
    }

    /// What to read again when it ends (SPEC 43).
    pub fn refresh_scope(&self) -> RefreshScope {
        match self {
            Self::Hunk {
                action: HunkAction::Stage | HunkAction::Unstage,
                ..
            }
            | Self::Stage(_)
            | Self::Unstage(_)
            | Self::StageAll
            | Self::UnstageAll => RefreshScope::Index,
            Self::Hunk { .. } | Self::Discard(_) | Self::DiscardAll | Self::Ignore(_) => {
                RefreshScope::Files
            }
            Self::Commit { .. } | Self::UndoLastCommit { .. } => RefreshScope::FilesAndHistory,
            Self::Push { .. }
            | Self::Fetch { .. }
            | Self::PublishBranch { .. }
            | Self::PushTags
            | Self::CreateTag { .. }
            | Self::DeleteTag { .. }
            | Self::AddRemote { .. }
            | Self::RemoveRemote { .. }
            | Self::RenameRemote { .. }
            | Self::RenameBranch { .. }
            | Self::DeleteBranch { .. } => RefreshScope::Refs,
            _ => RefreshScope::All,
        }
    }

    /// It takes whole files to the other side of the index.
    pub fn moves_whole_files(&self) -> bool {
        matches!(
            self,
            Self::Stage(_) | Self::Unstage(_) | Self::StageAll | Self::UnstageAll
        )
    }

    /// It leaves the index as it was.
    pub fn keeps_index(&self) -> bool {
        matches!(
            self,
            Self::Discard(_)
                | Self::DiscardAll
                | Self::Hunk {
                    action: HunkAction::Discard,
                    ..
                }
        )
    }

    /// The files or folders it changes, relative to the repository, when they
    /// are the only ones.
    pub fn touched(&self) -> Option<Vec<PathBuf>> {
        match self {
            Self::Stage(paths) | Self::Unstage(paths) | Self::Discard(paths) => Some(paths.clone()),
            Self::Hunk { path, .. } => Some(vec![path.clone()]),
            _ => None,
        }
    }
}

/// A side of a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictSide {
    Ours,
    Theirs,
}

/// What a checkout does with local changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckoutMode {
    /// Plain `git switch`: if it would overwrite local changes, the answer
    /// is [`ScmError::WouldOverwrite`] and nothing changes.
    Plain,
    /// «Stash & Checkout»: stash (untracked included), switch; the stash
    /// stays.
    StashFirst,
    /// «Migrate Changes»: stash, switch, `stash pop`. Conflicts leave the
    /// stash and answer [`ScmError::Conflicts`].
    Migrate,
}

/// What a successful operation answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScmReply {
    Done,
    /// Undo Last Commit: the undone commit's message, for the message box.
    Undone {
        message: String,
    },
    /// Undo Last Commit found the commit on a remote branch: ask first.
    ConfirmUndoPublished,
    /// The files of a commit of the graph.
    CommitFiles {
        hash: String,
        files: Vec<super::graph::CommitFile>,
    },
    /// The folder a clone created.
    Cloned {
        path: PathBuf,
    },
    /// A page of the graph and the lanes open after it.
    Graph {
        page: super::graph::GraphPage,
        lanes: super::graph::LaneState,
    },
    /// The files a stash changed (untracked ones included), repo-relative.
    StashFiles {
        index: u32,
        files: Vec<String>,
    },
}

/// What a queue runs: `op` on the repo at `repo` (its root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScmRequest {
    pub id: u64,
    pub repo: PathBuf,
    pub op: ScmOp,
}

/// Why an operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScmError {
    /// git exited with `code`; `stderr` is already redacted.
    Git {
        code: i32,
        stderr: String,
    },
    Timeout,
    Cancelled,
    /// It did not run: one before it on the same repository failed.
    Skipped,
    /// Publish needs the GitHub CLI (`gh`), which is not installed.
    GhMissing,
    /// `gh` is installed but not signed in.
    GhSignedOut,
    /// The hunk is not in git's diff any more: the view refreshes.
    HunkMismatch,
    /// A checkout would overwrite local changes: the dialog asks.
    WouldOverwrite,
    /// `git branch -d` refused: the branch has commits merged nowhere.
    NotFullyMerged,
    /// A network operation lacked credentials: `command` for «Run in
    /// Terminal».
    AuthRequired {
        command: Vec<String>,
    },
    /// The operation stopped on conflicts; they show in Merge Changes.
    Conflicts,
}

impl fmt::Display for ScmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git { stderr, .. } => {
                // The last meaningful line is the one git means for people.
                let line = stderr
                    .lines()
                    .map(str::trim)
                    .rfind(|l| !l.is_empty())
                    .unwrap_or("git failed");
                f.write_str(line)
            }
            Self::Timeout => f.write_str("git took too long and was stopped"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Skipped => f.write_str("the action before it failed"),
            Self::HunkMismatch => f.write_str("Hunk changed, refreshing"),
            Self::GhMissing => f.write_str("The GitHub CLI (gh) is not installed"),
            Self::GhSignedOut => f.write_str("The GitHub CLI (gh) is not signed in"),
            Self::WouldOverwrite => {
                f.write_str("Your local changes would be overwritten by checkout")
            }
            Self::Conflicts => f.write_str("Conflicts: resolve them in Merge Changes"),
            Self::NotFullyMerged => f.write_str("The branch is not fully merged"),
            Self::AuthRequired { .. } => {
                f.write_str("Authentication required: git could not ask for credentials here")
            }
        }
    }
}

/// Message of a lock that is still held after the retry.
pub const LOCKED_MESSAGE: &str = "Another git process is running in this repository (index.lock exists). Try again when it ends.";

/// Runs `op` in `repo` (no cancel).
#[cfg(test)]
pub fn run(repo: &Path, op: &ScmOp) -> Result<ScmReply, ScmError> {
    run_with(repo, op, &Arc::new(AtomicBool::new(false)))
}

/// Runs `op` in `repo`; setting `cancel` stops a network operation.
pub fn run_with(repo: &Path, op: &ScmOp, cancel: &Arc<AtomicBool>) -> Result<ScmReply, ScmError> {
    match op {
        ScmOp::Commit {
            message,
            amend,
            stage_all,
        } => commit(repo, message, *amend, *stage_all).map(|()| ScmReply::Done),
        ScmOp::Fetch { remote, prune, all } => {
            remote::fetch(repo, remote.as_deref(), *prune, *all, cancel).map(|()| ScmReply::Done)
        }
        ScmOp::Pull { rebase, remote } => {
            remote::pull(repo, *rebase, remote.as_deref(), cancel).map(|()| ScmReply::Done)
        }
        ScmOp::Push {
            force_with_lease,
            remote,
        } => remote::push(repo, *force_with_lease, remote.as_deref(), cancel)
            .map(|()| ScmReply::Done),
        ScmOp::Sync => remote::sync(repo, cancel).map(|()| ScmReply::Done),
        ScmOp::PushTags => remote::push_tags(repo, cancel).map(|()| ScmReply::Done),
        ScmOp::PublishBranch { name, remote } => {
            remote::publish_branch(repo, name, remote, cancel).map(|()| ScmReply::Done)
        }
        ScmOp::UndoLastCommit { confirmed } => undo_last_commit(repo, *confirmed),
        ScmOp::StashFiles { index } => stash_files(repo, *index),
        // The request's repo is the folder to initialize.
        ScmOp::Init { .. } => super::gh::init(repo).map(|()| ScmReply::Done),
        ScmOp::Clone { url, dest } => {
            super::gh::clone(url, dest, cancel).map(|path| ScmReply::Cloned { path })
        }
        ScmOp::Publish {
            name,
            description,
            private,
        } => super::gh::publish(repo, name, description.as_deref(), *private, cancel)
            .map(|()| ScmReply::Done),
        ScmOp::CommitFiles { hash, merge } => {
            let files = super::graph::commit_files(repo, hash, *merge)?;
            Ok(ScmReply::CommitFiles {
                hash: hash.clone(),
                files,
            })
        }
        ScmOp::GraphPage {
            scope,
            has_upstream,
            skip,
            count,
            lanes,
        } => {
            let mut lanes = lanes.clone();
            let page =
                super::graph::load_page(repo, *scope, *has_upstream, *skip, *count, &mut lanes)?;
            Ok(ScmReply::Graph { page, lanes })
        }
        _ => run_simple(repo, op).map(|()| ScmReply::Done),
    }
}

/// `git commit` (see [`ScmOp::Commit`]).
fn commit(repo: &Path, message: &str, amend: bool, stage_all: bool) -> Result<(), ScmError> {
    if stage_all {
        git(repo, &["add", "-A"])?;
    }
    let mut cmd = GitCmd::new(repo).arg("commit").timeout(COMMIT_TIMEOUT);
    if amend {
        cmd = cmd.arg("--amend");
    }
    cmd = if amend && message.trim().is_empty() {
        cmd.arg("--no-edit")
    } else {
        cmd.args(["-F", "-"]).stdin(message.as_bytes().to_vec())
    };
    run_cmd(&cmd)
}

/// `git reset --soft HEAD~1`, or the first commit's HEAD deleted; answers
/// the undone message.
fn undo_last_commit(repo: &Path, confirmed: bool) -> Result<ScmReply, ScmError> {
    let read = |args: &[&str]| {
        GitCmd::new(repo)
            .args(args)
            .read_only()
            .timeout(LOCAL_TIMEOUT)
            .run()
    };
    let message = read(&["log", "-1", "--format=%B"]);
    if !message.success() {
        return result_of(message).map(|()| ScmReply::Done);
    }
    if !confirmed {
        let remotes = read(&["branch", "-r", "--contains", "HEAD"]);
        if remotes.success() && !remotes.stdout_text().trim().is_empty() {
            return Ok(ScmReply::ConfirmUndoPublished);
        }
    }
    let has_parent = read(&["rev-parse", "--verify", "-q", "HEAD~1"]).success();
    if has_parent {
        git(repo, &["reset", "--soft", "HEAD~1"])?;
    } else {
        // The first commit: the branch becomes unborn, the index stays.
        git(repo, &["update-ref", "-d", "HEAD"])?;
    }
    Ok(ScmReply::Undone {
        message: message.stdout_text().trim_end().to_owned(),
    })
}

/// How `git switch` should reach `target`.
fn switch_args(repo: &Path, target: &str) -> Vec<String> {
    let exists = |r: &str| {
        GitCmd::new(repo)
            .args(["show-ref", "--verify", "--quiet", r])
            .read_only()
            .timeout(LOCAL_TIMEOUT)
            .run()
            .success()
    };
    let s = |v: &[&str]| v.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    if exists(&format!("refs/heads/{target}")) {
        return s(&["switch", target]);
    }
    if exists(&format!("refs/remotes/{target}")) {
        // `origin/feature` → a local `feature` tracking it (or the existing
        // local one).
        let local = target.split_once('/').map_or(target, |(_, b)| b);
        if exists(&format!("refs/heads/{local}")) {
            return s(&["switch", local]);
        }
        return s(&["switch", "--track", target]);
    }
    // A tag or a commit: detached HEAD.
    s(&["switch", "--detach", target])
}

/// The number of stash entries.
fn stash_count(repo: &Path) -> usize {
    GitCmd::new(repo)
        .args(["stash", "list", "--format=%gd"])
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run()
        .stdout_text()
        .lines()
        .filter(|l| !l.is_empty())
        .count()
}

/// See [`ScmOp::Checkout`].
fn checkout(repo: &Path, target: &str, mode: CheckoutMode) -> Result<(), ScmError> {
    let args = switch_args(repo, target);
    let switch = || {
        let cmd = GitCmd::new(repo).args(&args).timeout(LOCAL_TIMEOUT);
        match run_cmd(&cmd) {
            Err(ScmError::Git { stderr, .. })
                if stderr.contains("would be overwritten by checkout")
                    || stderr.contains("Please commit your changes or stash them")
                    || stderr.contains("would be removed by checkout") =>
            {
                Err(ScmError::WouldOverwrite)
            }
            other => other,
        }
    };
    if mode == CheckoutMode::Plain {
        return switch();
    }
    let before = stash_count(repo);
    let message = format!("xlr8: checkout to {target}");
    git(
        repo,
        &["stash", "push", "--include-untracked", "-m", &message],
    )?;
    let stashed = stash_count(repo) > before;
    if let Err(err) = switch() {
        // Put the changes back where they were.
        if stashed {
            let _ = git(repo, &["stash", "pop", "--index"]);
        }
        return Err(err);
    }
    if mode == CheckoutMode::Migrate && stashed {
        return match git(repo, &["stash", "pop"]) {
            Ok(()) => Ok(()),
            Err(ScmError::Git { stderr, .. })
                if stderr.contains("CONFLICT") || has_conflicts(repo) =>
            {
                Err(ScmError::Conflicts)
            }
            Err(err) => Err(err),
        };
    }
    Ok(())
}

/// The files of `stash@{index}`, untracked ones included (git 2.32+;
/// older gits list the tracked ones).
fn stash_files(repo: &Path, index: u32) -> Result<ScmReply, ScmError> {
    let stash = format!("stash@{{{index}}}");
    let show = |extra: &[&str]| {
        GitCmd::new(repo)
            .args([
                "-c",
                "core.quotepath=false",
                "stash",
                "show",
                "--name-only",
                "-z",
            ])
            .args(extra)
            .arg(&stash)
            .read_only()
            .timeout(LOCAL_TIMEOUT)
            .run()
    };
    let mut out = show(&["--include-untracked"]);
    if !out.success() {
        out = show(&[]);
    }
    if !out.success() {
        return result_of(out).map(|()| ScmReply::Done);
    }
    let mut files: Vec<String> = out
        .stdout
        .split(|&b| b == 0)
        .filter(|e| !e.is_empty())
        .map(|e| String::from_utf8_lossy(e).into_owned())
        .collect();
    files.sort();
    files.dedup();
    Ok(ScmReply::StashFiles { index, files })
}

/// The merge or rebase in progress in `repo`.
fn operation(repo: &Path) -> Option<crate::git::RepoOperation> {
    let dir = GitCmd::new(repo)
        .args(["rev-parse", "--absolute-git-dir"])
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run()
        .stdout_text();
    crate::git::repo_operation(Path::new(dir.trim()))
}

/// `git <args>` that may open an editor: it does not (`GIT_EDITOR=true`
/// keeps the prepared message).
fn git_editor_true(repo: &Path, args: &[&str]) -> Result<(), ScmError> {
    run_cmd(
        &GitCmd::new(repo)
            .args(args)
            .env("GIT_EDITOR", "true")
            .timeout(COMMIT_TIMEOUT),
    )
}

/// A merge or rebase that stopped with conflicts answers
/// [`ScmError::Conflicts`] (the flow goes on in Merge Changes).
fn stop_on_conflicts(repo: &Path, result: Result<(), ScmError>) -> Result<(), ScmError> {
    match result {
        Err(ScmError::Git { .. }) if has_conflicts(repo) => Err(ScmError::Conflicts),
        other => other,
    }
}

/// Whether the index has unmerged entries.
pub(super) fn has_conflicts(repo: &Path) -> bool {
    !GitCmd::new(repo)
        .args(["diff", "--name-only", "--diff-filter=U"])
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run()
        .stdout_text()
        .trim()
        .is_empty()
}

/// The operations that answer nothing but success.
fn run_simple(repo: &Path, op: &ScmOp) -> Result<(), ScmError> {
    match op {
        ScmOp::Commit { .. }
        | ScmOp::UndoLastCommit { .. }
        | ScmOp::Fetch { .. }
        | ScmOp::Pull { .. }
        | ScmOp::Push { .. }
        | ScmOp::Sync
        | ScmOp::PublishBranch { .. }
        | ScmOp::PushTags => Ok(()),
        ScmOp::CreateTag { name, message } => {
            match message.as_deref().filter(|m| !m.trim().is_empty()) {
                Some(message) => git(repo, &["tag", "-a", name, "-m", message]),
                None => git(repo, &["tag", name]),
            }
        }
        ScmOp::DeleteTag { name } => git(repo, &["tag", "-d", name]),
        ScmOp::AddRemote { name, url } => git(repo, &["remote", "add", name, url]),
        ScmOp::RemoveRemote { name } => git(repo, &["remote", "remove", name]),
        ScmOp::RenameRemote { from, to } => git(repo, &["remote", "rename", from, to]),
        ScmOp::Hunk { path, hunk, action } => apply_hunk(repo, path, *hunk, *action),
        ScmOp::Checkout { target, mode } => checkout(repo, target, *mode),
        ScmOp::StashPush {
            message,
            include_untracked,
        } => {
            let mut args = vec!["stash", "push"];
            if *include_untracked {
                args.push("--include-untracked");
            }
            if let Some(message) = message.as_deref().filter(|m| !m.trim().is_empty()) {
                args.extend(["-m", message]);
            }
            git(repo, &args)
        }
        ScmOp::StashApply { index, pop } => {
            let stash = format!("stash@{{{index}}}");
            let verb = if *pop { "pop" } else { "apply" };
            stop_on_conflicts(repo, git(repo, &["stash", verb, &stash]))
        }
        ScmOp::StashDrop { index } => git(repo, &["stash", "drop", &format!("stash@{{{index}}}")]),
        ScmOp::StashFiles { .. }
        | ScmOp::GraphPage { .. }
        | ScmOp::CommitFiles { .. }
        | ScmOp::Init { .. }
        | ScmOp::Clone { .. }
        | ScmOp::Publish { .. } => Ok(()),
        ScmOp::Merge { branch } => {
            stop_on_conflicts(repo, git(repo, &["merge", "--no-edit", branch]))
        }
        ScmOp::Rebase { onto } => stop_on_conflicts(repo, git_editor_true(repo, &["rebase", onto])),
        ScmOp::Continue => match operation(repo) {
            Some(crate::git::RepoOperation::Rebasing { .. }) => {
                stop_on_conflicts(repo, git_editor_true(repo, &["rebase", "--continue"]))
            }
            Some(crate::git::RepoOperation::Merging { .. }) => {
                if has_conflicts(repo) {
                    return Err(ScmError::Conflicts);
                }
                git_editor_true(repo, &["commit", "--no-edit"])
            }
            None => Err(ScmError::Git {
                code: -1,
                stderr: "No merge or rebase in progress".to_owned(),
            }),
        },
        ScmOp::Abort => match operation(repo) {
            Some(crate::git::RepoOperation::Rebasing { .. }) => git(repo, &["rebase", "--abort"]),
            Some(crate::git::RepoOperation::Merging { .. }) => git(repo, &["merge", "--abort"]),
            None => Ok(()),
        },
        ScmOp::TakeSide { path, side } => {
            let flag = match side {
                ConflictSide::Ours => "--ours",
                ConflictSide::Theirs => "--theirs",
            };
            let rel = path_bytes(path);
            let checkout = git(repo, &["--literal-pathspecs", "checkout", flag, "--", &rel]);
            match checkout {
                Ok(()) => git(repo, &["--literal-pathspecs", "add", "--", &rel]),
                // That side deleted the file: taking it means deleting.
                Err(ScmError::Git { stderr, .. }) if stderr.contains("does not have") => {
                    git(repo, &["--literal-pathspecs", "rm", "-q", "--", &rel])
                }
                Err(err) => Err(err),
            }
        }
        ScmOp::MarkResolved(paths) => git_paths(repo, &["add"], paths),
        ScmOp::RenameBranch { from, to } => git(repo, &["branch", "-m", from, to]),
        ScmOp::DeleteBranch { name, force } => {
            let flag = if *force { "-D" } else { "-d" };
            match git(repo, &["branch", flag, name]) {
                Err(ScmError::Git { stderr, .. }) if stderr.contains("not fully merged") => {
                    Err(ScmError::NotFullyMerged)
                }
                other => other,
            }
        }
        ScmOp::CreateBranch {
            name,
            from,
            checkout,
        } => {
            let mut args = if *checkout {
                vec!["switch", "-c", name.as_str()]
            } else {
                vec!["branch", name.as_str()]
            };
            if let Some(from) = from {
                args.push(from);
            }
            git(repo, &args)
        }
        ScmOp::Stage(paths) => git_paths(repo, &["add", "-A"], paths),
        ScmOp::Unstage(paths) => {
            match git_paths(repo, &["restore", "--staged"], paths) {
                // Unborn branch: nothing to restore from; drop the entries.
                Err(_) if !has_head(repo) => {
                    git_paths(repo, &["rm", "--cached", "-r", "-q"], paths)
                }
                result => result,
            }
        }
        ScmOp::StageAll => git(repo, &["add", "-A"]),
        ScmOp::Ignore(paths) => append_gitignore(repo, paths),
        ScmOp::Discard(paths) => {
            if paths.is_empty() {
                Ok(())
            } else {
                discard(repo, Some(paths))
            }
        }
        ScmOp::DiscardAll => discard(repo, None),
        ScmOp::UnstageAll => match git(repo, &["reset", "-q"]) {
            Err(_) if !has_head(repo) => git(
                repo,
                &["rm", "--cached", "-r", "-q", "--ignore-unmatch", "."],
            ),
            result => result,
        },
    }
}

/// Appends `paths` to the root `.gitignore` (one pattern per line, anchored
/// with `/`, special characters escaped), on its own line after the file's
/// last one; patterns already there are skipped.
fn append_gitignore(repo: &Path, paths: &[PathBuf]) -> Result<(), ScmError> {
    let file = repo.join(".gitignore");
    let failed = |err: String| ScmError::Git {
        code: -1,
        stderr: format!("cannot write .gitignore: {err}"),
    };
    let current = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(failed(err.to_string())),
    };
    let existing: Vec<&str> = current.lines().map(str::trim_end).collect();
    let mut added = String::new();
    for path in paths {
        let pattern = ignore_pattern(&path_bytes(path));
        if !existing.contains(&pattern.as_str()) && !added.lines().any(|l| l == pattern) {
            added.push_str(&pattern);
            added.push('\n');
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    let newline = if current.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut text = current;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(newline);
    }
    text.push_str(&added.replace('\n', newline));
    write_file_atomic(&file, text.as_bytes())
        .map(|_| ())
        .map_err(failed)
}

/// A `.gitignore` line matching exactly `rel` from the repo root.
fn ignore_pattern(rel: &str) -> String {
    let mut out = String::from("/");
    for c in rel.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\' | '!' | '#') {
            out.push('\\');
        }
        out.push(c);
    }
    // Trailing spaces are ignored by git unless escaped.
    let trimmed = out.trim_end_matches(' ').len();
    let spaces = out.len() - trimmed;
    out.truncate(trimmed);
    for _ in 0..spaces {
        out.push_str("\\ ");
    }
    out
}

/// Discards the working tree changes of `paths` (all when `None`):
/// tracked files go back to their index version (`git restore
/// --worktree`), untracked ones are deleted with their emptied folders.
/// Conflicted files are left for the merge flow.
fn discard(repo: &Path, paths: Option<&[PathBuf]>) -> Result<(), ScmError> {
    let out = GitCmd::new(repo)
        .args([
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ])
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run();
    if !out.success() {
        return result_of(out);
    }
    // `git status` takes no pathspec file.
    let wanted: Option<HashSet<String>> =
        paths.map(|paths| paths.iter().map(|p| path_bytes(p)).collect());
    let (mut changed, mut untracked) = (Vec::new(), Vec::new());
    for file in crate::git::parse_status_z(&out.stdout) {
        let path = file.path.trim_end_matches('/');
        if wanted.as_ref().is_some_and(|w| !w.contains(path)) {
            continue;
        }
        match file.unstaged {
            None | Some(ChangeKind::Conflict) => {}
            Some(ChangeKind::Untracked) => untracked.push(PathBuf::from(path)),
            Some(_) => changed.push(PathBuf::from(path)),
        }
    }
    if !changed.is_empty() {
        git_paths(repo, &["restore", "--worktree"], &changed)?;
    }
    for rel in untracked {
        let path = repo.join(&rel);
        let link = path.is_symlink();
        if path.is_dir() && !link {
            // A nested repository: never deleted from here.
            continue;
        }
        let mut removed = std::fs::remove_file(&path);
        if link && removed.is_err() {
            // Windows removes the link to a folder as a folder.
            removed = std::fs::remove_dir(&path);
        }
        removed.map_err(|err| ScmError::Git {
            code: -1,
            stderr: format!("cannot delete {}: {err}", rel.display()),
        })?;
        // Folders left empty go too, up to the repo root.
        let mut dir = path.parent();
        while let Some(d) = dir {
            if d == repo || std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
    Ok(())
}

/// `true` when `HEAD` points at a commit (not an unborn branch).
fn has_head(repo: &Path) -> bool {
    GitCmd::new(repo)
        .args(["rev-parse", "--verify", "-q", "HEAD"])
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run()
        .success()
}

fn git(repo: &Path, args: &[&str]) -> Result<(), ScmError> {
    run_cmd(&GitCmd::new(repo).args(args).timeout(LOCAL_TIMEOUT))
}

/// `git <args> --pathspec-from-file=-` with the paths NUL-separated on stdin:
/// no command line length limit, and literal paths (no globbing).
fn git_paths(repo: &Path, args: &[&str], paths: &[PathBuf]) -> Result<(), ScmError> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut list = Vec::new();
    for path in paths {
        list.extend_from_slice(path_bytes(path).as_bytes());
        list.push(0);
    }
    let cmd = GitCmd::new(repo)
        .arg("--literal-pathspecs")
        .args(args)
        .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
        .stdin(list)
        .timeout(LOCAL_TIMEOUT);
    run_cmd(&cmd)
}

/// A repo-relative path with `/` separators, as git expects.
pub(super) fn path_bytes(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// Runs `cmd`, retrying once after [`INDEX_LOCK_RETRY`] when another git
/// holds `index.lock`.
pub(super) fn run_cmd(cmd: &GitCmd) -> Result<(), ScmError> {
    let out = cmd.clone().run();
    if is_index_locked(&out) {
        thread::sleep(INDEX_LOCK_RETRY);
        let retry = cmd.clone().run();
        if is_index_locked(&retry) {
            return Err(ScmError::Git {
                code: exit_code(&retry.end),
                stderr: LOCKED_MESSAGE.to_owned(),
            });
        }
        return result_of(retry);
    }
    result_of(out)
}

fn is_index_locked(out: &GitOutput) -> bool {
    !out.success() && out.stderr.contains("index.lock")
}

fn exit_code(end: &RunEnd) -> i32 {
    match end {
        RunEnd::Exited(code) => *code,
        _ => -1,
    }
}

pub(super) fn result_of(out: GitOutput) -> Result<(), ScmError> {
    match out.end {
        RunEnd::Exited(0) => Ok(()),
        RunEnd::Exited(code) => Err(ScmError::Git {
            code,
            stderr: out.stderr,
        }),
        RunEnd::SpawnFailed(err) => Err(ScmError::Git {
            code: -1,
            stderr: format!("cannot run git: {err}"),
        }),
        RunEnd::TimedOut => Err(ScmError::Timeout),
        RunEnd::Cancelled => Err(ScmError::Cancelled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scm::testutil::TempRepo;

    #[test]
    fn stage_and_unstage_selected_paths() {
        let Some(repo) = TempRepo::new("ops-stage") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.write("b.txt", "b\n");
        repo.write("dir/c d.txt", "c\n");
        repo.commit_all("base");
        repo.write("a.txt", "a2\n");
        repo.write("b.txt", "b2\n");
        repo.write("dir/c d.txt", "c2\n");

        let paths = vec![PathBuf::from("a.txt"), PathBuf::from("dir").join("c d.txt")];
        run(repo.path(), &ScmOp::Stage(paths)).expect("stage");
        assert_eq!(repo.staged(), ["a.txt", "dir/c d.txt"]);

        run(repo.path(), &ScmOp::Unstage(vec![PathBuf::from("a.txt")])).expect("unstage");
        assert_eq!(repo.staged(), ["dir/c d.txt"]);
    }

    #[test]
    fn stage_all_includes_deletions_and_untracked() {
        let Some(repo) = TempRepo::new("ops-stage-all") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.write("gone.txt", "x\n");
        repo.commit_all("base");
        repo.write("a.txt", "changed\n");
        repo.remove("gone.txt");
        repo.write("new.txt", "n\n");

        run(repo.path(), &ScmOp::StageAll).expect("stage all");
        assert_eq!(repo.staged(), ["a.txt", "gone.txt", "new.txt"]);
        run(repo.path(), &ScmOp::UnstageAll).expect("unstage all");
        assert!(repo.staged().is_empty());
    }

    #[test]
    fn operations_run_few_commands() {
        let Some(repo) = TempRepo::new("ops-count") else {
            return;
        };
        let text: Vec<String> = (0..20).map(|i| format!("{i}\n")).collect();
        repo.write("a.txt", &text.concat());
        repo.commit_all("base");
        repo.write("a.txt", &text.concat().replace("5\n", "five\n"));
        let count = |op: ScmOp| {
            let since = crate::scm::output::last_seq();
            run(repo.path(), &op).expect("done");
            repo.commands_since(since).len()
        };
        let a = || vec![PathBuf::from("a.txt")];
        assert_eq!(count(ScmOp::Stage(a())), 1);
        assert_eq!(count(ScmOp::Unstage(a())), 1);
        assert_eq!(count(ScmOp::StageAll), 1);
        assert_eq!(count(ScmOp::UnstageAll), 1);
        let hunk = |action| {
            let staged: &[&str] = match action {
                HunkAction::Unstage => &["diff", "--cached"],
                _ => &["diff"],
            };
            let diff = repo.git(staged);
            let header = diff.lines().find(|l| l.starts_with("@@")).expect("a hunk");
            ScmOp::Hunk {
                path: PathBuf::from("a.txt"),
                hunk: crate::scm::patch::parse_hunk_header(header).expect("its range"),
                action,
            }
        };
        assert_eq!(count(hunk(HunkAction::Stage)), 2);
        assert_eq!(count(hunk(HunkAction::Unstage)), 2);
        assert_eq!(count(hunk(HunkAction::Discard)), 2);
        repo.write("a.txt", "changed\n");
        assert_eq!(count(ScmOp::Discard(a())), 2);
    }

    #[test]
    fn unstage_works_before_the_first_commit() {
        let Some(repo) = TempRepo::new("ops-unborn") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.write("b.txt", "b\n");
        run(repo.path(), &ScmOp::StageAll).expect("stage all");
        assert_eq!(repo.staged(), ["a.txt", "b.txt"]);
        run(repo.path(), &ScmOp::Unstage(vec![PathBuf::from("a.txt")])).expect("unstage");
        assert_eq!(repo.staged(), ["b.txt"]);
        run(repo.path(), &ScmOp::UnstageAll).expect("unstage all");
        assert!(repo.staged().is_empty());
        // The files stay in the working tree.
        assert!(repo.path().join("a.txt").is_file());
    }

    #[test]
    fn glob_characters_are_literal() {
        let Some(repo) = TempRepo::new("ops-literal") else {
            return;
        };
        repo.write("x.txt", "x\n");
        repo.write("y.txt", "y\n");
        // `*.txt` is not a file name on Windows; `[x].txt` is valid everywhere.
        repo.write("[x].txt", "z\n");
        run(repo.path(), &ScmOp::Stage(vec![PathBuf::from("[x].txt")])).expect("stage");
        assert_eq!(repo.staged(), ["[x].txt"]);
    }

    #[test]
    fn taking_a_side_touches_only_the_file_it_names() {
        let Some(repo) = TempRepo::new("ops-literal-side") else {
            return;
        };
        for branch in ["base", "other", "main"] {
            match branch {
                "other" => drop(repo.git(&["switch", "-q", "-c", "other"])),
                "main" => drop(repo.git(&["switch", "-q", "main"])),
                _ => {}
            }
            repo.write("[x].txt", branch);
            repo.write("x.txt", branch);
            repo.commit_all(branch);
        }
        let merge = ScmOp::Merge {
            branch: "other".to_owned(),
        };
        assert_eq!(run(repo.path(), &merge), Err(ScmError::Conflicts));
        let side = ScmOp::TakeSide {
            path: PathBuf::from("[x].txt"),
            side: ConflictSide::Theirs,
        };
        run(repo.path(), &side).expect("theirs");
        // `[x]` is not a pattern: the conflict of `x.txt` stays.
        let left = repo.git(&["diff", "--name-only", "--diff-filter=U"]);
        assert_eq!(left.trim(), "x.txt");
    }

    #[cfg(unix)]
    #[test]
    fn an_untracked_link_is_discarded_and_not_what_it_points_at() {
        let Some(repo) = TempRepo::new("ops-discard-link") else {
            return;
        };
        repo.write("dir/a.txt", "a\n");
        repo.commit_all("base");
        let link = repo.path().join("link");
        std::os::unix::fs::symlink("dir", &link).expect("link");
        run(repo.path(), &ScmOp::Discard(vec![PathBuf::from("link")])).expect("discard");
        assert!(!link.is_symlink());
        assert!(repo.path().join("dir/a.txt").is_file());
    }

    #[test]
    fn index_lock_is_retried_once() {
        let Some(repo) = TempRepo::new("ops-lock") else {
            return;
        };
        repo.write("a.txt", "a\n");
        let lock = repo.path().join(".git").join("index.lock");

        // Released before the retry: the operation succeeds.
        std::fs::write(&lock, "").expect("lock");
        let releaser = {
            let lock = lock.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(150));
                let _ = std::fs::remove_file(lock);
            })
        };
        run(repo.path(), &ScmOp::StageAll).expect("stage after retry");
        let _ = releaser.join();
        assert_eq!(repo.staged(), ["a.txt"]);

        // Still held: a clear error.
        std::fs::write(&lock, "").expect("lock");
        let err = run(repo.path(), &ScmOp::UnstageAll).expect_err("locked");
        assert_eq!(
            err,
            ScmError::Git {
                code: 128,
                stderr: LOCKED_MESSAGE.to_owned()
            }
        );
        let _ = std::fs::remove_file(&lock);
    }

    #[test]
    fn discard_reverts_selected_files_and_deletes_untracked() {
        let Some(repo) = TempRepo::new("ops-discard") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.write("b.txt", "b\n");
        repo.write("gone.txt", "g\n");
        repo.commit_all("base");
        repo.write("a.txt", "a changed\n");
        repo.write("b.txt", "b changed\n");
        repo.remove("gone.txt");
        repo.write("new/dir/u.txt", "untracked\n");
        // A staged change survives a discard of the working tree.
        repo.write("s.txt", "staged\n");
        repo.git(&["add", "s.txt"]);
        repo.write("s.txt", "staged then edited\n");

        let paths = vec![
            PathBuf::from("a.txt"),
            PathBuf::from("gone.txt"),
            PathBuf::from("new/dir/u.txt"),
            PathBuf::from("s.txt"),
        ];
        run(repo.path(), &ScmOp::Discard(paths)).expect("discard");
        let read = |rel: &str| std::fs::read_to_string(repo.path().join(rel)).ok();
        assert_eq!(read("a.txt").as_deref(), Some("a\n"));
        assert_eq!(read("b.txt").as_deref(), Some("b changed\n"));
        assert_eq!(read("gone.txt").as_deref(), Some("g\n"));
        assert_eq!(read("s.txt").as_deref(), Some("staged\n"));
        assert!(!repo.path().join("new").exists(), "emptied folders go too");
        assert_eq!(repo.staged(), ["s.txt"]);
    }

    #[test]
    fn discard_all_cleans_the_working_tree_but_keeps_ignored_and_staged() {
        let Some(repo) = TempRepo::new("ops-discard-all") else {
            return;
        };
        repo.write(".gitignore", "*.log\n");
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.write("a.txt", "changed\n");
        repo.write("u.txt", "untracked\n");
        repo.write("keep.log", "ignored\n");
        repo.write("st.txt", "staged\n");
        repo.git(&["add", "st.txt"]);

        run(repo.path(), &ScmOp::DiscardAll).expect("discard all");
        let status = repo.git(&["status", "--porcelain", "--untracked-files=all"]);
        assert_eq!(status, "A  st.txt\n");
        assert!(repo.path().join("keep.log").is_file());
    }

    #[test]
    fn discard_works_before_the_first_commit() {
        let Some(repo) = TempRepo::new("ops-discard-unborn") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.git(&["add", "a.txt"]);
        repo.write("a.txt", "edited\n");
        repo.write("u.txt", "u\n");
        run(repo.path(), &ScmOp::DiscardAll).expect("discard all");
        let a = std::fs::read_to_string(repo.path().join("a.txt")).expect("read");
        assert_eq!(a, "a\n");
        assert!(!repo.path().join("u.txt").exists());
    }

    fn commit_op(message: &str, amend: bool, stage_all: bool) -> ScmOp {
        ScmOp::Commit {
            message: message.to_owned(),
            amend,
            stage_all,
        }
    }

    #[test]
    fn remotes_are_added_renamed_and_removed() {
        let Some(repo) = TempRepo::new("ops-remotes") else {
            return;
        };
        let remotes = || repo.git(&["remote", "-v"]);
        run(
            repo.path(),
            &ScmOp::AddRemote {
                name: "up".to_owned(),
                url: "https://example.com/r.git".to_owned(),
            },
        )
        .expect("add");
        assert!(remotes().contains("up\thttps://example.com/r.git"));
        run(
            repo.path(),
            &ScmOp::RenameRemote {
                from: "up".to_owned(),
                to: "origin".to_owned(),
            },
        )
        .expect("rename");
        assert!(remotes().starts_with("origin\t"));
        run(
            repo.path(),
            &ScmOp::RemoveRemote {
                name: "origin".to_owned(),
            },
        )
        .expect("remove");
        assert!(remotes().trim().is_empty());
    }

    #[test]
    fn commit_keeps_the_exact_message() {
        let Some(repo) = TempRepo::new("ops-commit") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.git(&["add", "a.txt"]);
        let message = "feat: first\n\n- body line\n-- not an option";
        run(repo.path(), &commit_op(message, false, false)).expect("commit");
        assert_eq!(repo.git(&["log", "-1", "--format=%B"]).trim_end(), message);
        assert!(repo.staged().is_empty());
    }

    #[test]
    fn smart_commit_stages_everything_first() {
        let Some(repo) = TempRepo::new("ops-commit-all") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.write("b.txt", "b\n");
        run(repo.path(), &commit_op("all", false, true)).expect("commit");
        let files = repo.git(&["show", "--name-only", "--format=", "HEAD"]);
        assert_eq!(files.lines().collect::<Vec<_>>(), ["a.txt", "b.txt"]);
    }

    #[test]
    fn amend_with_and_without_a_message() {
        let Some(repo) = TempRepo::new("ops-amend") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("original");
        let first = repo.git(&["rev-parse", "HEAD"]);

        // Without a message: same message, new hash (the new file is in).
        repo.write("b.txt", "b\n");
        repo.git(&["add", "b.txt"]);
        run(repo.path(), &commit_op("  ", true, false)).expect("amend");
        let second = repo.git(&["rev-parse", "HEAD"]);
        assert_ne!(first, second);
        assert_eq!(
            repo.git(&["log", "-1", "--format=%B"]).trim_end(),
            "original"
        );
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "1");

        run(repo.path(), &commit_op("reworded", true, false)).expect("amend");
        assert_eq!(
            repo.git(&["log", "-1", "--format=%B"]).trim_end(),
            "reworded"
        );
    }

    #[test]
    fn undo_last_commit_returns_its_message_and_keeps_changes_staged() {
        let Some(repo) = TempRepo::new("ops-undo") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.write("b.txt", "b\n");
        repo.git(&["add", "b.txt"]);
        run(repo.path(), &commit_op("add b\n\nwith body", false, false)).expect("commit");

        let reply = run(repo.path(), &ScmOp::UndoLastCommit { confirmed: false }).expect("undo");
        assert_eq!(
            reply,
            ScmReply::Undone {
                message: "add b\n\nwith body".to_owned()
            }
        );
        assert_eq!(repo.staged(), ["b.txt"]);
        assert_eq!(repo.git(&["log", "-1", "--format=%s"]).trim(), "base");

        // The first commit too: the branch is unborn again, files staged.
        let reply = run(repo.path(), &ScmOp::UndoLastCommit { confirmed: false }).expect("undo");
        assert_eq!(
            reply,
            ScmReply::Undone {
                message: "base".to_owned()
            }
        );
        assert_eq!(repo.staged(), ["a.txt", "b.txt"]);
        assert!(!has_head(repo.path()));
    }

    #[test]
    fn undo_of_a_published_commit_asks_first() {
        let Some(repo) = TempRepo::new("ops-undo-pub") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.write("b.txt", "b\n");
        repo.commit_all("published");
        // A remote-tracking ref at HEAD, as after a push.
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let reply = run(repo.path(), &ScmOp::UndoLastCommit { confirmed: false }).expect("ask");
        assert_eq!(reply, ScmReply::ConfirmUndoPublished);
        assert_eq!(repo.git(&["log", "-1", "--format=%s"]).trim(), "published");
        let reply = run(repo.path(), &ScmOp::UndoLastCommit { confirmed: true }).expect("undo");
        assert!(matches!(reply, ScmReply::Undone { .. }));
        assert_eq!(repo.git(&["log", "-1", "--format=%s"]).trim(), "base");
    }

    #[test]
    fn failing_pre_commit_hook_blocks_and_is_logged() {
        let Some(repo) = TempRepo::new("ops-hook") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.git(&["add", "a.txt"]);
        let hook = repo.path().join(".git").join("hooks").join("pre-commit");
        std::fs::create_dir_all(hook.parent().expect("hooks dir")).expect("mkdir");
        std::fs::write(&hook, "#!/bin/sh\necho xlr8-hook-said-no >&2\nexit 1\n").expect("hook");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let err = run(repo.path(), &commit_op("blocked", false, false)).expect_err("hook");
        assert!(
            matches!(&err, ScmError::Git { stderr, .. } if stderr.contains("xlr8-hook-said-no"))
        );
        assert!(!has_head(repo.path()), "no commit was made");
        let logged = crate::scm::output::entries()
            .into_iter()
            .any(|e| e.output.contains("xlr8-hook-said-no"));
        assert!(logged, "the hook's output is in Git Output");
    }

    fn head_name(repo: &TempRepo) -> String {
        repo.git(&["rev-parse", "--abbrev-ref", "HEAD"])
            .trim()
            .to_owned()
    }

    #[test]
    fn create_branch_and_checkout_local_remote_and_tag() {
        let Some(repo) = TempRepo::new("ops-branches") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.git(&["tag", "v1"]);
        let create = |name: &str, from: Option<&str>, checkout: bool| ScmOp::CreateBranch {
            name: name.to_owned(),
            from: from.map(str::to_owned),
            checkout,
        };
        run(repo.path(), &create("feature", None, true)).expect("create");
        assert_eq!(head_name(&repo), "feature");
        run(repo.path(), &create("later", Some("main"), false)).expect("create");
        assert_eq!(head_name(&repo), "feature");
        assert!(repo.git(&["branch", "--list", "later"]).contains("later"));

        let checkout = |target: &str| ScmOp::Checkout {
            target: target.to_owned(),
            mode: CheckoutMode::Plain,
        };
        run(repo.path(), &checkout("main")).expect("local");
        assert_eq!(head_name(&repo), "main");

        // A remote branch: a local one tracking it.
        repo.git(&["remote", "add", "origin", "https://example.com/r.git"]);
        repo.git(&["update-ref", "refs/remotes/origin/remote-only", "HEAD"]);
        run(repo.path(), &checkout("origin/remote-only")).expect("remote");
        assert_eq!(head_name(&repo), "remote-only");
        let upstream = repo.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]);
        assert_eq!(upstream.trim(), "origin/remote-only");

        run(repo.path(), &checkout("v1")).expect("tag");
        assert_eq!(head_name(&repo), "HEAD", "detached");
    }

    /// `main` and `other` with different `c.txt`; `c.txt` edited locally.
    fn clashing(name: &str) -> Option<TempRepo> {
        let repo = TempRepo::new(name)?;
        repo.write("c.txt", "base\n");
        repo.commit_all("base");
        repo.git(&["switch", "-q", "-c", "other"]);
        repo.write("c.txt", "other\n");
        repo.commit_all("other");
        repo.git(&["switch", "-q", "main"]);
        repo.write("c.txt", "local edit\n");
        Some(repo)
    }

    #[test]
    fn checkout_over_local_changes_asks_and_can_stash_or_migrate() {
        let Some(repo) = clashing("ops-checkout-clash") else {
            return;
        };
        let op = |mode| ScmOp::Checkout {
            target: "other".to_owned(),
            mode,
        };
        let err = run(repo.path(), &op(CheckoutMode::Plain)).expect_err("clash");
        assert_eq!(err, ScmError::WouldOverwrite);
        assert_eq!(head_name(&repo), "main");

        run(repo.path(), &op(CheckoutMode::StashFirst)).expect("stash & checkout");
        assert_eq!(head_name(&repo), "other");
        assert_eq!(stash_count(repo.path()), 1);
        let text = std::fs::read_to_string(repo.path().join("c.txt")).expect("read");
        assert_eq!(text, "other\n");
    }

    #[test]
    fn migrate_changes_brings_them_along() {
        let Some(repo) = TempRepo::new("ops-migrate") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.git(&["branch", "next"]);
        repo.write("a.txt", "edited\n");
        repo.write("new.txt", "untracked\n");
        run(
            repo.path(),
            &ScmOp::Checkout {
                target: "next".to_owned(),
                mode: CheckoutMode::Migrate,
            },
        )
        .expect("migrate");
        assert_eq!(head_name(&repo), "next");
        let a = std::fs::read_to_string(repo.path().join("a.txt")).expect("read");
        assert_eq!(a, "edited\n");
        assert!(repo.path().join("new.txt").is_file());
        assert_eq!(stash_count(repo.path()), 0);

        // With conflicts: they land in the working tree, the stash stays.
        let Some(repo) = clashing("ops-migrate-conflict") else {
            return;
        };
        let err = run(
            repo.path(),
            &ScmOp::Checkout {
                target: "other".to_owned(),
                mode: CheckoutMode::Migrate,
            },
        )
        .expect_err("conflict");
        assert_eq!(err, ScmError::Conflicts);
        assert_eq!(head_name(&repo), "other");
        assert!(has_conflicts(repo.path()));
    }

    #[test]
    fn migrate_without_changes_does_not_pop_an_old_stash() {
        let Some(repo) = TempRepo::new("ops-migrate-clean") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.git(&["branch", "next"]);
        repo.write("a.txt", "old work\n");
        repo.git(&["stash", "push", "-q", "-m", "older"]);
        run(
            repo.path(),
            &ScmOp::Checkout {
                target: "next".to_owned(),
                mode: CheckoutMode::Migrate,
            },
        )
        .expect("migrate");
        assert_eq!(stash_count(repo.path()), 1, "the older stash stays");
    }

    #[test]
    fn rename_delete_and_publish_branches() {
        let Some(repo) = TempRepo::new("ops-branch-admin") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.git(&["branch", "old"]);
        run(
            repo.path(),
            &ScmOp::RenameBranch {
                from: "old".to_owned(),
                to: "new".to_owned(),
            },
        )
        .expect("rename");
        let list = repo.git(&["branch", "--format=%(refname:short)"]);
        assert!(list.contains("new") && !list.contains("old"), "{list}");

        // Merged: deleted without force.
        let delete = |name: &str, force| ScmOp::DeleteBranch {
            name: name.to_owned(),
            force,
        };
        run(repo.path(), &delete("new", false)).expect("delete merged");

        // Not merged: refused, then forced.
        repo.git(&["switch", "-q", "-c", "work"]);
        repo.write("b.txt", "b\n");
        repo.commit_all("unmerged");
        repo.git(&["switch", "-q", "main"]);
        let err = run(repo.path(), &delete("work", false)).expect_err("not merged");
        assert_eq!(err, ScmError::NotFullyMerged);
        run(repo.path(), &delete("work", true)).expect("force");
        assert!(!repo.git(&["branch"]).contains("work"));

        // Publish to a bare remote: the upstream is set.
        let bare = repo.path().with_extension("remote.git");
        let _ = std::fs::remove_dir_all(&bare);
        let ok = std::process::Command::new("git")
            .args(["init", "-q", "--bare"])
            .arg(&bare)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok);
        repo.git(&["remote", "add", "origin", &bare.to_string_lossy()]);
        let publish = ScmOp::PublishBranch {
            name: "main".to_owned(),
            remote: "origin".to_owned(),
        };
        let cancelled = Arc::new(AtomicBool::new(true));
        assert_eq!(
            run_with(repo.path(), &publish, &cancelled),
            Err(ScmError::Cancelled)
        );
        run(repo.path(), &publish).expect("publish");
        let upstream = repo.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]);
        assert_eq!(upstream.trim(), "origin/main");
        let _ = std::fs::remove_dir_all(&bare);
    }

    /// `main` and `other` change `c.txt` differently.
    fn conflict_repo(name: &str) -> Option<TempRepo> {
        let repo = TempRepo::new(name)?;
        repo.write("c.txt", "base\n");
        repo.write("other.txt", "o\n");
        repo.commit_all("base");
        repo.git(&["switch", "-q", "-c", "other"]);
        repo.write("c.txt", "theirs\n");
        repo.commit_all("theirs");
        repo.git(&["switch", "-q", "main"]);
        repo.write("c.txt", "ours\n");
        repo.commit_all("ours");
        Some(repo)
    }

    fn read(repo: &TempRepo, rel: &str) -> String {
        std::fs::read_to_string(repo.path().join(rel)).expect("read")
    }

    #[test]
    fn merge_conflict_accept_theirs_and_continue() {
        let Some(repo) = conflict_repo("ops-merge") else {
            return;
        };
        let err = run(
            repo.path(),
            &ScmOp::Merge {
                branch: "other".to_owned(),
            },
        )
        .expect_err("conflict");
        assert_eq!(err, ScmError::Conflicts);
        assert!(matches!(
            operation(repo.path()),
            Some(crate::git::RepoOperation::Merging { .. })
        ));
        // Continue is refused while conflicts remain.
        assert_eq!(run(repo.path(), &ScmOp::Continue), Err(ScmError::Conflicts));

        run(
            repo.path(),
            &ScmOp::TakeSide {
                path: PathBuf::from("c.txt"),
                side: ConflictSide::Theirs,
            },
        )
        .expect("theirs");
        assert_eq!(read(&repo, "c.txt"), "theirs\n");
        assert_eq!(repo.staged(), ["c.txt"]);
        assert!(!has_conflicts(repo.path()));

        run(repo.path(), &ScmOp::Continue).expect("continue");
        assert!(operation(repo.path()).is_none());
        let parents = repo.git(&["rev-list", "--parents", "-n", "1", "HEAD"]);
        assert_eq!(parents.split_whitespace().count(), 3, "a merge commit");
    }

    #[test]
    fn mark_resolved_after_editing_and_abort_merge() {
        let Some(repo) = conflict_repo("ops-merge-abort") else {
            return;
        };
        let head = repo.git(&["rev-parse", "HEAD"]);
        let _ = run(
            repo.path(),
            &ScmOp::Merge {
                branch: "other".to_owned(),
            },
        );
        repo.write("c.txt", "both\n");
        run(
            repo.path(),
            &ScmOp::MarkResolved(vec![PathBuf::from("c.txt")]),
        )
        .expect("resolved");
        assert!(!has_conflicts(repo.path()));
        run(repo.path(), &ScmOp::Abort).expect("abort");
        assert!(operation(repo.path()).is_none());
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(read(&repo, "c.txt"), "ours\n");
    }

    #[test]
    fn rebase_conflict_abort_returns_head_and_continue_finishes() {
        let Some(repo) = conflict_repo("ops-rebase") else {
            return;
        };
        let head = repo.git(&["rev-parse", "HEAD"]);
        let rebase = ScmOp::Rebase {
            onto: "other".to_owned(),
        };
        assert_eq!(run(repo.path(), &rebase), Err(ScmError::Conflicts));
        assert!(matches!(
            operation(repo.path()),
            Some(crate::git::RepoOperation::Rebasing { step: 1, total: 1 })
        ));
        run(repo.path(), &ScmOp::Abort).expect("abort");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head, "HEAD back");

        assert_eq!(run(repo.path(), &rebase), Err(ScmError::Conflicts));
        // In a rebase git's "theirs" is the commit being replayed (ours).
        run(
            repo.path(),
            &ScmOp::TakeSide {
                path: PathBuf::from("c.txt"),
                side: ConflictSide::Theirs,
            },
        )
        .expect("ours");
        run(repo.path(), &ScmOp::Continue).expect("continue");
        assert!(operation(repo.path()).is_none());
        let log = repo.git(&["log", "--format=%s"]);
        assert!(log.starts_with("ours\ntheirs\n"), "{log}");
    }

    #[test]
    fn stash_push_list_files_pop_and_drop() {
        let Some(repo) = TempRepo::new("ops-stash") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        let list = || {
            repo.git(&["stash", "list", "--format=%gs"])
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        repo.write("a.txt", "edited\n");
        run(
            repo.path(),
            &ScmOp::StashPush {
                message: Some("first".to_owned()),
                include_untracked: false,
            },
        )
        .expect("stash");
        repo.write("u.txt", "untracked\n");
        run(
            repo.path(),
            &ScmOp::StashPush {
                message: None,
                include_untracked: true,
            },
        )
        .expect("stash untracked");
        assert!(!repo.path().join("u.txt").exists());
        assert_eq!(list().len(), 2);
        assert!(list()[1].ends_with("first"));

        let files = run(repo.path(), &ScmOp::StashFiles { index: 0 }).expect("files");
        assert!(
            matches!(&files, ScmReply::StashFiles { index: 0, files } if files.contains(&"u.txt".to_owned())),
            "{files:?}"
        );

        // Pop the latest: the untracked file is back, one entry left.
        run(
            repo.path(),
            &ScmOp::StashApply {
                index: 0,
                pop: true,
            },
        )
        .expect("pop");
        assert!(repo.path().join("u.txt").is_file());
        assert_eq!(list().len(), 1);
        // Apply keeps the entry; drop removes it.
        run(
            repo.path(),
            &ScmOp::StashApply {
                index: 0,
                pop: false,
            },
        )
        .expect("apply");
        assert_eq!(list().len(), 1);
        assert_eq!(
            std::fs::read_to_string(repo.path().join("a.txt")).expect("read"),
            "edited\n"
        );
        run(repo.path(), &ScmOp::StashDrop { index: 0 }).expect("drop");
        assert!(list().is_empty());
    }

    #[test]
    fn stash_diff_shows_the_stashed_change() {
        use crate::files::diff::{DiffJob, DiffMode, load};
        let Some(repo) = TempRepo::new("ops-stash-diff") else {
            return;
        };
        repo.write("a.txt", "one\n");
        repo.commit_all("base");
        repo.write("a.txt", "two\n");
        repo.write("n.txt", "new\n");
        repo.git(&["stash", "push", "-q", "--include-untracked"]);
        let tracked = load(&DiffJob::of(
            repo.path(),
            "a.txt",
            None,
            DiffMode::Stash { index: 0 },
        ))
        .diff
        .expect("diff");
        assert_eq!(&*tracked.old_text, "one\n");
        assert_eq!(&*tracked.new_text, "two\n");
        let untracked = load(&DiffJob::of(
            repo.path(),
            "n.txt",
            None,
            DiffMode::Stash { index: 0 },
        ))
        .diff
        .expect("diff");
        assert_eq!(&*untracked.old_text, "");
        assert_eq!(&*untracked.new_text, "new\n");
    }

    #[test]
    fn tags_lightweight_annotated_and_deleted() {
        let Some(repo) = TempRepo::new("ops-tags") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        let create = |name: &str, message: Option<&str>| ScmOp::CreateTag {
            name: name.to_owned(),
            message: message.map(str::to_owned),
        };
        run(repo.path(), &create("light", None)).expect("light");
        run(repo.path(), &create("v1.0", Some("First release"))).expect("annotated");
        assert_eq!(repo.git(&["cat-file", "-t", "light"]).trim(), "commit");
        assert_eq!(repo.git(&["cat-file", "-t", "v1.0"]).trim(), "tag");
        assert_eq!(
            repo.git(&["tag", "-l", "--format=%(contents:subject)", "v1.0"])
                .trim(),
            "First release"
        );
        run(
            repo.path(),
            &ScmOp::DeleteTag {
                name: "light".to_owned(),
            },
        )
        .expect("delete");
        assert_eq!(repo.git(&["tag"]).trim(), "v1.0");
    }

    #[test]
    fn ignore_appends_anchored_patterns_once() {
        let Some(repo) = TempRepo::new("ops-ignore") else {
            return;
        };
        repo.write(".gitignore", "target/");
        repo.write("logs/a.log", "x\n");
        repo.write("[x] #1.txt", "y\n");
        let paths = vec![PathBuf::from("logs/a.log"), PathBuf::from("[x] #1.txt")];
        run(repo.path(), &ScmOp::Ignore(paths.clone())).expect("ignore");
        run(repo.path(), &ScmOp::Ignore(paths)).expect("ignore again");
        let text = std::fs::read_to_string(repo.path().join(".gitignore")).expect("read");
        assert_eq!(text, "target/\n/logs/a.log\n/\\[x\\] \\#1.txt\n");
        // git agrees: both files are ignored now.
        let status = repo.git(&["status", "--porcelain", "--untracked-files=all"]);
        assert!(
            !status.contains("a.log") && !status.contains("#1"),
            "{status}"
        );
    }

    #[test]
    fn ignore_patterns_escape_trailing_spaces() {
        assert_eq!(ignore_pattern("a b "), "/a b\\ ");
        assert_eq!(ignore_pattern("!x"), "/\\!x");
    }

    #[test]
    fn errors_show_the_last_stderr_line() {
        let err = ScmError::Git {
            code: 1,
            stderr: "hint: one\nfatal: the real reason\n\n".to_owned(),
        };
        assert_eq!(err.to_string(), "fatal: the real reason");
    }
}
