//! `xlr8 --bench api` (SPEC 28): the data and the local server of the API
//! client's bench, and its report. The driver is `app/bench_api_ui.rs`.

use std::io::{self, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use serde::Serialize;

use crate::api::http::read_request;
use crate::api::model::{ApiProject, Endpoint, Item, ProjectLocalState};
use crate::api::store::{self, Store};

/// Endpoints of the generated project.
pub const ENDPOINTS: usize = 200;
/// Folders they are spread over (all expanded).
const FOLDERS: usize = 10;
/// Small requests sent.
pub const SMALL_REQUESTS: usize = 50;
/// Size of the big JSON answer.
pub const BIG_BYTES: usize = 5 * 1_000_000;

/// The generated data.
#[derive(Debug, Clone)]
pub struct ApiBench {
    pub data_dir: PathBuf,
    pub small: String,
    pub big: String,
}

/// Results of `--bench api`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ApiBenchReport {
    pub idle_rss_bytes: u64,
    pub idle_threads: u32,
    pub tree_endpoints: usize,
    /// Longest UI frame while the tree loaded and appeared.
    pub tree_frame_max_ms: f64,
    pub small_requests: usize,
    pub big_response_bytes: u64,
    /// UI frames while the formatted 5 MB answer was shown and scrolled.
    pub api_json_frame_p99_ms: f64,
    pub api_json_frame_max_ms: f64,
    /// Frames in 5 s with the window open and nothing in flight.
    pub open_idle_redraws: usize,
    /// 10 s after closing the panel and the windows.
    pub closed_rss_bytes: u64,
    pub closed_rss_delta_bytes: i64,
    pub closed_threads: u32,
    pub closed_api_threads: usize,
}

/// A JSON array of about `BIG_BYTES`, in one line as servers send it.
fn big_json() -> Vec<u8> {
    let mut out = Vec::with_capacity(BIG_BYTES + 256);
    out.push(b'[');
    let mut i = 0;
    while out.len() < BIG_BYTES {
        if i > 0 {
            out.push(b',');
        }
        let _ = write!(
            out,
            r#"{{"id":{i},"name":"item {i}","active":true,"tags":["a","b"],"score":{i}.5}}"#
        );
        i += 1;
    }
    out.push(b']');
    out
}

/// A server on a free local port: `/big` answers the 5 MB JSON, anything
/// else a small one.
fn server() -> io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    std::thread::Builder::new()
        .name("bench-server".to_owned())
        .spawn(move || {
            let big = big_json();
            for mut stream in listener.incoming().flatten() {
                let Some((head, _)) = read_request(&mut stream) else {
                    continue;
                };
                let body: &[u8] = if head.starts_with("GET /big") {
                    &big
                } else {
                    br#"{"ok":true,"items":[1,2,3]}"#
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
            }
        })?;
    Ok(url)
}

/// Writes the project in a fresh temporary data directory and starts the
/// server.
pub fn prepare() -> io::Result<ApiBench> {
    let data_dir = std::env::temp_dir().join(format!("xlr8-bench-api-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data_dir);
    let url = server()?;
    let mut project = ApiProject::new("Bench");
    let mut local = ProjectLocalState::default();
    let endpoint = |name: String, path: &str| {
        let mut e = Endpoint::new(&name);
        e.url = format!("{url}{path}");
        e
    };
    let small = endpoint("Small".to_owned(), "/small");
    let big = endpoint("Big".to_owned(), "/big");
    let ids = (small.id.clone(), big.id.clone());
    project.items.push(Item::Endpoint(Box::new(small)));
    project.items.push(Item::Endpoint(Box::new(big)));
    let rest = ENDPOINTS - 2;
    for folder in 0..FOLDERS {
        let id = format!("f_bench{folder}");
        local.expanded.push(id.clone());
        let items = (folder..rest)
            .step_by(FOLDERS)
            .map(|i| Item::Endpoint(Box::new(endpoint(format!("Endpoint {i}"), "/small"))))
            .collect();
        project.items.push(Item::Folder {
            id,
            name: format!("Folder {folder}"),
            auth: Default::default(),
            items,
        });
    }
    let store = Store::new(&data_dir);
    store::save(&store.new_local_path(&project.id), &project)?;
    store.save_local_state(&project.id, &local)?;
    Ok(ApiBench {
        data_dir,
        small: ids.0,
        big: ids.1,
    })
}
