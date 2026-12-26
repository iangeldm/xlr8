//! `xlr8 --bench`: dumps a deterministic 100 MB file through the real PTY and
//! measures throughput and frame times. `xlr8 --bench drawing` (SPEC 11)
//! does the same with box drawing, block, mosaic, Braille and Powerline
//! characters, and reports the first-use rasterizing times. `xlr8 --bench
//! typing` (SPEC 12) injects key presses into the input editor and then in
//! classic mode, and measures from each key event to the `present` of the
//! frame that shows it. `xlr8 --bench files` (SPEC 13) builds a synthetic
//! repository and measures the file tree, its index, the viewer and a
//! large diff. `xlr8 --bench session` (SPEC 14, `crate::bench_session`)
//! restores a synthetic session while dumping the file and measures the
//! snapshots and the port scanner.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use portable_pty::CommandBuilder;
use serde::Serialize;

use crate::session::BENCH_DONE_TITLE;

/// Size of the bench file: 100 MB (decimal).
pub const BENCH_BYTES: u64 = 100_000_000;

/// Which bench `--bench` runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BenchKind {
    /// `--bench` (SPEC 02): words, colors, attributes and CJK.
    Throughput,
    /// `--bench drawing` (SPEC 11): the built-in drawing characters.
    Drawing,
    /// `--bench typing` (SPEC 12): key-to-present latency.
    Typing,
    /// `--bench files` (SPEC 13): file tree, index, viewer and diff.
    Files,
    /// `--bench session` (SPEC 14): restore, saves, snapshots and the port
    /// scanner's cost.
    Session,
    /// `--bench perf` (SPEC 20): startup, idle RAM/CPU/threads and Tab latency.
    Perf,
    /// `--bench api` (SPEC 28): the API client's cost in use and after.
    Api,
    /// `--bench remote` (SPEC 29): Remote's cost in use and after.
    Remote,
    /// `--bench project` (SPEC 32): the quick search and the Project tab.
    Project,
    /// `--bench workspace` (SPEC 35): the project search, splits and
    /// utilities.
    Workspace,
    /// `--bench ssh` (SPEC 36): 200 hosts and a fake `ssh`.
    Ssh,
    /// `--bench sql` (SPEC 37): the SQL client's cost in use and after.
    Sql,
    /// `--bench extensions` (SPEC 42): each one off, on, in use and off.
    Extensions,
    /// `--bench interact` (SPEC 43): the GPU and CPU of each interaction.
    Interact,
    /// `--bench scm` (SPEC 43): what each Source Control action takes.
    Scm,
}

impl BenchKind {
    /// Name of the bench file in the temp directory (`None`: the bench
    /// dumps no file).
    fn file_name(self) -> Option<&'static str> {
        match self {
            // The session bench dumps the throughput file too.
            Self::Throughput | Self::Session | Self::Remote => Some("xlr8-bench-100mb.txt"),
            Self::Drawing => Some("xlr8-bench-drawing-100mb.txt"),
            Self::Typing
            | Self::Files
            | Self::Perf
            | Self::Api
            | Self::Project
            | Self::Workspace
            | Self::Ssh
            | Self::Sql
            | Self::Extensions
            | Self::Interact
            | Self::Scm => None,
        }
    }
}

/// The `--bench ssh` figures (SPEC 36).
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SshBenchReport {
    pub hosts: usize,
    /// Why the tabs were not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    pub ssh_config_parse_ms: f64,
    pub ssh_config_parse_cached_ms: f64,
    pub profile_menu_open_ms: f64,
    /// The bare shell to its prompt.
    pub local_shell_ms: f64,
    pub ssh_boot_ms: f64,
    pub ssh_frame_p99_ms: f64,
    pub flood_frames: usize,
    pub idle_rss_bytes: u64,
    pub ssh_rss_after_close_bytes: u64,
    pub rss_delta_bytes: i64,
}

/// Printable keys injected by `--bench typing` in each mode.
pub const TYPING_PRINTABLE: usize = 2_000;
/// Backspaces injected by `--bench typing` in each mode: one after every
/// tenth printable key.
pub const TYPING_BACKSPACES: usize = 200;

/// One key injected by `--bench typing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchKey {
    Char(char),
    Backspace,
}

/// The deterministic key sequence of `--bench typing`: lowercase letters
/// and digits, with a Backspace after every tenth one.
pub fn typing_keys() -> Vec<BenchKey> {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = Lcg(SEED);
    let mut keys = Vec::with_capacity(TYPING_PRINTABLE + TYPING_BACKSPACES);
    for i in 1..=TYPING_PRINTABLE {
        let c = CHARS[rng.below(CHARS.len() as u32) as usize];
        keys.push(BenchKey::Char(char::from(c)));
        if i % (TYPING_PRINTABLE / TYPING_BACKSPACES) == 0 {
            keys.push(BenchKey::Backspace);
        }
    }
    keys
}

/// Code point ranges drawn in code (SPEC 11), used by the drawing bench.
const DRAWING_RANGES: [(u32, u32); 6] = [
    (0x2500, 0x257F),
    (0x2580, 0x259F),
    (0x2800, 0x28FF),
    (0xE0B0, 0xE0BF),
    (0x1FB00, 0x1FB8B),
    (0x1CD00, 0x1CDE5),
];

/// LCG seed; changing it changes the file (and invalidates old results).
const SEED: u64 = 0x786c_7238_6265_6e63; // "xlr8benc"

/// Rough line length in tokens; lines wrap freely in the terminal.
const TOKENS_PER_LINE: u32 = 14;

/// Instant `main` started, for `first_frame_ms`.
static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// Records the process start; call first thing in `main`.
pub fn mark_process_start() {
    let _ = PROCESS_START.set(Instant::now());
}

/// Time since [`mark_process_start`] (zero if it was never called).
pub fn since_process_start() -> Duration {
    PROCESS_START.get().map_or(Duration::ZERO, Instant::elapsed)
}

/// Per-frame CPU time: instance rebuild plus `RedrawRequested` → `present()`.
#[derive(Debug, Default)]
pub struct FrameStats {
    samples: Vec<Duration>,
}

impl FrameStats {
    pub fn push(&mut self, sample: Duration) {
        self.samples.push(sample);
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// The samples after the first `mark`.
    pub fn since(&self, mark: usize) -> Self {
        Self {
            samples: self.samples.get(mark..).unwrap_or_default().to_vec(),
        }
    }

    pub fn mean(&self) -> Duration {
        let count = u32::try_from(self.samples.len()).unwrap_or(u32::MAX);
        if count == 0 {
            return Duration::ZERO;
        }
        self.samples.iter().sum::<Duration>() / count
    }

    /// 99th percentile, nearest-rank method.
    pub fn p99(&self) -> Duration {
        let mut sorted = self.samples.clone();
        sorted.sort_unstable();
        let Some(last) = sorted.len().checked_sub(1) else {
            return Duration::ZERO;
        };
        let rank = (sorted.len() * 99).div_ceil(100);
        sorted[rank.saturating_sub(1).min(last)]
    }

    pub fn max(&self) -> Duration {
        self.samples.iter().copied().max().unwrap_or_default()
    }
}

/// Result of one bench run, written as `xlr8-bench-<unix_secs>.json`.
#[derive(Debug, Serialize)]
pub struct BenchReport {
    pub kind: BenchKind,
    pub version: String,
    pub os: String,
    pub adapter: String,
    pub backend: String,
    pub present_mode: String,
    pub grid: [usize; 2],
    pub bytes: u64,
    pub seconds: f64,
    pub mb_per_s: f64,
    pub frames: usize,
    pub frame_mean_ms: f64,
    pub frame_p99_ms: f64,
    pub frame_max_ms: f64,
    /// `font.builtin_box_drawing` during the run.
    pub builtin_box_drawing: bool,
    /// Mean first-use time (lookup, rasterizing and upload) of a built-in
    /// drawing glyph, in microseconds.
    pub raster_builtin_us: f64,
    /// Mean first-use time (shaping, rasterizing and upload) of a font
    /// glyph, in microseconds.
    pub raster_font_us: f64,
    /// From process start to the first `present`.
    pub first_frame_ms: f64,
    /// `--bench typing` only (0 otherwise): key event to the `present` of
    /// the frame that shows it, in the input editor.
    pub key_to_present_editor_ms_mean: f64,
    pub key_to_present_editor_ms_p99: f64,
    /// Same, in classic mode (the key goes through the PTY and the shell
    /// echoes it).
    pub key_to_present_classic_ms_mean: f64,
    pub key_to_present_classic_ms_p99: f64,
    /// `--bench typing` only (SPEC 40): the same in the code editor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<CodeTypingReport>,
    /// `--bench typing` only (SPEC 40): the same in an editable diff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffTypingReport>,
    /// `--bench files` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<FilesBenchReport>,
    /// `--bench session` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<crate::bench_session::SessionBenchReport>,
    /// `--bench perf` only (SPEC 20).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perf: Option<PerfMetrics>,
    /// `--bench api` only (SPEC 28).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<crate::bench_api::ApiBenchReport>,
    /// `--bench project` only (SPEC 32).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<crate::bench_project::ProjectBenchReport>,
    /// `--bench workspace` only (SPEC 35).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<crate::bench_project::WorkspaceBenchReport>,
    /// `--bench sql` only (SPEC 37).
    #[cfg(feature = "sql")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<crate::bench_sql::SqlBenchReport>,
    /// `--bench ssh` only (SPEC 36).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshBenchReport>,
    /// `--bench extensions` only (SPEC 42).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extensions: Option<crate::bench_extensions::ExtensionsBenchReport>,
    /// `--bench interact` only (SPEC 43).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interact: Option<crate::bench_interact::InteractBenchReport>,
    /// `--bench scm` only (SPEC 43).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scm: Option<crate::bench_scm::ScmBenchReport>,
    /// `--bench remote` (SPEC 29).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<crate::bench_remote::RemoteBenchReport>,
}

impl BenchReport {
    /// Writes the report to `xlr8-bench-<unix_secs>.json` in the current
    /// directory and returns its path.
    pub fn write(&self) -> io::Result<PathBuf> {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = PathBuf::from(format!("xlr8-bench-{secs}.json"));
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        std::fs::write(&path, json)?;
        Ok(path)
    }
}

/// Folders of the `--bench files` repo.
pub const FILES_DIRS: usize = 2_000;
/// Files per folder (50 000 in all).
pub const FILES_PER_DIR: usize = 25;
/// Lines of the big `.rs` file and of the diffed file.
pub const FILES_BIG_LINES: usize = 10_000;
/// Lines changed in the diffed file.
pub const FILES_DIFF_CHANGES: usize = 1_000;

/// Folder that `--bench files` fills once and leaves for the next runs;
/// writing and committing its 50 000 files takes minutes.
const FILES_REPO_VAR: &str = "XLR8_BENCH_FILES_REPO";
/// Written in `.git` once the repo is whole.
const FILES_REPO_DONE: &str = "xlr8-bench-done";

/// The synthetic repository of `--bench files`, removed on drop unless it is
/// kept for other runs.
#[derive(Debug)]
pub struct FilesRepo {
    pub root: PathBuf,
    /// The 10 000-line `.rs` opened in the viewer.
    pub big_file: PathBuf,
    /// Relative path of the file with 1 000 changed lines.
    pub diff_file: &'static str,
    keep: bool,
}

impl Drop for FilesRepo {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        if let Err(err) = std::fs::remove_dir_all(&self.root) {
            log::warn!("bench: cannot remove {}: {err}", self.root.display());
        }
    }
}

/// Deterministic Rust-like source of `lines` lines; `salt` changes every
/// tenth line (the diffed file's edits).
pub fn bench_source(lines: usize, salt: Option<u32>) -> String {
    let mut out = String::with_capacity(lines * 48);
    for i in 0..lines {
        let changed = salt.filter(|_| i % (lines / FILES_DIFF_CHANGES).max(1) == 0);
        let line = match (i % 8, changed) {
            (_, Some(s)) => format!("    let changed_{i} = {s} + {i}; // edited\n"),
            (0, _) => format!("/// Item number {i}, with a doc comment.\n"),
            (1, _) => format!("pub fn item_{i}(value: u32) -> u32 {{\n"),
            (2, _) => format!("    let text = \"line {i}\";\n"),
            (3, _) => "    if value > 10 && text.len() < 100 {\n".to_owned(),
            (4, _) => format!("        return value * {i};\n"),
            (5, _) => "    }\n".to_owned(),
            (6, _) => "    value.wrapping_add(text.len() as u32)\n".to_owned(),
            _ => "}\n".to_owned(),
        };
        out.push_str(&line);
    }
    out
}

/// Creates the `--bench files` repo in the temp directory: 50 000 files
/// in 2 000 folders, a 10 000-line `big.rs`, and `diff.rs` committed and
/// then edited on 1 000 lines. Without `git` the repo is a plain folder
/// (the diff is then measured against nothing).
pub fn prepare_files_repo() -> io::Result<FilesRepo> {
    let kept = std::env::var_os(FILES_REPO_VAR).filter(|dir| !dir.is_empty());
    files_repo(kept.map(PathBuf::from), FILES_DIRS)
}

/// The repo with `dirs` folders, in `kept` or in a folder of its own.
fn files_repo(kept: Option<PathBuf>, dirs: usize) -> io::Result<FilesRepo> {
    let keep = kept.is_some();
    let root = kept.unwrap_or_else(|| {
        std::env::temp_dir().join(format!("xlr8-bench-files-{}", std::process::id()))
    });
    let repo = FilesRepo {
        big_file: root.join("big.rs"),
        diff_file: "diff.rs",
        keep,
        root,
    };
    let done = repo.root.join(".git").join(FILES_REPO_DONE);
    if keep && done.is_file() {
        log::info!("bench: reusing {}", repo.root.display());
        return Ok(repo);
    }
    if keep {
        // A folder of the user's is never emptied.
        std::fs::create_dir_all(&repo.root)?;
        if std::fs::read_dir(&repo.root)?.next().is_some() {
            return Err(io::Error::other(format!(
                "{} is neither empty nor a repo of the bench",
                repo.root.display()
            )));
        }
    } else {
        if repo.root.exists() {
            std::fs::remove_dir_all(&repo.root)?;
        }
        std::fs::create_dir_all(&repo.root)?;
    }
    log::info!(
        "bench: generating {} files in {}",
        dirs * FILES_PER_DIR,
        repo.root.display()
    );
    for d in 0..dirs {
        let dir = repo.root.join(format!("dir{d:04}"));
        std::fs::create_dir(&dir)?;
        for f in 0..FILES_PER_DIR {
            std::fs::write(dir.join(format!("file{f:02}.txt")), format!("{d} {f}\n"))?;
        }
    }
    std::fs::write(&repo.big_file, bench_source(FILES_BIG_LINES, None))?;
    std::fs::write(
        repo.root.join(repo.diff_file),
        bench_source(FILES_BIG_LINES, None),
    )?;
    let committed = bench_commit(&repo.root);
    std::fs::write(
        repo.root.join(repo.diff_file),
        bench_source(FILES_BIG_LINES, Some(7)),
    )?;
    if keep && committed {
        std::fs::write(done, "")?;
    }
    Ok(repo)
}

/// Lines of the file typed in by the code phase of `--bench typing`.
pub const TYPING_CODE_LINES: usize = 10_000;

/// The code phase of `--bench typing` (SPEC 40): a key typed into a
/// 10 000-line `.tsx` full of colors, with its language server running.
#[derive(Debug, Default, Clone, Serialize)]
pub struct CodeTypingReport {
    pub key_to_present_ms_mean: f64,
    pub key_to_present_ms_p99: f64,
    pub key_to_present_ms_max: f64,
    /// Whether a language server was ready while typing.
    pub server_ready: bool,
    /// Frames and CPU of 10 s without touching anything.
    pub idle_redraws: u32,
    pub idle_cpu_pct: f64,
}

/// The same typed in the editable diff of that file, `10 s` idle included.
#[derive(Debug, Default, Clone, Serialize)]
pub struct DiffTypingReport {
    #[serde(flatten)]
    pub typing: CodeTypingReport,
    /// Diffs that arrived between keys, and the longest that taking one in
    /// and drawing it took.
    pub arrivals: usize,
    pub arrival_ms_max: f64,
}

/// The project the code phase of `--bench typing` opens, removed on drop.
#[derive(Debug)]
pub struct TypingProject {
    pub root: PathBuf,
    pub file: PathBuf,
}

impl Drop for TypingProject {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.root) {
            log::warn!("bench: cannot remove {}: {err}", self.root.display());
        }
    }
}

/// `.tsx` source of `lines` lines with a color every fourth one.
pub fn typing_source(lines: usize) -> String {
    let mut out = String::with_capacity(lines * 40);
    for i in 0..lines {
        let color = (i * 2_654_435) & 0x00ff_ffff;
        let line = match i % 8 {
            0 => format!("export function Item{i}(props: {{ size: number }}) {{\n"),
            1 => format!("  const accent = \"#{color:06x}\";\n"),
            2 => "  const wide = props.size > 10;\n".to_owned(),
            3 => "  return (\n".to_owned(),
            4 => format!("    <div title=\"{i}\" className={{wide ? \"a\" : \"b\"}}>\n"),
            5 => format!("      <span style={{{{ color: \"#{color:06x}\" }}}}>{{accent}}</span>\n"),
            6 => "    </div>\n".to_owned(),
            _ => "  );}\n".to_owned(),
        };
        out.push_str(&line);
    }
    out
}

/// Writes the project of the code phase to the temp directory, committed and
/// then edited on one line of every hundred when `git` is there.
pub fn prepare_typing_project() -> io::Result<TypingProject> {
    let root = std::env::temp_dir().join(format!("xlr8-bench-typing-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }
    std::fs::create_dir_all(&root)?;
    let project = TypingProject {
        file: root.join("big.tsx"),
        root,
    };
    std::fs::write(
        project.root.join("tsconfig.json"),
        r#"{ "compilerOptions": { "jsx": "preserve", "module": "esnext", "target": "esnext" } }"#,
    )?;
    let source = typing_source(TYPING_CODE_LINES);
    std::fs::write(&project.file, &source)?;
    bench_commit(&project.root);
    let edited: String = source
        .lines()
        .enumerate()
        .map(|(i, line)| match i % 100 {
            50 => format!("{line} // edited\n"),
            _ => format!("{line}\n"),
        })
        .collect();
    std::fs::write(&project.file, edited)?;
    Ok(project)
}

/// Makes `root` a repository with everything in it committed.
pub fn bench_commit(root: &Path) -> bool {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "xlr8 bench")
            .env("GIT_AUTHOR_EMAIL", "bench@xlr8.invalid")
            .env("GIT_COMMITTER_NAME", "xlr8 bench")
            .env("GIT_COMMITTER_EMAIL", "bench@xlr8.invalid")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let committed =
        git(&["init", "-q"]) && git(&["add", "-A"]) && git(&["commit", "-q", "-m", "bench"]);
    if !committed {
        log::warn!("bench: git unavailable or failed; the diff compares with nothing");
    }
    committed
}

/// `--bench files` results (SPEC 13), in milliseconds.
#[derive(Debug, Default, Clone, Serialize)]
pub struct FilesBenchReport {
    /// Opening Files on the repo until the first rows are drawn.
    pub tree_first_rows_ms: f64,
    /// The whole 50 000-file index (off the UI thread).
    pub index_50k_ms: f64,
    /// Opening the 10 000-line `.rs` until its first frame (grammars
    /// already loaded).
    pub open_10k_lines_ms: f64,
    /// Scrolling the file from top to bottom.
    pub scroll_frame_p99_ms: f64,
    /// The diff of 10 000 lines with 1 000 changes, from request to answer.
    pub diff_large_ms: f64,
    /// UI frames while the index is built.
    pub ui_frame_p99_during_index_ms: f64,
}

/// `--bench perf` results (SPEC 20, SPEC 21): startup, idle RAM/CPU/threads
/// (1 tab and 10 tabs), binary size and Tab completion latency.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PerfMetrics {
    pub binary_bytes: u64,
    pub first_frame_ms: f64,
    pub startup_pty_resizes: u32,
    pub idle_rss_bytes: u64,
    pub idle_private_bytes: u64,
    pub idle_10_tabs_rss_bytes: u64,
    pub idle_10_tabs_private_bytes: u64,
    pub idle_threads: u32,
    pub idle_cpu_ms: f64,
    pub idle_cpu_pct: f64,
    pub idle_redraws: u32,
    /// Resident memory along the startup (SPEC 43).
    pub rss_steps: RssSteps,
    pub tab_cached_us: f64,
    pub tab_uncached_ms: f64,
    /// Worst right-click to `present` of the menu, over Files, Changes and
    /// the editor's text (SPEC 22; 0 if none could be measured).
    pub context_menu_open_ms: f64,
    /// Peak video memory occupied by uploaded image textures during the VRAM
    /// budget probe (SPEC 23/25, capped at 256 MiB).
    pub image_vram_peak_bytes: u64,
    /// Video memory occupied by uploaded image textures at the end of the run (SPEC 23/24).
    pub image_vram_bytes: u64,
    /// Microseconds to evaluate snippet candidates for a language (SPEC 26; target < 100 µs).
    pub snippet_eval_us: f64,
    /// Microseconds to filter and rank cached LSP completions locally (SPEC 26; target < 200 µs).
    pub lsp_local_filter_us: f64,
}

/// A moment of the startup whose memory `--bench perf` reads (SPEC 43).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RssStep {
    Start,
    Window,
    GpuInstance,
    GpuDevice,
    Fonts,
    FirstFrame,
}

/// Resident memory after each [`RssStep`], in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RssSteps {
    pub start_bytes: u64,
    pub window_bytes: u64,
    pub gpu_instance_bytes: u64,
    pub gpu_device_bytes: u64,
    pub fonts_bytes: u64,
    pub first_frame_bytes: u64,
}

/// `Some` only in `--bench perf`.
static RSS_STEPS: std::sync::Mutex<Option<RssSteps>> = std::sync::Mutex::new(None);

fn rss_steps_lock() -> std::sync::MutexGuard<'static, Option<RssSteps>> {
    RSS_STEPS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Starts reading the memory of the startup.
pub fn record_rss_steps() {
    *rss_steps_lock() = Some(RssSteps::default());
    note_rss(RssStep::Start);
}

/// Reads the memory at `step`, the first time it happens.
pub fn note_rss(step: RssStep) {
    let mut steps = rss_steps_lock();
    let Some(steps) = steps.as_mut() else {
        return;
    };
    let slot = match step {
        RssStep::Start => &mut steps.start_bytes,
        RssStep::Window => &mut steps.window_bytes,
        RssStep::GpuInstance => &mut steps.gpu_instance_bytes,
        RssStep::GpuDevice => &mut steps.gpu_device_bytes,
        RssStep::Fonts => &mut steps.fonts_bytes,
        RssStep::FirstFrame => &mut steps.first_frame_bytes,
    };
    if *slot == 0 {
        *slot = crate::usage::memory_of(std::process::id()).unwrap_or(0);
    }
}

pub fn rss_steps() -> RssSteps {
    rss_steps_lock().unwrap_or_default()
}

/// Performance budgets enforced by SPEC 26 (LSP + Snippets).
#[cfg(test)]
pub const SPEC26_SNIPPET_EVAL_BUDGET_US: f64 = 100.0;
#[cfg(test)]
pub const SPEC26_LSP_LOCAL_FILTER_BUDGET_US: f64 = 200.0;
pub const SPEC26_MAX_LSP_FILE_LINES: usize = 20_000;
pub const SPEC26_MAX_COMPLETION_ITEMS: usize = 50;
pub const SPEC26_MAX_DIAGNOSTICS_PER_DOC: usize = 200;

/// Snapshot of the current process's memory, thread count and cumulative CPU
/// time, collected without external tools.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMetrics {
    pub rss_bytes: u64,
    pub private_bytes: u64,
    pub threads: u32,
    pub cpu_ms: f64,
}

/// Size in bytes of the running executable (`0` if unavailable).
pub fn current_binary_bytes() -> u64 {
    std::env::current_exe()
        .and_then(std::fs::metadata)
        .map_or(0, |m| m.len())
}

/// Samples RSS, private memory, active thread count and cumulative process CPU
/// time (in milliseconds) for the current process.
pub fn sample_process_metrics() -> ProcessMetrics {
    #[cfg(windows)]
    {
        sample_process_metrics_windows()
    }
    #[cfg(target_os = "linux")]
    {
        sample_process_metrics_linux()
    }
    #[cfg(target_os = "macos")]
    {
        sample_process_metrics_macos()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        ProcessMetrics::default()
    }
}

#[cfg(windows)]
fn sample_process_metrics_windows() -> ProcessMetrics {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessTimes,
    };

    let mut out = ProcessMetrics::default();
    // SAFETY: Win32 queries on the current process with properly sized output structs.
    unsafe {
        let proc = GetCurrentProcess();
        let mut mem: PROCESS_MEMORY_COUNTERS_EX = zeroed();
        mem.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(
            proc,
            (&raw mut mem).cast::<PROCESS_MEMORY_COUNTERS>(),
            mem.cb,
        ) != 0
        {
            out.rss_bytes = mem.WorkingSetSize as u64;
            out.private_bytes = mem.PrivateUsage as u64;
        }

        let (mut creation, mut exit, mut kernel, mut user): (
            FILETIME,
            FILETIME,
            FILETIME,
            FILETIME,
        ) = (zeroed(), zeroed(), zeroed(), zeroed());
        if GetProcessTimes(
            proc,
            &raw mut creation,
            &raw mut exit,
            &raw mut kernel,
            &raw mut user,
        ) != 0
        {
            let to_u64 =
                |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
            let ticks_100ns = to_u64(kernel).saturating_add(to_u64(user));
            out.cpu_ms = ticks_100ns as f64 / 10_000.0;
        }

        let pid = GetCurrentProcessId();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap != INVALID_HANDLE_VALUE && snap != 0 {
            let mut te: THREADENTRY32 = zeroed();
            te.dwSize = size_of::<THREADENTRY32>() as u32;
            if Thread32First(snap, &raw mut te) != 0 {
                loop {
                    if te.th32OwnerProcessID == pid {
                        out.threads = out.threads.saturating_add(1);
                    }
                    if Thread32Next(snap, &raw mut te) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn sample_process_metrics_linux() -> ProcessMetrics {
    let mut out = ProcessMetrics {
        cpu_ms: unix_rusage_cpu_ms(),
        ..ProcessMetrics::default()
    };
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                if let Some(kb) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    out.rss_bytes = kb.saturating_mul(1024);
                }
            } else if let Some(rest) = line.strip_prefix("RssAnon:") {
                if let Some(kb) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    out.private_bytes = kb.saturating_mul(1024);
                }
            } else if let Some(rest) = line.strip_prefix("Threads:")
                && let Some(n) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
            {
                out.threads = n;
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn sample_process_metrics_macos() -> ProcessMetrics {
    let mut out = ProcessMetrics {
        cpu_ms: unix_rusage_cpu_ms(),
        ..ProcessMetrics::default()
    };
    // SAFETY: proc_pidinfo fills a stack-allocated proc_taskinfo for the current PID.
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        let ret = libc::proc_pidinfo(
            std::process::id() as libc::c_int,
            libc::PROC_PIDTASKINFO,
            0,
            (&raw mut info).cast::<libc::c_void>(),
            size,
        );
        if ret == size {
            out.rss_bytes = info.pti_resident_size;
            out.private_bytes = info.pti_resident_size;
            out.threads = info.pti_threadnum.max(0) as u32;
        }
    }
    out
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn unix_rusage_cpu_ms() -> f64 {
    // SAFETY: getrusage writes into a valid zeroed rusage struct.
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &raw mut ru) == 0 {
            let user_ms =
                (ru.ru_utime.tv_sec as f64) * 1000.0 + (ru.ru_utime.tv_usec as f64) / 1000.0;
            let sys_ms =
                (ru.ru_stime.tv_sec as f64) * 1000.0 + (ru.ru_stime.tv_usec as f64) / 1000.0;
            return user_ms + sys_ms;
        }
    }
    0.0
}

/// Milliseconds as `f64`, for the report.
pub fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Path of the bench file of `kind`, generating it if it is missing or has
/// the wrong size. `None` for a bench without a file.
pub fn prepare_file(kind: BenchKind) -> io::Result<Option<PathBuf>> {
    let Some(name) = kind.file_name() else {
        return Ok(None);
    };
    let path = std::env::temp_dir().join(name);
    match std::fs::metadata(&path) {
        Ok(meta) if meta.len() == BENCH_BYTES => {
            log::info!("bench: reusing {}", path.display());
        }
        _ => {
            log::info!("bench: generating {}", path.display());
            let mut out = BufWriter::with_capacity(1 << 20, File::create(&path)?);
            match kind {
                BenchKind::Throughput | BenchKind::Session | BenchKind::Remote => {
                    generate(&mut out, BENCH_BYTES)?
                }
                BenchKind::Drawing => generate_drawing(&mut out, BENCH_BYTES)?,
                BenchKind::Typing
                | BenchKind::Files
                | BenchKind::Perf
                | BenchKind::Api
                | BenchKind::Project
                | BenchKind::Workspace
                | BenchKind::Ssh
                | BenchKind::Extensions
                | BenchKind::Interact
                | BenchKind::Scm
                | BenchKind::Sql => {
                    return Ok(None);
                }
            }
            out.flush()?;
        }
    }
    Ok(Some(path))
}

/// Command that dumps `file` through the PTY.
pub fn command(file: &Path) -> CommandBuilder {
    #[cfg(windows)]
    {
        let mut cmd = CommandBuilder::new("cmd.exe");
        cmd.arg("/c");
        cmd.arg("type");
        cmd.arg(file);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg(format!("cat '{}'", file.display()));
        cmd
    }
}

/// Writes exactly `size` bytes of deterministic terminal output: ASCII
/// words, SGR 16/256/truecolor colors, attributes and CJK text, ending with
/// the bench sentinel title. `size` must leave room for the final reset and
/// sentinel.
pub fn generate(out: &mut impl Write, size: u64) -> io::Result<()> {
    generate_lines(out, size, push_line)
}

/// Like [`generate`], with lines of characters from every built-in drawing
/// range (SPEC 11) in 256-color and truecolor SGR, plus some plain words.
pub fn generate_drawing(out: &mut impl Write, size: u64) -> io::Result<()> {
    generate_lines(out, size, push_drawing_line)
}

/// Writes exactly `size` bytes of lines made by `push`, then the sentinel.
fn generate_lines(
    out: &mut impl Write,
    size: u64,
    push: fn(&mut Lcg, &mut Vec<u8>),
) -> io::Result<()> {
    let tail = sentinel();
    let budget = size
        .checked_sub(tail.len() as u64)
        .ok_or_else(|| io::Error::other("bench size too small"))?;
    let mut rng = Lcg(SEED);
    let mut line = Vec::with_capacity(4096);
    let mut written = 0u64;
    loop {
        line.clear();
        push(&mut rng, &mut line);
        if written + line.len() as u64 > budget {
            break;
        }
        out.write_all(&line)?;
        written += line.len() as u64;
    }
    // Pad with plain text so the file ends exactly at `size`.
    let pad = usize::try_from(budget - written).map_err(io::Error::other)?;
    out.write_all(&vec![b'x'; pad])?;
    out.write_all(&tail)
}

/// Attribute reset, newline and the OSC 2 sentinel title.
fn sentinel() -> Vec<u8> {
    let mut tail = b"\x1b[0m\r\n\x1b]2;".to_vec();
    tail.extend_from_slice(BENCH_DONE_TITLE.as_bytes());
    tail.push(0x07);
    tail
}

/// 64-bit LCG (Knuth's MMIX constants); output from the high bits.
pub(crate) struct Lcg(u64);

impl Lcg {
    /// The bench sequence shifted by `salt` (`--bench session` tabs).
    pub(crate) fn seeded(salt: u64) -> Self {
        Self(SEED ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }

    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }

    fn byte(&mut self) -> u8 {
        (self.next() & 0xff) as u8
    }
}

pub(crate) fn push_line(rng: &mut Lcg, line: &mut Vec<u8>) {
    for token in 0..TOKENS_PER_LINE {
        if token > 0 {
            line.push(b' ');
        }
        match rng.below(10) {
            0..=4 => push_word(rng, line),
            5 => {
                // SGR 16: normal (30-37) or bright (90-97) foreground.
                let base = if rng.below(2) == 0 { 30 } else { 90 };
                push_sgr(line, &[base + rng.below(8) as u8]);
                push_word(rng, line);
                line.extend_from_slice(b"\x1b[39m");
            }
            6 => {
                line.extend_from_slice(b"\x1b[38;5;");
                push_u8(line, rng.byte());
                line.push(b'm');
                push_word(rng, line);
                line.extend_from_slice(b"\x1b[39m");
            }
            7 => {
                // Truecolor foreground and background.
                for (lead, rgb) in [(b"38", rng_rgb(rng)), (b"48", rng_rgb(rng))] {
                    line.extend_from_slice(b"\x1b[");
                    line.extend_from_slice(lead);
                    line.extend_from_slice(b";2");
                    for c in rgb {
                        line.push(b';');
                        push_u8(line, c);
                    }
                    line.push(b'm');
                }
                push_word(rng, line);
                line.extend_from_slice(b"\x1b[0m");
            }
            8 => {
                const ATTRS: [u8; 7] = [1, 2, 3, 4, 7, 8, 9];
                push_sgr(line, &[ATTRS[rng.below(ATTRS.len() as u32) as usize]]);
                push_word(rng, line);
                line.extend_from_slice(b"\x1b[0m");
            }
            _ => {
                // 2-4 CJK ideographs (wide, 3 bytes each in UTF-8).
                for _ in 0..2 + rng.below(3) {
                    let c = char::from_u32(0x4e00 + rng.below(0x5000)).unwrap_or('字');
                    let mut buf = [0; 4];
                    line.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
    }
    line.extend_from_slice(b"\x1b[0m\r\n");
}

fn push_drawing_line(rng: &mut Lcg, line: &mut Vec<u8>) {
    for token in 0..TOKENS_PER_LINE {
        if token > 0 && rng.below(4) == 0 {
            line.push(b' ');
        }
        if rng.below(8) == 0 {
            push_word(rng, line);
            continue;
        }
        // A run of 3-10 characters from one range, sometimes colored.
        let color = rng.below(3);
        match color {
            0 => {}
            1 => {
                line.extend_from_slice(b"\x1b[38;5;");
                push_u8(line, rng.byte());
                line.push(b'm');
            }
            _ => {
                for (lead, rgb) in [(b"38", rng_rgb(rng)), (b"48", rng_rgb(rng))] {
                    line.extend_from_slice(b"\x1b[");
                    line.extend_from_slice(lead);
                    line.extend_from_slice(b";2");
                    for c in rgb {
                        line.push(b';');
                        push_u8(line, c);
                    }
                    line.push(b'm');
                }
            }
        }
        let (first, last) = DRAWING_RANGES[rng.below(DRAWING_RANGES.len() as u32) as usize];
        for _ in 0..3 + rng.below(8) {
            let c = char::from_u32(first + rng.below(last - first + 1)).unwrap_or('█');
            let mut buf = [0; 4];
            line.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        if color != 0 {
            line.extend_from_slice(b"\x1b[0m");
        }
    }
    line.extend_from_slice(b"\x1b[0m\r\n");
}

fn rng_rgb(rng: &mut Lcg) -> [u8; 3] {
    [rng.byte(), rng.byte(), rng.byte()]
}

fn push_word(rng: &mut Lcg, line: &mut Vec<u8>) {
    for _ in 0..2 + rng.below(9) {
        line.push(b'a' + rng.below(26) as u8);
    }
}

fn push_sgr(line: &mut Vec<u8>, params: &[u8]) {
    line.extend_from_slice(b"\x1b[");
    for (i, p) in params.iter().enumerate() {
        if i > 0 {
            line.push(b';');
        }
        push_u8(line, *p);
    }
    line.push(b'm');
}

/// Decimal digits of `n`, without allocating.
fn push_u8(line: &mut Vec<u8>, n: u8) {
    if n >= 100 {
        line.push(b'0' + n / 100);
    }
    if n >= 10 {
        line.push(b'0' + (n / 10) % 10);
    }
    line.push(b'0' + n % 10);
}

#[cfg(test)]
mod tests {
    use std::hash::{DefaultHasher, Hasher};

    use super::*;

    /// Counts and hashes everything written to it.
    struct HashSink {
        hasher: DefaultHasher,
        len: u64,
        tail: Vec<u8>,
    }

    impl Write for HashSink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.hasher.write(buf);
            self.len += buf.len() as u64;
            self.tail.extend_from_slice(buf);
            let keep = self.tail.len().saturating_sub(64);
            self.tail.drain(..keep);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn digest(size: u64) -> (u64, u64, Vec<u8>) {
        let mut sink = HashSink {
            hasher: DefaultHasher::new(),
            len: 0,
            tail: Vec::new(),
        };
        generate(&mut sink, size).expect("generate");
        (sink.len, sink.hasher.finish(), sink.tail)
    }

    #[test]
    fn generator_is_exactly_100_mb_and_deterministic() {
        let (len_a, hash_a, tail) = digest(BENCH_BYTES);
        let (len_b, hash_b, _) = digest(BENCH_BYTES);
        assert_eq!(len_a, BENCH_BYTES);
        assert_eq!(len_b, BENCH_BYTES);
        assert_eq!(hash_a, hash_b);
        assert!(tail.ends_with(&sentinel()));
    }

    #[test]
    fn generator_covers_colors_attributes_and_cjk() {
        let mut out = Vec::new();
        generate(&mut out, 200_000).expect("generate");
        let text = String::from_utf8(out).expect("valid UTF-8");
        assert_eq!(text.len(), 200_000);
        for needle in [
            "\x1b[38;5;",
            "\x1b[38;2;",
            "\x1b[48;2;",
            "\x1b[1m",
            "\x1b[4m",
        ] {
            assert!(text.contains(needle), "missing {needle:?}");
        }
        assert!(text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)));
    }

    #[test]
    fn drawing_generator_covers_every_range() {
        let mut out = Vec::new();
        generate_drawing(&mut out, 400_000).expect("generate");
        assert_eq!(out.len(), 400_000);
        assert!(out.ends_with(&sentinel()));
        let text = String::from_utf8(out).expect("valid UTF-8");
        for (first, last) in DRAWING_RANGES {
            assert!(
                text.chars().any(|c| (first..=last).contains(&(c as u32))),
                "no U+{first:04X}..U+{last:04X}"
            );
        }
        for needle in ["\x1b[38;5;", "\x1b[38;2;", "\x1b[48;2;"] {
            assert!(text.contains(needle), "missing {needle:?}");
        }
        // Deterministic.
        let mut again = Vec::new();
        generate_drawing(&mut again, 400_000).expect("generate");
        assert_eq!(text.as_bytes(), again.as_slice());
    }

    #[test]
    fn drawing_bench_has_its_own_file() {
        assert_ne!(
            BenchKind::Drawing.file_name(),
            BenchKind::Throughput.file_name()
        );
        assert_eq!(BenchKind::Typing.file_name(), None);
        assert_eq!(
            serde_json::to_string(&BenchKind::Drawing).expect("json"),
            "\"drawing\""
        );
    }

    #[test]
    fn typing_keys_are_deterministic_with_backspaces() {
        let keys = typing_keys();
        assert_eq!(keys.len(), TYPING_PRINTABLE + TYPING_BACKSPACES);
        let backspaces = keys.iter().filter(|k| **k == BenchKey::Backspace).count();
        assert_eq!(backspaces, TYPING_BACKSPACES);
        assert!(keys.iter().all(|k| match k {
            BenchKey::Char(c) => c.is_ascii_alphanumeric(),
            BenchKey::Backspace => true,
        }));
        assert_eq!(keys[10], BenchKey::Backspace);
        assert_eq!(keys, typing_keys());
        assert_eq!(
            serde_json::to_string(&BenchKind::Typing).expect("json"),
            "\"typing\""
        );
    }

    #[test]
    fn p99_mean_and_max_of_known_sample() {
        let mut stats = FrameStats::default();
        // 1..=100 ms: nearest-rank p99 is the 99th value.
        for ms in 1..=100 {
            stats.push(Duration::from_millis(ms));
        }
        assert_eq!(stats.p99(), Duration::from_millis(99));
        assert_eq!(stats.max(), Duration::from_millis(100));
        assert_eq!(stats.mean(), Duration::from_micros(50_500));
        assert_eq!(stats.len(), 100);

        let mut small = FrameStats::default();
        small.push(Duration::from_millis(3));
        small.push(Duration::from_millis(9));
        assert_eq!(small.p99(), Duration::from_millis(9));
        assert_eq!(FrameStats::default().p99(), Duration::ZERO);
    }

    #[test]
    fn files_bench_sources() {
        let a = bench_source(FILES_BIG_LINES, None);
        let b = bench_source(FILES_BIG_LINES, Some(7));
        assert_eq!(a.lines().count(), FILES_BIG_LINES);
        assert_eq!(b.lines().count(), FILES_BIG_LINES);
        let changed = a.lines().zip(b.lines()).filter(|(x, y)| x != y).count();
        assert_eq!(changed, FILES_DIFF_CHANGES);
        assert_eq!(a, bench_source(FILES_BIG_LINES, None));
        assert_eq!(
            serde_json::to_string(&BenchKind::Files).expect("json"),
            "\"files\""
        );
    }

    #[test]
    fn perf_bench_kind_and_process_metrics() {
        assert_eq!(BenchKind::Perf.file_name(), None);
        assert_eq!(
            serde_json::to_string(&BenchKind::Perf).expect("json"),
            "\"perf\""
        );
        let perf_json = serde_json::to_string(&PerfMetrics::default()).expect("perf json");
        assert!(perf_json.contains("\"idle_10_tabs_rss_bytes\":0"));
        assert!(perf_json.contains("\"idle_10_tabs_private_bytes\":0"));
        assert!(perf_json.contains("\"image_vram_peak_bytes\":0"));
        assert!(perf_json.contains("\"image_vram_bytes\":0"));
        assert!(perf_json.contains("\"snippet_eval_us\":0.0"));
        assert!(perf_json.contains("\"lsp_local_filter_us\":0.0"));
        assert_eq!(SPEC26_MAX_LSP_FILE_LINES, 20_000);
        assert_eq!(SPEC26_MAX_COMPLETION_ITEMS, 50);
        assert_eq!(SPEC26_MAX_DIAGNOSTICS_PER_DOC, 200);
        assert!(current_binary_bytes() > 0);
        let m = sample_process_metrics();
        assert!(m.rss_bytes > 0);
        assert!(m.threads >= 1);
    }

    #[test]
    fn decimal_digits() {
        let mut out = Vec::new();
        for n in [0, 7, 42, 100, 255] {
            push_u8(&mut out, n);
            out.push(b',');
        }
        assert_eq!(out, b"0,7,42,100,255,");
    }

    #[test]
    fn a_kept_files_repo_is_reused_and_nothing_else_is_touched() {
        let dir = std::env::temp_dir().join(format!("xlr8-test-files-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let repo = files_repo(Some(dir.clone()), 2).expect("written");
        let committed = dir.join(".git").join(FILES_REPO_DONE).is_file();
        let first = dir.join("dir0000").join("file00.txt");
        assert!(first.is_file());
        drop(repo);
        assert!(first.is_file(), "kept for the next run");

        if committed {
            std::fs::write(&first, "same repo").expect("writes");
            drop(files_repo(Some(dir.clone()), 2).expect("reused"));
            let text = std::fs::read_to_string(&first).expect("reads");
            assert_eq!(text, "same repo");
            std::fs::remove_file(dir.join(".git").join(FILES_REPO_DONE)).expect("removes");
        }
        // Not a repo of the bench: it could be anything.
        assert!(files_repo(Some(dir.clone()), 2).is_err());
        assert!(first.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
