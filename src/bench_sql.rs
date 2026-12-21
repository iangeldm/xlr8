//! `xlr8 --bench sql` (SPEC 37): the generated database, the bench's own
//! connections and its report. The driver is `app/bench_sql_ui.rs`.

use std::io;
use std::path::PathBuf;

use serde::Serialize;

use crate::sql::store::{self, SqlConnection, SqlTarget, SslMode};

const TABLES: usize = 200;
pub const BIG_ROWS: u64 = 1_000_000;
/// Saved connections the panel lists.
const CONNECTIONS: usize = 50;

#[derive(Debug, Clone)]
pub struct SqlBench {
    /// Data folder of this run; `config/` inside it holds the connections.
    pub data_dir: PathBuf,
    /// The generated database: the first connection of the list.
    pub database: PathBuf,
}

impl SqlBench {
    pub fn config_dir(&self) -> PathBuf {
        self.data_dir.join("config")
    }
}

/// Results of `--bench sql`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SqlBenchReport {
    pub idle_rss_bytes: u64,
    pub idle_threads: u32,
    /// From opening the SQL tab to the frame with the connections.
    pub sql_panel_open_ms: f64,
    /// From expanding the 200 table database to the frame with the list.
    pub sql_tree_expand_ms: f64,
    /// `SELECT * FROM big` to the frame with its first rows. The rows are
    /// shown once loaded, so it is also the load of the row limit.
    pub sql_first_rows_ms: f64,
    pub sql_load_10k_ms: f64,
    /// Scrolling the loaded rows from top to bottom.
    pub sql_frame_p99_ms: f64,
    pub sql_result_bytes: u64,
    /// Frames in 10 s with the results in view and nothing changing.
    pub sql_idle_redraws: usize,
    pub sql_export_csv_rows_per_s: f64,
    pub sql_export_peak_rss_delta: i64,
    /// 10 s after closing the panel and the windows, over idle.
    pub sql_rss_after_close_bytes: i64,
    pub sql_threads_after_close: usize,
    /// RSS growth between the second and the tenth open, run and close.
    pub sql_cycles_rss_growth_bytes: i64,
    /// `XLR8_BENCH_PG`: milliseconds of `SELECT generate_series(1, 1000000)`
    /// to its first rows, or `skipped`.
    pub postgres: String,
}

fn database() -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("xlr8-bench-sql");
    let path = dir.join("bench.db");
    let marker = dir.join(".complete");
    if marker.is_file() {
        return Ok(path);
    }
    log::info!("bench: generating {}", path.display());
    std::fs::create_dir_all(&dir)?;
    let _ = std::fs::remove_file(&path);
    let columns: Vec<String> = (0..10).map(|i| format!("c{i} TEXT")).collect();
    let mut script = String::from("BEGIN;");
    for t in 0..TABLES - 1 {
        script.push_str(&format!("CREATE TABLE t{t:03} ({});", columns.join(", ")));
    }
    // 10 columns of about 20 bytes.
    let values: Vec<String> = (0..9)
        .map(|i| format!("printf('%020d', n * {})", i + 1))
        .collect();
    script.push_str(&format!(
        "CREATE TABLE big (id INTEGER PRIMARY KEY, {});\
         WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < {BIG_ROWS}) \
         INSERT INTO big SELECT n, {} FROM r;",
        columns[1..].join(", "),
        values.join(", ")
    ));
    script.push_str("COMMIT;");
    rusqlite::Connection::open(&path)
        .and_then(|db| db.execute_batch(&script))
        .map_err(io::Error::other)?;
    std::fs::write(marker, "")?;
    Ok(path)
}

pub fn prepare() -> io::Result<SqlBench> {
    let database = database()?;
    let data_dir = std::env::temp_dir().join(format!("xlr8-bench-sql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data_dir);
    let bench = SqlBench { data_dir, database };
    let connections: Vec<SqlConnection> = (0..CONNECTIONS)
        .map(|i| SqlConnection {
            id: format!("{i:016x}"),
            name: format!("connection {i:02}"),
            production: i % 10 == 9,
            target: if i % 2 == 0 {
                SqlTarget::Sqlite {
                    path: bench.database.to_string_lossy().into_owned(),
                }
            } else {
                SqlTarget::Postgres {
                    host: "localhost".into(),
                    port: 5432,
                    database: "bench".into(),
                    user: "bench".into(),
                    sslmode: SslMode::Disable,
                    remember_password: false,
                }
            },
        })
        .collect();
    store::save(&bench.config_dir(), &connections).map_err(io::Error::other)?;
    Ok(bench)
}

/// Milliseconds to the row limit of a million row query, as text. Blocking:
/// only the bench, on the machine that asked for it.
pub fn postgres(url: &str) -> Result<String, String> {
    use crate::sql::engine::Engine as _;
    let url = url::Url::parse(url).map_err(|e| e.to_string())?;
    let params = crate::sql::pg::PgParams {
        host: url.host_str().ok_or("no host")?.to_owned(),
        port: url.port().unwrap_or(5432),
        database: url.path().trim_start_matches('/').to_owned(),
        user: url.username().to_owned(),
        sslmode: SslMode::Prefer,
    };
    let password = crate::sql::secret::SecretBytes::new(
        url.password().unwrap_or_default().as_bytes().to_vec(),
    );
    let started = std::time::Instant::now();
    let mut db = crate::sql::pg::Pg::connect(&params, Some(&password), false)
        .map_err(|e| format!("{e:?}"))?;
    let mut rows = crate::sql::result::Collect::new(10_000);
    db.execute("SELECT generate_series(1, 1000000)", &mut rows)
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "{:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    ))
}
