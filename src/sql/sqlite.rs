//! SQLite (SPEC 37) through `rusqlite`, one connection per thread. Read-only
//! is the engine's: the file is opened read-only and `query_only` is set.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};

use super::engine::{Canceller, Engine, ItemKind, SchemaItem, SchemaPath};
use super::result::{Cell, Column, DbError, Executed, Flow, RowSink};

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Sqlite {
    conn: Connection,
    path: PathBuf,
    read_only: bool,
}

fn error(err: rusqlite::Error) -> DbError {
    // The engine's own words, without rusqlite's wrapping.
    let message = match &err {
        rusqlite::Error::SqliteFailure(_, Some(message)) => message.clone(),
        other => other.to_string(),
    };
    DbError::new(message)
}

fn open(path: &Path, read_only: bool) -> Result<Connection, DbError> {
    let mode = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn =
        Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(error)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(error)?;
    if read_only {
        conn.execute_batch("PRAGMA query_only = 1").map_err(error)?;
    }
    // Reads the header: «file is not a database» shows now.
    conn.query_row("PRAGMA schema_version", [], |_| Ok(()))
        .map_err(error)?;
    Ok(conn)
}

impl Sqlite {
    /// Opens an existing database; it never creates the file.
    pub fn open(path: &Path, read_only: bool) -> Result<Self, DbError> {
        Ok(Self {
            conn: open(path, read_only)?,
            path: path.to_owned(),
            read_only,
        })
    }

    fn names(&self, sql: &str) -> Result<Vec<SchemaItem>, DbError> {
        let mut statement = self.conn.prepare(sql).map_err(error)?;
        let mut rows = statement.query([]).map_err(error)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().map_err(error)? {
            let name: String = row.get(0).map_err(error)?;
            let kind: String = row.get(1).map_err(error)?;
            let kind = if kind == "view" {
                ItemKind::View
            } else {
                ItemKind::Table
            };
            found.push(SchemaItem::new(name, kind));
        }
        Ok(found)
    }

    fn columns(&self, table: &str) -> Result<Vec<SchemaItem>, DbError> {
        let mut statement = self
            .conn
            .prepare("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1)")
            .map_err(error)?;
        let mut rows = statement.query([table]).map_err(error)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().map_err(error)? {
            let mut item =
                SchemaItem::new(row.get::<_, String>(0).map_err(error)?, ItemKind::Column);
            item.type_name = row.get(1).map_err(error)?;
            item.not_null = row.get::<_, i64>(2).map_err(error)? != 0;
            item.primary_key = row.get::<_, i64>(3).map_err(error)? != 0;
            found.push(item);
        }
        Ok(found)
    }
}

impl Engine for Sqlite {
    fn execute(&mut self, sql: &str, sink: &mut dyn RowSink) -> Result<Executed, DbError> {
        let before = self.conn.total_changes();
        let mut statement = self.conn.prepare(sql).map_err(error)?;
        let count = statement.column_count();
        if count == 0 {
            statement.raw_execute().map_err(error)?;
            drop(statement);
            // DDL and transaction control change no rows: just «OK».
            let changed = self.conn.total_changes() != before;
            return Ok(Executed {
                affected: changed.then(|| self.conn.changes()),
            });
        }
        let columns: Vec<Column> = statement
            .columns()
            .iter()
            .map(|c| Column {
                name: c.name().to_owned(),
                type_name: c.decl_type().unwrap_or_default().to_owned(),
            })
            .collect();
        sink.columns(columns)?;
        let mut rows = statement.raw_query();
        // Reused between rows: the text of the numbers.
        let mut numbers = vec![String::new(); count];
        // Text that is not UTF-8, which SQLite allows: shown with `U+FFFD`.
        let mut repaired = vec![String::new(); count];
        while let Some(row) = rows.next().map_err(error)? {
            for (i, (number, fixed)) in numbers.iter_mut().zip(&mut repaired).enumerate() {
                number.clear();
                fixed.clear();
                use std::fmt::Write as _;
                match row.get_ref(i).map_err(error)? {
                    ValueRef::Integer(n) => {
                        let _ = write!(number, "{n}");
                    }
                    ValueRef::Real(n) => {
                        let _ = write!(number, "{n:?}");
                    }
                    ValueRef::Text(t) if std::str::from_utf8(t).is_err() => {
                        fixed.push_str(&String::from_utf8_lossy(t));
                    }
                    _ => {}
                }
            }
            let mut cells = Vec::with_capacity(count);
            for i in 0..count {
                cells.push(match row.get_ref(i).map_err(error)? {
                    ValueRef::Null => Cell::Null,
                    ValueRef::Integer(_) | ValueRef::Real(_) => Cell::Number(&numbers[i]),
                    ValueRef::Text(t) => Cell::Text(std::str::from_utf8(t).unwrap_or(&repaired[i])),
                    ValueRef::Blob(bytes) => Cell::Blob(bytes),
                });
            }
            if sink.row(&cells)? == Flow::Stop {
                break;
            }
        }
        Ok(Executed::default())
    }

    fn in_transaction(&self) -> bool {
        !self.conn.is_autocommit()
    }

    fn unlock_writes(&mut self) -> Result<(), DbError> {
        if self.read_only {
            self.conn = open(&self.path, false)?;
            self.read_only = false;
        }
        Ok(())
    }

    fn schema(&mut self, path: &SchemaPath) -> Result<Vec<SchemaItem>, DbError> {
        match path {
            SchemaPath::Root | SchemaPath::Schema(_) => self.names(
                "SELECT name, type FROM sqlite_master \
                 WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
                 ORDER BY name COLLATE NOCASE",
            ),
            SchemaPath::Table { name, .. } => self.columns(name),
        }
    }

    fn version(&mut self) -> Result<String, DbError> {
        Ok(format!("SQLite {}", rusqlite::version()))
    }

    fn canceller(&self) -> Canceller {
        let handle = self.conn.get_interrupt_handle();
        Arc::new(move || handle.interrupt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::result::Collect;

    /// A database file in a temp folder of its own, removed on drop.
    struct Db(PathBuf);

    impl Db {
        fn new(tag: &str, script: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("xlr8-sqlite-{tag}-{}", crate::sql::store::new_id()));
            std::fs::create_dir_all(&dir).expect("dir");
            let path = dir.join("t.db");
            Connection::open(&path)
                .expect("create")
                .execute_batch(script)
                .expect("script");
            Self(path)
        }
    }

    impl Drop for Db {
        fn drop(&mut self) {
            if let Some(dir) = self.0.parent() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    fn query(db: &mut Sqlite, sql: &str, max: usize) -> Result<Collect, DbError> {
        let mut collect = Collect::new(max);
        db.execute(sql, &mut collect)?;
        Ok(collect)
    }

    const SCRIPT: &str = "
        CREATE TABLE a (id INTEGER PRIMARY KEY, name TEXT NOT NULL, data BLOB, x REAL);
        INSERT INTO a VALUES (1, 'ñandú', x'0102', 1.0), (2, 'NULL', NULL, NULL);
        CREATE VIEW v AS SELECT name FROM a;";

    #[test]
    fn values_nulls_blobs_and_the_limit() {
        let file = Db::new("values", SCRIPT);
        let mut db = Sqlite::open(&file.0, false).expect("open");
        let got = query(&mut db, "SELECT * FROM a ORDER BY id", 10).expect("select");
        assert_eq!(got.set.columns[1].type_name, "TEXT");
        assert_eq!(got.set.cell(0, 1), Some("ñandú"));
        assert_eq!(got.set.cell(0, 2), Some("<blob 2 bytes>"));
        assert_eq!(got.set.cell(0, 3), Some("1.0"));
        assert_eq!(got.set.cell(1, 1), Some("NULL"));
        assert_eq!(got.set.cell(1, 2), None);
        let got = query(&mut db, "SELECT * FROM a", 1).expect("select");
        assert!(got.set.truncated);
        assert_eq!(got.set.rows(), 1);
        let done = db
            .execute("UPDATE a SET x = 2", &mut Collect::new(1))
            .expect("update");
        assert_eq!(done.affected, Some(2));
        let done = db
            .execute("CREATE TABLE b (n)", &mut Collect::new(1))
            .expect("create");
        assert_eq!(done.affected, None);
    }

    #[test]
    fn schema_and_columns() {
        let file = Db::new("schema", SCRIPT);
        let mut db = Sqlite::open(&file.0, false).expect("open");
        let root = db.schema(&SchemaPath::Root).expect("root");
        assert_eq!(
            root.iter()
                .map(|i| (i.name.as_str(), i.kind))
                .collect::<Vec<_>>(),
            [("a", ItemKind::Table), ("v", ItemKind::View)]
        );
        let columns = db
            .schema(&SchemaPath::Table {
                schema: None,
                name: "a".into(),
            })
            .expect("columns");
        assert!(columns[0].primary_key);
        assert!(columns[1].not_null);
        assert_eq!(columns[1].type_name, "TEXT");
    }

    #[test]
    fn production_is_read_only_until_unlocked() {
        let file = Db::new("readonly", SCRIPT);
        let mut db = Sqlite::open(&file.0, true).expect("open");
        for sql in [
            "INSERT INTO a (name) VALUES ('x')",
            "UPDATE a SET name = 'x'",
            "DELETE FROM a",
            "CREATE TABLE c (n)",
        ] {
            let err = db.execute(sql, &mut Collect::new(1)).expect_err(sql);
            assert!(err.message.contains("readonly"), "{sql}: {err}");
        }
        db.unlock_writes().expect("unlock");
        db.execute("DELETE FROM a", &mut Collect::new(1))
            .expect("delete");
        assert!(!db.in_transaction());
        db.execute("BEGIN", &mut Collect::new(1)).expect("begin");
        assert!(db.in_transaction());
    }

    #[test]
    fn interrupt_stops_a_query() {
        let file = Db::new("interrupt", SCRIPT);
        let mut db = Sqlite::open(&file.0, false).expect("open");
        let cancel = db.canceller();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            cancel();
        });
        let endless = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) \
                       SELECT count(*) FROM r";
        let err = query(&mut db, endless, 1).expect_err("interrupted");
        assert!(err.message.contains("interrupted"), "{err}");
        thread.join().expect("join");
    }

    #[test]
    fn not_a_database_and_missing_files() {
        let file = Db::new("bad", SCRIPT);
        let bad = file.0.with_file_name("bad.db");
        std::fs::write(&bad, "this is not a database at all, only text".repeat(10)).expect("write");
        let err = Sqlite::open(&bad, false).err().expect("error");
        assert!(err.message.contains("not a database"), "{err}");
        let missing = file.0.with_file_name("missing.db");
        assert!(Sqlite::open(&missing, false).is_err());
        assert!(!missing.exists(), "never created");
    }
}
