//! The quick search and the Project tab (SPEC 32): everything that reads the
//! disk or looks at processes runs on the `project-io` thread and answers
//! with a [`ProjectEvent`].

pub mod files;
pub mod recent;

use crate::api::io::{IDLE, IoHandle};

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
