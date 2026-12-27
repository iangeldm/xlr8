//! `xlr8 --bench extensions` (SPEC 42): what each extension is used on, and
//! the report. The driver is `app/bench_extensions_ui.rs`.

use std::io::{self, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;

use crate::api::http::read_request;
use crate::bench_api::{self, ApiBench};
#[cfg(feature = "sql")]
use crate::bench_sql::{self, SqlBench};

/// Times each extension is turned on, used and turned off again after the
/// samples.
pub const CYCLES: usize = 10;

#[derive(Debug, Clone)]
pub struct ExtensionsBench {
    pub api: ApiBench,
    #[cfg(feature = "sql")]
    pub sql: SqlBench,
    /// A local page.
    pub page: String,
    /// Requests it has answered.
    pub page_requests: Arc<AtomicUsize>,
    /// A folder with [`RUST_FILE`] and [`SCRIPT_FILE`], in the data folder.
    pub project: PathBuf,
}

/// For `rust-analyzer`.
pub const RUST_FILE: &str = "src/main.rs";
/// For Biome, which complains about it.
pub const SCRIPT_FILE: &str = "app.js";

/// What xlr8 holds at one moment, and what it did in the seconds before.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Sample {
    pub rss_bytes: u64,
    pub threads: u32,
    /// The ones that the extension started.
    pub own_threads: u32,
    pub processes: usize,
    pub processes_rss_bytes: u64,
    /// Of one core.
    pub cpu_pct: f64,
    pub redraws: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExtensionReport {
    pub key: &'static str,
    pub off: Sample,
    pub on_unused: Sample,
    /// `null` if it could not be used: [`Self::missing`] says why.
    pub in_use: Option<Sample>,
    /// The browser, with its panel closed.
    pub panel_closed: Option<Sample>,
    /// Whether the page was asked for again when the panel opened.
    pub page_reloaded: Option<bool>,
    pub off_again: Sample,
    /// After each cycle.
    pub cycles_rss_bytes: Vec<u64>,
    /// Between the second and the last cycle.
    pub cycles_rss_growth_bytes: Option<i64>,
    /// The program that is not installed, or what did not answer.
    pub missing: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExtensionsBenchReport {
    pub extensions: Vec<ExtensionReport>,
}

/// Serves the page on a free local port.
fn serve_page(requests: Arc<AtomicUsize>) -> io::Result<String> {
    const PAGE: &str = "<!doctype html><title>Bench</title><h1>Bench</h1><p>A local page.</p>";
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/", listener.local_addr()?);
    std::thread::Builder::new()
        .name("bench-page".to_owned())
        .spawn(move || {
            for mut stream in listener.incoming().flatten() {
                if read_request(&mut stream).is_some() {
                    requests.fetch_add(1, Ordering::Relaxed);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
                        PAGE.len()
                    );
                }
            }
        })?;
    Ok(url)
}

fn write_project(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir.join("src"))?;
    let manifest = "[package]\nname = \"bench\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    std::fs::write(dir.join("Cargo.toml"), manifest)?;
    let main =
        "fn main() {\n    let name = String::from(\"bench\");\n    println!(\"{name}\");\n}\n";
    std::fs::write(dir.join(RUST_FILE), main)?;
    std::fs::write(dir.join("biome.json"), "{}\n")?;
    std::fs::write(dir.join(SCRIPT_FILE), "debugger;\n")
}

/// Everything in new temporary folders: nothing of the user's.
pub fn prepare() -> io::Result<ExtensionsBench> {
    let api = bench_api::prepare()?;
    let project = api.data_dir.join("project");
    write_project(&project)?;
    let page_requests = Arc::default();
    Ok(ExtensionsBench {
        api,
        #[cfg(feature = "sql")]
        sql: bench_sql::prepare()?,
        page: serve_page(Arc::clone(&page_requests))?,
        page_requests,
        project,
    })
}

impl ExtensionsBench {
    pub fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.api.data_dir);
        #[cfg(feature = "sql")]
        let _ = std::fs::remove_dir_all(&self.sql.data_dir);
    }
}
