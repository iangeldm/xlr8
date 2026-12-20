//! `xlr8 --bench project` (SPEC 32): the data of the quick search's and the
//! Project tab's bench, and its report. The driver is
//! `app/bench_project_ui.rs`.

use std::io;
use std::path::PathBuf;

use serde::Serialize;

const DIRS: usize = 500;
const FILES_PER_DIR: usize = 100;
/// Written last: a tree with it is complete and can be reused.
const MARKER: &str = ".complete";

#[derive(Debug, Clone)]
pub struct ProjectBench {
    pub root: PathBuf,
    pub data_dir: PathBuf,
}

/// Results of `--bench project`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ProjectBenchReport {
    pub idle_rss_bytes: u64,
    pub idle_threads: u32,
    /// From `quick_open` to the frame that shows the modal.
    pub modal_on_screen_ms: f64,
    /// From `quick_open` with a query to the first results.
    pub first_results_ms: f64,
    pub indexed_files: usize,
    /// UI frames while typing with the whole index.
    pub typing_frame_p99_ms: f64,
    pub typing_frame_max_ms: f64,
    /// Longest UI frame while the Project tab opened and filled.
    pub tab_open_frame_max_ms: f64,
    /// Frames in 10 s with the tab open, Ports showing and nothing changing.
    pub open_idle_redraws: usize,
    /// CPU of one port scan of xlr8's terminals.
    pub port_scan_cpu_ms: f64,
    /// Scans in 10 s with Ports folded.
    pub folded_scans: usize,
    /// Scans in 10 s with the window minimized.
    pub minimized_scans: usize,
    /// 10 s after closing the tab.
    pub closed_rss_delta_bytes: i64,
    pub project_io_running_after_close: bool,
    /// RSS growth between the second and the tenth open and close.
    pub cycles_rss_growth_bytes: i64,
}

/// Results of `--bench workspace` (SPEC 35).
#[derive(Debug, Clone, Default, Serialize)]
pub struct WorkspaceBenchReport {
    pub idle_rss_bytes: u64,
    pub idle_threads: u32,
    /// From `Enter` to the first results.
    pub first_results_ms: f64,
    /// A search that finds nothing in the 50 000 files, disk cache warm.
    pub full_search_ms: f64,
    /// UI frames while a search streams its results.
    pub search_frame_p99_ms: f64,
    /// From stopping a search to its walk ending.
    pub cancel_ms: f64,
    /// UI frames while scrolling 10,000 results.
    pub scroll_frame_p99_ms: f64,
    /// UI frames while 1,000 files are replaced.
    pub replace_frame_p99_ms: f64,
    pub replaced_files: usize,
    /// Frames in 10 s with the results in view and nothing changing.
    pub open_idle_redraws: usize,
    pub search_io_running_after_close: bool,
    /// 10 s after closing the search.
    pub closed_rss_delta_bytes: i64,
    /// RSS growth between the second and the tenth search and close.
    pub cycles_rss_growth_bytes: i64,
    /// Laying out 16 windows with splits.
    pub split_layout_ms: f64,
    /// Choosing a utility until it is on screen.
    pub utility_on_screen_ms: f64,
}

/// The 50 000 file project, made once and kept, and a data folder of its own.
pub fn prepare() -> io::Result<ProjectBench> {
    let root = std::env::temp_dir().join("xlr8-bench-project-50k");
    if !root.join(MARKER).is_file() {
        log::info!(
            "bench: generating {} files in {}",
            DIRS * FILES_PER_DIR,
            root.display()
        );
        for d in 0..DIRS {
            let dir = root.join(format!("dir{d:04}"));
            std::fs::create_dir_all(&dir)?;
            for f in 0..FILES_PER_DIR {
                std::fs::write(dir.join(format!("file{f:02}.txt")), "x\n")?;
            }
        }
        std::fs::write(
            root.join("package.json"),
            r#"{"scripts":{"dev":"vite","build":"vite build","test":"vitest"}}"#,
        )?;
        std::fs::write(root.join("Makefile"), "all:\n\t@echo ok\n")?;
        std::fs::write(root.join(".env"), "PORT=3000\nTOKEN=bench\n")?;
        std::fs::write(root.join(".env.example"), "PORT=\nTOKEN=\nURL=\n")?;
        std::fs::write(root.join(MARKER), "")?;
    }
    let data_dir = std::env::temp_dir().join(format!("xlr8-bench-data-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data_dir);
    std::fs::create_dir_all(&data_dir)?;
    Ok(ProjectBench { root, data_dir })
}
