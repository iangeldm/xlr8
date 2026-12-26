//! The API client (SPEC 28). [`ApiState`] exists only while the API tab or an
//! endpoint window is open: nothing of it is made at startup, and closing the
//! client frees it. Disk, network and keyring work happen on `api-io` and
//! `api-req-N` threads, which end when they have nothing to do.

pub mod capture;
pub mod curl;
pub mod format;
pub mod history;
pub mod http;
pub mod import;
pub mod io;
pub mod model;
pub mod multipart;
pub mod request;
pub mod run;
pub mod secrets;
pub mod store;
pub mod url;
pub mod vars;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use self::io::IoHandle;
use self::model::{ApiIndex, HistoryEntry, ProjectLocalState};
use self::run::{Job, Outcome};
use self::store::{Loaded, Location, ProjectMeta, Store};
use crate::extensions::hangup::Hangup;
use crate::extensions::{ExtensionId, threads};

/// Requests running at once; more wait in a queue.
pub const MAX_RUNNING: usize = 4;
/// Changes are written this long after the last one.
pub const SAVE_DELAY: Duration = Duration::from_millis(500);

/// What the client's threads tell the app.
#[derive(Debug)]
pub enum ApiEvent {
    Listed {
        projects: Vec<ProjectMeta>,
        index: ApiIndex,
        repo: Option<PathBuf>,
    },
    Loaded {
        path: PathBuf,
        result: Result<Box<(Loaded, ProjectLocalState)>, String>,
    },
    /// A request started reading secrets, or sending.
    Stage {
        id: u64,
        keyring: bool,
    },
    Done {
        id: u64,
        result: Result<Box<Outcome>, String>,
    },
    History {
        endpoint: String,
        entries: Vec<HistoryEntry>,
    },
    /// The files changed: list them again, and select `open` if given.
    Changed {
        open: Option<PathBuf>,
    },
    Toast {
        error: bool,
        text: String,
    },
    /// How [`ApiState::write_all`] went.
    Written(Result<(), String>),
    /// «Copy as cURL with secrets» is ready.
    Clipboard {
        text: String,
    },
    Imported {
        id: String,
        path: PathBuf,
    },
    /// A file dialog was answered.
    Picked {
        purpose: Pick,
        path: PathBuf,
    },
}

/// Why a file dialog was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Import,
    /// The binary body of the window with this tab.
    Binary(u64),
    /// A form-data file field.
    FormFile(u64, u16),
    SaveBody(u64),
    SaveFull(u64),
}

/// Where the threads send their events.
pub type Sink = Arc<dyn Fn(ApiEvent) + Send + Sync>;

/// What could not be written, by project and whether it is its local state.
type Failed = Arc<Mutex<HashMap<(String, bool), String>>>;

fn failures(failed: &Failed) -> std::sync::MutexGuard<'_, HashMap<(String, bool), String>> {
    failed.lock().unwrap_or_else(PoisonError::into_inner)
}

fn note(failed: &Failed, id: &str, local: bool, result: Result<(), String>) {
    let key = (id.to_owned(), local);
    match result {
        Ok(()) => failures(failed).remove(&key),
        Err(error) => failures(failed).insert(key, error),
    };
}

/// A project in memory.
#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: model::ApiProject,
    pub local: ProjectLocalState,
    pub path: PathBuf,
    pub location: Location,
    pub read_only: bool,
    /// When the project file is written.
    pub save_at: Option<Instant>,
    pub save_local_at: Option<Instant>,
}

#[derive(Debug)]
pub struct InFlight {
    pub project: String,
    pub endpoint: String,
    pub cancel: Hangup,
    pub running: bool,
    /// «Save full to file»: the response on screen stays.
    pub saving: bool,
}

pub struct ApiState {
    pub store: Store,
    pub io: IoHandle,
    pub sink: Sink,
    pub secrets: secrets::Secrets,
    pub roots: http::Roots,
    pub projects: Vec<ProjectMeta>,
    /// The repository listed, and the folder it was found from.
    pub repo: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub index: ApiIndex,
    /// The selected project's id.
    pub current: Option<String>,
    pub open: HashMap<String, LoadedProject>,
    pub in_flight: HashMap<u64, InFlight>,
    queue: VecDeque<Job>,
    next_id: u64,
    listed: bool,
    failed: Failed,
    /// Something was queued since [`Self::write_all`] asked how it went.
    unchecked: bool,
}

impl std::fmt::Debug for ApiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiState")
            .field("current", &self.current)
            .field("in_flight", &self.in_flight.len())
            .finish_non_exhaustive()
    }
}

/// The repository `cwd` is in.
pub fn repo_of(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

impl ApiState {
    pub fn new(data_dir: &Path, sink: Sink) -> Self {
        Self {
            store: Store::new(data_dir),
            io: IoHandle::default(),
            sink,
            secrets: secrets::Secrets::default(),
            roots: http::Roots::default(),
            projects: Vec::new(),
            repo: None,
            cwd: None,
            index: ApiIndex::default(),
            current: None,
            open: HashMap::new(),
            in_flight: HashMap::new(),
            queue: VecDeque::new(),
            next_id: 0,
            listed: false,
            failed: Failed::default(),
            unchecked: false,
        }
    }

    pub fn listed(&self) -> bool {
        self.listed
    }

    /// Lists the projects, and those of the repository `cwd` is in.
    pub fn list(&mut self, cwd: Option<PathBuf>) {
        self.cwd = cwd.clone();
        let store = self.store.clone();
        let sink = Arc::clone(&self.sink);
        self.io.submit(move || {
            let repo = cwd.as_deref().and_then(repo_of);
            sink(ApiEvent::Listed {
                projects: store.list(repo.as_deref()),
                index: store.index(),
                repo,
            });
        });
    }

    /// The listing arrived; returns the file to load, if a project must be.
    pub fn on_listed(
        &mut self,
        projects: Vec<ProjectMeta>,
        index: ApiIndex,
        repo: Option<PathBuf>,
    ) -> Option<PathBuf> {
        self.listed = true;
        self.projects = projects;
        self.index = index;
        self.repo = repo;
        let known = |id: &str| self.projects.iter().any(|p| p.id == id);
        if self.current.as_deref().is_none_or(|id| !known(id)) {
            self.current = self
                .index
                .last_project
                .clone()
                .filter(|id| known(id))
                .or_else(|| {
                    self.projects
                        .iter()
                        .find(|p| p.error.is_none())
                        .map(|p| p.id.clone())
                });
        }
        let id = self.current.as_deref()?;
        if self.open.contains_key(id) {
            return None;
        }
        self.projects
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.path.clone())
    }

    pub fn load(&self, path: PathBuf) {
        let store = self.store.clone();
        let sink = Arc::clone(&self.sink);
        self.io.submit(move || {
            let result = store::load(&path).map(|loaded| {
                let local = store.local_state(&loaded.project.id);
                Box::new((loaded, local))
            });
            sink(ApiEvent::Loaded { path, result });
        });
    }

    pub fn on_loaded(&mut self, path: PathBuf, loaded: Loaded, local: ProjectLocalState) {
        let location = self
            .projects
            .iter()
            .find(|p| p.path == path)
            .map_or(Location::Local, |p| p.location);
        let id = loaded.project.id.clone();
        self.open.insert(
            id,
            LoadedProject {
                project: loaded.project,
                local,
                path,
                location,
                read_only: loaded.read_only,
                save_at: None,
                save_local_at: None,
            },
        );
    }

    /// Selects a project of the list.
    pub fn select(&mut self, id: &str) {
        self.current = Some(id.to_owned());
        self.index.format = 1;
        self.index.last_project = Some(id.to_owned());
        let store = self.store.clone();
        let index = self.index.clone();
        self.io.submit(move || {
            if let Err(err) = store.save_index(&index) {
                log::warn!("api: cannot save the index: {err}");
            }
        });
        if !self.open.contains_key(id)
            && let Some(meta) = self.projects.iter().find(|p| p.id == id)
        {
            self.load(meta.path.clone());
        }
    }

    pub fn current_project(&self) -> Option<&LoadedProject> {
        self.open.get(self.current.as_deref()?)
    }

    /// Schedules writing the project file.
    pub fn touch(&mut self, id: &str, now: Instant) {
        if let Some(p) = self.open.get_mut(id)
            && !p.read_only
        {
            p.save_at = Some(now + SAVE_DELAY);
            // The list shows the name.
            if let Some(meta) = self.projects.iter_mut().find(|m| m.id == id) {
                meta.name.clone_from(&p.project.name);
            }
        }
    }

    pub fn touch_local(&mut self, id: &str, now: Instant) {
        if let Some(p) = self.open.get_mut(id) {
            p.save_local_at = Some(now + SAVE_DELAY);
        }
    }

    /// Writes what is due (`force`: everything pending). Returns the ids of
    /// the projects whose file was queued and the next deadline.
    pub fn flush(&mut self, now: Instant, force: bool) -> (Vec<String>, Option<Instant>) {
        if force {
            // Another try for what could not be written.
            for (id, local) in failures(&self.failed).keys() {
                if let Some(p) = self.open.get_mut(id) {
                    let at = if *local {
                        &mut p.save_local_at
                    } else {
                        &mut p.save_at
                    };
                    *at = Some(now);
                }
            }
        }
        let mut saved = Vec::new();
        let mut next: Option<Instant> = None;
        for (id, p) in &mut self.open {
            let due = |at: Instant| force || now >= at;
            if p.save_at.is_some_and(due) {
                p.save_at = None;
                let (path, project) = (p.path.clone(), p.project.clone());
                let sink = Arc::clone(&self.sink);
                let failed = Arc::clone(&self.failed);
                self.unchecked = true;
                self.io.submit(move || {
                    let result = store::save(&path, &project).map_err(|e| e.to_string());
                    note(&failed, &project.id, false, result.clone());
                    if let Err(err) = result {
                        sink(ApiEvent::Toast {
                            error: true,
                            text: format!("Could not save {}: {err}", path.display()),
                        });
                    }
                });
                saved.push(id.clone());
            }
            if p.save_local_at.is_some_and(due) {
                p.save_local_at = None;
                let (store, id, local) = (self.store.clone(), id.clone(), p.local.clone());
                let failed = Arc::clone(&self.failed);
                self.unchecked = true;
                self.io.submit(move || {
                    let result = store
                        .save_local_state(&id, &local)
                        .map_err(|e| e.to_string());
                    note(&failed, &id, true, result.clone());
                    if let Err(err) = result {
                        log::warn!("api: cannot save the local state: {err}");
                    }
                });
            }
            for at in [p.save_at, p.save_local_at].into_iter().flatten() {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
        }
        (saved, next)
    }

    /// A project that was deleted has nothing left to write.
    pub fn forget(&mut self, id: &str) {
        let (failed, id) = (Arc::clone(&self.failed), id.to_owned());
        // After the writes that were queued.
        self.io
            .submit(move || failures(&failed).retain(|(project, _), _| *project != id));
    }

    /// The next [`Self::write_all`] asks how the writes went.
    #[cfg(test)]
    pub fn ask_again(&mut self) {
        self.unchecked = true;
    }

    /// Writes everything pending. `true`: it is on disk already; `false`:
    /// [`ApiEvent::Written`] will say how it went.
    pub fn write_all(&mut self) -> bool {
        self.flush(Instant::now(), true);
        if !std::mem::take(&mut self.unchecked) {
            return true;
        }
        let sink = Arc::clone(&self.sink);
        let failed = Arc::clone(&self.failed);
        // After the ones before it.
        self.io.submit(move || {
            let error = failures(&failed).values().next().cloned();
            sink(ApiEvent::Written(error.map_or(Ok(()), Err)));
        });
        false
    }

    pub fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn running(&self) -> usize {
        self.in_flight.values().filter(|f| f.running).count()
    }

    /// Starts `job` or queues it. `true`: it is running.
    pub fn submit(&mut self, job: Job) -> bool {
        self.in_flight.insert(
            job.id,
            InFlight {
                project: job.project.id.clone(),
                endpoint: job.endpoint.clone(),
                cancel: job.cancel.clone(),
                running: false,
                saving: job.save_to.is_some(),
            },
        );
        if self.running() >= MAX_RUNNING {
            self.queue.push_back(job);
            return false;
        }
        self.start(job);
        true
    }

    fn start(&mut self, job: Job) {
        let id = job.id;
        let sink = Arc::clone(&self.sink);
        let spawned = threads::spawn(ExtensionId::Api, format!("api-req-{id}"), move || {
            let result = run::run(&job, &sink).map(Box::new);
            sink(ApiEvent::Done { id, result });
        });
        match spawned {
            Ok(_) => {
                if let Some(f) = self.in_flight.get_mut(&id) {
                    f.running = true;
                }
            }
            Err(err) => (self.sink)(ApiEvent::Done {
                id,
                result: Err(format!("Cannot start the request: {err}")),
            }),
        }
    }

    /// A thread finished; returns what it was and the queued ids now running.
    pub fn finished(&mut self, id: u64) -> (Option<InFlight>, Vec<u64>) {
        let done = self.in_flight.remove(&id);
        let mut started = Vec::new();
        while self.running() < MAX_RUNNING {
            let Some(job) = self.queue.pop_front() else {
                break;
            };
            if job.cancel.cancelled() {
                self.in_flight.remove(&job.id);
                continue;
            }
            started.push(job.id);
            self.start(job);
        }
        (done, started)
    }

    /// Cancels: the UI shows it at once; a running thread ends on its own.
    pub fn cancel(&mut self, id: u64) {
        if let Some(f) = self.in_flight.get(&id) {
            f.cancel.cancel();
        }
        if let Some(at) = self.queue.iter().position(|j| j.id == id) {
            self.queue.remove(at);
            self.in_flight.remove(&id);
        }
    }

    pub fn cancel_all(&mut self) {
        self.queue.clear();
        for f in self.in_flight.values() {
            f.cancel.cancel();
        }
    }
}

impl Drop for ApiState {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::channel;

    use super::*;
    use crate::api::model::{ApiProject, Endpoint, Item};
    use crate::api::store::TempDir;
    use crate::config::ApiConfig;

    #[test]
    fn a_new_state_has_no_threads_and_lists_on_demand() {
        let dir = TempDir::new("state");
        let (tx, rx) = channel();
        let sink: Sink = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let mut state = ApiState::new(&dir.0, sink);
        assert!(!state.io.running() && state.in_flight.is_empty());
        let p = ApiProject::new("Shop");
        store::save(&state.store.new_local_path(&p.id), &p).expect("save");
        state.list(None);
        let Ok(ApiEvent::Listed {
            projects,
            index,
            repo,
        }) = rx.recv_timeout(Duration::from_secs(5))
        else {
            panic!("listed");
        };
        let path = state.on_listed(projects, index, repo).expect("to load");
        assert_eq!(state.current.as_deref(), Some(p.id.as_str()));
        state.load(path);
        let Ok(ApiEvent::Loaded {
            path,
            result: Ok(found),
        }) = rx.recv_timeout(Duration::from_secs(5))
        else {
            panic!("loaded");
        };
        let (loaded, local) = *found;
        state.on_loaded(path, loaded, local);
        assert_eq!(state.current_project().expect("open").project, p);
    }

    #[test]
    fn four_requests_run_and_the_fifth_waits() {
        let gate = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hold = Arc::clone(&gate);
        let base = http::test_server(move |_, _, stream| {
            use std::io::Write;
            while hold.load(Ordering::Relaxed) == 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });
        let dir = TempDir::new("queue");
        let (tx, rx) = channel();
        let sink: Sink = Arc::new(move |e| {
            if let ApiEvent::Done { id, result } = e {
                let _ = tx.send((id, result.is_ok()));
            }
        });
        let mut state = ApiState::new(&dir.0, sink);
        let mut project = ApiProject::new("x");
        let mut e = Endpoint::new("e");
        e.url = base;
        let endpoint = e.id.clone();
        project.items.push(Item::Endpoint(Box::new(e)));
        let started: Vec<bool> = (0..5)
            .map(|_| {
                let job = Job {
                    env: None,
                    id: state.next_id(),
                    project: project.clone(),
                    local: ProjectLocalState::default(),
                    port: None,
                    endpoint: endpoint.clone(),
                    config: ApiConfig::default(),
                    secrets: state.secrets.clone(),
                    roots: state.roots.clone(),
                    cancel: Hangup::default(),
                    save_to: None,
                };
                state.submit(job)
            })
            .collect();
        assert_eq!(started, [true, true, true, true, false]);
        gate.store(1, Ordering::Relaxed);
        let mut done = 0;
        while done < 5 {
            let (id, ok) = rx.recv_timeout(Duration::from_secs(10)).expect("done");
            assert!(ok);
            state.finished(id);
            done += 1;
        }
        assert!(state.in_flight.is_empty());
    }
}
