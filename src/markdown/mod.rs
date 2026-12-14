//! Markdown GFM AST, parser and background worker (SPEC 24).
//!
//! Parsing runs off the UI thread on `markdown-worker` (spawned lazily on
//! first preview) and produces a block tree with 0-based inclusive source
//! line ranges so preview <-> code navigation stays synchronized.

#![allow(dead_code)]

pub mod fetch;
pub mod mermaid;
pub mod parse;
pub mod worker;

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Parsed Markdown document ready for layout and rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct MdDocument {
    pub version: u64,
    pub blocks: Vec<MdBlock>,
    /// Mapping of heading anchor slug (`id`) to top-level block index.
    pub headings: Vec<(String, usize)>,
}

/// A single block-level Markdown node with its 0-based inclusive line span
/// in the source buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct MdBlock {
    pub kind: MdBlockKind,
    /// 0-based inclusive `(start_line, end_line)` in the editor buffer.
    pub source_lines: (u32, u32),
}

/// Kind of block-level Markdown element.
#[derive(Debug, Clone, PartialEq)]
pub enum MdBlockKind {
    Heading {
        level: u8,
        id: String,
        inlines: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Code {
        lang: Option<String>,
        text: Arc<str>,
    },
    Mermaid {
        source: Arc<str>,
    },
    Quote(Vec<MdBlock>),
    Alert {
        kind: AlertKind,
        blocks: Vec<MdBlock>,
    },
    List {
        ordered: Option<u64>,
        items: Vec<ListItem>,
    },
    Table {
        align: Vec<Align>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Image(ImageRef),
    Details {
        summary: Vec<Inline>,
        blocks: Vec<MdBlock>,
    },
    Rule,
    FootnoteDef {
        label: String,
        blocks: Vec<MdBlock>,
    },
    /// Unsupported raw HTML shown as muted text.
    Html(String),
}

/// GitHub-style alert callout kinds (`> [!NOTE]`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    /// Display title for the alert header.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }

    /// Parses a `[!KIND]` marker (case-insensitive).
    pub fn from_marker(marker: &str) -> Option<Self> {
        let trimmed = marker.trim();
        let inner = trimmed.strip_prefix("[!")?.strip_suffix(']')?;
        match inner.to_ascii_uppercase().as_str() {
            "NOTE" => Some(Self::Note),
            "TIP" => Some(Self::Tip),
            "IMPORTANT" => Some(Self::Important),
            "WARNING" => Some(Self::Warning),
            "CAUTION" => Some(Self::Caution),
            _ => None,
        }
    }
}

/// A single item inside an ordered or unordered list.
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// `Some(true)` for `[x]`, `Some(false)` for `[ ]`, `None` for normal items.
    pub task: Option<bool>,
    pub blocks: Vec<MdBlock>,
}

/// Column alignment in a GFM table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// Inline-level Markdown node.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strike(Vec<Inline>),
    Code(String),
    Link { href: String, children: Vec<Inline> },
    Image(ImageRef),
    FootnoteRef(String),
    LineBreak,
}

/// Reference to a local or remote image.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRef {
    pub src: ImageSrc,
    pub alt: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub center: bool,
}

/// Cache key for a local or remote image referenced by a Markdown document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImageKey {
    Local(PathBuf),
    Remote(String),
}

/// Source location of an image referenced by Markdown or HTML `<img>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImageSrc {
    Local(PathBuf),
    Remote(String),
}

impl ImageSrc {
    /// Classifies an image URL/path string as remote (`http://` / `https://`)
    /// or local.
    pub fn from_raw(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            Self::Remote(trimmed.to_owned())
        } else {
            Self::Local(PathBuf::from(trimmed))
        }
    }
}

/// Returns `true` for `.md`, `.markdown` and `.mdx` paths (case-insensitive).
pub fn is_markdown_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    ext.eq_ignore_ascii_case("md")
        || ext.eq_ignore_ascii_case("markdown")
        || ext.eq_ignore_ascii_case("mdx")
}

/// Returns `true` for `.mdx` paths (case-insensitive).
pub fn is_mdx_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mdx"))
}
