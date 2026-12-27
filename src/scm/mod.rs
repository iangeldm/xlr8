//! Source control (SPEC 17): running git ([`exec`]), the Git Output log
//! ([`output`]) and the threads that run the operations ([`ops`]): one per
//! [`Queue`], in arrival order.
//!
//! The state of the repository is read on `git-worker`. Writes are serial
//! because two at once would collide on `index.lock`; a push or a fetch does
//! not touch it, so the others do not wait for them. When an operation ends
//! the UI gets `UserEvent::ScmDone` and forces a `git-worker` refresh.

pub mod autofetch;
pub mod exec;
pub mod gh;
pub mod graph;
pub mod ops;
// The window does not use it yet.
#[cfg(test)]
pub mod optimistic;
pub mod output;
pub mod patch;
pub mod remote;
#[cfg(test)]
pub mod testutil;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use winit::event_loop::EventLoopProxy;

use self::ops::{ScmError, ScmOp, ScmReply, ScmRequest};
use crate::event::UserEvent;

type ScmEmit = Arc<Mutex<dyn FnMut(u64, PathBuf, Result<ScmReply, ScmError>) + Send>>;

/// The threads that run operations, each one in arrival order (SPEC 43).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queue {
    /// What writes in the local repository, pull and sync included.
    Index,
    Network,
    /// The graph and the files of a commit or a stash.
    Read,
}

/// The queues, each on its own lazily-started thread.
pub struct ScmWorker {
    emit: ScmEmit,
    lanes: [OnceLock<Option<mpsc::Sender<ScmRequest>>>; 3],
    next_id: AtomicU64,
    turns: Arc<Turns>,
}

/// The operations of [`Queue::Index`] and [`Queue::Network`] that have not
/// ended, for the ones that have to wait for another queue.
#[derive(Default)]
struct Turns {
    state: Mutex<TurnState>,
    ended: Condvar,
}

#[derive(Default)]
struct TurnState {
    /// In arrival order. Each one waits only for some before it, so they
    /// cannot wait for each other.
    live: Vec<Live>,
    /// Repositories with a failure that the window has not seen yet.
    failed: Vec<PathBuf>,
}

struct Live {
    id: u64,
    repo: PathBuf,
    queue: Queue,
    /// It talks to a remote: only one does at a time.
    network: bool,
    cancel: Arc<AtomicBool>,
    /// One before it failed.
    skip: bool,
}

impl Live {
    fn waits_for(&self, before: &Self) -> bool {
        // A push takes what was committed before it.
        let commits = self.queue == Queue::Network
            && before.queue == Queue::Index
            && before.repo == self.repo;
        (self.network && before.network) || commits
    }
}

impl Turns {
    /// The state is only plain data: a panic elsewhere leaves it usable.
    fn state(&self) -> MutexGuard<'_, TurnState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `id` may run. `Err`: it must not.
    fn wait(&self, id: u64) -> Result<Arc<AtomicBool>, ScmError> {
        let mut state = self.state();
        loop {
            let Some(at) = state.live.iter().position(|l| l.id == id) else {
                // A read.
                return Ok(Arc::default());
            };
            let (before, me) = (&state.live[..at], &state.live[at]);
            if me.skip {
                return Err(ScmError::Skipped);
            }
            if me.cancel.load(Ordering::Acquire) {
                return Err(ScmError::Cancelled);
            }
            if !before.iter().any(|b| me.waits_for(b)) {
                return Ok(Arc::clone(&me.cancel));
            }
            let woken = self.ended.wait(state);
            state = woken.unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// `id` ended. If it failed, what waited behind it on its repository does
    /// not run: it was asked for on top of something that did not happen.
    fn end(&self, id: u64, failed: bool) {
        let mut state = self.state();
        if let Some(at) = state.live.iter().position(|l| l.id == id) {
            let ended = state.live.remove(at);
            if failed && !ended.skip && ended.queue == Queue::Index {
                for later in &mut state.live[at..] {
                    later.skip |= later.queue == Queue::Index && later.repo == ended.repo;
                }
                state.failed.push(ended.repo);
            }
        }
        drop(state);
        self.ended.notify_all();
    }
}

impl ScmWorker {
    /// Creates a lazy handle; each thread spawns on the first
    /// [`ScmWorker::submit`] of its queue so startup spawns no unused thread.
    /// Results arrive as `UserEvent::ScmDone`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with(move |id, repo, result| {
            let _ = proxy.send_event(UserEvent::ScmDone { id, repo, result });
        })
    }

    fn spawn_with<E>(emit: E) -> Self
    where
        E: FnMut(u64, PathBuf, Result<ScmReply, ScmError>) + Send + 'static,
    {
        Self {
            emit: Arc::new(Mutex::new(emit)),
            lanes: Default::default(),
            next_id: AtomicU64::new(1),
            turns: Arc::default(),
        }
    }

    fn sender(&self, queue: Queue) -> Option<&mpsc::Sender<ScmRequest>> {
        let name = match queue {
            Queue::Index => "scm-index",
            Queue::Network => "scm-network",
            Queue::Read => "scm-read",
        };
        self.lanes[queue as usize]
            .get_or_init(|| {
                let (tx, rx) = mpsc::channel::<ScmRequest>();
                let (emit, turns) = (Arc::clone(&self.emit), Arc::clone(&self.turns));
                let spawned = thread::Builder::new().name(name.into()).spawn(move || {
                    while let Ok(req) = rx.recv() {
                        let turn = turns.wait(req.id);
                        let result =
                            turn.and_then(|cancel| ops::run_with(&req.repo, &req.op, &cancel));
                        turns.end(req.id, result.is_err());
                        let mut emit = emit.lock().unwrap_or_else(PoisonError::into_inner);
                        (*emit)(req.id, req.repo, result);
                    }
                });
                if let Err(err) = &spawned {
                    log::warn!("{name} thread failed to start: {err}");
                }
                spawned.is_ok().then_some(tx)
            })
            .as_ref()
    }

    /// Stops operation `id`: its git process is killed, or never starts. It
    /// answers `Cancelled`.
    pub fn cancel(&self, id: u64) {
        if let Some(live) = self.turns.state().live.iter().find(|l| l.id == id) {
            live.cancel.store(true, Ordering::Release);
        }
        self.turns.ended.notify_all();
    }

    /// The window knows that an operation on `repo` failed: what is sent from
    /// now on is on top of what it shows after it.
    pub fn failure_seen(&self, repo: &Path) {
        self.turns.state().failed.retain(|r| r != repo);
    }

    /// Queues `op` on the repo at `repo` (its root); returns the id that
    /// `ScmDone` carries.
    pub fn submit(&self, repo: PathBuf, op: ScmOp) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let queue = op.queue();
        let Some(tx) = self.sender(queue) else {
            log::warn!("no thread for {queue:?}; operation {id} dropped");
            return id;
        };
        if queue != Queue::Read {
            let mut state = self.turns.state();
            let skip = queue == Queue::Index && state.failed.contains(&repo);
            state.live.push(Live {
                id,
                repo: repo.clone(),
                queue,
                network: queue == Queue::Network || matches!(op, ScmOp::Pull { .. } | ScmOp::Sync),
                cancel: Arc::default(),
                skip,
            });
        }
        if tx.send(ScmRequest { id, repo, op }).is_err() {
            log::warn!("the thread of {queue:?} is gone; operation {id} dropped");
            self.turns.end(id, false);
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::testutil::TempRepo;
    use super::*;

    #[test]
    fn runs_operations_in_order_and_reports_each() {
        let Some(repo) = TempRepo::new("worker-fifo") else {
            return;
        };
        repo.write("a.txt", "a\n");
        repo.write("b.txt", "b\n");
        let (tx, rx) = mpsc::channel();
        let worker = ScmWorker::spawn_with(move |id, repo, result| {
            let _ = tx.send((id, repo, result));
        });
        let root = repo.path().to_path_buf();
        let first = worker.submit(root.clone(), ScmOp::StageAll);
        let second = worker.submit(root.clone(), ScmOp::Unstage(vec![PathBuf::from("b.txt")]));
        let third = worker.submit(root.join("missing"), ScmOp::StageAll);

        let wait = || rx.recv_timeout(Duration::from_secs(30)).expect("ScmDone");
        let (id, done_repo, result) = wait();
        assert_eq!((id, &done_repo, result), (first, &root, Ok(ScmReply::Done)));
        let (id, _, result) = wait();
        assert_eq!((id, result), (second, Ok(ScmReply::Done)));
        let (id, _, result) = wait();
        assert_eq!(id, third);
        assert!(matches!(result, Err(ScmError::Git { .. })), "{result:?}");

        assert_eq!(repo.staged(), ["a.txt"]);
    }

    type Done = (u64, Result<ScmReply, ScmError>);

    fn worker() -> (ScmWorker, impl Fn() -> Done) {
        let (tx, rx) = mpsc::channel();
        let worker = ScmWorker::spawn_with(move |id, _, result| {
            let _ = tx.send((id, result));
        });
        let next = move || rx.recv_timeout(Duration::from_secs(60)).expect("ScmDone");
        (worker, next)
    }

    fn commit(message: &str) -> ScmOp {
        ScmOp::Commit {
            message: message.to_owned(),
            amend: false,
            stage_all: false,
        }
    }

    const PUSH: ScmOp = ScmOp::Push {
        force_with_lease: false,
        remote: None,
    };

    /// A repository with a commit to push to a bare one, whose hook holds
    /// the push until the file `go` exists there.
    fn slow_push(name: &str) -> Option<(TempRepo, TempRepo)> {
        let bare = TempRepo::new(&format!("{name}-bare"))?;
        bare.git(&["config", "core.bare", "true"]);
        bare.write(
            ".git/hooks/pre-receive",
            "#!/bin/sh\nn=0\nwhile [ ! -f go ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done\n",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let hook = bare.path().join(".git/hooks/pre-receive");
            std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let repo = TempRepo::new(name)?;
        repo.write("a.txt", "a\n");
        repo.commit_all("first");
        let url = bare.path().join(".git");
        repo.git(&["remote", "add", "origin", &url.to_string_lossy()]);
        Some((repo, bare))
    }

    #[test]
    fn a_push_does_not_hold_a_stage() {
        let Some((repo, bare)) = slow_push("worker-lanes") else {
            return;
        };
        let (worker, next) = worker();
        let root = repo.path().to_path_buf();
        let push = worker.submit(root.clone(), PUSH);
        repo.write("b.txt", "b\n");
        let stage = worker.submit(root.clone(), ScmOp::StageAll);
        assert_eq!(next(), (stage, Ok(ScmReply::Done)));
        assert_eq!(repo.staged(), ["b.txt"]);
        // This commit is not in that push, but it is in the next one, and the
        // pull waits for both.
        let commit = worker.submit(root.clone(), commit("second"));
        let again = worker.submit(root.clone(), PUSH);
        let pull = worker.submit(
            root,
            ScmOp::Pull {
                rebase: false,
                remote: None,
            },
        );
        assert_eq!(next(), (commit, Ok(ScmReply::Done)));
        bare.write(".git/go", "");
        for id in [push, again, pull] {
            assert_eq!(next(), (id, Ok(ScmReply::Done)));
        }
        let head = repo.git(&["rev-parse", "HEAD"]);
        assert_eq!(bare.git(&["rev-parse", "main"]), head);
    }

    #[test]
    fn a_push_is_cancelled_running_or_waiting() {
        let Some((repo, _bare)) = slow_push("worker-cancel") else {
            return;
        };
        let (worker, next) = worker();
        let root = repo.path().to_path_buf();
        let running = worker.submit(root.clone(), PUSH);
        let waiting = worker.submit(root, PUSH);
        worker.cancel(waiting);
        worker.cancel(running);
        assert_eq!(next(), (running, Err(ScmError::Cancelled)));
        assert_eq!(next(), (waiting, Err(ScmError::Cancelled)));
    }

    #[test]
    fn what_waits_behind_a_failure_does_not_run() {
        let (Some(repo), Some(other)) = (TempRepo::new("worker-skip"), TempRepo::new("worker-ok"))
        else {
            return;
        };
        for repo in [&repo, &other] {
            repo.write("a.txt", "a\n");
            repo.commit_all("first");
            repo.write("a.txt", "b\n");
            repo.git(&["add", "-A"]);
        }
        let head = repo.git(&["rev-parse", "HEAD"]);
        let (worker, next) = worker();
        let (root, elsewhere) = (repo.path().to_path_buf(), other.path().to_path_buf());
        let stage = worker.submit(
            root.clone(),
            ScmOp::Stage(vec![PathBuf::from("missing.txt")]),
        );
        let skipped = worker.submit(root.clone(), commit("not this"));
        let done = worker.submit(elsewhere, commit("this one"));
        let (id, result) = next();
        assert_eq!(id, stage);
        assert!(matches!(result, Err(ScmError::Git { .. })), "{result:?}");
        assert_eq!(next(), (skipped, Err(ScmError::Skipped)));
        assert_eq!(next(), (done, Ok(ScmReply::Done)));
        // Sent before the window knew.
        let late = worker.submit(root.clone(), commit("nor this"));
        assert_eq!(next(), (late, Err(ScmError::Skipped)));
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);

        worker.failure_seen(&root);
        let after = worker.submit(root, commit("after"));
        assert_eq!(next(), (after, Ok(ScmReply::Done)));
    }
}
