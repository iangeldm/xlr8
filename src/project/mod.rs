//! The quick search and the Project tab (SPEC 32): everything that reads the
//! disk or looks at processes runs on the `project-io` thread and answers
//! with a [`ProjectEvent`].

pub mod files;
pub mod recent;

use std::path::PathBuf;

use crate::api::io::{IDLE, IoHandle};

/// The Project tab's state. It exists only while the tab is on screen.
#[derive(Debug)]
pub struct ProjectState {
    /// The git root of the focused terminal's folder, else the folder.
    pub root: PathBuf,
    pub cwd: PathBuf,
    /// Answers for an older folder are dropped.
    #[allow(dead_code)]
    pub generation: u64,
}

/// Handle of `project-io`: it starts with the first job and ends after 5 s
/// without one.
pub fn io() -> IoHandle {
    IoHandle::named("project-io", IDLE)
}

/// What `project-io` tells the app.
#[derive(Debug)]
pub enum ProjectEvent {
    /// Bundled and user theme names, for the palette.
    Themes(Vec<String>),
    /// `quick-open.json`, for the open modal.
    Recents(Box<recent::QuickOpenFile>),
}
