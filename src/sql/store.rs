//! `sql/connections.json` and the query history (SPEC 37). Only `sql-*`
//! threads touch these files, and only once something of the client is open.

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::config::init::write_atomic;

pub const VERSION: u32 = 1;
/// The folder of the client, under the config and the data directories.
pub const DIR: &str = "sql";
pub const FILE: &str = "connections.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SqlConnections {
    pub version: u32,
    #[serde(default)]
    pub connections: Vec<SqlConnection>,
}

impl Default for SqlConnections {
    fn default() -> Self {
        Self {
            version: VERSION,
            connections: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SqlConnection {
    /// 16 hex digits, stable across renames; keyring account and history file.
    pub id: String,
    /// Unique, non-empty.
    pub name: String,
    #[serde(default)]
    pub production: bool,
    #[serde(flatten)]
    pub target: SqlTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "engine", rename_all = "snake_case")]
pub enum SqlTarget {
    Sqlite {
        path: String,
    },
    Postgres {
        host: String,
        #[serde(default = "pg_port")]
        port: u16,
        database: String,
        user: String,
        #[serde(default)]
        sslmode: SslMode,
        #[serde(default)]
        remember_password: bool,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
    VerifyFull,
}

impl SslMode {
    pub const ALL: [Self; 4] = [Self::Disable, Self::Prefer, Self::Require, Self::VerifyFull];

    pub fn label(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyFull => "verify-full",
        }
    }
}

pub fn pg_port() -> u16 {
    5432
}

impl SqlConnection {
    pub fn is_postgres(&self) -> bool {
        matches!(self.target, SqlTarget::Postgres { .. })
    }

    /// The id of its history. A temporary connection has none of its own:
    /// the hash of its path, which reads the disk (not on the UI thread).
    pub fn history_id(&self) -> String {
        match &self.target {
            SqlTarget::Sqlite { path } if self.id.is_empty() => path_id(&expand_home(path)),
            _ => self.id.clone(),
        }
    }

    /// A SQLite file opened from Files, not saved in `connections.json`.
    pub fn temporary(path: &Path) -> Self {
        Self {
            id: String::new(),
            name: path
                .file_name()
                .map_or_else(|| "database".into(), |n| n.to_string_lossy().into_owned()),
            production: false,
            target: SqlTarget::Sqlite {
                path: path.to_string_lossy().into_owned(),
            },
        }
    }

    /// Why the connection cannot be saved, for the form and the loader.
    pub fn problem(&self, others: &[SqlConnection]) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            return Some("Name is required");
        }
        if others
            .iter()
            .any(|o| o.id != self.id && o.name == self.name)
        {
            return Some("Another connection has this name");
        }
        match &self.target {
            SqlTarget::Sqlite { path } if path.trim().is_empty() => Some("Path is required"),
            SqlTarget::Postgres { host, .. } if host.trim().is_empty() => Some("Host is required"),
            SqlTarget::Postgres { port: 0, .. } => Some("Port must be 1\u{2013}65535"),
            SqlTarget::Postgres { user, .. } if user.trim().is_empty() => Some("User is required"),
            _ => None,
        }
    }
}

/// `~` and `~/…` expanded.
pub fn expand_home(path: &str) -> PathBuf {
    let rest = match path.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix(['/', '\\']),
        None => None,
    };
    match (rest, dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// A new connection id.
pub fn new_id() -> String {
    use ring::rand::SecureRandom as _;
    let mut bytes = [0u8; 8];
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        bytes = nanos.to_le_bytes();
    }
    hex(&bytes)
}

/// The id of a temporary connection: the hash of the canonical path.
pub fn path_id(path: &Path) -> String {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let digest = ring::digest::digest(
        &ring::digest::SHA256,
        canonical.to_string_lossy().as_bytes(),
    );
    hex(&digest.as_ref()[..8])
}

fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn file(config_dir: &Path) -> PathBuf {
    config_dir.join(DIR).join(FILE)
}

/// What the file holds and what was wrong with it.
#[derive(Debug, Default)]
pub struct Loaded {
    pub connections: Vec<SqlConnection>,
    pub warnings: Vec<String>,
    /// The file is there and could not be read: it must not be replaced.
    pub unread: bool,
}

/// A missing file is empty; an unreadable one is set aside as `.bad`; an
/// invalid connection is left out and the rest load.
pub fn load(config_dir: &Path) -> Loaded {
    let path = file(config_dir);
    let mut loaded = Loaded::default();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return loaded,
        Err(err) => {
            loaded
                .warnings
                .push(format!("Cannot read {}: {err}", path.display()));
            loaded.unread = true;
            return loaded;
        }
    };
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        connections: Vec<serde_json::Value>,
    }
    let mut bad = path.clone().into_os_string();
    bad.push(".bad");
    let raw: Raw = match serde_json::from_str(&text) {
        Ok(raw) => raw,
        Err(err) => {
            let _ = fs::rename(&path, bad);
            loaded.warnings.push(format!(
                "{FILE} could not be read and was renamed to {FILE}.bad: {err}"
            ));
            return loaded;
        }
    };
    let mut ids = HashSet::new();
    for value in raw.connections {
        let connection: SqlConnection = match serde_json::from_value(value) {
            Ok(connection) => connection,
            Err(err) => {
                loaded
                    .warnings
                    .push(format!("A connection was skipped: {err}"));
                continue;
            }
        };
        let problem = if !valid_id(&connection.id) || !ids.insert(connection.id.clone()) {
            Some("bad or repeated id")
        } else {
            connection.problem(&loaded.connections)
        };
        match problem {
            Some(problem) => loaded.warnings.push(format!(
                "Connection \u{201c}{}\u{201d} was skipped: {problem}",
                connection.name
            )),
            None => loaded.connections.push(connection),
        }
    }
    if !loaded.warnings.is_empty() {
        // The next save writes only the ones that loaded.
        let _ = fs::copy(&path, bad);
    }
    loaded
}

pub fn save(config_dir: &Path, connections: &[SqlConnection]) -> Result<(), String> {
    let path = file(config_dir);
    let data = SqlConnections {
        version: VERSION,
        connections: connections.to_vec(),
    };
    let text = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// History

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub sql: String,
    pub at: SystemTime,
    pub duration_ms: u64,
    /// Returned or affected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// First line only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What the history keeps instead of a statement with a password.
pub const REDACTED: &str = "statement not saved (contains a password)";
/// The most the history list shows.
pub const HISTORY_SHOWN: usize = 1_000;

pub fn history_file(data_dir: &Path, id: &str) -> PathBuf {
    data_dir
        .join(DIR)
        .join("history")
        .join(format!("{id}.jsonl"))
}

/// One connection's history file, appended to by its thread.
#[derive(Debug)]
pub struct History {
    path: PathBuf,
    /// Lines in the file; counted once, on the first write.
    lines: Option<usize>,
}

impl History {
    pub fn new(data_dir: &Path, id: &str) -> Self {
        Self {
            path: history_file(data_dir, id),
            lines: None,
        }
    }

    /// Appends `entry`; rewrites the file once it is 10 % over `limit`.
    pub fn append(&mut self, mut entry: HistoryEntry, limit: usize) -> std::io::Result<()> {
        if limit == 0 {
            return Ok(());
        }
        if super::split::mentions_password(&entry.sql) {
            entry.sql = REDACTED.to_owned();
            // The error of the engine may quote the statement.
            entry.error = None;
        }
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let lines = match self.lines {
            Some(lines) => lines,
            None => fs::read(&self.path).map_or(0, |b| b.iter().filter(|&&b| b == b'\n').count()),
        };
        let mut line = serde_json::to_vec(&entry)?;
        line.push(b'\n');
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?
            .write_all(&line)?;
        let lines = lines + 1;
        self.lines = Some(lines);
        if lines > limit + limit / 10 {
            let text = fs::read_to_string(&self.path)?;
            let kept: Vec<&str> = text.lines().skip(lines - limit).collect();
            let mut out = kept.join("\n");
            out.push('\n');
            write_atomic(&self.path, out.as_bytes())?;
            self.lines = Some(limit);
        }
        Ok(())
    }
}

/// The newest entries first; unreadable lines are skipped.
pub fn read_history(data_dir: &Path, id: &str) -> Vec<HistoryEntry> {
    let Ok(text) = fs::read_to_string(history_file(data_dir, id)) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str(line).ok())
        .take(HISTORY_SHOWN)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlr8-sql-{tag}-{}", new_id()));
        fs::create_dir_all(dir.join(DIR)).expect("dir");
        dir
    }

    fn pg(id: &str, name: &str, port: u16) -> String {
        format!(
            r#"{{"id":"{id}","name":"{name}","engine":"postgres","host":"h","port":{port},
                "database":"d","user":"u"}}"#
        )
    }

    #[test]
    fn invalid_connections_are_skipped_and_the_rest_load() {
        let dir = temp("load");
        let list = [
            pg("0000000000000001", "a", 5432),
            pg("0000000000000002", "a", 5432),
            pg("0000000000000003", "b", 0),
            pg("xx", "c", 1),
            pg("0000000000000004", "", 1),
            pg("0000000000000005", "d", 1),
        ]
        .join(",");
        fs::write(
            file(&dir),
            format!(r#"{{"version":1,"connections":[{list}]}}"#),
        )
        .expect("write");
        let loaded = load(&dir);
        let names: Vec<_> = loaded.connections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["a", "d"]);
        assert_eq!(loaded.warnings.len(), 4);
        // The next save drops the skipped ones: a copy keeps them.
        let bad = dir.join(DIR).join("connections.json.bad");
        assert!(fs::read_to_string(bad).is_ok_and(|t| t.contains("\"xx\"")));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_says_so() {
        let dir = temp("unread");
        assert!(!load(&dir).unread, "a missing file is just empty");
        // A folder cannot be read as a file.
        fs::create_dir_all(file(&dir)).expect("folder");
        assert!(load(&dir).unread);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_file_is_set_aside_and_saving_round_trips() {
        let dir = temp("bad");
        fs::write(file(&dir), "{nope").expect("write");
        let loaded = load(&dir);
        assert!(loaded.connections.is_empty());
        assert!(dir.join(DIR).join("connections.json.bad").exists());
        let saved = vec![SqlConnection {
            id: new_id(),
            name: "local".into(),
            production: true,
            target: SqlTarget::Sqlite {
                path: "~/a.db".into(),
            },
        }];
        save(&dir, &saved).expect("save");
        assert_eq!(load(&dir).connections, saved);
        let text = fs::read_to_string(file(&dir)).expect("read");
        assert!(text.contains(r#""engine": "sqlite""#));
        assert!(!dir.join(DIR).join("connections.json.tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn history_is_trimmed_and_hides_passwords() {
        let dir = temp("history");
        let mut history = History::new(&dir, "abc");
        let entry = |sql: &str| HistoryEntry {
            sql: sql.into(),
            at: SystemTime::now(),
            duration_ms: 1,
            rows: Some(1),
            error: None,
        };
        for i in 0..25 {
            history
                .append(entry(&format!("select {i}")), 10)
                .expect("append");
            let lines = fs::read_to_string(history_file(&dir, "abc"))
                .expect("read")
                .lines()
                .count();
            assert!(lines <= 11, "{lines}");
        }
        history
            .append(entry("ALTER ROLE x PASSWORD 'y'"), 10)
            .expect("append");
        let read = read_history(&dir, "abc");
        assert_eq!(read[0].sql, REDACTED);
        assert_eq!(read[1].sql, "select 24");
        assert!(
            !fs::read_to_string(history_file(&dir, "abc"))
                .expect("read")
                .contains("'y'")
        );
        let _ = fs::remove_dir_all(dir);
    }
}
