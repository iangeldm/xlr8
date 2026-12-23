//! Images, SVG and PDF shown in the file window (SPEC 23): which files are
//! media, and the types the `media-worker` thread answers with.

// SVG, PDF and animations arrive with the next steps of SPEC 23.
#![allow(dead_code)]

pub mod details;
pub mod pdf;
pub mod raster;
pub mod svg;
pub mod worker;

use std::io::{BufRead, BufReader, Cursor, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Bytes of a file looked at to tell what it is.
pub const SNIFF_BYTES: usize = 512;

/// A raster image format the viewer decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Bmp,
    Ico,
    Avif,
}

/// What a media file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Raster(RasterFormat),
    Svg,
    Pdf,
}

impl MediaKind {
    /// What the file at `path` holds, from its first [`SNIFF_BYTES`] and,
    /// when they say nothing, from its extension: a damaged image still
    /// opens in the viewer, which says what is wrong.
    pub fn detect(path: &Path, head: &[u8]) -> Option<Self> {
        let head = &head[..head.len().min(SNIFF_BYTES)];
        Self::from_magic(head).or_else(|| Self::from_extension(path))
    }

    fn from_magic(head: &[u8]) -> Option<Self> {
        use RasterFormat::*;
        let raster = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Png
        } else if head.starts_with(b"\xFF\xD8\xFF") {
            Jpeg
        } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
            Gif
        } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
            WebP
        // "BM" alone starts too many text files: the reserved words after
        // the size are zero in a bitmap.
        } else if head.starts_with(b"BM") && head.get(6..10) == Some(&[0; 4]) {
            Bmp
        } else if head.starts_with(&[0, 0, 1, 0]) && head.get(4..6).is_some_and(|n| n != [0, 0]) {
            Ico
        } else if head.get(4..8) == Some(b"ftyp")
            && matches!(head.get(8..12), Some(b"avif" | b"avis"))
        {
            Avif
        } else if head.starts_with(b"%PDF-") {
            return Some(Self::Pdf);
        } else if is_svg(head) {
            return Some(Self::Svg);
        } else {
            return None;
        };
        Some(Self::Raster(raster))
    }

    fn from_extension(path: &Path) -> Option<Self> {
        use RasterFormat::*;
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        let raster = match extension.as_str() {
            "png" => Png,
            "jpg" | "jpeg" => Jpeg,
            "gif" => Gif,
            "webp" => WebP,
            "bmp" => Bmp,
            "ico" => Ico,
            "avif" => Avif,
            "svg" | "svgz" => return Some(Self::Svg),
            "pdf" => return Some(Self::Pdf),
            _ => return None,
        };
        Some(Self::Raster(raster))
    }
}

/// Whether the root element of this XML is `<svg>`: only a byte order mark,
/// blanks, the declaration, comments and a doctype may come before it.
fn is_svg(head: &[u8]) -> bool {
    let mut rest = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    loop {
        rest = rest.trim_ascii_start();
        let end: &[u8] = if rest.starts_with(b"<?") {
            b"?>"
        } else if rest.starts_with(b"<!--") {
            b"-->"
        } else if rest.starts_with(b"<!") {
            b">"
        } else {
            break;
        };
        let Some(at) = memchr::memmem::find(rest, end) else {
            return false;
        };
        rest = &rest[at + end.len()..];
    }
    rest.strip_prefix(b"<svg")
        .and_then(<[u8]>::first)
        .is_some_and(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/')
}

/// Where the bytes of a media file are.
#[derive(Clone)]
pub enum MediaSource {
    /// A file on disk.
    File(PathBuf),
    /// A version git keeps, or the one a diff compared (SPEC 39). `path`
    /// only names it.
    Memory { path: PathBuf, bytes: Arc<[u8]> },
}

/// What the decoders read from.
pub trait MediaRead: BufRead + Seek + Send {}
impl<T: BufRead + Seek + Send> MediaRead for T {}

impl MediaSource {
    pub fn path(&self) -> &Path {
        match self {
            Self::File(path) | Self::Memory { path, .. } => path,
        }
    }

    pub fn open(&self) -> std::io::Result<Box<dyn MediaRead>> {
        Ok(match self {
            Self::File(path) => Box::new(BufReader::new(std::fs::File::open(path)?)),
            Self::Memory { bytes, .. } => Box::new(Cursor::new(Arc::clone(bytes))),
        })
    }
}

impl std::fmt::Debug for MediaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
            // Never the bytes.
            Self::Memory { path, bytes } => f
                .debug_struct("Memory")
                .field("path", path)
                .field("len", &bytes.len())
                .finish(),
        }
    }
}

impl From<PathBuf> for MediaSource {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl From<&PathBuf> for MediaSource {
    fn from(path: &PathBuf) -> Self {
        Self::File(path.clone())
    }
}

impl From<&MediaSource> for MediaSource {
    fn from(source: &MediaSource) -> Self {
        source.clone()
    }
}

/// Opaque texture handle owned by the renderer (SPEC 23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

impl ImageId {
    /// A handle no other image of this process has.
    pub fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A decoded frame, ready for `write_texture` (RGBA8, premultiplied).
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

impl DecodedImage {
    /// Bytes of its pixels, and of its texture.
    pub fn byte_len(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 4
    }
}

/// The frames of an animated image.
#[derive(Debug, Clone)]
pub struct Animation {
    pub frames: Vec<DecodedImage>,
    /// How long each frame stays; same length as `frames`.
    pub delays: Vec<Duration>,
}

/// What opening a media file gives.
#[derive(Debug, Clone)]
pub enum MediaContent {
    Still(DecodedImage),
    Animated(Animation),
    /// Rasterized apart, at the size it is shown.
    Svg,
    /// Width and height of each page, in points.
    Pdf {
        page_sizes: Arc<[(f32, f32)]>,
    },
    /// Cannot be shown, and why: the details are still known.
    Unavailable(String),
}

/// A piece of the text of a PDF page.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// `[x, y, w, h]` in page coordinates.
    pub rect: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name);
        std::fs::read(path).unwrap()
    }

    #[test]
    fn each_format_is_told_by_its_bytes() {
        use RasterFormat::*;
        let raster = MediaKind::Raster;
        for (name, kind) in [
            ("sample.png", raster(Png)),
            ("sample.jpg", raster(Jpeg)),
            ("sample.gif", raster(Gif)),
            ("sample.webp", raster(WebP)),
            ("sample.bmp", raster(Bmp)),
            ("sample.ico", raster(Ico)),
            ("sample.avif", raster(Avif)),
            ("sample.svg", MediaKind::Svg),
            ("sample.pdf", MediaKind::Pdf),
        ] {
            let found = MediaKind::detect(Path::new("no-extension"), &sample(name));
            assert_eq!(found, Some(kind), "{name}");
        }
    }

    #[test]
    fn the_extension_answers_when_the_bytes_do_not() {
        // Compressed: only the name tells it is an SVG.
        let svgz = sample("sample.svgz");
        assert_eq!(
            MediaKind::detect(Path::new("a.SVGZ"), &svgz),
            Some(MediaKind::Svg)
        );
        assert_eq!(MediaKind::detect(Path::new("a.gz"), &svgz), None);
        assert_eq!(
            MediaKind::detect(Path::new("broken.jpeg"), b"\0\0\0"),
            Some(MediaKind::Raster(RasterFormat::Jpeg))
        );
        // The bytes win over a wrong name.
        assert_eq!(
            MediaKind::detect(Path::new("photo.jpg"), &sample("sample.png")),
            Some(MediaKind::Raster(RasterFormat::Png))
        );
    }

    #[test]
    fn text_and_other_binaries_are_not_media() {
        for head in [
            &b"BMW owners manual"[..],
            b"<html><svg></svg></html>",
            b"<svgfoo>",
            b"<?xml version=\"1.0\"?><project/>",
            b"<!-- unfinished <svg>",
            b"\x7fELF\0\0",
            b"",
        ] {
            let found = MediaKind::detect(Path::new("file"), head);
            assert_eq!(found, None, "{}", String::from_utf8_lossy(head));
        }
    }

    #[test]
    fn an_svg_root_may_follow_a_prolog() {
        let head = b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"x\">\n<svg>";
        assert_eq!(
            MediaKind::detect(Path::new("file"), head),
            Some(MediaKind::Svg)
        );
    }
}
