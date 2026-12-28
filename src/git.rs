//! Background git status worker using the `git` CLI (`git status
//! --porcelain=v2 --branch` + `git diff --numstat HEAD`), with per-`cwd`
//! caching, deduplication, 150 ms debounce, and a 2 s per-command timeout.
//! The same thread also lists branches for completion (SPEC 09:
//! `git for-each-ref`) per repo root, and reads the repository of the panel
//! (SPEC 13 and 17: changes, branch, refs, remotes and stashes, 5 s timeout).
//! That read is one per repository, whatever the folders that ask for it, and
//! brings only what its [`RefreshScope`] says (SPEC 43). Every command goes
//! through the common runner of SPEC 17 (`scm::exec`) and is logged in Git
//! Output.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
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
/// The tests wait longer: many run git at once.
const CHANGES_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 5 });

/// Reads of one repository that run at once.
const PARALLEL: usize = 4;

/// Files, and bytes of their paths, that a read limits itself to: they go in
/// the command line, and with many it saves little.
const LIMIT_FILES: usize = 50;
const LIMIT_BYTES: usize = 8 * 1024;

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

/// What a refresh reads again (SPEC 43).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshScope {
    /// Stage and unstage: like `Files`, but the working tree is the same, and
    /// with it what it has against `HEAD`.
    Index,
    /// Discard, `.gitignore`.
    Files,
    /// Commit, amend, undo.
    FilesAndHistory,
    /// Push, fetch, tags, remotes, branch rename or delete.
    Refs,
    /// Everything else, the Refresh button, focus and the end of a command.
    All,
}

impl RefreshScope {
    /// What brings both up to date.
    fn with(self, other: Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a,
            (Self::Index, Self::Files) | (Self::Files, Self::Index) => Self::Files,
            (Self::Index | Self::Files, Self::FilesAndHistory)
            | (Self::FilesAndHistory, Self::Index | Self::Files) => Self::FilesAndHistory,
            _ => Self::All,
        }
    }

    fn lines(self) -> bool {
        self != Self::Refs
    }

    fn refs(self) -> bool {
        !matches!(self, Self::Index | Self::Files)
    }

    fn remotes(self) -> bool {
        matches!(self, Self::Refs | Self::All)
    }
}

/// What to read of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    scope: RefreshScope,
    /// The only files whose lines may differ, relative to the top level.
    /// `None`: any.
    files: Option<Vec<PathBuf>>,
    /// Whole files went to the other side of the index, or came back.
    whole: bool,
}

impl Reading {
    const ALL: Self = Self {
        scope: RefreshScope::All,
        files: None,
        whole: false,
    };

    /// What brings both up to date.
    fn with(mut self, other: &Self) -> Self {
        self.scope = self.scope.with(other.scope);
        self.files = match (self.files, &other.files) {
            (Some(mut files), Some(others)) => {
                for file in others {
                    if !files.contains(file) {
                        files.push(file.clone());
                    }
                }
                Some(files)
            }
            _ => None,
        };
        self.whole &= other.whole;
        self
    }
}

struct GitRequest {
    generation: u64,
    cwd: PathBuf,
    force_refresh: bool,
}

/// What to read after an action of the panel.
pub struct ActionRefresh {
    /// The folder of the panel, when it shows.
    pub panel: Option<PathBuf>,
    pub cwds: Vec<PathBuf>,
    /// The top level of the repository it changed: folders of others are left
    /// out. `None`: every one.
    pub repo: Option<PathBuf>,
    pub scope: RefreshScope,
    /// The files it touched, relative to the top level. `None`: any.
    pub files: Option<Vec<PathBuf>>,
    /// It staged or unstaged them whole, not a part of one.
    pub whole: bool,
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
    /// After an action of the panel: nothing to wait for.
    Action {
        generation: u64,
        refresh: ActionRefresh,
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
        Self::spawn_with_reader(DEBOUNCE, RepoReader::default(), move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    fn spawn_with_reader<R, E>(debounce: Duration, reader: R, emit: E) -> Self
    where
        R: Reader + Send + 'static,
        E: FnMut(UserEvent) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Msg>();
        let latest_gen = Arc::new(AtomicU64::new(0));

        let spawned = thread::Builder::new()
            .name("git-worker".into())
            .spawn(move || worker_loop(&rx, debounce, reader, emit));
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

    /// Reads again what an action of the panel changed, without the wait of
    /// the others. Returns its generation.
    pub fn refresh_after_action(&self, refresh: ActionRefresh) -> u64 {
        let generation = self.latest_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(Msg::Action {
            generation,
            refresh,
        });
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
    reading: Reading,
    /// Only if it belongs to this repository.
    only: Option<PathBuf>,
}

struct PendingChanges {
    root: PathBuf,
    generation: u64,
    reading: Reading,
}

/// Requests waiting to run: statuses deduplicated per `cwd` (in arrival
/// order), branch listings per root.
#[derive(Default)]
struct Queue {
    pending: HashMap<PathBuf, PendingEntry>,
    order: VecDeque<PathBuf>,
    refs: Vec<PathBuf>,
    changes: Vec<PendingChanges>,
    /// An action of the panel is among them.
    at_once: bool,
}

impl Queue {
    fn push(&mut self, msg: Msg) {
        match msg {
            Msg::Status(req) => self.push_status(
                req.cwd,
                PendingEntry {
                    generation: req.generation,
                    force_refresh: req.force_refresh,
                    reading: Reading::ALL,
                    only: None,
                },
            ),
            Msg::Refs(root) => {
                if !self.refs.contains(&root) {
                    self.refs.push(root);
                }
            }
            Msg::Changes { generation, root } => {
                self.push_changes(root, generation, Reading::ALL);
            }
            Msg::Action {
                generation,
                refresh,
            } => {
                self.at_once = true;
                let reading = Reading {
                    scope: refresh.scope,
                    files: refresh.files,
                    whole: refresh.whole,
                };
                if let Some(root) = refresh.panel {
                    self.push_changes(root, generation, reading.clone());
                }
                for cwd in refresh.cwds {
                    self.push_status(
                        cwd,
                        PendingEntry {
                            generation,
                            force_refresh: true,
                            reading: reading.clone(),
                            only: refresh.repo.clone(),
                        },
                    );
                }
            }
        }
    }

    fn push_status(&mut self, cwd: PathBuf, new: PendingEntry) {
        match self.pending.get_mut(&cwd) {
            Some(entry) => {
                entry.generation = entry.generation.max(new.generation);
                // One that the cache answers asks for nothing to be read.
                if entry.force_refresh && new.force_refresh {
                    entry.reading = entry.reading.clone().with(&new.reading);
                } else if new.force_refresh {
                    entry.reading = new.reading;
                }
                entry.force_refresh |= new.force_refresh;
                if entry.only != new.only {
                    entry.only = None;
                }
            }
            None => {
                self.order.push_back(cwd.clone());
                self.pending.insert(cwd, new);
            }
        }
    }

    fn push_changes(&mut self, root: PathBuf, generation: u64, reading: Reading) {
        match self.changes.iter_mut().find(|c| c.root == root) {
            Some(entry) => {
                entry.generation = entry.generation.max(generation);
                entry.reading = entry.reading.clone().with(&reading);
            }
            None => self.changes.push(PendingChanges {
                root,
                generation,
                reading,
            }),
        }
    }

    /// Takes the forced statuses of the folders of the repository at `top`.
    fn take_of(
        &mut self,
        top: &Path,
        mut top_of: impl FnMut(&Path) -> Option<PathBuf>,
    ) -> Vec<(PathBuf, PendingEntry)> {
        let mut taken = Vec::new();
        for cwd in std::mem::take(&mut self.order) {
            let forced = self.pending.get(&cwd).is_some_and(|e| e.force_refresh);
            if forced && top_of(&cwd).as_deref() == Some(top) {
                taken.extend(self.pending.remove(&cwd).map(|entry| (cwd, entry)));
            } else {
                self.order.push_back(cwd);
            }
        }
        taken
    }

    fn is_empty(&self) -> bool {
        self.order.is_empty() && self.refs.is_empty() && self.changes.is_empty()
    }
}

/// What the worker asks git (tests answer by themselves).
trait Reader {
    /// The top level of the repository `cwd` is in, if it is known to be in
    /// one.
    fn top_of(&mut self, cwd: &Path) -> Option<PathBuf>;
    /// The status of `cwd`, and the names of its branches when `scope` reads
    /// them.
    fn status(&mut self, cwd: &Path, scope: RefreshScope) -> (StatusOutcome, Option<Vec<String>>);
    fn refs(&mut self, root: &Path) -> Option<Vec<String>>;
    fn repo(&mut self, root: &Path, reading: &Reading) -> RepoRead;
}

/// Result of [`Reader::repo`].
enum RepoRead {
    NotRepo,
    Failed,
    Repo(Box<RepoState>),
}

/// Everything one read of a repository says.
struct RepoState {
    info: RepoInfo,
    changes: RepoChanges,
    /// Of any folder of it.
    status: StatusOutcome,
    /// The branches for completion, if read.
    refs: Option<Vec<String>>,
}

fn worker_loop<R, E>(rx: &mpsc::Receiver<Msg>, debounce: Duration, mut reader: R, mut emit: E)
where
    R: Reader,
    E: FnMut(UserEvent),
{
    let mut cache = StatusCache::default();
    let mut queue = Queue::default();

    while let Ok(mut msg) = rx.recv() {
        if let Msg::Status(first) = &mut msg
            // Fast path: non-forced request that already hits the cache
            // emits immediately without waiting for the debounce window.
            && !first.force_refresh
            && let Some(cached) = cache.entries.get(&first.cwd)
        {
            emit(UserEvent::GitStatusUpdated {
                generation: first.generation,
                cwd: first.cwd.clone(),
                status: cached.clone(),
                refs: None,
            });
            if !cache.stale.contains(&first.cwd) {
                continue;
            }
            // The last query failed: check again after the cached one.
            first.force_refresh = true;
        }
        // Debounce: coalesce rapid triggers across tabs and deduplicate by
        // folder. Branch listings and what follows an action of the panel run
        // right away.
        let debounced = !matches!(msg, Msg::Refs(_));
        queue.push(msg);
        let deadline = Instant::now() + debounce;
        while debounced && !queue.at_once {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match rx.recv_timeout(remaining) {
                Ok(msg) => queue.push(msg),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }

        // The panel first: it is in sight, and its read also answers the tabs
        // of its repository. Repeat while messages keep arriving.
        loop {
            while let Ok(msg) = rx.try_recv() {
                queue.push(msg);
            }
            if queue.is_empty() {
                break;
            }
            run_changes(&mut queue, &mut cache, &mut reader, &mut emit);
            run_statuses(rx, &mut queue, &mut cache, &mut reader, &mut emit);
            for root in std::mem::take(&mut queue.refs) {
                let refs = reader.refs(&root).unwrap_or_default();
                emit(UserEvent::GitRefsUpdated { root, refs });
            }
        }
        queue.at_once = false;
    }
}

/// Reads the repositories asked for with their changes, and answers the
/// folders of each one that wait for their status.
fn run_changes<R, E>(queue: &mut Queue, cache: &mut StatusCache, reader: &mut R, emit: &mut E)
where
    R: Reader,
    E: FnMut(UserEvent),
{
    for request in std::mem::take(&mut queue.changes) {
        let PendingChanges {
            root,
            generation,
            reading,
        } = request;
        // They may need more than the panel does.
        let waiting = match reader.top_of(&root) {
            Some(top) => queue.take_of(&top, |cwd| reader.top_of(cwd)),
            None => Vec::new(),
        };
        let reading = waiting
            .iter()
            .fold(reading, |all, (_, entry)| all.with(&entry.reading));
        match reader.repo(&root, &reading) {
            RepoRead::Failed => {
                log::debug!(
                    "git changes of {} failed; keeping the last state",
                    root.display()
                );
                for (cwd, _) in waiting {
                    cache.update(&cwd, StatusOutcome::Failed);
                }
            }
            RepoRead::NotRepo => {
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
                for (cwd, entry) in waiting {
                    report(cache, emit, cwd, &entry, StatusOutcome::NotRepo, None);
                }
            }
            RepoRead::Repo(state) => {
                let RepoState {
                    info,
                    changes,
                    status,
                    refs,
                } = *state;
                emit(UserEvent::RepoInfoUpdated {
                    generation,
                    root: root.clone(),
                    info: Some(info),
                });
                emit(UserEvent::ChangesUpdated {
                    generation,
                    root,
                    changes: Some(changes),
                });
                for (cwd, entry) in waiting {
                    report(cache, emit, cwd, &entry, status.clone(), refs.clone());
                }
            }
        }
    }
}

/// Tells what a query of `cwd` found, if it says something new.
fn report<E: FnMut(UserEvent)>(
    cache: &mut StatusCache,
    emit: &mut E,
    cwd: PathBuf,
    entry: &PendingEntry,
    outcome: StatusOutcome,
    refs: Option<Vec<String>>,
) {
    if let Some(status) = cache.update(&cwd, outcome) {
        emit(UserEvent::GitStatusUpdated {
            generation: entry.generation,
            cwd,
            status,
            refs,
        });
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

/// Runs every queued status request (from the cache unless forced), one
/// query per repository.
fn run_statuses<R, E>(
    rx: &mpsc::Receiver<Msg>,
    queue: &mut Queue,
    cache: &mut StatusCache,
    reader: &mut R,
    emit: &mut E,
) where
    R: Reader,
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
        if let Some(status) = cached {
            emit(UserEvent::GitStatusUpdated {
                generation: entry.generation,
                cwd,
                status,
                refs: None,
            });
            continue;
        }
        let top = reader.top_of(&cwd);
        if entry.only.is_some() && entry.only != top {
            continue;
        }
        let others = match &top {
            Some(top) => queue.take_of(top, |cwd| reader.top_of(cwd)),
            None => Vec::new(),
        };
        let scope = others
            .iter()
            .fold(entry.reading.scope, |s, (_, e)| s.with(e.reading.scope));
        let (outcome, refs) = reader.status(&cwd, scope);
        for (cwd, entry) in others {
            report(cache, emit, cwd, &entry, outcome.clone(), refs.clone());
        }
        report(cache, emit, cwd, &entry, outcome, refs);
    }
}

/// Where a repository is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RepoRoot {
    top: PathBuf,
    git_dir: PathBuf,
}

/// The closest `.git` to a folder and, when it is a file (a worktree or a
/// submodule), what it says.
type NearestGit = (PathBuf, Option<Vec<u8>>);

fn nearest_git(folder: &Path) -> Option<NearestGit> {
    folder.ancestors().find_map(|dir| {
        let git = dir.join(".git");
        let meta = std::fs::metadata(&git).ok()?;
        let text = meta.is_file().then(|| std::fs::read(&git).ok()).flatten();
        Some((git, text))
    })
}

/// Outputs of the last read, for what the next one leaves out.
struct Known {
    info: RepoInfo,
    files: Vec<FileChange>,
    /// Lines of the working tree and the index against `HEAD`.
    total: Option<(u32, u32)>,
}

impl Known {
    /// The files of `reading` when only their lines have to be counted again:
    /// the others keep theirs. Not with one that git starts or stops
    /// tracking, moves or has in conflict: renames pair files up.
    fn limit<'a>(&self, reading: &'a Reading) -> Option<Vec<&'a str>> {
        if !matches!(reading.scope, RefreshScope::Index | RefreshScope::Files) {
            return None;
        }
        let files: Vec<&str> = reading
            .files
            .as_ref()?
            .iter()
            .map(|file| file.to_str())
            .collect::<Option<_>>()?;
        let bytes: usize = files.iter().map(|file| file.len()).sum();
        let plain = self
            .files
            .iter()
            .filter(|f| files.contains(&f.path.as_str()))
            .all(only_edited);
        (!files.is_empty() && files.len() <= LIMIT_FILES && bytes <= LIMIT_BYTES && plain)
            .then_some(files)
    }
}

/// Edited, on either side, and nothing else.
fn only_edited(file: &FileChange) -> bool {
    let edited = |side| matches!(side, None | Some(ChangeKind::Modified));
    file.old_path.is_none() && edited(file.staged) && edited(file.unstaged)
}

/// The lines of `now`, staged and unstaged, when all that happened since
/// `before` is that whole files changed side: they are the ones they had.
fn changed_side(before: &[FileChange], now: &[FileChange]) -> Option<(Numstat, Numstat)> {
    if before.len() != now.len() {
        return None;
    }
    let (mut staged, mut unstaged) = (Numstat::new(), Numstat::new());
    for (old, new) in before.iter().zip(now) {
        let (left, right) = if row_of(old) == row_of(new) {
            (old.staged_stat, old.unstaged_stat)
        } else if old.path == new.path
            && on_one_side(old)
            && on_one_side(new)
            && old.staged == new.unstaged
        {
            (old.unstaged_stat, old.staged_stat)
        } else {
            return None;
        };
        staged.insert(new.path.clone(), left);
        unstaged.insert(new.path.clone(), right);
    }
    Some((staged, unstaged))
}

/// Edited, and all of it staged or none.
fn on_one_side(file: &FileChange) -> bool {
    only_edited(file) && file.staged.is_some() != file.unstaged.is_some()
}

/// The lines against `HEAD` of those of `files` in `among`, when nothing of
/// them is staged: then the unstaged ones are all.
fn unstaged_total(files: &[FileChange], among: &[&str]) -> Option<(u32, u32)> {
    let mut among = files.iter().filter(|f| among.contains(&f.path.as_str()));
    among.try_fold((0u32, 0u32), |(added, deleted), file| {
        let (a, d) = file.unstaged_stat.unwrap_or_default();
        file.staged
            .is_none()
            .then(|| (added.saturating_add(a), deleted.saturating_add(d)))
    })
}

/// Reads repositories with git, and remembers where each folder's is and
/// what was read of it.
#[derive(Default)]
struct RepoReader {
    /// Per folder, while its closest `.git` is the same.
    roots: HashMap<PathBuf, (Option<NearestGit>, Option<RepoRoot>)>,
    known: HashMap<PathBuf, Known>,
}

/// The commands of [`RepoReader`].
mod reads {
    pub const STATUS: &[&str] = &[
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=all",
    ];
    pub const STAGED: &[&str] = &["diff", "--numstat", "-z", "--cached"];
    pub const UNSTAGED: &[&str] = &["diff", "--numstat", "-z"];
    pub const TOTAL: &[&str] = &["diff", "--numstat", "HEAD"];
    pub const REFS: &[&str] = &[
        "for-each-ref",
        "--sort=-creatordate",
        "--format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)%00%(objectname)",
        "refs/heads",
        "refs/remotes",
        "refs/tags",
    ];
    pub const REMOTES: &[&str] = &["config", "--get-regexp", r"^remote\..*\.url$"];
    pub const STASHES: &[&str] = &["stash", "list", "--format=%gd%x00%ct%x00%gs"];
}

/// What several commands answered, by command.
struct Answers(Vec<(&'static [&'static str], GitRun)>);

impl Answers {
    /// Runs `reads` in `top`, at most [`PARALLEL`] at once. With `only`, the
    /// lines are those of these files.
    fn of(
        top: &Path,
        reads: &[&'static [&'static str]],
        only: Option<&[&str]>,
        timeout: Duration,
    ) -> Self {
        let next = AtomicUsize::new(0);
        let slots: Vec<OnceLock<GitRun>> = reads.iter().map(|_| OnceLock::new()).collect();
        let work = || {
            while let Some((args, slot)) = {
                let i = next.fetch_add(1, Ordering::Relaxed);
                reads.get(i).zip(slots.get(i))
            } {
                let run = match only {
                    Some(files) if [reads::STAGED, reads::UNSTAGED].contains(args) => {
                        let limited = [&["--literal-pathspecs"], *args, &["--"], files].concat();
                        run_git_outcome(top, &limited, timeout)
                    }
                    _ => run_git_outcome(top, args, timeout),
                };
                let _ = slot.set(run);
            }
        };
        thread::scope(|scope| {
            for _ in 1..reads.len().min(PARALLEL) {
                let spawned = thread::Builder::new()
                    .name("git-read".into())
                    .spawn_scoped(scope, work);
                if let Err(err) = spawned {
                    // This thread does them all.
                    log::warn!("git-read thread failed to start: {err}");
                    break;
                }
            }
            work();
        });
        let answers = slots
            .into_iter()
            .map(|slot| slot.into_inner().unwrap_or(GitRun::Failed));
        Self(reads.iter().copied().zip(answers).collect())
    }

    /// Those of `other` take the place of the same ones.
    fn add(&mut self, other: Self) {
        self.0
            .retain(|(args, _)| other.0.iter().all(|(new, _)| new != args));
        self.0.extend(other.0);
    }

    /// `None`: it failed, or was not run.
    fn get(&self, read: &[&str]) -> Option<&[u8]> {
        self.0.iter().find_map(|(args, run)| match run {
            GitRun::Ok(out) if *args == read => Some(out.as_slice()),
            _ => None,
        })
    }

    fn text(&self, read: &[&str]) -> Option<String> {
        Some(String::from_utf8_lossy(self.get(read)?).into_owned())
    }
}

impl RepoReader {
    /// The repository `folder` is in, asking git only the first time and when
    /// its closest `.git` changes. `Err`: git could not answer.
    fn root_of(&mut self, folder: &Path) -> Result<Option<RepoRoot>, ()> {
        let nearest = nearest_git(folder);
        if let Some((seen, root)) = self.roots.get(folder)
            && *seen == nearest
        {
            return Ok(root.clone());
        }
        let args = ["rev-parse", "--show-toplevel", "--absolute-git-dir"];
        let root = match run_git_outcome(folder, &args, CHANGES_TIMEOUT) {
            GitRun::Ok(out) => {
                let out = String::from_utf8_lossy(&out).into_owned();
                let mut lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
                // A bare repository or `.git` itself has no top level.
                lines.next().zip(lines.next()).map(|(top, dir)| RepoRoot {
                    top: PathBuf::from(top),
                    git_dir: PathBuf::from(dir),
                })
            }
            GitRun::Exited => None,
            // A folder that is gone cannot hold a repository.
            GitRun::Failed if !folder.is_dir() => None,
            GitRun::Failed => return Err(()),
        };
        // A `.git` that git does not take yet (one being created) is asked
        // about again.
        if root.is_some() || nearest.is_none() {
            self.roots
                .insert(folder.to_path_buf(), (nearest, root.clone()));
        } else {
            self.roots.remove(folder);
        }
        Ok(root)
    }

    fn read(&mut self, at: &RepoRoot, reading: &Reading) -> Option<RepoState> {
        let known = self.known.get(&at.top);
        // Nothing to complete a partial read with.
        let scope = known.map_or(RefreshScope::All, |_| reading.scope);
        let run = |reads: &[&'static [&'static str]], only: Option<&[&str]>| {
            Answers::of(&at.top, reads, only, CHANGES_TIMEOUT)
        };
        let of_reading = |f: &FileChange| {
            let files = reading.files.as_ref();
            files.is_none_or(|files| files.iter().any(|file| *file == Path::new(&f.path)))
        };
        // Only the status has to say it, and most times it does.
        let sides = reading.whole
            && scope == RefreshScope::Index
            && known.is_some_and(|k| {
                let mut files = k.files.iter().filter(|f| of_reading(f)).peekable();
                files.peek().is_some() && files.all(on_one_side)
            });
        let mut limit = known.and_then(|k| k.limit(reading)).filter(|_| !sides);
        // What the lines against `HEAD` of the files read had, to put the
        // new ones in their place.
        let total_before = known
            .zip(limit.as_deref())
            .filter(|(k, _)| k.total.is_some())
            .and_then(|(k, files)| unstaged_total(&k.files, files));
        let total_moves = match scope {
            // Only by what git starts or stops tracking.
            RefreshScope::Index => known.is_some_and(|k| {
                k.files.iter().filter(|f| of_reading(f)).any(|f| {
                    f.unstaged == Some(ChangeKind::Untracked) || f.staged == Some(ChangeKind::Added)
                })
            }),
            _ => total_before.is_none(),
        };

        let mut wanted = vec![reads::STATUS];
        if scope.lines() && !sides {
            wanted.extend([reads::STAGED, reads::UNSTAGED]);
            // Without commits there is no `HEAD` to compare with.
            if total_moves && known.is_some_and(|k| !matches!(k.info.head, HeadState::Unborn(_))) {
                wanted.push(reads::TOTAL);
            }
        }
        if scope.refs() {
            wanted.push(reads::REFS);
        }
        if scope.remotes() {
            wanted.push(reads::REMOTES);
        }
        if scope == RefreshScope::All {
            wanted.push(reads::STASHES);
        }
        let mut answers = run(&wanted, limit.as_deref());
        let status = answers.get(reads::STATUS)?;
        let mut info = parse_branch_header(&status_headers(status))?;
        let mut files = parse_status_z(status);

        // What this read left out, and turns out to have changed.
        let same_files =
            known.is_some_and(|k| k.files.iter().map(row_of).eq(files.iter().map(row_of)));
        let same_head = known.is_some_and(|k| {
            let of = |i: &RepoInfo| (i.head.clone(), i.commit.clone(), i.upstream.clone());
            of(&k.info) == of(&info) && (k.info.ahead, k.info.behind) == (info.ahead, info.behind)
        });
        let unborn = matches!(info.head, HeadState::Unborn(_));
        // The lines of the other files are the known ones only while nothing
        // else moved.
        let was_limited = limit.is_some();
        limit = limit.filter(|only| {
            let others = |f: &&FileChange| !only.contains(&f.path.as_str());
            same_head
                && files.iter().filter(|f| !others(f)).all(only_edited)
                && known.is_some_and(|k| {
                    let before = k.files.iter().filter(others).map(row_of);
                    before.eq(files.iter().filter(others).map(row_of))
                })
        });
        let kept = known
            .filter(|_| sides && same_head)
            .and_then(|k| changed_side(&k.files, &files));
        let moved_outside = was_limited && limit.is_none() || sides && kept.is_none();
        let lines = scope.lines() || !same_files;
        let mut missing = Vec::new();
        if lines && (!scope.lines() || moved_outside) {
            missing.extend([reads::STAGED, reads::UNSTAGED]);
        }
        // A file that git starts or stops tracking adds its lines.
        let same_total = scope == RefreshScope::Index
            && same_head
            && !moved_outside
            && known
                .is_some_and(|k| k.total.is_some() && untracked(&k.files).eq(untracked(&files)));
        // Their lines are not in `files` yet: this asks whether they will do.
        let adds_up = scope == RefreshScope::Files
            && total_before.is_some()
            && limit
                .as_deref()
                .is_some_and(|only| unstaged_total(&files, only).is_some());
        if lines && !unborn && !same_total && !adds_up && !wanted.contains(&reads::TOTAL) {
            missing.push(reads::TOTAL);
        }
        if !scope.refs() && !same_head {
            missing.push(reads::REFS);
        }
        if !missing.is_empty() {
            answers.add(run(&missing, None));
        }

        let total = if lines {
            let (mut staged, mut unstaged) = match kept {
                Some(lines) => lines,
                None => (
                    parse_numstat_z(answers.get(reads::STAGED)?),
                    parse_numstat_z(answers.get(reads::UNSTAGED)?),
                ),
            };
            if let Some((only, known)) = limit.as_deref().zip(known) {
                for file in &known.files {
                    if !only.contains(&file.path.as_str()) {
                        staged.insert(file.path.clone(), file.staged_stat);
                        unstaged.insert(file.path.clone(), file.unstaged_stat);
                    }
                }
            }
            set_lines(&at.top, &mut files, &staged, &unstaged);
            if unborn {
                Some(staged.values().flatten().fold((0, 0), |(a, d), stat| {
                    (stat.0.saturating_add(a), stat.1.saturating_add(d))
                }))
            } else {
                let read = answers.text(reads::TOTAL).map(|out| parse_numstat(&out));
                let added_up = limit.as_deref().filter(|_| adds_up).and_then(|only| {
                    let (total, before) = known.and_then(|k| k.total).zip(total_before)?;
                    let now = unstaged_total(&files, only)?;
                    let of = |total: u32, before: u32, now: u32| {
                        total.saturating_sub(before).saturating_add(now)
                    };
                    Some((of(total.0, before.0, now.0), of(total.1, before.1, now.1)))
                });
                read.or(added_up).or(known.and_then(|k| k.total))
            }
        } else {
            files = known.map(|k| k.files.clone()).unwrap_or_default();
            known.and_then(|k| k.total)
        };

        info.operation = repo_operation(&at.git_dir);
        let mut names = None;
        match answers.text(reads::REFS) {
            Some(out) => {
                info.branches = parse_branch_refs(&out);
                info.tags = parse_tags(&out);
                names = Some(branch_names(&out));
            }
            None => {
                if let Some(known) = known {
                    info.branches.clone_from(&known.info.branches);
                    info.tags.clone_from(&known.info.tags);
                }
            }
        }
        // Without remotes `git config` fails: that is an answer.
        info.remotes = if wanted.contains(&reads::REMOTES) {
            parse_remotes(&answers.text(reads::REMOTES).unwrap_or_default())
        } else {
            known.map(|k| k.info.remotes.clone()).unwrap_or_default()
        };
        info.stashes = match answers.text(reads::STASHES) {
            Some(out) => parse_stashes(&out),
            None => known.map(|k| k.info.stashes.clone()).unwrap_or_default(),
        };

        let status = status_of(&info, !files.is_empty(), total);
        self.known.insert(
            at.top.clone(),
            Known {
                info: info.clone(),
                files: files.clone(),
                total,
            },
        );
        Some(RepoState {
            info,
            changes: RepoChanges {
                repo_root: at.top.clone(),
                files,
            },
            status,
            refs: names,
        })
    }
}

impl Reader for RepoReader {
    fn top_of(&mut self, cwd: &Path) -> Option<PathBuf> {
        self.root_of(cwd).ok().flatten().map(|root| root.top)
    }

    fn status(&mut self, cwd: &Path, scope: RefreshScope) -> (StatusOutcome, Option<Vec<String>>) {
        match self.root_of(cwd) {
            Ok(Some(_)) => {}
            Ok(None) => return (StatusOutcome::NotRepo, None),
            Err(()) => return (StatusOutcome::Failed, None),
        }
        let outcome = query_status(cwd);
        let in_repo = matches!(outcome, StatusOutcome::Status { .. });
        let refs = (in_repo && scope.refs())
            .then(|| query_git_refs(cwd))
            .flatten();
        (outcome, refs)
    }

    fn refs(&mut self, root: &Path) -> Option<Vec<String>> {
        query_git_refs(root)
    }

    fn repo(&mut self, root: &Path, reading: &Reading) -> RepoRead {
        match self.root_of(root) {
            Ok(Some(at)) => self
                .read(&at, reading)
                .map_or(RepoRead::Failed, |state| RepoRead::Repo(Box::new(state))),
            Ok(None) => RepoRead::NotRepo,
            Err(()) => RepoRead::Failed,
        }
    }
}

/// The tab's status from what the panel's read says.
fn status_of(info: &RepoInfo, dirty: bool, total: Option<(u32, u32)>) -> StatusOutcome {
    let (branch, detached) = match &info.head {
        HeadState::Branch(name) | HeadState::Unborn(name) => (name.clone(), false),
        HeadState::Detached(short) => (format!("@{short}"), true),
    };
    let (added, deleted) = total.unwrap_or_default();
    StatusOutcome::Status {
        status: GitStatus {
            branch,
            detached,
            ahead: info.ahead,
            behind: info.behind,
            dirty,
            added,
            deleted,
        },
        diff: total,
    }
}

/// What tells a row of the list apart, besides its line counts.
fn row_of(file: &FileChange) -> (&str, Option<&str>, Option<ChangeKind>, Option<ChangeKind>) {
    (
        &file.path,
        file.old_path.as_deref(),
        file.staged,
        file.unstaged,
    )
}

fn untracked(files: &[FileChange]) -> impl Iterator<Item = &str> {
    let untracked = Some(ChangeKind::Untracked);
    let files = files.iter().filter(move |f| f.unstaged == untracked);
    files.map(|f| f.path.as_str())
}

/// The `# branch.*` headers of `git status --porcelain=v2 --branch -z`, one
/// per line.
fn status_headers(out: &[u8]) -> String {
    let headers = out
        .split(|&b| b == 0)
        .take_while(|entry| entry.starts_with(b"# "));
    let mut text = String::new();
    for header in headers {
        text.push_str(&String::from_utf8_lossy(header));
        text.push('\n');
    }
    text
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
    /// The hash of its last commit.
    pub commit: String,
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
    /// The hash of `HEAD`; empty without commits.
    pub commit: String,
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

impl RepoInfo {
    /// Whether the commit graph of both is the same: `HEAD`, the branches,
    /// the tags and the upstream did not move.
    pub fn same_history(&self, other: &Self) -> bool {
        let head = |i: &Self| (i.head.clone(), i.commit.clone(), i.upstream.clone());
        let branch = |b: &BranchInfo| (b.remote, b.name.clone(), b.commit.clone());
        head(self) == head(other)
            && self.tags == other.tags
            && self
                .branches
                .iter()
                .map(branch)
                .eq(other.branches.iter().map(branch))
    }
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
    let commit = if oid == "(initial)" {
        String::new()
    } else {
        oid.clone()
    };
    let head = if head == "(detached)" {
        HeadState::Detached(oid.chars().take(7).collect())
    } else if oid == "(initial)" {
        HeadState::Unborn(head)
    } else {
        HeadState::Branch(head)
    };
    Some(RepoInfo {
        head,
        commit,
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

/// `refname NUL upstream NUL track NUL time NUL hash` per line.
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
            commit: parts.next().unwrap_or("").trim().to_owned(),
            last_commit_time: time.trim().parse().unwrap_or(0),
        });
    }
    // Whatever the order of the lines: as git sorts them by name.
    branches.sort_by(|a, b| (a.remote, &a.name).cmp(&(b.remote, &b.name)));
    branches
}

/// The tags among the lines of [`parse_branch_refs`], in their order.
fn parse_tags(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|line| line.split('\0').next()?.strip_prefix("refs/tags/"))
        .map(str::to_owned)
        .collect()
}

/// The names [`query_git_refs`] would give, from the same lines.
fn branch_names(out: &str) -> Vec<String> {
    let mut refs: Vec<&str> = out
        .lines()
        .filter_map(|line| line.split('\0').next())
        .filter(|name| !name.starts_with("refs/tags/"))
        .collect();
    refs.sort_unstable();
    let short = |name: &str| {
        let name = name
            .strip_prefix("refs/heads/")
            .or_else(|| name.strip_prefix("refs/remotes/"))?;
        Some(name.strip_suffix("/HEAD").unwrap_or(name).to_owned())
    };
    refs.into_iter().filter_map(short).collect()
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
    let answers = Answers::of(
        &toplevel,
        &[reads::STATUS, reads::STAGED, reads::UNSTAGED],
        None,
        timeout,
    );
    let (Some(status), Some(staged), Some(unstaged)) = (
        answers.get(reads::STATUS),
        answers.get(reads::STAGED),
        answers.get(reads::UNSTAGED),
    ) else {
        return ChangesOutcome::Failed;
    };
    let mut files = parse_status_z(status);
    let (staged, unstaged) = (parse_numstat_z(staged), parse_numstat_z(unstaged));
    set_lines(&toplevel, &mut files, &staged, &unstaged);
    ChangesOutcome::Changes(RepoChanges {
        repo_root: toplevel,
        files,
    })
}

/// Lines added and deleted per path; `None` for a binary file.
type Numstat = HashMap<String, Option<(u32, u32)>>;

/// Fills in the `+N −M` of each file.
fn set_lines(top: &Path, files: &mut [FileChange], staged: &Numstat, unstaged: &Numstat) {
    for f in files {
        if f.staged.is_some() {
            f.staged_stat = staged.get(&f.path).copied().unwrap_or(Some((0, 0)));
        }
        f.unstaged_stat = match f.unstaged {
            None => None,
            Some(ChangeKind::Untracked) => count_untracked(&top.join(&f.path)),
            Some(_) => unstaged.get(&f.path).copied().unwrap_or(Some((0, 0))),
        };
    }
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
pub(crate) fn parse_status_z(out: &[u8]) -> Vec<FileChange> {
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
fn parse_numstat_z(out: &[u8]) -> Numstat {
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

    /// Answers by itself, for folders of no known repository.
    struct Fake<Q, R> {
        query: Q,
        refs: R,
    }

    impl<Q, R> Reader for Fake<Q, R>
    where
        Q: FnMut(&Path) -> StatusOutcome,
        R: FnMut(&Path) -> Option<Vec<String>>,
    {
        fn top_of(&mut self, _: &Path) -> Option<PathBuf> {
            None
        }

        fn status(&mut self, cwd: &Path, _: RefreshScope) -> (StatusOutcome, Option<Vec<String>>) {
            ((self.query)(cwd), None)
        }

        fn refs(&mut self, root: &Path) -> Option<Vec<String>> {
            (self.refs)(root)
        }

        fn repo(&mut self, _: &Path, _: &Reading) -> RepoRead {
            RepoRead::Failed
        }
    }

    impl GitWorker {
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
            Self::spawn_with_reader(debounce, Fake { query, refs }, emit)
        }
    }

    /// The [`RepoInfo`] of the repository at `root`, read for the first time.
    fn query_repo_info(root: &Path) -> Option<RepoInfo> {
        match RepoReader::default().repo(root, &Reading::ALL) {
            RepoRead::Repo(state) => Some(state.info),
            RepoRead::NotRepo | RepoRead::Failed => None,
        }
    }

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

    fn read(reader: &mut RepoReader, root: &Path, scope: RefreshScope) -> RepoState {
        read_files(reader, root, scope, None)
    }

    fn read_files(
        reader: &mut RepoReader,
        root: &Path,
        scope: RefreshScope,
        files: Option<&[&str]>,
    ) -> RepoState {
        let files = files.map(|files| files.iter().map(PathBuf::from).collect());
        // What stages and unstages here does it with whole files.
        let whole = scope == RefreshScope::Index;
        let reading = Reading {
            scope,
            files,
            whole,
        };
        match reader.repo(root, &reading) {
            RepoRead::Repo(state) => *state,
            RepoRead::NotRepo => panic!("not a repository"),
            RepoRead::Failed => panic!("the read failed"),
        }
    }

    #[test]
    fn one_read_answers_the_panel_and_every_tab_of_its_repository() {
        let Some(repo) = TempRepo::new("one-read") else {
            return;
        };
        let Some(other) = TempRepo::new("one-read-other") else {
            return;
        };
        repo.write("a/one.txt", "1\n");
        repo.write("b/two.txt", "2\n");
        repo.commit_all("first");
        repo.write("a/one.txt", "1\n1\n");
        let (ev_tx, ev_rx) = mpsc::channel();
        // Nothing here may wait for the debounce.
        let worker = GitWorker::spawn_with_reader(
            Duration::from_secs(600),
            RepoReader::default(),
            move |ev| {
                let _ = ev_tx.send(ev);
            },
        );
        let folders = [
            repo.path().to_path_buf(),
            repo.path().join("a"),
            repo.path().join("b"),
        ];
        let refresh = |scope| {
            let mut cwds = folders.to_vec();
            cwds.push(other.path().to_path_buf());
            let since = crate::scm::output::last_seq();
            let generation = worker.refresh_after_action(ActionRefresh {
                panel: Some(repo.path().to_path_buf()),
                cwds,
                repo: RepoReader::default().top_of(repo.path()),
                scope,
                files: None,
                whole: false,
            });
            worker.request_refs(PathBuf::from("/end"));
            let (mut info, mut changes, mut statuses) = (None, None, Vec::new());
            loop {
                match ev_rx.recv_timeout(Duration::from_secs(30)).expect("event") {
                    UserEvent::RepoInfoUpdated { info: i, .. } => info = i,
                    UserEvent::ChangesUpdated {
                        generation: g,
                        changes: c,
                        ..
                    } => {
                        assert_eq!(g, generation);
                        changes = c;
                    }
                    UserEvent::GitStatusUpdated {
                        cwd, status, refs, ..
                    } => {
                        let files_only = matches!(scope, RefreshScope::Index | RefreshScope::Files);
                        assert_eq!(refs.is_some(), !files_only);
                        statuses.push((cwd, status.expect("status")));
                    }
                    UserEvent::GitRefsUpdated { .. } => break,
                    other => panic!("unexpected {other:?}"),
                }
            }
            let roots = ["rev-parse", "for-each-ref --format=%(refname:short)"];
            let mut commands = repo.commands_since(since);
            commands.retain(|c| !roots.iter().any(|r| c.contains(r)));
            assert_eq!(info.expect("info").head, HeadState::Branch("main".into()));
            let mut answered: Vec<&PathBuf> = statuses.iter().map(|(cwd, _)| cwd).collect();
            answered.sort();
            // The other repository did not change: nobody looked at it.
            assert_eq!(answered, folders.iter().collect::<Vec<_>>());
            (changes.expect("changes"), statuses, commands)
        };

        let (changes, statuses, commands) = refresh(RefreshScope::All);
        assert_eq!(changes.files.len(), 1);
        for (_, status) in &statuses {
            assert_eq!((status.added, status.deleted, status.dirty), (1, 0, true));
        }
        assert_eq!(commands.len(), 7, "{commands:#?}");

        repo.git(&["add", "-A"]);
        let (changes, _, commands) = refresh(RefreshScope::Files);
        assert_eq!(changes.files[0].staged, Some(ChangeKind::Modified));
        assert_eq!(commands.len(), 4, "{commands:#?}");
        let count = |what: &str| commands.iter().filter(|c| c.contains(what)).count();
        assert_eq!((count("git status"), count("git diff")), (1, 3));
        let (_, statuses, commands) = refresh(RefreshScope::Index);
        assert_eq!(commands.len(), 3, "{commands:#?}");
        assert_eq!(statuses[0].1.added, 1);

        repo.git(&["commit", "-q", "-m", "second"]);
        let (changes, statuses, commands) = refresh(RefreshScope::FilesAndHistory);
        assert!(changes.files.is_empty() && !statuses[0].1.dirty);
        assert_eq!(commands.len(), 5, "{commands:#?}");
        let (.., commands) = refresh(RefreshScope::Refs);
        assert_eq!(commands.len(), 3, "{commands:#?}");
    }

    #[test]
    fn a_partial_read_completes_what_changed_outside() {
        let Some(repo) = TempRepo::new("partial") else {
            return;
        };
        repo.write("a.txt", "1\n");
        repo.commit_all("first");
        repo.git(&["tag", "v1"]);
        let mut reader = RepoReader::default();
        let root = repo.path();
        let first = read(&mut reader, root, RefreshScope::Files);
        assert_eq!(first.info.tags, ["v1"], "the first one reads it all");
        assert_eq!(first.info.commit, repo.git(&["rev-parse", "HEAD"]).trim());

        // A commit and a branch made in a terminal, then a stage here.
        repo.git(&["branch", "topic"]);
        repo.write("a.txt", "2\n");
        repo.commit_all("outside");
        let state = read(&mut reader, root, RefreshScope::Files);
        assert_ne!(state.info.commit, first.info.commit);
        assert_eq!(state.info.branches.len(), 2);
        assert_eq!(state.info.tags, ["v1"]);

        // A file changed meanwhile: a push also brings its lines.
        repo.write("a.txt", "2\n3\n");
        let state = read(&mut reader, root, RefreshScope::Refs);
        assert_eq!(state.changes.files[0].unstaged_stat, Some((1, 0)));
        let StatusOutcome::Status { diff, .. } = state.status else {
            panic!("a status");
        };
        assert_eq!(diff, Some((1, 0)));
    }

    #[test]
    fn a_read_of_the_files_touched_says_what_a_whole_one_does() {
        use RefreshScope::{Files, Index};
        let Some(repo) = TempRepo::new("limited") else {
            return;
        };
        let text = |lines: usize| "line\n".repeat(lines);
        for (name, lines) in [("a", 5), ("b", 6), ("[a]", 7), ("old", 40), ("gone", 8)] {
            repo.write(&format!("{name}.txt"), &text(lines));
        }
        repo.commit_all("first");
        for name in ["a", "b", "[a]"] {
            repo.write(&format!("{name}.txt"), &text(9));
        }
        let mut reader = RepoReader::default();
        read(&mut reader, repo.path(), RefreshScope::All);
        let notice = |reader: &mut RepoReader| {
            read(reader, repo.path(), RefreshScope::All);
        };
        // Reads after an action on `files`, and which lines it counts.
        let same = |reader: &mut RepoReader, what: &str, scope, files: &[&str], counts: &str| {
            let since = crate::scm::output::last_seq();
            let state = read_files(reader, repo.path(), scope, Some(files));
            let commands = repo.commands_since(since);
            let whole = read(&mut RepoReader::default(), repo.path(), RefreshScope::All);
            assert_eq!(state.changes, whole.changes, "{what}");
            assert_eq!(state.status, whole.status, "{what}");
            let ran: Vec<_> = commands.iter().filter(|c| c.contains("diff")).collect();
            let counted = match ran.len() {
                0 => "none",
                2 if ran.iter().all(|c| c.contains(" -- ")) => "theirs",
                _ => "all",
            };
            assert_eq!(counted, counts, "{what}: {commands:#?}");
        };

        repo.git(&["add", "a.txt"]);
        same(&mut reader, "stage", Index, &["a.txt"], "none");
        // An edit is told by the disk, and that reads it all.
        repo.write("a.txt", &text(12));
        notice(&mut reader);
        repo.git(&["add", "a.txt"]);
        same(
            &mut reader,
            "stage over a stage",
            Index,
            &["a.txt"],
            "theirs",
        );
        repo.git(&["--literal-pathspecs", "add", "[a].txt"]);
        same(
            &mut reader,
            "a name with a pattern",
            Index,
            &["[a].txt"],
            "none",
        );
        repo.git(&["reset", "-q", "a.txt"]);
        same(&mut reader, "unstage", Index, &["a.txt"], "none");
        repo.write("a.txt", &text(12));
        notice(&mut reader);
        repo.write("a.txt", &text(11));
        same(
            &mut reader,
            "discard of a hunk",
            Files,
            &["a.txt"],
            "theirs",
        );
        repo.git(&["checkout", "a.txt"]);
        same(&mut reader, "discard", Files, &["a.txt"], "theirs");

        // What is staged of it is not in its unstaged lines.
        repo.git(&["--literal-pathspecs", "checkout", "[a].txt"]);
        same(
            &mut reader,
            "discard over a stage",
            Files,
            &["[a].txt"],
            "all",
        );
        repo.write("a.txt", &text(4));
        repo.git(&["add", "b.txt"]);
        same(
            &mut reader,
            "another changed outside",
            Index,
            &["b.txt"],
            "all",
        );

        repo.write("new.txt", &text(2));
        same(&mut reader, "a new file", Index, &["b.txt"], "all");
        repo.git(&["add", "new.txt"]);
        same(
            &mut reader,
            "stage of a new file",
            Index,
            &["new.txt"],
            "all",
        );
        repo.git(&["reset", "-q", "new.txt"]);
        same(
            &mut reader,
            "unstage of a new file",
            Index,
            &["new.txt"],
            "all",
        );

        std::fs::rename(repo.path().join("old.txt"), repo.path().join("moved.txt"))
            .expect("rename");
        std::fs::remove_file(repo.path().join("gone.txt")).expect("remove");
        same(
            &mut reader,
            "a file moved outside",
            Index,
            &["b.txt"],
            "all",
        );
        repo.git(&["add", "moved.txt"]);
        same(
            &mut reader,
            "half of a rename",
            Index,
            &["moved.txt"],
            "all",
        );
        repo.git(&["add", "old.txt"]);
        same(&mut reader, "the other half", Index, &["old.txt"], "all");
        repo.git(&["add", "gone.txt"]);
        same(
            &mut reader,
            "stage of a file that is gone",
            Index,
            &["gone.txt"],
            "all",
        );
        repo.git(&["commit", "-q", "-m", "outside"]);
        same(
            &mut reader,
            "a commit made outside",
            Index,
            &["a.txt"],
            "all",
        );
    }

    #[test]
    fn the_read_of_the_panel_says_what_the_status_of_a_folder_does() {
        let Some(repo) = TempRepo::new("same-status") else {
            return;
        };
        let mut reader = RepoReader::default();
        let mut same = |what: &str| {
            let state = read(&mut reader, repo.path(), RefreshScope::All);
            let limit = Duration::from_secs(30);
            assert_eq!(
                state.status,
                query_status_within(repo.path(), limit),
                "{what}"
            );
            let ChangesOutcome::Changes(changes) = query_changes(repo.path()) else {
                panic!("{what}");
            };
            assert_eq!(state.changes, changes, "{what}");
            assert_eq!(state.refs, query_git_refs(repo.path()), "{what}");
        };
        same("empty");
        repo.write("a.txt", "1\n2\n");
        repo.git(&["add", "-A"]);
        same("no commits yet");
        repo.git(&["commit", "-q", "-m", "first"]);
        same("the first commit");
        repo.write("a.txt", "1\n");
        repo.write("new.txt", "x\n");
        same("changes");
        repo.git(&["branch", "zeta"]);
        repo.git(&["branch", "alpha/one"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ]);
        repo.git(&["branch", "-q", "--set-upstream-to=main", "zeta"]);
        same("branches");
        repo.git(&["checkout", "-q", "--detach"]);
        same("detached");
    }

    #[test]
    fn where_a_repository_is_is_asked_once_per_folder() {
        let Some(repo) = TempRepo::new("roots") else {
            return;
        };
        let inner = repo.path().join("inner");
        std::fs::create_dir_all(&inner).expect("folder");
        let mut reader = RepoReader::default();
        let since = crate::scm::output::last_seq();
        let outer = reader.top_of(&inner).expect("top");
        assert_eq!(reader.top_of(&inner), Some(outer.clone()));
        assert_eq!(repo.commands_since(since).len(), 1);
        // Another repository closer to it.
        repo.git(&["init", "-q", "inner"]);
        let top = reader.top_of(&inner).expect("top");
        assert_ne!(top, outer);
        std::fs::remove_dir_all(inner.join(".git")).expect("remove");
        assert_eq!(reader.top_of(&inner), Some(outer));
        std::fs::remove_dir_all(&inner).expect("remove");
        assert!(matches!(
            reader.repo(&inner.join("gone"), &Reading::ALL),
            RepoRead::NotRepo
        ));
    }

    #[test]
    fn only_what_moves_changes_the_history() {
        let Some(repo) = TempRepo::new("history") else {
            return;
        };
        repo.write("a.txt", "1\n");
        repo.commit_all("first");
        let info = || query_repo_info(repo.path()).expect("info");
        let first = info();
        repo.write("a.txt", "2\n");
        repo.git(&["stash", "-q"]);
        repo.git(&["config", "remote.up.url", "https://example.invalid/r.git"]);
        assert!(
            info().same_history(&first),
            "stashes and remotes are not in it"
        );
        let mut before = first;
        let moves: [&[&str]; 5] = [
            &["tag", "v1"],
            &["branch", "topic"],
            &["commit", "-q", "--amend", "-m", "other"],
            &["update-ref", "refs/remotes/up/main", "HEAD"],
            &["switch", "-q", "--detach"],
        ];
        for args in moves {
            repo.git(args);
            let now = info();
            assert!(!now.same_history(&before), "{args:?}");
            before = now;
        }
    }

    #[test]
    fn scopes_add_up() {
        use RefreshScope::{All, Files, FilesAndHistory, Index, Refs};
        assert_eq!(Files.with(Files), Files);
        assert_eq!(Files.with(FilesAndHistory), FilesAndHistory);
        assert_eq!(Index.with(Files), Files);
        assert_eq!(FilesAndHistory.with(Index), FilesAndHistory);
        assert_eq!(Index.with(Refs), All);
        assert_eq!(Files.with(Refs), All);
        assert_eq!(Refs.with(FilesAndHistory), All);
        assert_eq!(All.with(Files), All);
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
