//! Background git status worker using the `git` CLI (`git status
//! --porcelain=v2 --branch` + `git diff --numstat HEAD`), with per-`cwd`
//! caching, deduplication, 150 ms debounce, and a 2 s per-command timeout.
//! The same thread also lists branches for completion (SPEC 09:
//! `git for-each-ref`) per repo root, and the per-file changes of a repo
//! for the file explorer (SPEC 13: `git status --porcelain=v2 -z` and
//! `git diff --numstat -z`, 5 s timeout). Every command goes through the
//! common runner of SPEC 17 (`scm::exec`) and is logged in Git Output.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use winit::event_loop::EventLoopProxy;

use crate::event::UserEvent;
use crate::scm::exec::GitCmd;
use crate::scm::output::RunEnd;

/// Debounce window after a trigger before spawning `git`.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// Maximum time a single `git` subprocess is allowed to run before being killed.
const CMD_TIMEOUT: Duration = Duration::from_secs(2);

/// Timeout of each command of [`query_changes`]: `--untracked-files=all`
/// is slow in huge repos (SPEC 13).
const CHANGES_TIMEOUT: Duration = Duration::from_secs(5);

/// Untracked files up to this size have their lines counted (`+N`).
const UNTRACKED_COUNT_MAX: u64 = 5 * 1024 * 1024;

/// Repository status snapshot shown in the status bar and sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatus {
    /// Current branch name, or `"@<short-oid>"` in detached HEAD.
    pub branch: String,
    pub detached: bool,
    /// Commits ahead of upstream.
    pub ahead: u32,
    /// Commits behind upstream.
    pub behind: u32,
    /// `true` when there are staged, unstaged or untracked changes.
    pub dirty: bool,
    /// Lines added in the working tree + index vs HEAD.
    pub added: u32,
    /// Lines deleted in the working tree + index vs HEAD.
    pub deleted: u32,
}

/// What a status query found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusOutcome {
    /// `diff` is `None` when `git diff` failed or timed out.
    Status {
        status: GitStatus,
        diff: Option<(u32, u32)>,
    },
    NotRepo,
    /// `git status` could not run or timed out: keep the last state.
    Failed,
}

struct GitRequest {
    generation: u64,
    cwd: PathBuf,
    force_refresh: bool,
}

/// Message to the `git-worker` thread.
enum Msg {
    Status(GitRequest),
    /// Local and remote branches of the repo at this root.
    Refs(PathBuf),
    /// Per-file changes of the repo containing this folder (SPEC 13).
    Changes {
        generation: u64,
        root: PathBuf,
    },
}

/// How a path changed (one side: index vs HEAD, or working tree vs index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

/// One changed path of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Relative to the repo root, `/` as separator.
    pub path: String,
    /// The old path of a rename.
    pub old_path: Option<String>,
    /// Index vs HEAD.
    pub staged: Option<ChangeKind>,
    /// Working tree vs index (untracked and conflicts too).
    pub unstaged: Option<ChangeKind>,
    /// `(+, −)` lines; `None` for a binary file (or an untracked one that is
    /// binary or 5 MB or more).
    pub staged_stat: Option<(u32, u32)>,
    pub unstaged_stat: Option<(u32, u32)>,
}

/// The changes of the repository a folder belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChanges {
    /// `git rev-parse --show-toplevel`.
    pub repo_root: PathBuf,
    pub files: Vec<FileChange>,
}

/// Result of [`query_changes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesOutcome {
    /// The folder is not inside a repository (or `git` is missing).
    NotRepo,
    Changes(RepoChanges),
    /// A command failed or timed out: the last valid state stays.
    Failed,
}

/// Handle to the background `git-worker` thread.
pub struct GitWorker {
    tx: mpsc::Sender<Msg>,
    latest_gen: Arc<AtomicU64>,
}

impl GitWorker {
    /// Spawns the `git-worker` thread that delivers results via `proxy`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with_refs(DEBOUNCE, query_status, query_git_refs, move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    #[cfg(test)]
    fn spawn_with<Q, E>(debounce: Duration, query: Q, emit: E) -> Self
    where
        Q: FnMut(&Path) -> StatusOutcome + Send + 'static,
        E: FnMut(UserEvent) + Send + 'static,
    {
        Self::spawn_with_refs(debounce, query, |_: &Path| None, emit)
    }

    fn spawn_with_refs<Q, R, E>(debounce: Duration, query: Q, refs: R, emit: E) -> Self
    where
        Q: FnMut(&Path) -> StatusOutcome + Send + 'static,
        R: FnMut(&Path) -> Option<Vec<String>> + Send + 'static,
        E: FnMut(UserEvent) + Send + 'static,
    {
        Self::spawn_full(debounce, query, refs, query_changes, emit)
    }

    fn spawn_full<Q, R, C, E>(debounce: Duration, query: Q, refs: R, changes: C, emit: E) -> Self
    where
        Q: FnMut(&Path) -> StatusOutcome + Send + 'static,
        R: FnMut(&Path) -> Option<Vec<String>> + Send + 'static,
        C: FnMut(&Path) -> ChangesOutcome + Send + 'static,
        E: FnMut(UserEvent) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Msg>();
        let latest_gen = Arc::new(AtomicU64::new(0));

        let spawned = thread::Builder::new()
            .name("git-worker".into())
            .spawn(move || worker_loop(rx, debounce, query, refs, changes, emit));
        if let Err(err) = spawned {
            log::warn!("git-worker thread failed to start: {err}");
        }

        Self { tx, latest_gen }
    }

    /// Schedules a git status lookup for `cwd`.
    ///
    /// When `force_refresh` is `false` and `cwd` is already cached, the cached
    /// snapshot is delivered immediately without spawning `git`. When
    /// `force_refresh` is `true` (or on cache miss), requests for the same
    /// `cwd` within the debounce window are deduplicated into a single query.
    pub fn request(&self, cwd: PathBuf, force_refresh: bool) -> u64 {
        let generation = self.latest_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(Msg::Status(GitRequest {
            generation,
            cwd,
            force_refresh,
        }));
        generation
    }

    /// Lists the branches of the repo at `root`; answers with
    /// `UserEvent::GitRefsUpdated`.
    pub fn request_refs(&self, root: PathBuf) {
        let _ = self.tx.send(Msg::Refs(root));
    }

    /// Lists the changed files of the repo containing `root` (debounced and
    /// deduplicated like statuses); answers with `UserEvent::ChangesUpdated`
    /// carrying the returned generation, except when git fails or times out.
    pub fn request_changes(&self, root: PathBuf) -> u64 {
        let generation = self.latest_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(Msg::Changes { generation, root });
        generation
    }

    /// Schedules a forced refresh for each unique `cwd` in `cwds`.
    pub fn request_many(&self, cwds: impl IntoIterator<Item = PathBuf>) {
        let mut seen = Vec::<PathBuf>::new();
        for cwd in cwds {
            if !seen.contains(&cwd) {
                seen.push(cwd.clone());
                self.request(cwd, true);
            }
        }
    }
}

struct PendingEntry {
    generation: u64,
    force_refresh: bool,
}

/// Requests waiting to run: statuses deduplicated per `cwd` (in arrival
/// order), branch listings per root.
#[derive(Default)]
struct Queue {
    pending: HashMap<PathBuf, PendingEntry>,
    order: VecDeque<PathBuf>,
    refs: Vec<PathBuf>,
    /// Changes requests: root and newest generation.
    changes: Vec<(PathBuf, u64)>,
}

impl Queue {
    fn push(&mut self, msg: Msg) {
        match msg {
            Msg::Status(req) => match self.pending.get_mut(&req.cwd) {
                Some(entry) => {
                    entry.generation = entry.generation.max(req.generation);
                    entry.force_refresh |= req.force_refresh;
                }
                None => {
                    self.order.push_back(req.cwd.clone());
                    self.pending.insert(
                        req.cwd,
                        PendingEntry {
                            generation: req.generation,
                            force_refresh: req.force_refresh,
                        },
                    );
                }
            },
            Msg::Refs(root) => {
                if !self.refs.contains(&root) {
                    self.refs.push(root);
                }
            }
            Msg::Changes { generation, root } => {
                match self.changes.iter_mut().find(|(r, _)| *r == root) {
                    Some((_, g)) => *g = (*g).max(generation),
                    None => self.changes.push((root, generation)),
                }
            }
        }
    }
}

fn worker_loop<Q, R, C, E>(
    rx: mpsc::Receiver<Msg>,
    debounce: Duration,
    mut query: Q,
    mut query_refs: R,
    mut query_changes: C,
    mut emit: E,
) where
    Q: FnMut(&Path) -> StatusOutcome,
    R: FnMut(&Path) -> Option<Vec<String>>,
    C: FnMut(&Path) -> ChangesOutcome,
    E: FnMut(UserEvent),
{
    let mut cache = StatusCache::default();
    let mut queue = Queue::default();

    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Status(mut first) => {
                // Fast path: non-forced request that already hits the cache
                // emits immediately without waiting for the debounce window.
                if !first.force_refresh
                    && let Some(cached) = cache.entries.get(&first.cwd)
                {
                    emit(UserEvent::GitStatusUpdated {
                        generation: first.generation,
                        cwd: first.cwd.clone(),
                        status: cached.clone(),
                    });
                    if !cache.stale.contains(&first.cwd) {
                        continue;
                    }
                    // The last query failed: check again after the cached one.
                    first.force_refresh = true;
                }
                queue.push(Msg::Status(first));

                // Debounce: coalesce rapid triggers across tabs and
                // deduplicate by cwd.
                let deadline = Instant::now() + debounce;
                while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(remaining) {
                        Ok(msg) => queue.push(msg),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
            // Branch listings run right away (no debounce).
            refs @ Msg::Refs(_) => queue.push(refs),
            // Changes are debounced like statuses: one listing per burst.
            changes @ Msg::Changes { .. } => {
                queue.push(changes);
                let deadline = Instant::now() + debounce;
                while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(remaining) {
                        Ok(msg) => queue.push(msg),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
        }

        // Statuses first (they drive the status bar), then branch listings;
        // repeat while messages keep arriving.
        loop {
            run_statuses(&rx, &mut queue, &mut cache, &mut query, &mut emit);
            for (root, generation) in std::mem::take(&mut queue.changes) {
                match query_changes(&root) {
                    ChangesOutcome::Failed => {
                        log::debug!(
                            "git changes of {} failed; keeping the last state",
                            root.display()
                        );
                    }
                    ChangesOutcome::NotRepo => {
                        emit(UserEvent::RepoInfoUpdated {
                            generation,
                            root: root.clone(),
                            info: None,
                        });
                        emit(UserEvent::ChangesUpdated {
                            generation,
                            root,
                            changes: None,
                        });
                    }
                    ChangesOutcome::Changes(changes) => {
                        // The rest of the repo's state, with the same
                        // triggers (SPEC 17).
                        if let Some(info) = query_repo_info(&changes.repo_root) {
                            emit(UserEvent::RepoInfoUpdated {
                                generation,
                                root: root.clone(),
                                info: Some(info),
                            });
                        }
                        emit(UserEvent::ChangesUpdated {
                            generation,
                            root,
                            changes: Some(changes),
                        });
                    }
                }
            }
            for root in std::mem::take(&mut queue.refs) {
                let refs = query_refs(&root).unwrap_or_default();
                emit(UserEvent::GitRefsUpdated { root, refs });
            }
            while let Ok(msg) = rx.try_recv() {
                queue.push(msg);
            }
            if queue.order.is_empty() && queue.refs.is_empty() && queue.changes.is_empty() {
                break;
            }
        }
    }
}

/// The last known status of each folder.
#[derive(Default)]
struct StatusCache {
    entries: HashMap<PathBuf, Option<GitStatus>>,
    /// Folders whose last query failed: their entry is checked again.
    stale: HashSet<PathBuf>,
}

impl StatusCache {
    /// Takes in a query of `cwd` and returns what to report; `None` keeps
    /// the last state.
    fn update(&mut self, cwd: &Path, outcome: StatusOutcome) -> Option<Option<GitStatus>> {
        let fresh = match outcome {
            StatusOutcome::Failed => {
                log::debug!(
                    "git status of {} failed; keeping the last state",
                    cwd.display()
                );
                self.stale.insert(cwd.to_path_buf());
                return None;
            }
            StatusOutcome::NotRepo => None,
            StatusOutcome::Status { mut status, diff } => {
                let last = self.entries.get(cwd).and_then(Option::as_ref);
                let (added, deleted) =
                    diff.unwrap_or_else(|| last.map_or((0, 0), |s| (s.added, s.deleted)));
                status.added = added;
                status.deleted = deleted;
                Some(status)
            }
        };
        self.stale.remove(cwd);
        self.entries.insert(cwd.to_path_buf(), fresh.clone());
        Some(fresh)
    }
}

/// Runs every queued status request (from the cache unless forced).
fn run_statuses<Q, E>(
    rx: &mpsc::Receiver<Msg>,
    queue: &mut Queue,
    cache: &mut StatusCache,
    query: &mut Q,
    emit: &mut E,
) where
    Q: FnMut(&Path) -> StatusOutcome,
    E: FnMut(UserEvent),
{
    while let Some(cwd) = queue.order.pop_front() {
        // Drain any newly arrived requests before running the next query so
        // repeated triggers for the same cwd collapse together.
        while let Ok(msg) = rx.try_recv() {
            queue.push(msg);
        }
        let Some(entry) = queue.pending.remove(&cwd) else {
            continue;
        };
        let cached = (!entry.force_refresh && !cache.stale.contains(&cwd))
            .then(|| cache.entries.get(&cwd).cloned())
            .flatten();
        let status = match cached {
            Some(status) => status,
            None => match cache.update(&cwd, query(&cwd)) {
                Some(status) => status,
                None => continue,
            },
        };
        emit(UserEvent::GitStatusUpdated {
            generation: entry.generation,
            cwd,
            status,
        });
    }
}

/// Local and remote branch names of the repo at `root`
/// (`git for-each-ref --format=%(refname:short) refs/heads refs/remotes`).
pub fn query_git_refs(root: &Path) -> Option<Vec<String>> {
    let out = run_git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
        CMD_TIMEOUT,
    )?;
    Some(parse_refs(&out))
}

/// One ref per line, without duplicates; empty lines and a symbolic
/// `<remote>/HEAD` are dropped. (`refname:short` prints
/// `refs/remotes/origin/HEAD` as `origin`, which is kept: it still checks
/// out the remote's default branch.)
fn parse_refs(out: &str) -> Vec<String> {
    let mut refs: Vec<String> = Vec::new();
    for line in out.lines().map(str::trim) {
        if line.is_empty() || line.ends_with("/HEAD") || line == "HEAD" {
            continue;
        }
        if !refs.iter().any(|r| r == line) {
            refs.push(line.to_owned());
        }
    }
    refs
}

/// Queries git status and working-tree diff stats for `cwd`.
pub fn query_status(cwd: &Path) -> StatusOutcome {
    query_status_within(cwd, CMD_TIMEOUT)
}

/// [`query_status`] with its own time limit per command (tests check data,
/// not speed).
fn query_status_within(cwd: &Path, timeout: Duration) -> StatusOutcome {
    let status_out = match run_git_outcome(cwd, &["status", "--porcelain=v2", "--branch"], timeout)
    {
        GitRun::Ok(out) => String::from_utf8_lossy(&out).into_owned(),
        GitRun::Exited => return StatusOutcome::NotRepo,
        // A folder that is gone cannot hold a repository.
        GitRun::Failed if !cwd.is_dir() => return StatusOutcome::NotRepo,
        GitRun::Failed => return StatusOutcome::Failed,
    };
    let Some(parsed) = parse_porcelain_v2(&status_out) else {
        return StatusOutcome::Failed;
    };

    let diff_args: &[&str] = if parsed.initial_commit {
        &["diff", "--cached", "--numstat"]
    } else {
        &["diff", "--numstat", "HEAD"]
    };
    let diff = run_git(cwd, diff_args, timeout).map(|out| parse_numstat(&out));
    let (added, deleted) = diff.unwrap_or_default();

    StatusOutcome::Status {
        status: GitStatus {
            branch: parsed.branch,
            detached: parsed.detached,
            ahead: parsed.ahead,
            behind: parsed.behind,
            dirty: parsed.dirty,
            added,
            deleted,
        },
        diff,
    }
}

fn run_git(cwd: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    match run_git_outcome(cwd, args, timeout) {
        GitRun::Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        GitRun::Exited | GitRun::Failed => None,
    }
}

/// stdout of `git args` in `cwd`: `Ok(Some)` when it succeeded,
/// `Ok(None)` when git ran and failed (e.g. a path not in `HEAD`), `Err`
/// when it could not run or timed out (SPEC 13: the diff's `git show`).
pub(crate) fn git_output(
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Option<Vec<u8>>, ()> {
    match run_git_outcome(cwd, args, timeout) {
        GitRun::Ok(bytes) => Ok(Some(bytes)),
        GitRun::Exited => Ok(None),
        GitRun::Failed => Err(()),
    }
}

/// How a `git` command ended.
enum GitRun {
    /// Exit code 0, with its stdout.
    Ok(Vec<u8>),
    /// Ran and exited with an error (e.g. not a repository).
    Exited,
    /// Could not start, or timed out.
    Failed,
}

/// Runs a read-only `git` through the common runner (SPEC 17): no prompts,
/// time limit with kill, logged in Git Output.
fn run_git_outcome(cwd: &Path, args: &[&str], timeout: Duration) -> GitRun {
    let out = GitCmd::new(cwd)
        .args(args)
        .timeout(timeout)
        .read_only()
        .run();
    match out.end {
        RunEnd::Exited(0) => GitRun::Ok(out.stdout),
        RunEnd::Exited(_) => GitRun::Exited,
        RunEnd::SpawnFailed(_) | RunEnd::TimedOut | RunEnd::Cancelled => GitRun::Failed,
    }
}

/// What `HEAD` is (SPEC 17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadState {
    /// On a branch.
    Branch(String),
    /// Detached, at this short hash.
    Detached(String),
    /// On a branch with no commits yet.
    Unborn(String),
}

impl HeadState {
    /// The branch name (`None` when detached).
    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::Branch(name) | Self::Unborn(name) => Some(name),
            Self::Detached(_) => None,
        }
    }
}

/// A merge or rebase in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoOperation {
    /// `branch`: what is being merged (from `MERGE_MSG`, else the hash).
    Merging { branch: String },
    /// Step `step` of `total`.
    Rebasing { step: u32, total: u32 },
}

/// A local or remote branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    /// `main`, or `origin/main` for a remote one.
    pub name: String,
    pub remote: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Unix seconds of its last commit.
    pub last_commit_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteInfo {
    pub name: String,
    /// Credentials redacted.
    pub fetch_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashInfo {
    pub index: u32,
    pub message: String,
    pub time: i64,
}

/// Everything the Source Control panel shows about a repository besides
/// its changes (SPEC 17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    pub head: HeadState,
    /// `origin/main`.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub operation: Option<RepoOperation>,
    pub branches: Vec<BranchInfo>,
    pub tags: Vec<String>,
    pub remotes: Vec<RemoteInfo>,
    pub stashes: Vec<StashInfo>,
}

/// The [`RepoInfo`] of the repository at `root` (its top level). `None`
/// when git fails or times out.
pub fn query_repo_info(root: &Path) -> Option<RepoInfo> {
    let run = |args: &[&str]| run_git(root, args, CHANGES_TIMEOUT);
    let status = run(&[
        "status",
        "--porcelain=v2",
        "--branch",
        "--untracked-files=no",
    ])?;
    let mut info = parse_branch_header(&status)?;
    if let Some(git_dir) = run(&["rev-parse", "--absolute-git-dir"]) {
        info.operation = repo_operation(Path::new(git_dir.trim()));
    }
    let refs = run(&[
        "for-each-ref",
        "--format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)",
        "refs/heads",
        "refs/remotes",
    ])
    .unwrap_or_default();
    info.branches = parse_branch_refs(&refs);
    info.tags = run(&[
        "for-each-ref",
        "--sort=-creatordate",
        "--format=%(refname:short)",
        "refs/tags",
    ])
    .unwrap_or_default()
    .lines()
    .filter(|l| !l.is_empty())
    .map(str::to_owned)
    .collect();
    info.remotes =
        parse_remotes(&run(&["config", "--get-regexp", r"^remote\..*\.url$"]).unwrap_or_default());
    info.stashes =
        parse_stashes(&run(&["stash", "list", "--format=%gd%x00%ct%x00%gs"]).unwrap_or_default());
    Some(info)
}

/// Head, upstream and ahead/behind from the `# branch.*` lines of
/// `git status --porcelain=v2 --branch`.
fn parse_branch_header(out: &str) -> Option<RepoInfo> {
    let (mut oid, mut head, mut upstream) = (None, None, None);
    let (mut ahead, mut behind) = (0, 0);
    for line in out.lines() {
        if let Some(v) = line.strip_prefix("# branch.oid ") {
            oid = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("# branch.head ") {
            head = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("# branch.upstream ") {
            upstream = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("# branch.ab ") {
            for part in v.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    behind = n.parse().unwrap_or(0);
                }
            }
        }
    }
    let (oid, head) = (oid?, head?);
    let head = if head == "(detached)" {
        HeadState::Detached(oid.chars().take(7).collect())
    } else if oid == "(initial)" {
        HeadState::Unborn(head)
    } else {
        HeadState::Branch(head)
    };
    Some(RepoInfo {
        head,
        upstream,
        ahead,
        behind,
        operation: None,
        branches: Vec::new(),
        tags: Vec::new(),
        remotes: Vec::new(),
        stashes: Vec::new(),
    })
}

/// A merge (`MERGE_HEAD`) or rebase (`rebase-merge/`, `rebase-apply/`) in
/// progress in `git_dir`.
pub(crate) fn repo_operation(git_dir: &Path) -> Option<RepoOperation> {
    let read = |rel: &str| std::fs::read_to_string(git_dir.join(rel)).ok();
    let number = |rel: &str| read(rel).and_then(|s| s.trim().parse::<u32>().ok());
    if git_dir.join("rebase-merge").is_dir() {
        return Some(RepoOperation::Rebasing {
            step: number("rebase-merge/msgnum").unwrap_or(0),
            total: number("rebase-merge/end").unwrap_or(0),
        });
    }
    if git_dir.join("rebase-apply").is_dir() {
        return Some(RepoOperation::Rebasing {
            step: number("rebase-apply/next").unwrap_or(0),
            total: number("rebase-apply/last").unwrap_or(0),
        });
    }
    let merge_head = read("MERGE_HEAD")?;
    let branch = read("MERGE_MSG")
        .and_then(|msg| merge_source(&msg))
        .unwrap_or_else(|| merge_head.trim().chars().take(7).collect());
    Some(RepoOperation::Merging { branch })
}

/// `Merge branch 'feature' into main` → `feature`; also `remote-tracking
/// branch`, `tag` and `commit`.
fn merge_source(msg: &str) -> Option<String> {
    let first = msg.lines().next()?;
    let start = first.find('\'')? + 1;
    let end = first[start..].find('\'')? + start;
    Some(first[start..end].to_owned())
}

/// `refname NUL upstream NUL track NUL time` per line.
fn parse_branch_refs(out: &str) -> Vec<BranchInfo> {
    let mut branches = Vec::new();
    for line in out.lines() {
        let mut parts = line.split('\0');
        let (Some(refname), Some(upstream), Some(track), Some(time)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (name, remote) = if let Some(n) = refname.strip_prefix("refs/heads/") {
            (n, false)
        } else if let Some(n) = refname.strip_prefix("refs/remotes/") {
            (n, true)
        } else {
            continue;
        };
        if remote && name.ends_with("/HEAD") {
            continue;
        }
        let (mut ahead, mut behind) = (0, 0);
        for part in track.split(',').map(str::trim) {
            if let Some(n) = part.strip_prefix("ahead ") {
                ahead = n.parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                behind = n.parse().unwrap_or(0);
            }
        }
        branches.push(BranchInfo {
            name: name.to_owned(),
            remote,
            upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
            ahead,
            behind,
            last_commit_time: time.trim().parse().unwrap_or(0),
        });
    }
    branches
}

/// `remote.<name>.url <url>` lines; URLs redacted.
fn parse_remotes(out: &str) -> Vec<RemoteInfo> {
    let mut remotes: Vec<RemoteInfo> = Vec::new();
    for line in out.lines() {
        let Some((key, url)) = line.split_once(' ') else {
            continue;
        };
        let Some(name) = key
            .strip_prefix("remote.")
            .and_then(|k| k.strip_suffix(".url"))
        else {
            continue;
        };
        if remotes.iter().any(|r| r.name == name) {
            continue;
        }
        remotes.push(RemoteInfo {
            name: name.to_owned(),
            fetch_url: crate::scm::output::redact(url.trim()).into_owned(),
        });
    }
    remotes
}

/// `stash@{n} NUL time NUL message` per line.
fn parse_stashes(out: &str) -> Vec<StashInfo> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\0');
            let selector = parts.next()?;
            let time = parts.next()?.trim().parse().unwrap_or(0);
            let message = parts.next().unwrap_or("").to_owned();
            let index = selector
                .strip_prefix("stash@{")?
                .strip_suffix('}')?
                .parse()
                .ok()?;
            Some(StashInfo {
                index,
                message,
                time,
            })
        })
        .collect()
}

/// The changed files of the repository containing `root` (SPEC 13):
/// `git status --porcelain=v2 -z --untracked-files=all` for the kinds,
/// `git diff --numstat -z` with and without `--cached` for the line counts,
/// and a line count of each untracked text file under 5 MB.
pub fn query_changes(root: &Path) -> ChangesOutcome {
    query_changes_within(root, CHANGES_TIMEOUT)
}

/// [`query_changes`] with its own time limit per command (tests).
fn query_changes_within(root: &Path, timeout: Duration) -> ChangesOutcome {
    let toplevel = match run_git_outcome(root, &["rev-parse", "--show-toplevel"], timeout) {
        GitRun::Ok(out) => PathBuf::from(String::from_utf8_lossy(&out).trim()),
        GitRun::Exited => return ChangesOutcome::NotRepo,
        GitRun::Failed => return ChangesOutcome::Failed,
    };
    if toplevel.as_os_str().is_empty() {
        // A bare repository or `.git` itself: nothing to show.
        return ChangesOutcome::NotRepo;
    }
    let run = |args: &[&str]| match run_git_outcome(&toplevel, args, timeout) {
        GitRun::Ok(out) => Some(out),
        GitRun::Exited | GitRun::Failed => None,
    };
    let Some(status) = run(&["status", "--porcelain=v2", "-z", "--untracked-files=all"]) else {
        return ChangesOutcome::Failed;
    };
    let Some(staged) = run(&["diff", "--numstat", "-z", "--cached"]) else {
        return ChangesOutcome::Failed;
    };
    let Some(unstaged) = run(&["diff", "--numstat", "-z"]) else {
        return ChangesOutcome::Failed;
    };
    let mut files = parse_status_z(&status);
    let staged = parse_numstat_z(&staged);
    let unstaged = parse_numstat_z(&unstaged);
    for f in &mut files {
        if f.staged.is_some() {
            f.staged_stat = staged.get(&f.path).copied().unwrap_or(Some((0, 0)));
        }
        f.unstaged_stat = match f.unstaged {
            None => None,
            Some(ChangeKind::Untracked) => count_untracked(&toplevel.join(&f.path)),
            Some(_) => unstaged.get(&f.path).copied().unwrap_or(Some((0, 0))),
        };
    }
    ChangesOutcome::Changes(RepoChanges {
        repo_root: toplevel,
        files,
    })
}

/// `+N` of an untracked file: its lines when it is text (no NUL in the
/// first 8 KB) under 5 MB.
fn count_untracked(path: &Path) -> Option<(u32, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() >= UNTRACKED_COUNT_MAX {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes[..bytes.len().min(8 * 1024)].contains(&0) {
        return None;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    let lines = newlines + usize::from(bytes.last().is_some_and(|&b| b != b'\n'));
    Some((u32::try_from(lines).unwrap_or(u32::MAX), 0))
}

/// One side of a porcelain v2 `XY` pair; `.` is unchanged.
fn change_kind(c: u8) -> Option<ChangeKind> {
    match c {
        b'M' | b'T' => Some(ChangeKind::Modified),
        b'A' | b'C' => Some(ChangeKind::Added),
        b'D' => Some(ChangeKind::Deleted),
        b'R' => Some(ChangeKind::Renamed),
        b'U' => Some(ChangeKind::Conflict),
        _ => None,
    }
}

/// Parses `git status --porcelain=v2 -z` entries (headers and ignored
/// entries are skipped). Paths are relative to the repo root.
fn parse_status_z(out: &[u8]) -> Vec<FileChange> {
    let mut fields = out.split(|&b| b == 0);
    let mut files = Vec::new();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    while let Some(entry) = fields.next() {
        let Some(&kind) = entry.first() else {
            continue;
        };
        let change = |staged, unstaged, path, old_path| FileChange {
            path,
            old_path,
            staged,
            unstaged,
            staged_stat: None,
            unstaged_stat: None,
        };
        match kind {
            // `1 XY sub mH mI mW hH hI path`
            b'1' => {
                let parts: Vec<&[u8]> = entry.splitn(9, |&b| b == b' ').collect();
                let (Some(xy), Some(path)) = (parts.get(1), parts.get(8)) else {
                    continue;
                };
                let xy = xy.get(..2).unwrap_or(b"..");
                files.push(change(
                    change_kind(xy[0]),
                    change_kind(xy[1]),
                    text(path),
                    None,
                ));
            }
            // `2 XY sub mH mI mW hH hI Xscore path` then `origPath`.
            b'2' => {
                let parts: Vec<&[u8]> = entry.splitn(10, |&b| b == b' ').collect();
                let orig = fields.next().map(text);
                let (Some(xy), Some(path)) = (parts.get(1), parts.get(9)) else {
                    continue;
                };
                let xy = xy.get(..2).unwrap_or(b"..");
                files.push(change(
                    change_kind(xy[0]),
                    change_kind(xy[1]),
                    text(path),
                    orig,
                ));
            }
            // `u XY sub m1 m2 m3 mW h1 h2 h3 path`: a conflict to resolve in
            // the working tree.
            b'u' => {
                let parts: Vec<&[u8]> = entry.splitn(11, |&b| b == b' ').collect();
                let Some(path) = parts.get(10) else {
                    continue;
                };
                files.push(change(None, Some(ChangeKind::Conflict), text(path), None));
            }
            b'?' => {
                let path = entry.get(2..).unwrap_or_default();
                files.push(change(None, Some(ChangeKind::Untracked), text(path), None));
            }
            _ => {}
        }
    }
    files
}

/// Parses `git diff --numstat -z`: path → `(+, −)`, `None` for binary
/// files. A rename is keyed by its new path.
fn parse_numstat_z(out: &[u8]) -> HashMap<String, Option<(u32, u32)>> {
    let mut map = HashMap::new();
    let mut fields = out.split(|&b| b == 0);
    while let Some(entry) = fields.next() {
        if entry.is_empty() {
            continue;
        }
        let mut parts = entry.splitn(3, |&b| b == b'\t');
        let (Some(a), Some(d), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let path = if path.is_empty() {
            // Rename: `a\td\t\0old\0new\0`.
            let _old = fields.next();
            fields.next().unwrap_or_default()
        } else {
            path
        };
        let num = |b: &[u8]| std::str::from_utf8(b).ok()?.parse::<u32>().ok();
        let stat = num(a).zip(num(d));
        map.insert(String::from_utf8_lossy(path).into_owned(), stat);
    }
    map
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedPorcelain {
    branch: String,
    detached: bool,
    initial_commit: bool,
    ahead: u32,
    behind: u32,
    dirty: bool,
}

fn parse_porcelain_v2(stdout: &str) -> Option<ParsedPorcelain> {
    let mut oid: Option<&str> = None;
    let mut head: Option<&str> = None;
    let mut initial_commit = false;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut dirty = false;

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            let val = rest.trim();
            if val == "(initial)" {
                initial_commit = true;
            } else {
                oid = Some(val);
            }
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            head = Some(rest.trim());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for token in rest.split_whitespace() {
                if let Some(n) = token.strip_prefix('+') {
                    ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = token.strip_prefix('-') {
                    behind = n.parse().unwrap_or(0);
                }
            }
        } else if !line.is_empty() && !line.starts_with("# ") {
            // `1 ` (ordinary), `2 ` (renamed/copied), `u ` (unmerged), `? ` (untracked).
            dirty = true;
        }
    }

    let head = head?;
    let (branch, detached) = if head == "(detached)" {
        let short = oid
            .map(|h| &h[..h.len().min(7)])
            .filter(|s| !s.is_empty())
            .unwrap_or("HEAD");
        (format!("@{short}"), true)
    } else {
        (head.to_owned(), false)
    };

    Some(ParsedPorcelain {
        branch,
        detached,
        initial_commit,
        ahead,
        behind,
        dirty,
    })
}

fn parse_numstat(stdout: &str) -> (u32, u32) {
    let mut added = 0u32;
    let mut deleted = 0u32;
    for line in stdout.lines() {
        let mut parts = line.split('\t');
        let (Some(a), Some(d)) = (parts.next(), parts.next()) else {
            continue;
        };
        // Binary files report `-\t-\t<path>` and are skipped.
        if let (Ok(a), Ok(d)) = (a.parse::<u32>(), d.parse::<u32>()) {
            added = added.saturating_add(a);
            deleted = deleted.saturating_add(d);
        }
    }
    (added, deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::atomic::AtomicUsize;

    fn found(branch: &str, dirty: bool, diff: Option<(u32, u32)>) -> StatusOutcome {
        let (added, deleted) = diff.unwrap_or_default();
        StatusOutcome::Status {
            status: GitStatus {
                branch: branch.to_owned(),
                detached: false,
                ahead: 0,
                behind: 0,
                dirty,
                added,
                deleted,
            },
            diff,
        }
    }

    /// Forces one query per outcome and returns what the worker reported
    /// for each (`None`: nothing), plus how many queries ran.
    fn reports(outcomes: Vec<StatusOutcome>) -> (Vec<Option<Option<GitStatus>>>, usize) {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let (ev_tx, ev_rx) = mpsc::channel();
        let count = outcomes.len();
        let mut outcomes = VecDeque::from(outcomes);
        let worker = GitWorker::spawn_with(
            Duration::ZERO,
            move |_| {
                counted.fetch_add(1, Ordering::AcqRel);
                outcomes.pop_front().unwrap_or(StatusOutcome::NotRepo)
            },
            move |ev| {
                let _ = ev_tx.send(ev);
            },
        );
        let mut got = Vec::new();
        for i in 0..count {
            worker.request(PathBuf::from("/r"), true);
            // A branch listing is answered after the status queue drained.
            worker.request_refs(PathBuf::from(format!("/{i}")));
            let mut reported = None;
            loop {
                match ev_rx.recv_timeout(Duration::from_secs(30)).expect("event") {
                    UserEvent::GitStatusUpdated { status, .. } => reported = Some(status),
                    UserEvent::GitRefsUpdated { .. } => break,
                    other => panic!("unexpected {other:?}"),
                }
            }
            got.push(reported);
        }
        (got, calls.load(Ordering::Acquire))
    }

    fn summary(report: &Option<Option<GitStatus>>) -> Option<(String, bool, u32, u32)> {
        let status = report.clone().flatten()?;
        Some((status.branch, status.dirty, status.added, status.deleted))
    }

    #[test]
    fn a_failed_query_keeps_the_last_state_and_queries_again() {
        let (got, calls) = reports(vec![
            found("main", true, Some((3, 1))),
            StatusOutcome::Failed,
            found("dev", false, None),
        ]);
        assert_eq!(got[1], None, "nothing is reported for a failed query");
        assert_eq!(calls, 3);
        // The counts of before the failure survived it.
        assert_eq!(summary(&got[2]), Some(("dev".to_owned(), false, 3, 1)));
    }

    #[test]
    fn a_failed_query_without_a_previous_state_reports_nothing() {
        let (got, _) = reports(vec![StatusOutcome::Failed, found("main", false, None)]);
        assert_eq!(got[0], None);
        assert_eq!(summary(&got[1]), Some(("main".to_owned(), false, 0, 0)));
    }

    #[test]
    fn a_failed_diff_updates_the_rest_and_keeps_the_counts() {
        let (got, _) = reports(vec![
            found("main", false, Some((5, 2))),
            found("topic", true, None),
        ]);
        assert_eq!(summary(&got[1]), Some(("topic".to_owned(), true, 5, 2)));
    }

    #[test]
    fn a_folder_that_stops_being_a_repo_loses_its_state() {
        let (got, _) = reports(vec![
            found("main", false, Some((1, 1))),
            StatusOutcome::NotRepo,
            found("main", false, None),
        ]);
        assert_eq!(got[1], Some(None));
        assert_eq!(summary(&got[2]), Some(("main".to_owned(), false, 0, 0)));
    }

    #[test]
    fn a_cached_request_after_a_failure_queries_again() {
        let (ev_tx, ev_rx) = mpsc::channel();
        let mut outcomes = VecDeque::from([
            found("main", false, Some((0, 0))),
            StatusOutcome::Failed,
            found("dev", false, Some((0, 0))),
        ]);
        let worker = GitWorker::spawn_with(
            Duration::ZERO,
            move |_| outcomes.pop_front().unwrap_or(StatusOutcome::Failed),
            move |ev| {
                let _ = ev_tx.send(ev);
            },
        );
        let event = || ev_rx.recv_timeout(Duration::from_secs(30)).expect("event");
        let branch = || match event() {
            UserEvent::GitStatusUpdated { status, .. } => status.expect("status").branch,
            other => panic!("unexpected {other:?}"),
        };
        let repo = PathBuf::from("/r");
        worker.request(repo.clone(), true);
        assert_eq!(branch(), "main");
        // The failing query: the branch listing answers once it is done.
        worker.request(repo.clone(), true);
        worker.request_refs(PathBuf::from("/done"));
        assert!(matches!(event(), UserEvent::GitRefsUpdated { .. }));
        // Queried again. An idle worker reports the cached state first; one
        // still finishing the listing goes straight to the query.
        worker.request(repo, false);
        let mut last = branch();
        if last == "main" {
            last = branch();
        }
        assert_eq!(last, "dev");
    }

    #[test]
    fn worker_deduplicates_bursts_and_caches_per_cwd() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_q = Arc::clone(&calls);
        let (ev_tx, ev_rx) = mpsc::channel();
        let worker = GitWorker::spawn_with(
            Duration::from_millis(20),
            move |cwd| {
                let n = calls_q.fetch_add(1, Ordering::AcqRel) + 1;
                found(&format!("{}-{n}", cwd.display()), false, Some((0, 0)))
            },
            move |ev| {
                let _ = ev_tx.send(ev);
            },
        );

        let repo_a = PathBuf::from("/repo-a");
        let repo_b = PathBuf::from("/repo-b");

        // 10 requests for repo_a + 5 for repo_b in one burst -> 1 query each.
        for _ in 0..10 {
            worker.request(repo_a.clone(), true);
        }
        for _ in 0..5 {
            worker.request(repo_b.clone(), true);
        }

        let mut got = Vec::new();
        for _ in 0..2 {
            let ev = ev_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("two updates");
            if let UserEvent::GitStatusUpdated { cwd, status, .. } = ev {
                got.push((cwd, status.unwrap().branch));
            }
        }
        assert_eq!(calls.load(Ordering::Acquire), 2);
        assert_eq!(got.len(), 2);

        // Non-forced request for cached repo_a returns immediately without running query.
        worker.request(repo_a.clone(), false);
        let ev = ev_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("cached update");
        assert!(matches!(ev, UserEvent::GitStatusUpdated { cwd, .. } if cwd == repo_a));
        assert_eq!(calls.load(Ordering::Acquire), 2);

        // Forced refresh re-runs query and updates cache.
        worker.request(repo_a.clone(), true);
        let ev = ev_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("forced update");
        assert!(matches!(ev, UserEvent::GitStatusUpdated { cwd, .. } if cwd == repo_a));
        assert_eq!(calls.load(Ordering::Acquire), 3);
    }

    #[test]
    fn parses_normal_branch_ahead_behind_and_dirty() {
        let sample = "\
# branch.oid 0123456789abcdef0123456789abcdef01234567
# branch.head main
# branch.upstream origin/main
# branch.ab +3 -2
1 .M N... 100644 100644 100644 aaaa bbbb src/main.rs
? untracked.txt
";
        let p = parse_porcelain_v2(sample).expect("parsed");
        assert_eq!(p.branch, "main");
        assert!(!p.detached);
        assert!(!p.initial_commit);
        assert_eq!(p.ahead, 3);
        assert_eq!(p.behind, 2);
        assert!(p.dirty);
    }

    #[test]
    fn parses_detached_head_and_initial_repo() {
        let detached = "\
# branch.oid abcdef1234567890
# branch.head (detached)
";
        let p = parse_porcelain_v2(detached).expect("parsed");
        assert_eq!(p.branch, "@abcdef1");
        assert!(p.detached);
        assert!(!p.dirty);

        let initial = "\
# branch.oid (initial)
# branch.head main
? README.md
";
        let p = parse_porcelain_v2(initial).expect("parsed");
        assert_eq!(p.branch, "main");
        assert!(p.initial_commit);
        assert!(p.dirty);
    }

    #[test]
    fn parses_numstat_skipping_binary_files() {
        let sample = "12\t4\tsrc/app.rs\n-\t-\tassets/logo.png\n3\t0\tREADME.md\n";
        assert_eq!(parse_numstat(sample), (15, 4));
    }

    /// Only keeps a hung `git` from hanging the tests: they check data.
    const LIVE_TIMEOUT: Duration = Duration::from_secs(60);

    /// The status of `repo`, with its diff counts.
    fn status(repo: &Path) -> Option<GitStatus> {
        match query_status_within(repo, LIVE_TIMEOUT) {
            StatusOutcome::Status {
                status,
                diff: Some(_),
            } => Some(status),
            _ => None,
        }
    }

    #[test]
    fn live_git_repo_tracks_commits_edits_untracked_and_branches() {
        let git_ok = Command::new("git")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !git_ok {
            eprintln!("skipping live git test: git not in PATH");
            return;
        }

        let unique = format!(
            "xlr8-git-test-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let repo = root.join("repo");
        let outside = root.join("outside");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let run = |args: &[&str]| {
            let st = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?} failed");
        };

        // Outside a repo → None.
        assert_eq!(
            query_status_within(&outside, LIVE_TIMEOUT),
            StatusOutcome::NotRepo
        );

        // Fresh repo without commits.
        run(&["init", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        let st = status(&repo).expect("initial repo status");
        assert_eq!(st.branch, "main");
        assert!(st.dirty);

        // Initial commit → clean.
        run(&["add", "a.txt"]);
        run(&["commit", "-m", "init"]);
        let st = status(&repo).expect("clean status");
        assert_eq!(st.branch, "main");
        assert!(!st.dirty);
        assert_eq!((st.added, st.deleted), (0, 0));

        // Modify file → dirty + (+2, -1).
        std::fs::write(repo.join("a.txt"), "one\nTWO\nthree\n").unwrap();
        let st = status(&repo).expect("modified status");
        assert!(st.dirty);
        assert_eq!((st.added, st.deleted), (2, 1));

        // Commit changes → clean again.
        run(&["add", "a.txt"]);
        run(&["commit", "-m", "edit"]);
        let st = status(&repo).expect("after commit");
        assert!(!st.dirty);
        assert_eq!((st.added, st.deleted), (0, 0));

        // Untracked file → dirty, diff 0/0.
        std::fs::write(repo.join("new.txt"), "hello\n").unwrap();
        let st = status(&repo).expect("untracked status");
        assert!(st.dirty);
        assert_eq!((st.added, st.deleted), (0, 0));

        // Branch switch.
        run(&["checkout", "-b", "feature/ui"]);
        let st = status(&repo).expect("branch switched");
        assert_eq!(st.branch, "feature/ui");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refs_parsing() {
        let out = "main\nfeature/x\norigin/HEAD\norigin\norigin/main\n\nmain\n";
        assert_eq!(
            parse_refs(out),
            ["main", "feature/x", "origin", "origin/main"]
        );
    }

    #[test]
    fn worker_lists_refs() {
        let (ev_tx, ev_rx) = mpsc::channel();
        let worker = GitWorker::spawn_with_refs(
            Duration::from_millis(5),
            |_| StatusOutcome::NotRepo,
            |root: &Path| Some(vec![format!("{}-main", root.display())]),
            move |ev| {
                let _ = ev_tx.send(ev);
            },
        );
        worker.request_refs(PathBuf::from("/r"));
        worker.request_refs(PathBuf::from("/r"));
        let ev = ev_rx.recv_timeout(Duration::from_secs(2)).expect("refs");
        match ev {
            UserEvent::GitRefsUpdated { root, refs } => {
                assert_eq!(root, PathBuf::from("/r"));
                assert_eq!(refs, [format!("{}-main", Path::new("/r").display())]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn status_z_parses_every_entry_kind() {
        let out = b"# branch.oid abc\0# branch.head main\0\
1 .M N... 100644 100644 100644 aaa aaa src/main.rs\0\
1 A. N... 000000 100644 100644 000 bbb new file.rs\0\
1 D. N... 100644 000000 000000 ccc 000 gone.rs\0\
1 MM N... 100644 100644 100644 ddd eee both.rs\0\
2 R. N... 100644 100644 100644 fff fff R100 dir/new.rs\0old.rs\0\
u UU N... 100644 100644 100644 100644 ggg hhh iii conflict.rs\0\
? untracked dir/u.txt\0\
! ignored.log\0";
        let files = parse_status_z(out);
        let got: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.staged, f.unstaged, f.old_path.as_deref()))
            .collect();
        use ChangeKind::*;
        assert_eq!(
            got,
            [
                ("src/main.rs", None, Some(Modified), None),
                ("new file.rs", Some(Added), None, None),
                ("gone.rs", Some(Deleted), None, None),
                ("both.rs", Some(Modified), Some(Modified), None),
                ("dir/new.rs", Some(Renamed), None, Some("old.rs")),
                ("conflict.rs", None, Some(Conflict), None),
                ("untracked dir/u.txt", None, Some(Untracked), None),
            ]
        );
    }

    #[test]
    fn numstat_z_parses_counts_binaries_and_renames() {
        let out = b"3\t1\tsrc/a.rs\0-\t-\tlogo.png\0\
2\t0\t\0old name.rs\0new name.rs\0";
        let map = parse_numstat_z(out);
        assert_eq!(map["src/a.rs"], Some((3, 1)));
        assert_eq!(map["logo.png"], None);
        assert_eq!(map["new name.rs"], Some((2, 0)));
        assert!(!map.contains_key("old name.rs"));
    }

    #[test]
    fn query_changes_in_a_real_repo() {
        let git_ok = Command::new("git")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !git_ok {
            eprintln!("skipping live git test: git not in PATH");
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root =
            std::env::temp_dir().join(format!("xlr8-changes-{}-{nanos}", std::process::id()));
        let repo = root.join("repo");
        let outside = root.join("outside");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        let write = |name: &str, text: &str| std::fs::write(repo.join(name), text).unwrap();

        assert_eq!(
            query_changes_within(&outside, LIVE_TIMEOUT),
            ChangesOutcome::NotRepo
        );

        // A repo without commits: everything is untracked.
        assert!(git(&["init", "-b", "main"]));
        assert!(git(&["config", "core.autocrlf", "false"]));
        write("m.txt", "1\n2\n3\n");
        write("d.txt", "d\n");
        write("r.txt", "r\n");
        write("s.txt", "s\n");
        write("c.txt", "base\n");
        let ChangesOutcome::Changes(initial) = query_changes_within(&repo, LIVE_TIMEOUT) else {
            panic!("changes expected");
        };
        assert!(
            initial
                .files
                .iter()
                .all(|f| f.unstaged == Some(ChangeKind::Untracked))
        );

        assert!(git(&["add", "."]));
        assert!(git(&["commit", "-m", "base"]));
        // A conflict: the same line changed on two branches.
        assert!(git(&["checkout", "-b", "other"]));
        write("c.txt", "theirs\n");
        assert!(git(&["commit", "-am", "theirs"]));
        assert!(git(&["checkout", "main"]));
        write("c.txt", "ours\n");
        assert!(git(&["commit", "-am", "ours"]));
        assert!(!git(&["merge", "other"]));

        write("m.txt", "1\nX\n3\n4\n");
        write("a.txt", "a\nb\n");
        assert!(git(&["add", "a.txt"]));
        assert!(git(&["rm", "-q", "d.txt"]));
        assert!(git(&["mv", "r.txt", "sub/r2.txt"]));
        write("s.txt", "s\nstaged\n");
        assert!(git(&["add", "s.txt"]));
        write("s.txt", "s\nstaged\nunstaged\n");
        write("u.txt", "x\ny\nz");

        // Asked from a subfolder, paths stay relative to the repo root.
        let ChangesOutcome::Changes(changes) =
            query_changes_within(&repo.join("sub"), LIVE_TIMEOUT)
        else {
            panic!("changes expected");
        };
        assert!(
            changes.repo_root.join("m.txt").is_file(),
            "{:?}",
            changes.repo_root
        );
        let find = |path: &str| {
            changes
                .files
                .iter()
                .find(|f| f.path == path)
                .unwrap_or_else(|| panic!("{path} missing: {:?}", changes.files))
        };
        use ChangeKind::*;
        let m = find("m.txt");
        assert_eq!(
            (m.staged, m.unstaged, m.unstaged_stat),
            (None, Some(Modified), Some((2, 1)))
        );
        let a = find("a.txt");
        assert_eq!((a.staged, a.staged_stat), (Some(Added), Some((2, 0))));
        let d = find("d.txt");
        assert_eq!((d.staged, d.staged_stat), (Some(Deleted), Some((0, 1))));
        let r = find("sub/r2.txt");
        assert_eq!(
            (r.staged, r.old_path.as_deref()),
            (Some(Renamed), Some("r.txt"))
        );
        let s = find("s.txt");
        assert_eq!(
            (s.staged, s.staged_stat, s.unstaged, s.unstaged_stat),
            (Some(Modified), Some((1, 0)), Some(Modified), Some((1, 0)))
        );
        let u = find("u.txt");
        assert_eq!(
            (u.unstaged, u.unstaged_stat),
            (Some(Untracked), Some((3, 0)))
        );
        assert_eq!(find("c.txt").unstaged, Some(Conflict));

        // The counts match `git diff --numstat` (staged and unstaged).
        for (args, staged) in [
            (&["diff", "--numstat"][..], false),
            (&["diff", "--numstat", "--cached"][..], true),
        ] {
            let out = run_git(&repo, args, LIVE_TIMEOUT).unwrap_or_default();
            for line in out.lines() {
                let mut parts = line.split('\t');
                let (Some(a), Some(d), Some(path)) = (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                if path.contains("=>") || path == "c.txt" {
                    continue;
                }
                let (Ok(a), Ok(d)) = (a.parse::<u32>(), d.parse::<u32>()) else {
                    continue;
                };
                let f = find(path);
                let stat = if staged {
                    f.staged_stat
                } else {
                    f.unstaged_stat
                };
                assert_eq!(stat, Some((a, d)), "{path} staged={staged}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC 17: RepoInfo.

    use crate::scm::testutil::TempRepo;

    #[test]
    fn repo_info_parsers() {
        let header = "# branch.oid 0123456789abcdef\n# branch.head main\n\
                      # branch.upstream origin/main\n# branch.ab +2 -3\n";
        let info = parse_branch_header(header).expect("info");
        assert_eq!(info.head, HeadState::Branch("main".to_owned()));
        assert_eq!(info.upstream.as_deref(), Some("origin/main"));
        assert_eq!((info.ahead, info.behind), (2, 3));
        let detached = parse_branch_header("# branch.oid abcdef123456\n# branch.head (detached)\n")
            .expect("detached");
        assert_eq!(detached.head, HeadState::Detached("abcdef1".to_owned()));
        let unborn =
            parse_branch_header("# branch.oid (initial)\n# branch.head dev\n").expect("unborn");
        assert_eq!(unborn.head, HeadState::Unborn("dev".to_owned()));

        let refs = [
            "refs/heads/main\x00origin/main\x00ahead 1, behind 2\x00100",
            "refs/heads/topic\x00\x00\x00200",
            "refs/remotes/origin/HEAD\x00\x00\x00300",
            "refs/remotes/origin/main\x00\x00\x00400",
        ]
        .join("\n");
        let branches = parse_branch_refs(&refs);
        assert_eq!(branches.len(), 3);
        assert_eq!(
            (
                branches[0].ahead,
                branches[0].behind,
                branches[0].upstream.as_deref()
            ),
            (1, 2, Some("origin/main"))
        );
        assert!(!branches[1].remote && branches[1].upstream.is_none());
        assert!(branches[2].remote && branches[2].name == "origin/main");
        assert_eq!(branches[2].last_commit_time, 400);

        let remotes = parse_remotes(
            "remote.origin.url https://me:tok@host/r.git\nremote.up.url git@h:o/r.git\n",
        );
        assert_eq!(remotes[0].fetch_url, "https://***@host/r.git");
        assert_eq!(remotes[1].name, "up");

        let stashes =
            parse_stashes("stash@{0}\x0050\x00WIP on main: x\nstash@{1}\x0040\x00On dev: y\n");
        assert_eq!(stashes.len(), 2);
        assert_eq!((stashes[1].index, stashes[1].time), (1, 40));
        assert_eq!(stashes[0].message, "WIP on main: x");

        assert_eq!(
            merge_source("Merge branch 'feature/x' into main\n"),
            Some("feature/x".to_owned())
        );
    }

    #[test]
    fn repo_info_of_unborn_branch_and_detached_head() {
        let Some(repo) = TempRepo::new("info-heads") else {
            return;
        };
        let info = query_repo_info(repo.path()).expect("info");
        assert_eq!(info.head, HeadState::Unborn("main".to_owned()));
        assert!(info.branches.is_empty() && info.operation.is_none());

        repo.write("a.txt", "a\n");
        repo.commit_all("one");
        repo.git(&["tag", "v1"]);
        repo.write("a.txt", "b\n");
        repo.commit_all("two");
        let info = query_repo_info(repo.path()).expect("info");
        assert_eq!(info.head, HeadState::Branch("main".to_owned()));
        assert_eq!(info.tags, ["v1"]);
        assert!(info.upstream.is_none());

        repo.git(&["checkout", "-q", "v1"]);
        let info = query_repo_info(repo.path()).expect("info");
        assert!(matches!(info.head, HeadState::Detached(ref h) if h.len() == 7));
        assert_eq!(info.head.branch(), None);
    }

    #[test]
    fn repo_info_upstream_remotes_and_stashes() {
        let Some(repo) = TempRepo::new("info-upstream") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.commit_all("base");
        repo.git(&[
            "remote",
            "add",
            "origin",
            "https://user:secret@example.com/r.git",
        ]);
        // origin/main one commit behind: main is 1 ahead.
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["config", "branch.main.remote", "origin"]);
        repo.git(&["config", "branch.main.merge", "refs/heads/main"]);
        repo.write("a.txt", "changed\n");
        repo.commit_all("local");
        repo.write("a.txt", "dirty\n");
        repo.git(&["stash", "push", "-q", "-m", "keep this"]);

        let info = query_repo_info(repo.path()).expect("info");
        assert_eq!(info.upstream.as_deref(), Some("origin/main"));
        assert_eq!((info.ahead, info.behind), (1, 0));
        assert_eq!(info.remotes.len(), 1);
        assert_eq!(info.remotes[0].fetch_url, "https://***@example.com/r.git");
        assert_eq!(info.stashes.len(), 1);
        assert!(info.stashes[0].message.contains("keep this"));
        let main = info
            .branches
            .iter()
            .find(|b| b.name == "main")
            .expect("main");
        assert_eq!(
            (main.ahead, main.upstream.as_deref()),
            (1, Some("origin/main"))
        );
        assert!(
            info.branches
                .iter()
                .any(|b| b.remote && b.name == "origin/main")
        );
    }

    /// `main` and `other` change the same line.
    fn conflicting(name: &str) -> Option<TempRepo> {
        let repo = TempRepo::new(name)?;
        repo.write("c.txt", "base\n");
        repo.commit_all("base");
        repo.git(&["checkout", "-q", "-b", "other"]);
        repo.write("c.txt", "theirs\n");
        repo.commit_all("theirs");
        repo.git(&["checkout", "-q", "main"]);
        repo.write("c.txt", "ours\n");
        repo.commit_all("ours");
        Some(repo)
    }

    fn git_fails(repo: &TempRepo, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .env("GIT_EDITOR", "true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        assert!(!ok, "{args:?} should stop on the conflict");
    }

    #[test]
    fn repo_info_sees_a_merge_in_progress() {
        let Some(repo) = conflicting("info-merge") else {
            return;
        };
        git_fails(&repo, &["merge", "other"]);
        let info = query_repo_info(repo.path()).expect("info");
        assert_eq!(
            info.operation,
            Some(RepoOperation::Merging {
                branch: "other".to_owned()
            })
        );
    }

    #[test]
    fn repo_info_sees_a_rebase_in_progress() {
        let Some(repo) = conflicting("info-rebase") else {
            return;
        };
        git_fails(&repo, &["rebase", "other"]);
        let info = query_repo_info(repo.path()).expect("info");
        assert_eq!(
            info.operation,
            Some(RepoOperation::Rebasing { step: 1, total: 1 })
        );
    }
}
