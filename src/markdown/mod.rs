//! Markdown GFM AST, parser and background worker (SPEC 24).
//!
//! Parsing runs off the UI thread on `markdown-worker` (spawned lazily on
//! first preview) and produces a block tree with 0-based inclusive source
//! line ranges so preview <-> code navigation stays synchronized.

#![allow(dead_code)]

mod emoji;
pub mod fetch;
mod html;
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
    /// Where its lines go, from an `align` of the HTML around it.
    pub align: Align,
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
        /// Empty if it has none.
        head: Vec<MdCell>,
        rows: Vec<Vec<MdCell>>,
    },
    Details {
        /// Starts open (`<details open>`).
        open: bool,
        summary: Vec<Inline>,
        blocks: Vec<MdBlock>,
    },
    Rule,
    FootnoteDef {
        label: String,
        blocks: Vec<MdBlock>,
    },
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

/// A cell of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct MdCell {
    pub blocks: Vec<MdBlock>,
    pub align: Align,
}

/// Horizontal alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Align {
    #[default]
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
    /// `<ins>`: underlined.
    Inserted(Vec<Inline>),
    Sub(Vec<Inline>),
    Sup(Vec<Inline>),
    /// `<kbd>`: a key.
    Kbd(Vec<Inline>),
    Code(String),
    Link {
        href: String,
        children: Vec<Inline>,
    },
    Image(ImageRef),
    FootnoteRef(String),
    LineBreak,
}

impl Inline {
    /// What is inside it.
    pub fn children(&self) -> &[Inline] {
        match self {
            Self::Strong(c)
            | Self::Emphasis(c)
            | Self::Strike(c)
            | Self::Inserted(c)
            | Self::Sub(c)
            | Self::Sup(c)
            | Self::Kbd(c)
            | Self::Link { children: c, .. } => c,
            Self::Text(_)
            | Self::Code(_)
            | Self::Image(_)
            | Self::FootnoteRef(_)
            | Self::LineBreak => &[],
        }
    }
}

/// Calls `see` with every inline of `inlines`, the ones inside others too.
pub fn walk_inlines(inlines: &[Inline], see: &mut dyn FnMut(&Inline)) {
    for inline in inlines {
        see(inline);
        walk_inlines(inline.children(), see);
    }
}

/// Calls `see` with every inline of `blocks`.
pub fn walk_blocks(blocks: &[MdBlock], see: &mut dyn FnMut(&Inline)) {
    for block in blocks {
        match &block.kind {
            MdBlockKind::Heading { inlines, .. } | MdBlockKind::Paragraph(inlines) => {
                walk_inlines(inlines, see);
            }
            MdBlockKind::Quote(blocks)
            | MdBlockKind::Alert { blocks, .. }
            | MdBlockKind::FootnoteDef { blocks, .. } => walk_blocks(blocks, see),
            MdBlockKind::Details {
                summary, blocks, ..
            } => {
                walk_inlines(summary, see);
                walk_blocks(blocks, see);
            }
            MdBlockKind::List { items, .. } => {
                for item in items {
                    walk_blocks(&item.blocks, see);
                }
            }
            MdBlockKind::Table { head, rows } => {
                for cell in head.iter().chain(rows.iter().flatten()) {
                    walk_blocks(&cell.blocks, see);
                }
            }
            MdBlockKind::Code { .. } | MdBlockKind::Mermaid { .. } | MdBlockKind::Rule => {}
        }
    }
}

/// A size of the `width` or `height` of an image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Px(f32),
    /// Of the space there is.
    Percent(f32),
}

/// Reference to a local or remote image.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRef {
    pub src: ImageSrc,
    /// In its place with a dark theme, and with a light one (`<picture>`).
    pub dark: Option<ImageSrc>,
    pub light: Option<ImageSrc>,
    /// Shown only with a dark theme (`Some(true)`) or a light one
    /// (`#gh-dark-mode-only`, `#gh-light-mode-only`).
    pub only_dark: Option<bool>,
    pub alt: String,
    pub width: Option<Length>,
    pub height: Option<Length>,
    /// `align="left"` or `"right"`: the text goes around it.
    pub float: Align,
    /// `align="middle"`: the text is at the middle of its height.
    pub middle: bool,
}

impl ImageRef {
    pub fn new(src: ImageSrc, alt: String) -> Self {
        Self {
            src,
            dark: None,
            light: None,
            only_dark: None,
            alt,
            width: None,
            height: None,
            float: Align::None,
            middle: false,
        }
    }

    /// The image for a dark or a light theme; `None` if it has none there.
    pub fn source(&self, dark: bool) -> Option<&ImageSrc> {
        if self.only_dark.is_some_and(|only| only != dark) {
            return None;
        }
        let own = if dark { &self.dark } else { &self.light };
        Some(own.as_ref().unwrap_or(&self.src))
    }
}

/// An image of a document, decoded.
#[derive(Debug, Clone)]
pub struct MdImage {
    pub image: crate::media::DecodedImage,
    /// Its size in the page's pixels: a drawing is decoded larger.
    pub natural: (u32, u32),
}

impl From<crate::media::DecodedImage> for MdImage {
    fn from(image: crate::media::DecodedImage) -> Self {
        let natural = (image.width, image.height);
        Self { image, natural }
    }
}

/// Cache key for a local or remote image referenced by a Markdown document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImageKey {
    Local(PathBuf),
    Remote(String),
    /// One drawn by its font, at a size in pixels.
    Emoji(String, u32),
}

/// Source location of an image referenced by Markdown or HTML `<img>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImageSrc {
    Local(PathBuf),
    Remote(String),
}

impl ImageSrc {
    /// The image at `raw`. A file of a GitHub page (`/blob/`) is the file
    /// itself, and `data:` goes with the remote ones: it is decoded the same
    /// way, without a request.
    pub fn from_raw(raw: &str) -> Self {
        let raw = raw.trim();
        let scheme = |s: &str| {
            raw.get(..s.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(s))
        };
        if let Some(path) = raw.strip_prefix("//") {
            return Self::Remote(format!("https://{path}"));
        }
        if scheme("https://github.com/") {
            let url = raw.split(['?', '#']).next().unwrap_or(raw);
            return Self::Remote(if url.contains("/blob/") {
                url.replacen("/blob/", "/raw/", 1)
            } else {
                raw.to_owned()
            });
        }
        if scheme("http://") || scheme("https://") || scheme("data:") {
            return Self::Remote(raw.to_owned());
        }
        let path = raw.split(['?', '#']).next().unwrap_or(raw);
        Self::Local(PathBuf::from(percent_decode(path)))
    }
}

impl ImageKey {
    /// Whether it can be loaded: with remote images off, nothing asks the
    /// network for one.
    pub fn may_load(&self, remote_images: bool) -> bool {
        match self {
            Self::Remote(url) => remote_images || is_data_url(url),
            Self::Local(_) | Self::Emoji(..) => true,
        }
    }
}

/// Whether the image is in its own address, with no request to make.
pub fn is_data_url(url: &str) -> bool {
    url.get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
}

/// `text` with its `%20` resolved; as it is if they are not UTF-8.
pub fn percent_decode(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        let mut ahead = bytes.clone();
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        if b == b'%'
            && let Some(high) = digit(ahead.next())
            && let Some(low) = digit(ahead.next())
        {
            out.push((high * 16 + low) as u8);
            bytes = ahead;
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_an_image_is() {
        let remote = |url: &str| ImageSrc::Remote(url.to_owned());
        let local = |path: &str| ImageSrc::Local(PathBuf::from(path));
        for (raw, src) in [
            (
                "https://github.com/o/r/blob/main/a.png?raw=true",
                remote("https://github.com/o/r/raw/main/a.png"),
            ),
            ("//img.dev/a.svg", remote("https://img.dev/a.svg")),
            ("HTTPS://img.dev/a", remote("HTTPS://img.dev/a")),
            (
                "data:image/png;base64,AA",
                remote("data:image/png;base64,AA"),
            ),
            ("docs/a%20b.png?raw=true", local("docs/a b.png")),
            ("/assets/a.png#x", local("/assets/a.png")),
            ("100%.png", local("100%.png")),
        ] {
            assert_eq!(ImageSrc::from_raw(raw), src, "{raw}");
        }
    }

    #[test]
    fn the_image_of_a_theme() {
        let src = |s: &str| ImageSrc::Remote(s.to_owned());
        let mut img = ImageRef::new(src("a"), String::new());
        assert_eq!(img.source(true), Some(&src("a")));
        img.dark = Some(src("d"));
        assert_eq!(img.source(true), Some(&src("d")));
        assert_eq!(img.source(false), Some(&src("a")));
        img.only_dark = Some(true);
        assert_eq!(img.source(false), None);
    }

    #[test]
    fn nothing_is_asked_of_the_network_with_remote_images_off() {
        let key = |raw: &str| match ImageSrc::from_raw(raw) {
            ImageSrc::Remote(url) => ImageKey::Remote(url),
            ImageSrc::Local(path) => ImageKey::Local(path),
        };
        let remote = [
            "https://example.com/a.png",
            "http://example.com/a.png",
            "//example.com/a.png",
            "https://github.com/o/r/blob/main/a.png",
        ];
        for raw in remote {
            assert!(!key(raw).may_load(false), "{raw}");
            assert!(key(raw).may_load(true), "{raw}");
        }
        for raw in ["a.png", "/a.png", "data:image/png;base64,AA=="] {
            assert!(key(raw).may_load(false), "{raw}");
        }
    }
}
