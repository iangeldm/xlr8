//! What the details panel shows about a media file (SPEC 23). The parts for
//! images, EXIF, SVG and PDF arrive with the code that reads them.

use std::path::PathBuf;
use std::time::SystemTime;

/// What every media file has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileDetails {
    pub name: String,
    pub path: PathBuf,
    /// Bytes on disk.
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Not every system gives it.
    pub created: Option<SystemTime>,
    pub mime: &'static str,
}

/// Size of an image in its file, upright.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ImageDetails {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaDetails {
    pub file: FileDetails,
    pub image: Option<ImageDetails>,
}
