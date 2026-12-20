//! The quick search and the Project tab (SPEC 32): everything that reads the
//! disk or looks at processes runs on the `project-io` thread and answers
//! with a [`ProjectEvent`].

pub mod alerts;
pub mod commands;
pub mod env;
pub mod env_ref;
pub mod files;
pub mod ports;
pub mod recent;
pub mod run;
pub mod tasks;

use std::path::PathBuf;

use crate::api::io::{IDLE, IoHandle};

/// FNV-1a: the same across versions of Rust, for file names and hashes that
/// are saved.
pub fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// What the Ports section knows.
#[derive(Debug, Default)]
pub struct PortsState {
    pub list: Vec<ports::ListeningPort>,
    /// Every port of the machine, not only xlr8's.
    pub show_all: bool,
    pub scanning: bool,
    /// When the next scan is due; `None`: now.
    pub next_at: Option<std::time::Instant>,
    /// A scan answered.
    pub loaded: bool,
    /// Processes asked to end, and when (Unix offers `Force kill` later).
    pub asked: std::collections::HashMap<u32, std::time::Instant>,
    /// Why the last kill failed, shown in its row.
    pub failed: Option<(u32, String)>,
    pub error: Option<String>,
}

/// The Project tab's state. It exists only while the tab is on screen.
#[derive(Debug)]
pub struct ProjectState {
    /// The git root of the focused terminal's folder, else the folder.
    pub root: PathBuf,
    pub cwd: PathBuf,
    /// Answers for an older folder are dropped.
    pub generation: u64,
    pub commands: commands::CommandList,
    pub approved: std::collections::BTreeMap<String, u64>,
    pub tasks: tasks::Tasks,
    pub ports: PortsState,
    /// `None` until read. Keys and states, never values.
    pub env: Option<env::EnvView>,
    /// The one value shown.
    pub revealed: Option<(String, env::Secret)>,
    /// The task whose terminal waits for a second click to be closed.
    pub closing: Option<usize>,
    /// Command waiting for its second click to be deleted.
    pub deleting: Option<(commands::CommandScope, String)>,
}

/// Handle of `project-io`: it starts with the first job and ends after 5 s
/// without one.
pub fn io() -> IoHandle {
    IoHandle::named("project-io", IDLE)
}

/// Handle of `project-alerts`, apart so a slow check never delays the panel.
pub fn alerts_io() -> IoHandle {
    IoHandle::named("project-alerts", IDLE)
}

/// What `project-io` tells the app.
#[derive(Debug)]
pub enum ProjectEvent {
    /// The result of a text utility (SPEC 35), for the input it was asked
    /// for.
    Utility {
        generation: u64,
        result: Result<crate::utilities::Output, String>,
    },
    /// Bundled and user theme names, for the palette.
    Themes(Vec<String>),
    /// The saved commands of the Project tab, after loading or changing.
    Commands {
        generation: u64,
        list: Box<commands::CommandList>,
        error: Option<String>,
        /// The repository commands approved on this machine.
        approved: std::collections::BTreeMap<String, u64>,
    },
    /// The keys of the `.env` the API client reads.
    ApiEnv { repo: bool, keys: Vec<String> },
    /// The values a command line refers to, to run it in a new terminal.
    EnvRun {
        line: String,
        root: PathBuf,
        values: Result<Vec<(String, env::Secret)>, String>,
    },
    /// The keys of the chosen `.env`.
    Env {
        generation: u64,
        view: Box<env::EnvView>,
    },
    /// One value, asked to show or copy it.
    EnvValue {
        generation: u64,
        file: PathBuf,
        key: String,
        value: Option<env::Secret>,
        copy: bool,
    },
    /// What may be wrong in the project, from `project-alerts`.
    Alerts {
        generation: u64,
        found: Vec<alerts::Alert>,
    },
    /// A value was written in a `.env`, or why not.
    EnvSaved {
        key: String,
        result: Result<(), String>,
    },
    /// The answer to `Kill process`.
    Killed {
        generation: u64,
        pid: u32,
        result: Result<(), String>,
    },
    /// A port scan of the Project tab.
    Ports {
        generation: u64,
        result: Result<Vec<ports::ListeningPort>, String>,
    },
    /// The tasks of the Project tab.
    Tasks {
        generation: u64,
        tasks: Box<tasks::Tasks>,
    },
    /// The same, for the open modal's Actions mode.
    PaletteCommands {
        root: PathBuf,
        list: Box<commands::CommandList>,
        approved: std::collections::BTreeMap<String, u64>,
        tasks: Box<tasks::Tasks>,
    },
    /// `quick-open.json`, for the open modal.
    Recents(Box<recent::QuickOpenFile>),
}
