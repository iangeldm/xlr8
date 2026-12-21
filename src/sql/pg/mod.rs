//! PostgreSQL (SPEC 37): protocol 3.0 with the simple query flow only, in
//! text format, blocking, one connection per thread.

pub mod auth;
pub mod tls;
pub mod types;
pub mod wire;

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::sql::engine::{Canceller, Engine, ItemKind, SchemaItem, SchemaPath};
use crate::sql::result::{Cell, Collect, Column, DbError, Executed, Flow, RowSink};
use crate::sql::secret::SecretBytes;
use crate::sql::store::SslMode;

/// Connecting and authenticating.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a waiting read looks at the cancel flag.
const POLL: Duration = Duration::from_millis(100);
/// How long a cancelled query may take to answer before the connection is
/// taken for dead (the network is gone).
const CANCEL_GRACE: Duration = Duration::from_secs(5);
/// Most rows a level of the schema tree lists.
const SCHEMA_ROWS: usize = 10_000;

#[derive(Debug, Clone)]
pub struct PgParams {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub sslmode: SslMode,
}

/// Why a connection did not open.
#[derive(Debug)]
pub enum ConnectError {
    /// The server asks for a password and none was given.
    NeedsPassword,
    Failed(DbError),
}

impl From<DbError> for ConnectError {
    fn from(err: DbError) -> Self {
        Self::Failed(err)
    }
}

pub struct Pg {
    stream: tls::Stream,
    /// Bytes received and not yet consumed: `inbox[start..]`.
    inbox: Vec<u8>,
    start: usize,
    address: SocketAddr,
    /// `BackendKeyData`, for `CancelRequest`.
    process: u32,
    secret: u32,
    server_version: String,
    /// `ReadyForQuery`'s status: idle, in a transaction or failed.
    status: u8,
    cancelled: Arc<AtomicBool>,
    /// While connecting.
    deadline: Option<Instant>,
}

fn lost(err: impl std::fmt::Display) -> DbError {
    DbError::lost(format!("Connection lost: {err}"))
}

fn connect_tcp(host: &str, port: u16) -> Result<(TcpStream, SocketAddr), DbError> {
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|err| DbError::new(format!("Cannot resolve {host}: {err}")))?;
    let mut last = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(socket) => {
                let _ = socket.set_nodelay(true);
                let _ = socket.set_read_timeout(Some(CONNECT_TIMEOUT));
                let _ = socket.set_write_timeout(Some(CONNECT_TIMEOUT));
                return Ok((socket, address));
            }
            Err(err) => last = Some(err),
        }
    }
    Err(DbError::new(match last {
        Some(err) => format!("Cannot connect to {host}:{port}: {err}"),
        None => format!("No address for {host}"),
    }))
}

/// Sends `CancelRequest` on a connection of its own and waits until the
/// server closes it, so it cannot reach the next query.
fn send_cancel(address: SocketAddr, process: u32, secret: u32) -> io::Result<()> {
    let mut socket = TcpStream::connect_timeout(&address, CANCEL_GRACE)?;
    socket.set_read_timeout(Some(CANCEL_GRACE))?;
    socket.write_all(&wire::cancel_request(process, secret))?;
    let mut end = [0];
    let _ = socket.read(&mut end);
    Ok(())
}

fn text(value: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(value)
}

fn literal(value: &str) -> String {
    // `E''` reads the same whatever `standard_conforming_strings` says.
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

impl Pg {
    pub fn connect(
        params: &PgParams,
        password: Option<&SecretBytes>,
        read_only: bool,
    ) -> Result<Self, ConnectError> {
        let (socket, address) = connect_tcp(&params.host, params.port)?;
        let stream = tls::negotiate(socket, &params.host, params.sslmode).map_err(DbError::new)?;
        let mut pg = Self {
            stream,
            inbox: Vec::new(),
            start: 0,
            address,
            process: 0,
            secret: 0,
            server_version: String::new(),
            status: b'I',
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Some(Instant::now() + CONNECT_TIMEOUT),
        };
        let database = if params.database.is_empty() {
            &params.user
        } else {
            &params.database
        };
        pg.send(&wire::startup(&params.user, database))?;
        pg.authenticate(&params.user, password)?;
        pg.deadline = None;
        let _ = pg.stream.socket().set_read_timeout(Some(POLL));
        if read_only {
            pg.run("SET default_transaction_read_only = on")?;
        }
        Ok(pg)
    }

    fn send(&mut self, message: &[u8]) -> Result<(), DbError> {
        self.stream
            .write_all(message)
            .and_then(|()| self.stream.flush())
            .map_err(lost)
    }

    /// The next message: its tag and where its body is in `inbox`.
    fn receive(&mut self) -> Result<(u8, std::ops::Range<usize>), DbError> {
        let mut cancelled_at = None;
        loop {
            let pending = &self.inbox[self.start..];
            let mut need = 5;
            if pending.len() >= 5 {
                let len = u32::from_be_bytes([pending[1], pending[2], pending[3], pending[4]]);
                let len = len as usize;
                if !(4..=wire::MAX_MESSAGE).contains(&len) {
                    return Err(lost("invalid message from the server"));
                }
                need = len + 1;
                if pending.len() >= need {
                    let tag = pending[0];
                    let body = self.start + 5..self.start + need;
                    self.start += need;
                    return Ok((tag, body));
                }
            }
            // Drop what was consumed, then read more.
            if self.start > 0 {
                self.inbox.drain(..self.start);
                self.start = 0;
                // A huge row must not keep its memory.
                if self.inbox.capacity() > 1 << 20 && need < 1 << 16 {
                    self.inbox.shrink_to(1 << 16);
                }
            }
            let filled = self.inbox.len();
            self.inbox
                .resize(filled + (need - filled).max(16 * 1024), 0);
            let read = self.stream.read(&mut self.inbox[filled..]);
            self.inbox
                .truncate(filled + read.as_ref().map_or(0, |&n| n));
            match read {
                Ok(0) => return Err(lost("the server closed the connection")),
                Ok(_) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    let now = Instant::now();
                    if self.deadline.is_some_and(|d| now >= d) {
                        return Err(DbError::new("Connection timed out"));
                    }
                    if self.cancelled.load(Ordering::Relaxed)
                        && now - *cancelled_at.get_or_insert(now) >= CANCEL_GRACE
                    {
                        return Err(lost("the server does not answer"));
                    }
                }
                Err(err) => return Err(lost(err)),
            }
        }
    }

    fn authenticate(
        &mut self,
        user: &str,
        password: Option<&SecretBytes>,
    ) -> Result<(), ConnectError> {
        let mut scram = None;
        loop {
            let (tag, body) = self.receive()?;
            let body = &self.inbox[body];
            match tag {
                b'R' => {
                    let mut body = wire::Body(body);
                    let method = body.u32().ok_or_else(|| lost("bad authentication"))?;
                    match method {
                        0 => {}
                        3 => {
                            if !self.stream.is_encrypted() {
                                return Err(DbError::new(
                                    "Server asks for a cleartext password over an unencrypted \
                                     connection",
                                )
                                .into());
                            }
                            let password = password.ok_or(ConnectError::NeedsPassword)?;
                            let message = wire::password(password.expose());
                            self.send_secret(message)?;
                        }
                        5 => {
                            let salt = body.u32().ok_or_else(|| lost("bad MD5 salt"))?;
                            let password = password.ok_or(ConnectError::NeedsPassword)?;
                            let hashed =
                                auth::md5_password(user, password.expose(), salt.to_be_bytes());
                            self.send(&wire::password(hashed.as_bytes()))?;
                        }
                        10 => {
                            let offered =
                                std::iter::from_fn(|| body.str().filter(|m| !m.is_empty()))
                                    .any(|m| m == "SCRAM-SHA-256");
                            if !offered {
                                return Err(DbError::new(
                                    "The server offers no supported SASL mechanism",
                                )
                                .into());
                            }
                            if password.is_none() {
                                return Err(ConnectError::NeedsPassword);
                            }
                            let (exchange, first) =
                                auth::Scram::new("", auth::Scram::nonce().map_err(DbError::new)?);
                            scram = Some(exchange);
                            self.send(&wire::sasl_initial("SCRAM-SHA-256", first.as_bytes()))?;
                        }
                        11 | 12 => {
                            let message = text(body.rest()).into_owned();
                            let (Some(scram), Some(password)) = (scram.as_mut(), password) else {
                                return Err(lost("unexpected SASL message").into());
                            };
                            if method == 11 {
                                let reply = scram
                                    .respond(&message, password.expose())
                                    .map_err(DbError::new)?;
                                self.send(&wire::sasl_response(reply.as_bytes()))?;
                            } else {
                                scram.verify(&message).map_err(DbError::new)?;
                            }
                        }
                        _ => {
                            return Err(DbError::new(
                                "The server's authentication method is not supported",
                            )
                            .into());
                        }
                    }
                }
                b'K' => {
                    let mut body = wire::Body(body);
                    self.process = body.u32().unwrap_or_default();
                    self.secret = body.u32().unwrap_or_default();
                }
                b'S' => self.parameter(body.to_vec()),
                b'E' => return Err(to_error(wire::server_error(body)).into()),
                b'Z' => {
                    self.status = body.first().copied().unwrap_or(b'I');
                    return Ok(());
                }
                b'N' => log::debug!("sql: {}", wire::server_error(body).message),
                _ => {}
            }
        }
    }

    /// Sends a message holding the password and wipes it.
    fn send_secret(&mut self, message: Vec<u8>) -> Result<(), DbError> {
        let message = SecretBytes::new(message);
        self.send(message.expose())
    }

    fn parameter(&mut self, body: Vec<u8>) {
        let mut body = wire::Body(&body);
        if let (Some("server_version"), Some(value)) = (body.str(), body.str()) {
            self.server_version = value.to_owned();
        }
    }

    /// A statement of our own, whose rows do not matter.
    fn run(&mut self, sql: &str) -> Result<(), DbError> {
        self.execute(sql, &mut Collect::new(0)).map(|_| ())
    }

    fn rows(&mut self, sql: &str) -> Result<Collect, DbError> {
        let mut collect = Collect::new(SCHEMA_ROWS);
        self.execute(sql, &mut collect)?;
        Ok(collect)
    }
}

fn to_error(error: wire::ServerError) -> DbError {
    DbError {
        // `57P01`… the server is closing this connection.
        lost: error.code.starts_with("57P"),
        message: error.message,
        code: (!error.code.is_empty()).then_some(error.code),
        position: error.position,
    }
}

const COPY_UNSUPPORTED: &str = "COPY is not supported";

impl Engine for Pg {
    fn execute(&mut self, sql: &str, sink: &mut dyn RowSink) -> Result<Executed, DbError> {
        self.cancelled.store(false, Ordering::Relaxed);
        // Cancelling inside a transaction would abort it: read it all then.
        let may_cancel = self.status == b'I' && crate::sql::split::is_plain_read(sql);
        self.send(&wire::query(sql))?;
        let mut oids: Vec<u32> = Vec::new();
        let mut executed = Executed::default();
        let mut failure: Option<DbError> = None;
        let mut stopped = false;
        let mut stopped_by_us = false;
        loop {
            let (tag, body) = self.receive()?;
            match tag {
                b'T' => {
                    let columns = wire::row_description(&self.inbox[body])
                        .ok_or_else(|| lost("bad row description"))?;
                    oids = columns.iter().map(|c| c.1).collect();
                    let columns = columns
                        .into_iter()
                        .map(|(name, oid)| Column {
                            name,
                            type_name: types::name(oid).into_owned(),
                        })
                        .collect();
                    if let Err(err) = sink.columns(columns) {
                        failure = Some(DbError::new(err));
                        stopped = true;
                    }
                }
                b'D' if !stopped => {
                    let row = &self.inbox[body];
                    let mut body = wire::Body(row);
                    let count = usize::from(body.u16().unwrap_or_default());
                    let values: Vec<Option<&[u8]>> = (0..count)
                        .map(|_| body.value())
                        .collect::<Option<_>>()
                        .ok_or_else(|| lost("bad data row"))?;
                    let texts: Vec<_> = values.iter().map(|v| v.map(text)).collect();
                    let blobs: Vec<Option<Vec<u8>>> = texts
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            (oids.get(i) == Some(&types::BYTEA))
                                .then(|| t.as_deref().and_then(types::bytea))
                                .flatten()
                        })
                        .collect();
                    let cells: Vec<Cell<'_>> = texts
                        .iter()
                        .enumerate()
                        .map(|(i, t)| match (&blobs[i], t) {
                            (Some(bytes), _) => Cell::Blob(bytes),
                            (None, None) => Cell::Null,
                            (None, Some(t))
                                if oids.get(i).is_some_and(|&o| types::is_number(o)) =>
                            {
                                Cell::Number(t)
                            }
                            (None, Some(t)) => Cell::Text(t),
                        })
                        .collect();
                    match sink.row(&cells) {
                        Ok(Flow::More) => {}
                        Ok(Flow::Stop) => {
                            stopped = true;
                            if may_cancel {
                                stopped_by_us = true;
                                let _ = send_cancel(self.address, self.process, self.secret);
                            }
                        }
                        Err(err) => {
                            failure = Some(DbError::new(err));
                            stopped = true;
                            stopped_by_us = true;
                            let _ = send_cancel(self.address, self.process, self.secret);
                        }
                    }
                }
                b'C' => {
                    let tag = wire::Body(&self.inbox[body])
                        .str()
                        .unwrap_or_default()
                        .to_owned();
                    executed.affected = wire::affected(&tag);
                }
                b'E' => {
                    let error = to_error(wire::server_error(&self.inbox[body]));
                    // Our own cancel is not an error of the query.
                    let ours = stopped_by_us && error.code.as_deref() == Some("57014");
                    if !ours {
                        let fatal = error.lost;
                        failure.get_or_insert(error);
                        if fatal {
                            break;
                        }
                    }
                }
                b'Z' => {
                    self.status = self.inbox[body].first().copied().unwrap_or(b'I');
                    break;
                }
                b'G' => {
                    failure = Some(DbError::new(COPY_UNSUPPORTED));
                    self.send(&wire::copy_fail(COPY_UNSUPPORTED))?;
                }
                b'H' | b'W' => failure = Some(DbError::new(COPY_UNSUPPORTED)),
                b'S' => {
                    let body = self.inbox[body].to_vec();
                    self.parameter(body);
                }
                b'N' => log::debug!("sql: {}", wire::server_error(&self.inbox[body]).message),
                // `EmptyQueryResponse`, notifications, copy data.
                _ => {}
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(executed),
        }
    }

    fn in_transaction(&self) -> bool {
        self.status != b'I'
    }

    fn unlock_writes(&mut self) -> Result<(), DbError> {
        self.run("SET default_transaction_read_only = off")
    }

    fn schema(&mut self, path: &SchemaPath) -> Result<Vec<SchemaItem>, DbError> {
        let items = match path {
            SchemaPath::Root => {
                let found = self.rows(
                    "SELECT nspname FROM pg_catalog.pg_namespace \
                     WHERE nspname NOT LIKE 'pg\\_toast%' AND nspname NOT LIKE 'pg\\_temp%' \
                     ORDER BY nspname",
                )?;
                (0..found.set.rows())
                    .filter_map(|r| found.set.cell(r, 0))
                    .map(|name| {
                        let kind = if matches!(name, "pg_catalog" | "information_schema") {
                            ItemKind::SystemSchema
                        } else {
                            ItemKind::Schema
                        };
                        SchemaItem::new(name, kind)
                    })
                    .collect()
            }
            SchemaPath::Schema(schema) => {
                let found = self.rows(&format!(
                    "SELECT c.relname, c.relkind FROM pg_catalog.pg_class c \
                     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = {} AND c.relkind IN ('r','p','f','v','m') \
                     ORDER BY c.relname",
                    literal(schema)
                ))?;
                (0..found.set.rows())
                    .filter_map(|r| Some((found.set.cell(r, 0)?, found.set.cell(r, 1)?)))
                    .map(|(name, kind)| {
                        let kind = if matches!(kind, "v" | "m") {
                            ItemKind::View
                        } else {
                            ItemKind::Table
                        };
                        SchemaItem::new(name, kind)
                    })
                    .collect()
            }
            SchemaPath::Table { schema, name } => {
                let found = self.rows(&format!(
                    "SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod), \
                     a.attnotnull, coalesce(a.attnum = ANY(i.indkey), false) \
                     FROM pg_catalog.pg_attribute a \
                     JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
                     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                     LEFT JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND i.indisprimary \
                     WHERE n.nspname = {} AND c.relname = {} \
                     AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
                    literal(schema.as_deref().unwrap_or("public")),
                    literal(name)
                ))?;
                let set = &found.set;
                (0..set.rows())
                    .map(|r| {
                        let mut item =
                            SchemaItem::new(set.cell(r, 0).unwrap_or_default(), ItemKind::Column);
                        item.type_name = set.cell(r, 1).unwrap_or_default().to_owned();
                        item.not_null = set.cell(r, 2) == Some("t");
                        item.primary_key = set.cell(r, 3) == Some("t");
                        item
                    })
                    .collect()
            }
        };
        Ok(items)
    }

    fn version(&mut self) -> Result<String, DbError> {
        // `16.2 (Debian 16.2-1)` shows as `16.2`.
        let version = self.server_version.split(' ').next().unwrap_or_default();
        Ok(format!("PostgreSQL {version}"))
    }

    fn canceller(&self) -> Canceller {
        let (address, process, secret) = (self.address, self.process, self.secret);
        let cancelled = Arc::clone(&self.cancelled);
        Arc::new(move || {
            cancelled.store(true, Ordering::Relaxed);
            if let Err(err) = send_cancel(address, process, secret) {
                log::warn!("sql: cannot cancel: {err}");
            }
        })
    }
}

impl Drop for Pg {
    fn drop(&mut self) {
        // The server rolls back an open transaction.
        let _ = self.stream.write_all(&wire::terminate());
    }
}

#[cfg(test)]
mod tests;
