//! File explorer, code viewer and diff back end (SPEC 13).
//!
//! Everything here runs off the UI thread: directory listing and the path
//! index (`fs-worker`), syntax highlighting (`highlight-worker`), diffs
//! (`diff-worker`), the folder watcher and editor detection
//! (`editor-detect`). The UI thread only paints what these workers send back.

pub mod code_buffer;
#[allow(dead_code)] // The variables come with the next step.
pub mod colors;
pub mod complete;
pub mod diff;
pub mod document;
pub mod editors;
pub mod fold;
pub mod highlight;
pub mod indent;
pub mod lorem;
pub mod markup;
pub mod markup_data;
pub mod ops;
pub mod reveal;
pub mod snippets;
pub mod tree;
pub mod watch;
pub mod worker;
pub mod wrap;

/// Entries shown per folder; the rest become a «N more — filter to find»
/// row.
pub const MAX_DIR_ENTRIES: usize = 5_000;

/// Paths kept in the filter's index; the rest are left out with a
/// «Index truncated» row.
pub const MAX_INDEX_ENTRIES: usize = 50_000;

/// Paths per `IndexProgress` message.
pub const INDEX_BATCH: usize = 2_000;

/// Folders watched at once: the root and the most recently expanded ones.
pub const MAX_WATCHED_DIRS: usize = 256;
