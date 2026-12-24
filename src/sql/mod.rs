//! The SQL client's core (SPEC 37): its state and its `sql-*` threads.
//! Nothing here exists until something of the client is opened, and the UI
//! thread never opens a database, touches a file or asks the keyring.

pub mod engine;
pub mod export;
pub mod mark;
pub mod pg;
pub mod result;
pub mod secret;
pub mod split;
pub mod sqlite;
pub mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use engine::{Canceller, Engine, SchemaItem, SchemaPath};
use result::{Collect, DbError, ResultSet};
use secret::SecretBytes;
use store::{HistoryEntry, SqlConnection, SqlTarget};

/// An idle schema thread ends after this.
const SCHEMA_IDLE: Duration = Duration::from_secs(60);
/// A keyring that does not answer: ask for the password instead.
const KEYRING_TIMEOUT: Duration = Duration::from_secs(30);

/// What a `sql-*` thread tells the UI.
#[derive(Debug)]
pub enum SqlEvent {
    ConnectionsLoaded {
        connections: Vec<SqlConnection>,
        warnings: Vec<String>,
        /// Why **Remember password** cannot be used.
        keyring: Option<String>,
    },
    /// A write that failed (`connections.json` or the keyring).
    Failed(String),
    SchemaLoaded {
        connection: String,
        path: SchemaPath,
        result: Result<Vec<SchemaItem>, DbError>,
    },
    /// The schema tree's connection asks for a password.
    SchemaPassword {
        connection: String,
        path: SchemaPath,
    },
    RunDone {
        window: u64,
        report: Box<RunReport>,
    },
    /// A run that waits for a password.
    RunPassword {
        window: u64,
    },
    Unlocked {
        window: u64,
        result: Result<(), DbError>,
    },
    ExportProgress {
        window: u64,
        rows: u64,
    },
    ExportDone {
        window: u64,
        result: Result<(u64, PathBuf), String>,
    },
    HistoryLoaded {
        window: u64,
        entries: Vec<HistoryEntry>,
    },
    TestDone {
        request: u64,
        result: Result<String, String>,
    },
    /// The file chosen for a window's export.
    ExportPicked {
        window: u64,
        path: PathBuf,
    },
    /// The database chosen in the settings form.
    DatabasePicked(PathBuf),
}

pub type Sink = Arc<dyn Fn(SqlEvent) + Send + Sync>;

/// `sql-*` threads alive, for the tests and `--bench sql`.
static LIVE: AtomicUsize = AtomicUsize::new(0);

pub fn live_threads() -> usize {
    LIVE.load(Ordering::SeqCst)
}

struct Alive;

impl Drop for Alive {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    LIVE.fetch_add(1, Ordering::SeqCst);
    let alive = Alive;
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _alive = alive;
            body();
        });
    if let Err(err) = spawned {
        // The closure is dropped, and `alive` with it.
        log::error!("sql: cannot start {name}: {err}");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum OpenError {
    NeedsPassword,
    Failed(DbError),
}

/// The saved password, unless the keyring takes too long to answer.
fn saved_password(id: &str) -> Option<SecretBytes> {
    let (tx, rx) = channel();
    let id = id.to_owned();
    spawn("sql-keyring", move || {
        let _ = tx.send(secret::load(&id));
    });
    match rx.recv_timeout(KEYRING_TIMEOUT) {
        Ok(Ok(found)) => found,
        Ok(Err(err)) => {
            log::warn!("sql: keyring unavailable: {err}");
            None
        }
        Err(_) => None,
    }
}

/// Opens the connection's engine. `password` is the one typed this session;
/// without it the keyring is asked when the connection remembers it.
fn open(
    connection: &SqlConnection,
    password: Option<&SecretBytes>,
    read_only: bool,
) -> Result<Box<dyn Engine>, OpenError> {
    match &connection.target {
        SqlTarget::Sqlite { path } => sqlite::Sqlite::open(&store::expand_home(path), read_only)
            .map(|db| Box::new(db) as Box<dyn Engine>)
            .map_err(OpenError::Failed),
        SqlTarget::Postgres {
            host,
            port,
            database,
            user,
            sslmode,
            remember_password,
        } => {
            let params = pg::PgParams {
                host: host.clone(),
                port: *port,
                database: database.clone(),
                user: user.clone(),
                sslmode: *sslmode,
            };
            let saved = if password.is_none() && *remember_password {
                saved_password(&connection.id)
            } else {
                None
            };
            match pg::Pg::connect(&params, password.or(saved.as_ref()), read_only) {
                Ok(db) => Ok(Box::new(db)),
                Err(pg::ConnectError::NeedsPassword) => Err(OpenError::NeedsPassword),
                Err(pg::ConnectError::Failed(err)) => Err(OpenError::Failed(err)),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// One connection per window.

/// What **Run** sends.
pub struct RunJob {
    pub connection: SqlConnection,
    /// Where each statement starts in the editor, and its text.
    pub statements: Vec<(usize, String)>,
    pub max_rows: usize,
    pub password: Option<SecretBytes>,
    /// Writes were unlocked in this window.
    pub writes: bool,
    pub history_limit: usize,
    pub data_dir: PathBuf,
}

/// How a run ended.
#[derive(Debug)]
pub struct RunReport {
    /// The rows of the last statement that returns rows, and that statement.
    pub result: Option<(ResultSet, String)>,
    /// Rows changed by the last statement, when it returns none.
    pub affected: Option<u64>,
    /// Statements that ran.
    pub statements: usize,
    pub elapsed: Duration,
    /// Its `position` counts from the start of the failed statement, which
    /// starts at `error_at` in the editor.
    pub error: Option<DbError>,
    pub error_at: usize,
    pub in_transaction: bool,
    /// The connection is open after it.
    pub connected: bool,
}

enum ConnMessage {
    Run(Box<RunJob>),
    Unlock,
}

/// The `sql-conn-<n>` thread of a window.
pub struct ConnWorker {
    tx: Sender<ConnMessage>,
    /// A run is in flight.
    busy: Arc<AtomicBool>,
    canceller: Arc<Mutex<Option<Canceller>>>,
    /// **Cancel** pressed: stops between statements too.
    cancelled: Arc<AtomicBool>,
    in_transaction: Arc<AtomicBool>,
}

impl std::fmt::Debug for ConnMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConnMessage")
    }
}

impl std::fmt::Debug for ConnWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConnWorker")
    }
}

impl ConnWorker {
    pub fn start(window: u64, sink: Sink) -> Self {
        let (tx, rx) = channel();
        let worker = Self {
            tx,
            busy: Arc::default(),
            canceller: Arc::default(),
            cancelled: Arc::default(),
            in_transaction: Arc::default(),
        };
        let busy = Arc::clone(&worker.busy);
        let canceller = Arc::clone(&worker.canceller);
        let cancelled = Arc::clone(&worker.cancelled);
        let in_transaction = Arc::clone(&worker.in_transaction);
        spawn(&format!("sql-conn-{window}"), move || {
            Conn {
                window,
                sink,
                engine: None,
                writes: false,
                history: None,
                busy,
                canceller,
                cancelled,
                in_transaction,
            }
            .serve(&rx);
        });
        worker
    }

    pub fn run(&self, job: RunJob) {
        self.cancelled.store(false, Ordering::SeqCst);
        self.busy.store(true, Ordering::SeqCst);
        let _ = self.tx.send(ConnMessage::Run(Box::new(job)));
    }

    pub fn unlock(&self) {
        let _ = self.tx.send(ConnMessage::Unlock);
    }

    /// Stops the statement in flight.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(cancel) = lock(&self.canceller).clone() {
            spawn("sql-cancel", move || cancel());
        }
    }

    pub fn in_transaction(&self) -> bool {
        self.in_transaction.load(Ordering::SeqCst)
    }
}

/// Closing the window stops what it was running.
impl Drop for ConnWorker {
    fn drop(&mut self) {
        if self.busy.load(Ordering::SeqCst) {
            self.cancel();
        }
    }
}

struct Conn {
    window: u64,
    sink: Sink,
    busy: Arc<AtomicBool>,
    engine: Option<Box<dyn Engine>>,
    writes: bool,
    history: Option<store::History>,
    canceller: Arc<Mutex<Option<Canceller>>>,
    cancelled: Arc<AtomicBool>,
    in_transaction: Arc<AtomicBool>,
}

impl Conn {
    fn serve(mut self, rx: &Receiver<ConnMessage>) {
        while let Ok(message) = rx.recv() {
            match message {
                ConnMessage::Run(job) => self.run(*job),
                ConnMessage::Unlock => {
                    let result = match &mut self.engine {
                        Some(engine) => engine.unlock_writes(),
                        // The next connection opens writable.
                        None => Ok(()),
                    };
                    self.writes = result.is_ok();
                    self.publish_canceller();
                    (self.sink)(SqlEvent::Unlocked {
                        window: self.window,
                        result,
                    });
                }
            }
        }
    }

    fn publish_canceller(&self) {
        *lock(&self.canceller) = self.engine.as_ref().map(|e| e.canceller());
    }

    fn run(&mut self, job: RunJob) {
        let started = Instant::now();
        self.writes |= job.writes;
        let mut report = RunReport {
            result: None,
            affected: None,
            statements: 0,
            elapsed: Duration::ZERO,
            error: None,
            error_at: 0,
            in_transaction: false,
            connected: false,
        };
        if self.engine.is_none() {
            let read_only = job.connection.production && !self.writes;
            match open(&job.connection, job.password.as_ref(), read_only) {
                Ok(engine) => {
                    self.engine = Some(engine);
                    self.publish_canceller();
                    self.remember(&job);
                }
                Err(OpenError::NeedsPassword) => {
                    self.busy.store(false, Ordering::SeqCst);
                    (self.sink)(SqlEvent::RunPassword {
                        window: self.window,
                    });
                    return;
                }
                Err(OpenError::Failed(err)) => report.error = Some(err),
            }
        }
        if let Some(engine) = &mut self.engine {
            for (at, sql) in &job.statements {
                if self.cancelled.load(Ordering::SeqCst) {
                    report.error = Some(DbError::new("Query cancelled"));
                    break;
                }
                let began = Instant::now();
                let mut collect = Collect::new(job.max_rows);
                let outcome = engine.execute(sql, &mut collect);
                let rows = match &outcome {
                    Ok(_) if collect.returns_rows => Some(collect.set.rows() as u64),
                    Ok(done) => done.affected,
                    Err(_) => None,
                };
                let history = self.history.get_or_insert_with(|| {
                    store::History::new(&job.data_dir, &job.connection.history_id())
                });
                let entry = HistoryEntry {
                    sql: sql.clone(),
                    at: SystemTime::now(),
                    duration_ms: began.elapsed().as_millis() as u64,
                    rows,
                    error: outcome
                        .as_ref()
                        .err()
                        .map(|e| e.message.lines().next().unwrap_or_default().to_owned()),
                };
                if let Err(err) = history.append(entry, job.history_limit) {
                    log::warn!("sql: cannot write the history: {err}");
                }
                match outcome {
                    Ok(done) => {
                        report.statements += 1;
                        if collect.returns_rows {
                            report.result = Some((collect.finish(), sql.clone()));
                            report.affected = None;
                        } else {
                            report.affected = done.affected;
                        }
                    }
                    Err(err) => {
                        report.error_at = *at;
                        report.error = Some(err);
                        break;
                    }
                }
            }
            report.in_transaction = engine.in_transaction();
        }
        if report.error.as_ref().is_some_and(|e| e.lost) {
            self.engine = None;
            report.in_transaction = false;
            self.publish_canceller();
        }
        self.in_transaction
            .store(report.in_transaction, Ordering::SeqCst);
        report.connected = self.engine.is_some();
        report.elapsed = started.elapsed();
        self.busy.store(false, Ordering::SeqCst);
        (self.sink)(SqlEvent::RunDone {
            window: self.window,
            report: Box::new(report),
        });
    }

    /// Saves a password typed for a connection that remembers it.
    fn remember(&self, job: &RunJob) {
        if let (
            SqlTarget::Postgres {
                remember_password: true,
                ..
            },
            Some(password),
        ) = (&job.connection.target, &job.password)
            && let Err(err) = secret::store(&job.connection.id, password)
        {
            (self.sink)(SqlEvent::Failed(format!("Cannot save the password: {err}")));
        }
    }
}

// ---------------------------------------------------------------------------
// The schema tree.

/// The `sql-schema` thread of an expanded connection.
pub struct SchemaWorker {
    tx: Sender<(SchemaPath, Option<SecretBytes>)>,
    /// Cleared by the thread as it gives up waiting.
    alive: Arc<Mutex<bool>>,
}

fn schema_worker(connection: SqlConnection, sink: Sink) -> SchemaWorker {
    let (tx, rx) = channel::<(SchemaPath, Option<SecretBytes>)>();
    let alive = Arc::new(Mutex::new(true));
    let flag = Arc::clone(&alive);
    spawn("sql-schema", move || {
        let mut engine: Option<Box<dyn Engine>> = None;
        loop {
            let (path, password) = match rx.recv_timeout(SCHEMA_IDLE) {
                Ok(request) => request,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    let mut alive = lock(&flag);
                    match rx.try_recv() {
                        Ok(request) => request,
                        Err(_) => {
                            *alive = false;
                            return;
                        }
                    }
                }
            };
            if engine.is_none() {
                // The tree only reads.
                match open(&connection, password.as_ref(), connection.production) {
                    Ok(opened) => engine = Some(opened),
                    Err(OpenError::NeedsPassword) => {
                        sink(SqlEvent::SchemaPassword {
                            connection: connection.id.clone(),
                            path,
                        });
                        continue;
                    }
                    Err(OpenError::Failed(err)) => {
                        sink(SqlEvent::SchemaLoaded {
                            connection: connection.id.clone(),
                            path,
                            result: Err(err),
                        });
                        continue;
                    }
                }
            }
            let Some(db) = &mut engine else { continue };
            let result = db.schema(&path);
            if result.as_ref().is_err_and(|e| e.lost) {
                engine = None;
            }
            sink(SqlEvent::SchemaLoaded {
                connection: connection.id.clone(),
                path,
                result,
            });
        }
    });
    SchemaWorker { tx, alive }
}

// ---------------------------------------------------------------------------
// Export and test.

/// Runs `sql` again on a connection of its own and writes every row to
/// `file`. Always read-only: an export never writes to the database twice.
pub fn start_export(
    window: u64,
    connection: SqlConnection,
    password: Option<SecretBytes>,
    sql: String,
    file: PathBuf,
    sink: Sink,
) -> ExportHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let canceller: Arc<Mutex<Option<Canceller>>> = Arc::default();
    let handle = ExportHandle {
        cancel: Arc::clone(&cancel),
        canceller: Arc::clone(&canceller),
    };
    spawn("sql-export", move || {
        let result = export_to(
            window,
            &connection,
            password.as_ref(),
            &sql,
            &file,
            (&cancel, &canceller),
            &sink,
        );
        // Nothing left to cancel.
        *lock(&canceller) = None;
        // The engine has its own words for it.
        let result = result.map_err(|err| match cancel.load(Ordering::SeqCst) {
            true => export::CANCELLED.to_owned(),
            false => err,
        });
        sink(SqlEvent::ExportDone {
            window,
            result: result.map(|rows| (rows, file)),
        });
    });
    handle
}

fn export_to(
    window: u64,
    connection: &SqlConnection,
    password: Option<&SecretBytes>,
    sql: &str,
    file: &std::path::Path,
    (cancel, canceller): (&AtomicBool, &Mutex<Option<Canceller>>),
    sink: &Sink,
) -> Result<u64, String> {
    let mut engine = open(connection, password, true).map_err(|err| match err {
        OpenError::NeedsPassword => "The password is needed again: run the query first".to_owned(),
        OpenError::Failed(err) => err.to_string(),
    })?;
    *lock(canceller) = Some(engine.canceller());
    let mut progress = |rows| sink(SqlEvent::ExportProgress { window, rows });
    // What the file held stays until the export ends well.
    crate::files::ops::replace_file(file, |out| {
        let mut writer = export::Export::new(out, export::Format::of(file), cancel, &mut progress);
        engine
            .execute(sql, &mut writer)
            .map_err(|err| err.to_string())?;
        writer.finish()
    })
}

pub struct ExportHandle {
    cancel: Arc<AtomicBool>,
    canceller: Arc<Mutex<Option<Canceller>>>,
}

impl std::fmt::Debug for SchemaWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SchemaWorker")
    }
}

impl std::fmt::Debug for ExportHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExportHandle")
    }
}

/// Closing the window stops its export.
impl Drop for ExportHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl ExportHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(cancel) = lock(&self.canceller).clone() {
            spawn("sql-cancel", move || cancel());
        }
    }
}

/// **Test Connection** of the settings.
pub fn start_test(
    request: u64,
    connection: SqlConnection,
    password: Option<SecretBytes>,
    sink: Sink,
) {
    spawn("sql-test", move || {
        let result = match open(&connection, password.as_ref(), true) {
            Ok(mut engine) => engine.version().map_err(|e| e.to_string()),
            Err(OpenError::NeedsPassword) => Err("The server asks for a password".to_owned()),
            Err(OpenError::Failed(err)) => Err(err.to_string()),
        };
        sink(SqlEvent::TestDone {
            request,
            result: result.map(|version| format!("Connected \u{b7} {version}")),
        });
    });
}

// ---------------------------------------------------------------------------
// The state.

enum IoJob {
    Load,
    /// The new list, a password to store and ids whose secrets go.
    Save {
        connections: Vec<SqlConnection>,
        password: Option<(String, SecretBytes)>,
        forget: Vec<String>,
    },
    History {
        window: u64,
        connection: Box<SqlConnection>,
    },
}

/// Exists from the first use of the client until nothing of it is open.
pub struct SqlState {
    pub connections: Vec<SqlConnection>,
    /// `connections.json` has been read.
    pub loaded: bool,
    /// Why **Remember password** cannot be used.
    pub keyring: Option<String>,
    /// Passwords typed this session, per connection id.
    pub passwords: HashMap<String, SecretBytes>,
    workers: HashMap<String, SchemaWorker>,
    io: Sender<IoJob>,
    sink: Sink,
    pub data_dir: PathBuf,
    next_window: u64,
}

impl std::fmt::Debug for IoJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IoJob")
    }
}

impl std::fmt::Debug for SqlState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SqlState")
    }
}

impl SqlState {
    pub fn new(config_dir: PathBuf, data_dir: PathBuf, sink: Sink) -> Self {
        let (io, rx) = channel();
        let events = Arc::clone(&sink);
        let history_dir = data_dir.clone();
        spawn("sql-io", move || {
            serve_io(&rx, &config_dir, &history_dir, &events);
        });
        let state = Self {
            connections: Vec::new(),
            loaded: false,
            keyring: None,
            passwords: HashMap::new(),
            workers: HashMap::new(),
            io,
            sink,
            data_dir,
            next_window: 0,
        };
        let _ = state.io.send(IoJob::Load);
        state
    }

    pub fn sink(&self) -> Sink {
        Arc::clone(&self.sink)
    }

    pub fn next_window(&mut self) -> u64 {
        self.next_window += 1;
        self.next_window
    }

    pub fn connection(&self, id: &str) -> Option<&SqlConnection> {
        self.connections.iter().find(|c| c.id == id)
    }

    /// Writes the list; `password` is stored and `forget` removed from the
    /// keyring.
    pub fn save(
        &mut self,
        connections: Vec<SqlConnection>,
        password: Option<(String, SecretBytes)>,
        forget: Vec<String>,
    ) {
        for id in &forget {
            self.passwords.remove(id);
        }
        self.connections = connections.clone();
        let _ = self.io.send(IoJob::Save {
            connections,
            password,
            forget,
        });
    }

    pub fn load_history(&self, window: u64, connection: SqlConnection) {
        let _ = self.io.send(IoJob::History {
            window,
            connection: Box::new(connection),
        });
    }

    /// Asks for one level of a connection's schema.
    pub fn schema(&mut self, connection: &SqlConnection, path: SchemaPath) {
        let password = self.passwords.get(&connection.id).cloned();
        if let Some(worker) = self.workers.get(&connection.id) {
            let alive = lock(&worker.alive);
            if *alive && worker.tx.send((path.clone(), password.clone())).is_ok() {
                return;
            }
        }
        let worker = schema_worker(connection.clone(), self.sink());
        let _ = worker.tx.send((path, password));
        self.workers.insert(connection.id.clone(), worker);
    }

    /// Closes the tree's connection.
    pub fn disconnect(&mut self, id: &str) {
        self.workers.remove(id);
    }
}

fn serve_io(
    rx: &Receiver<IoJob>,
    config_dir: &std::path::Path,
    data_dir: &std::path::Path,
    sink: &Sink,
) {
    // `connections.json` is there and could not be read.
    let mut unread = false;
    while let Ok(job) = rx.recv() {
        match job {
            IoJob::Load => {
                let loaded = store::load(config_dir);
                unread = loaded.unread;
                sink(SqlEvent::ConnectionsLoaded {
                    connections: loaded.connections,
                    warnings: loaded.warnings,
                    keyring: secret::load("probe").err(),
                });
            }
            IoJob::Save {
                connections,
                password,
                forget,
            } => {
                let saved = if unread {
                    // It would replace connections nobody has seen.
                    Err(format!("{} could not be read", store::FILE))
                } else {
                    store::save(config_dir, &connections)
                };
                if let Err(err) = saved {
                    sink(SqlEvent::Failed(format!(
                        "Cannot save the connections: {err}"
                    )));
                }
                for id in forget {
                    if let Err(err) = secret::delete(&id) {
                        log::warn!("sql: cannot remove a saved password: {err}");
                    }
                }
                if let Some((id, password)) = password
                    && let Err(err) = secret::store(&id, &password)
                {
                    sink(SqlEvent::Failed(format!("Cannot save the password: {err}")));
                }
            }
            IoJob::History { window, connection } => sink(SqlEvent::HistoryLoaded {
                window,
                entries: store::read_history(data_dir, &connection.history_id()),
            }),
        }
    }
}

#[cfg(test)]
mod tests;
