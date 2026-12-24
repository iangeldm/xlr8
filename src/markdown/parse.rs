//! Markdown GFM parser using `pulldown-cmark` (SPEC 24).
//!
//! Converts raw Markdown (or MDX) source into an [`MdDocument`] whose blocks
//! carry 0-based inclusive source line ranges.
//!
//! The HTML that GitHub allows goes through the same stack of open tags as
//! Markdown (SPEC 40): `<div>` can hold a list of Markdown, and `**` a
//! `<kbd>`.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
};

use super::html::{self, OpenTag, Token};
use super::{
    AlertKind, Align, ImageRef, ImageSrc, Inline, Length, ListItem, MdBlock, MdBlockKind, MdCell,
    MdDocument, emoji,
};

/// Parses Markdown (or MDX when `is_mdx` is `true`) into an [`MdDocument`].
pub fn parse_markdown(source: &str, version: u64, is_mdx: bool) -> MdDocument {
    let preprocessed;
    let input = if is_mdx {
        preprocessed = preprocess_mdx(source);
        preprocessed.as_str()
    } else {
        source
    };

    let (blocks, headings) = build(input, is_mdx);
    MdDocument {
        version,
        blocks,
        headings,
    }
}

/// Strips top-level `import` / `export` lines in `.mdx` files while preserving
/// exact line count so `source_lines` maps 1:1 to the editor buffer.
fn preprocess_mdx(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_fence = false;
    let mut fence_char = b'`';
    let mut fence_len = 0usize;

    for segment in source.split_inclusive('\n') {
        let (line, nl) = match segment.strip_suffix('\n') {
            Some(l) => (l.strip_suffix('\r').unwrap_or(l), "\n"),
            None => (segment.strip_suffix('\r').unwrap_or(segment), ""),
        };
        let trimmed = line.trim_start();
        if let Some((ch, len)) = fence_delimiter(trimmed) {
            if !in_fence {
                in_fence = true;
                fence_char = ch;
                fence_len = len;
            } else if ch == fence_char && len >= fence_len && trimmed[len..].trim().is_empty() {
                in_fence = false;
            }
            out.push_str(line);
            out.push_str(nl);
            continue;
        }
        if !in_fence && is_mdx_import_or_export(trimmed) {
            out.push_str(nl);
        } else {
            out.push_str(line);
            out.push_str(nl);
        }
    }
    out
}

fn fence_delimiter(trimmed: &str) -> Option<(u8, usize)> {
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|&b| b == first).count();
    (len >= 3).then_some((first, len))
}

fn is_mdx_import_or_export(trimmed: &str) -> bool {
    trimmed.starts_with("import ")
        || trimmed.starts_with("import{")
        || trimmed.starts_with("import*")
        || trimmed.starts_with("import\"")
        || trimmed.starts_with("import'")
        || trimmed.starts_with("export ")
        || trimmed.starts_with("export{")
        || trimmed.starts_with("export*")
}

/// Maps byte offsets in a string to 0-based line numbers.
struct LineIndex {
    starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(idx + 1);
            }
        }
        Self {
            starts,
            len: text.len(),
        }
    }

    fn line_of(&self, byte_offset: usize) -> u32 {
        let clamped = byte_offset.min(self.len);
        match self.starts.binary_search(&clamped) {
            Ok(idx) => idx as u32,
            Err(idx) => idx.saturating_sub(1) as u32,
        }
    }

    fn range_to_lines(&self, text: &str, range: Range<usize>) -> (u32, u32) {
        let start = self.line_of(range.start);
        let end_byte = if range.end > range.start {
            let mut e = range.end.min(text.len());
            if e > range.start && text.as_bytes()[e - 1] == b'\n' {
                e -= 1;
            }
            if e > range.start && text.as_bytes()[e - 1] == b'\r' {
                e -= 1;
            }
            e
        } else {
            range.start
        };
        let end = self.line_of(end_byte).max(start);
        (start, end)
    }
}

/// Generates unique GitHub-style heading anchor IDs.
#[derive(Default)]
struct Slugger {
    counts: HashMap<String, usize>,
}

impl Slugger {
    fn slug(&mut self, explicit_id: Option<&str>, written: &str) -> String {
        let base = if let Some(id) = explicit_id.filter(|s| !s.is_empty()) {
            id.to_owned()
        } else {
            slugify(written)
        };
        let count = self.counts.entry(base.clone()).or_insert(0);
        let out = if *count == 0 {
            base
        } else {
            format!("{base}-{}", *count)
        };
        *count += 1;
        out
    }
}

/// GitHub-compatible heading slugifier.
pub fn slugify(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        } else if ch == ' ' {
            out.push('-');
        }
    }
    out
}

/// Flattens a slice of [`Inline`] nodes to plain text.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    collect_plain_text(inlines, &mut out);
    out
}

fn collect_plain_text(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::Image(img) => out.push_str(&img.alt),
            Inline::FootnoteRef(label) => {
                out.push('[');
                out.push_str(label);
                out.push(']');
            }
            Inline::LineBreak => out.push(' '),
            _ => collect_plain_text(inline.children(), out),
        }
    }
}

/// What an open tag, of Markdown or of HTML, makes when it closes.
enum Kind {
    Root,
    Paragraph,
    Heading {
        level: u8,
        id: Option<String>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Quote(Option<AlertKind>),
    List {
        ordered: Option<u64>,
        items: Vec<ListItem>,
    },
    Item(Option<bool>),
    Table {
        aligns: Vec<Align>,
        head: Vec<MdCell>,
        rows: Vec<Vec<MdCell>>,
        /// Rows each column is still taken for, from a `rowspan`.
        taken: Vec<usize>,
    },
    Row {
        cells: Vec<MdCell>,
        /// Every cell so far is a header.
        head: bool,
    },
    Cell {
        head: bool,
        cols: usize,
        rows: usize,
    },
    Footnote(String),
    Details {
        open: bool,
        summary: Vec<Inline>,
    },
    Summary,
    /// The term of a `<dl>`: bold.
    Term,
    /// `<div>`, `<center>`: only what is inside, with its alignment.
    Group,
    Strong,
    Emphasis,
    Strike,
    Inserted,
    Sub,
    Sup,
    Kbd,
    InlineCode,
    Link(String),
    /// An image of Markdown; its alternative text is inside.
    Image(String),
    /// `<picture>`: its sources for a dark and a light theme.
    Picture {
        dark: Option<ImageSrc>,
        light: Option<ImageSrc>,
    },
    /// Never drawn: `<script>`, `<style>`.
    Skip,
}

/// Tags inside one another that are drawn as such. Whoever reads the tree
/// calls itself for each level, so more could use up the stack.
const MAX_NESTING: usize = 64;

impl Kind {
    /// Whether it holds blocks inside a block of its own.
    fn nests(&self) -> bool {
        matches!(
            self,
            Self::Quote(_)
                | Self::List { .. }
                | Self::Item(_)
                | Self::Table { .. }
                | Self::Row { .. }
                | Self::Cell { .. }
                | Self::Details { .. }
        )
    }

    fn is_inline(&self) -> bool {
        matches!(
            self,
            Self::Strong
                | Self::Emphasis
                | Self::Strike
                | Self::Inserted
                | Self::Sub
                | Self::Sup
                | Self::Kbd
                | Self::InlineCode
                | Self::Link(_)
                | Self::Image(_)
                | Self::Picture { .. }
                | Self::Skip
        )
    }
}

struct Frame {
    kind: Kind,
    /// The tag that opened it; `None` if it was Markdown.
    html: Option<String>,
    line: u32,
    align: Align,
    in_link: bool,
    in_code: bool,
    blocks: Vec<MdBlock>,
    /// Not in a block yet.
    inlines: Vec<Inline>,
    /// After `inlines`: joined first, as a name of an emoji or an address
    /// arrives in pieces.
    text: String,
    /// Lines of `inlines` and `text`.
    inline_lines: Option<(u32, u32)>,
}

impl Frame {
    fn new(kind: Kind, html: Option<String>, line: u32) -> Self {
        Self {
            in_link: matches!(kind, Kind::Link(_)),
            in_code: matches!(kind, Kind::InlineCode | Kind::Code { .. }),
            kind,
            html,
            line,
            align: Align::None,
            blocks: Vec::new(),
            inlines: Vec::new(),
            text: String::new(),
            inline_lines: None,
        }
    }

    fn touch(&mut self, line: u32) {
        let (from, to) = self.inline_lines.unwrap_or((line, line));
        self.inline_lines = Some((from.min(line), to.max(line)));
    }

    fn settle(&mut self) {
        let text = std::mem::take(&mut self.text);
        if text.is_empty() {
        } else if self.in_code {
            self.inlines.push(Inline::Text(text));
        } else if self.in_link {
            self.inlines.extend(emoji::replace(&text));
        } else {
            for part in linkify_text(&text) {
                match part {
                    Inline::Text(text) => self.inlines.extend(emoji::replace(&text)),
                    link => self.inlines.push(link),
                }
            }
        }
    }

    /// The inlines so far become a paragraph.
    fn flush(&mut self) {
        self.settle();
        let inlines = trimmed(std::mem::take(&mut self.inlines));
        let lines = self.inline_lines.take();
        if !inlines.is_empty() {
            self.blocks.push(MdBlock {
                kind: MdBlockKind::Paragraph(inlines),
                source_lines: lines.unwrap_or((self.line, self.line)),
                align: self.align,
            });
        }
    }

    /// What is inside as one run of inlines, and the blocks that have none.
    fn into_inlines(mut self) -> (Vec<Inline>, Vec<MdBlock>) {
        if self.blocks.is_empty() {
            self.settle();
            return (trimmed(self.inlines), Vec::new());
        }
        self.flush();
        let mut out = Vec::new();
        let mut rest = Vec::new();
        for block in self.blocks {
            match block.kind {
                MdBlockKind::Paragraph(inlines) | MdBlockKind::Heading { inlines, .. } => {
                    if !out.is_empty() {
                        out.push(Inline::LineBreak);
                    }
                    out.extend(inlines);
                }
                _ => rest.push(block),
            }
        }
        (out, rest)
    }

    fn into_blocks(mut self) -> Vec<MdBlock> {
        self.flush();
        self.blocks
    }
}

struct Builder {
    /// The first one is the document, never closed.
    stack: Vec<Frame>,
    line: u32,
    is_mdx: bool,
    slugger: Slugger,
    /// The text of the open heading as it is written, for its anchor.
    heading: String,
    /// Names a link can jump to, with their line.
    anchors: Vec<(String, u32)>,
}

impl Builder {
    fn new(is_mdx: bool) -> Self {
        Self {
            stack: vec![Frame::new(Kind::Root, None, 0)],
            line: 0,
            is_mdx,
            slugger: Slugger::default(),
            heading: String::new(),
            anchors: Vec::new(),
        }
    }

    fn top(&mut self) -> &mut Frame {
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    fn open(&mut self, mut kind: Kind, html: Option<&OpenTag<'_>>) {
        if self.stack.len() > MAX_NESTING && kind.nests() {
            kind = Kind::Group;
        }
        if !kind.is_inline() {
            self.start_block();
        }
        let align = html.and_then(|tag| match tag.name.as_str() {
            "center" => Some(Align::Center),
            "th" => tag.attr("align").map_or(Some(Align::Center), align_of),
            _ => tag.attr("align").and_then(align_of),
        });
        if matches!(kind, Kind::Heading { .. }) {
            self.heading.clear();
        }
        let line = self.line;
        let mut frame = Frame::new(kind, html.map(|tag| tag.name.clone()), line);
        let parent = self.top();
        frame.in_link |= parent.in_link;
        frame.in_code |= parent.in_code;
        frame.align = align.unwrap_or(parent.align);
        parent.touch(line);
        self.stack.push(frame);
    }

    /// A block ends the `<p>` it is in, as in any browser, and the text
    /// before it is a paragraph.
    fn start_block(&mut self) {
        let mut at = self.stack.len();
        while at > 1 {
            let frame = &self.stack[at - 1];
            if frame.html.is_none() {
                break;
            }
            if matches!(frame.kind, Kind::Paragraph) {
                self.close_to(at - 1);
                break;
            }
            if !frame.kind.is_inline() {
                break;
            }
            at -= 1;
        }
        self.top().flush();
    }

    fn close_to(&mut self, len: usize) {
        while self.stack.len() > len.max(1) {
            self.close();
        }
    }

    /// Ends the last Markdown tag, and the HTML ones left open inside.
    fn close_markdown(&mut self) {
        if let Some(at) = self.stack.iter().rposition(|f| f.html.is_none()) {
            self.close_to(at);
        }
    }

    /// The last open tag for which `is` holds, not looking past one that
    /// Markdown opened nor past `stop`.
    fn find_html(&self, stop: &[&str], is: impl Fn(&str) -> bool) -> Option<usize> {
        for (at, frame) in self.stack.iter().enumerate().rev() {
            let name = frame.html.as_deref()?;
            if is(name) {
                return Some(at);
            }
            if stop.contains(&name) {
                return None;
            }
        }
        None
    }

    fn close(&mut self) {
        if self.stack.len() <= 1 {
            return;
        }
        let Some(mut frame) = self.stack.pop() else {
            return;
        };
        let source_lines = (frame.line, self.line.max(frame.line));
        let align = frame.align;
        let block = |kind| MdBlock {
            kind,
            source_lines,
            align,
        };
        match std::mem::replace(&mut frame.kind, Kind::Skip) {
            Kind::Root | Kind::Skip | Kind::Picture { .. } => {
                let inlines = std::mem::take(&mut frame.inlines);
                for inline in inlines {
                    if matches!(inline, Inline::Image(_)) {
                        self.push_inline(inline);
                    }
                }
            }
            Kind::Paragraph => {
                let markdown = frame.html.is_none();
                let mut blocks = frame.into_blocks();
                if let ([only], true) = (&mut blocks[..], markdown) {
                    only.source_lines = source_lines;
                }
                self.push_blocks(blocks);
            }
            Kind::Group => self.push_blocks(frame.into_blocks()),
            Kind::Term => {
                let mut blocks = frame.into_blocks();
                map_inlines(&mut blocks, &|c| Inline::Strong(c));
                self.push_blocks(blocks);
            }
            Kind::Heading { level, id } => {
                let written = std::mem::take(&mut self.heading);
                let (inlines, rest) = frame.into_inlines();
                if !inlines.is_empty() {
                    let id = self.slugger.slug(id.as_deref(), &written);
                    self.anchors.push((id.clone(), source_lines.0));
                    self.push_block(block(MdBlockKind::Heading { level, id, inlines }));
                }
                self.push_blocks(rest);
            }
            Kind::Code { lang, text } => {
                let text = Arc::from(text.strip_suffix('\n').unwrap_or(&text));
                let mermaid = |l: &str| l.eq_ignore_ascii_case("mermaid");
                self.push_block(block(if lang.as_deref().is_some_and(mermaid) {
                    MdBlockKind::Mermaid { source: text }
                } else {
                    MdBlockKind::Code { lang, text }
                }));
            }
            Kind::Quote(alert) => {
                let mut blocks = frame.into_blocks();
                let alert = alert.or_else(|| extract_manual_alert(&mut blocks));
                self.push_block(block(match alert {
                    Some(kind) => MdBlockKind::Alert { kind, blocks },
                    None => MdBlockKind::Quote(blocks),
                }));
            }
            Kind::List { ordered, items } => {
                self.push_blocks(frame.into_blocks());
                if !items.is_empty() {
                    self.push_block(block(MdBlockKind::List { ordered, items }));
                }
            }
            Kind::Item(task) => {
                let blocks = frame.into_blocks();
                if let Kind::List { items, .. } = &mut self.top().kind {
                    items.push(ListItem { task, blocks });
                } else {
                    self.push_blocks(blocks);
                }
            }
            Kind::Table { head, rows, .. } => {
                self.push_blocks(frame.into_blocks());
                if !head.is_empty() || !rows.is_empty() {
                    self.push_block(block(MdBlockKind::Table { head, rows }));
                }
            }
            Kind::Row { cells, head } => {
                self.push_blocks(frame.into_blocks());
                self.push_row(cells, head);
            }
            Kind::Cell { head, cols, rows } => {
                let blocks = frame.into_blocks();
                self.push_cell(MdCell { blocks, align }, head, cols, rows);
            }
            Kind::Footnote(label) => {
                let blocks = frame.into_blocks();
                self.anchors.push((format!("fn-{label}"), source_lines.0));
                self.push_block(block(MdBlockKind::FootnoteDef { label, blocks }));
            }
            Kind::Details { open, summary } => {
                let blocks = frame.into_blocks();
                let summary = if summary.is_empty() {
                    vec![Inline::Text("Details".to_owned())]
                } else {
                    summary
                };
                self.push_block(block(MdBlockKind::Details {
                    open,
                    summary,
                    blocks,
                }));
            }
            Kind::Summary => {
                let (inlines, rest) = frame.into_inlines();
                if let Kind::Details { summary, .. } = &mut self.top().kind {
                    *summary = inlines;
                } else if !inlines.is_empty() {
                    self.push_block(block(MdBlockKind::Paragraph(inlines)));
                }
                self.push_blocks(rest);
            }
            Kind::Strong => self.push_wrapped(frame, &|c| Inline::Strong(c)),
            Kind::Emphasis => self.push_wrapped(frame, &|c| Inline::Emphasis(c)),
            Kind::Strike => self.push_wrapped(frame, &|c| Inline::Strike(c)),
            Kind::Inserted => self.push_wrapped(frame, &|c| Inline::Inserted(c)),
            Kind::Sub => self.push_wrapped(frame, &|c| Inline::Sub(c)),
            Kind::Sup => self.push_wrapped(frame, &|c| Inline::Sup(c)),
            Kind::Kbd => self.push_wrapped(frame, &|c| Inline::Kbd(c)),
            Kind::InlineCode => self.push_wrapped(frame, &|c| Inline::Code(plain_text(&c))),
            Kind::Link(href) => self.push_wrapped(frame, &|children| Inline::Link {
                href: href.clone(),
                children,
            }),
            Kind::Image(src) => {
                frame.settle();
                if let Some(img) = image_at(&src, plain_text(&frame.inlines)) {
                    self.push_inline(Inline::Image(img));
                }
            }
        }
    }

    fn push_inline(&mut self, inline: Inline) {
        let line = self.line;
        let top = self.top();
        top.touch(line);
        top.settle();
        top.inlines.push(inline);
    }

    fn push_text(&mut self, text: &str) {
        let line = self.line;
        if self.top().in_code || !matches!(self.top().kind, Kind::Image(_)) {
            self.heading.push_str(text);
        }
        let top = self.top();
        top.touch(line);
        top.text.push_str(text);
    }

    fn push_block(&mut self, block: MdBlock) {
        let top = self.top();
        top.flush();
        match &mut top.kind {
            Kind::List { items, .. } if !items.is_empty() => {
                if let Some(item) = items.last_mut() {
                    item.blocks.push(block);
                }
            }
            _ => top.blocks.push(block),
        }
    }

    fn push_blocks(&mut self, blocks: Vec<MdBlock>) {
        for block in blocks {
            self.push_block(block);
        }
    }

    fn push_wrapped(&mut self, mut frame: Frame, wrap: &dyn Fn(Vec<Inline>) -> Inline) {
        if frame.blocks.is_empty() {
            frame.settle();
            if self.stack.len() > MAX_NESTING {
                for inline in frame.inlines {
                    self.push_inline(inline);
                }
            } else if !frame.inlines.is_empty() {
                self.push_inline(wrap(frame.inlines));
            }
        } else {
            let mut blocks = frame.into_blocks();
            map_inlines(&mut blocks, wrap);
            self.push_blocks(blocks);
        }
    }

    fn push_row(&mut self, cells: Vec<MdCell>, is_head: bool) {
        if let Kind::Table { head, rows, .. } = &mut self.top().kind
            && !cells.is_empty()
        {
            if is_head && head.is_empty() && rows.is_empty() {
                *head = cells;
            } else {
                rows.push(cells);
            }
        }
    }

    fn push_cell(&mut self, mut cell: MdCell, is_head: bool, cols: usize, span: usize) {
        let len = self.stack.len();
        if len < 2 {
            return;
        }
        let (tables, rows) = self.stack.split_at_mut(len - 1);
        let Some(Kind::Table { aligns, taken, .. }) = tables.last_mut().map(|f| &mut f.kind) else {
            return;
        };
        let Kind::Row { cells, head } = &mut rows[0].kind else {
            return;
        };
        let empty = || MdCell {
            blocks: Vec::new(),
            align: Align::None,
        };
        while let Some(rows) = taken.get_mut(cells.len()).filter(|rows| **rows > 0) {
            *rows -= 1;
            cells.push(empty());
        }
        if let Some(align) = aligns.get(cells.len()) {
            cell.align = *align;
        }
        *head &= is_head;
        let first = cells.len();
        if taken.len() < first + cols {
            taken.resize(first + cols, 0);
        }
        taken[first..first + cols].fill(span - 1);
        cells.push(cell);
        cells.resize_with(first + cols, empty);
    }

    /// The tags and the text of `raw`, which starts at `line`.
    fn html(&mut self, raw: &str, line: u32) {
        let mut seen = 0;
        self.line = line;
        for (at, token) in html::tokens(raw) {
            self.line += raw[seen..at].matches('\n').count() as u32;
            seen = at;
            if matches!(self.top().kind, Kind::Skip) {
                if let Token::Close(name, _) = &token
                    && self.top().html.as_deref() == Some(name)
                {
                    self.close();
                }
                continue;
            }
            match token {
                Token::Text(text) => self.html_text(text),
                Token::Open(tag) => self.html_open(&tag),
                Token::Close(name, raw) => self.html_close(&name, raw),
            }
        }
        self.line += raw[seen..].trim_end().matches('\n').count() as u32;
    }

    fn html_text(&mut self, raw: &str) {
        let decoded = html::decode(raw);
        let top = self.top();
        if let Kind::Code { text, .. } = &mut top.kind {
            // The line break right after `<pre>` is not part of it.
            let first = text.is_empty();
            let decoded = decoded.strip_prefix('\n').filter(|_| first);
            text.push_str(decoded.unwrap_or(&html::decode(raw)));
            return;
        }
        let mut out = String::with_capacity(decoded.len());
        let mut space = top.text.ends_with(' ') || (top.text.is_empty() && top.inlines.is_empty());
        for c in decoded.chars() {
            if !c.is_ascii_whitespace() {
                out.push(c);
            } else if !space {
                out.push(' ');
            }
            space = c.is_ascii_whitespace();
        }
        if !out.is_empty() {
            self.push_text(&out);
        }
    }

    fn html_open(&mut self, tag: &OpenTag<'_>) {
        for name in ["id", "name"].iter().filter_map(|a| tag.attr(a)) {
            if !name.is_empty() {
                self.anchors.push((name.to_owned(), self.line));
            }
        }
        if let Kind::Code { text, .. } = &mut self.top().kind {
            if tag.name == "br" {
                text.push('\n');
            }
            return;
        }
        // A component of MDX, whatever its name.
        let component = tag.raw[1..].starts_with(|c: char| c.is_ascii_uppercase());
        if self.is_mdx && component {
            return self.push_inline(Inline::Code(tag.raw.to_owned()));
        }
        let number = |name| tag.attr(name).and_then(|v| v.parse::<usize>().ok());
        let kind = match tag.name.as_str() {
            "p" => Kind::Paragraph,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Kind::Heading {
                level: tag.name.as_bytes()[1] - b'0',
                id: None,
            },
            "address" | "article" | "aside" | "center" | "dd" | "div" | "dl" | "figcaption"
            | "figure" | "footer" | "header" | "main" | "nav" | "section" | "caption" => {
                if tag.name == "dd" {
                    self.close_implied(&["dt", "dd"], &["dl"]);
                }
                Kind::Group
            }
            "dt" => {
                self.close_implied(&["dt", "dd"], &["dl"]);
                Kind::Term
            }
            "blockquote" => Kind::Quote(None),
            "pre" => Kind::Code {
                lang: tag.attr("lang").map(str::to_owned),
                text: String::new(),
            },
            "ul" => Kind::List {
                ordered: None,
                items: Vec::new(),
            },
            "ol" => Kind::List {
                ordered: Some(number("start").map_or(1, |n| n as u64)),
                items: Vec::new(),
            },
            "li" => {
                self.close_implied(&["li"], &["ul", "ol"]);
                Kind::Item(None)
            }
            "table" => Kind::Table {
                aligns: Vec::new(),
                head: Vec::new(),
                rows: Vec::new(),
                taken: Vec::new(),
            },
            "tr" => {
                self.close_implied(&["tr"], &["table"]);
                if !matches!(self.top().kind, Kind::Table { .. }) {
                    return;
                }
                Kind::Row {
                    cells: Vec::new(),
                    head: true,
                }
            }
            "td" | "th" => {
                self.close_implied(&["td", "th"], &["table", "tr"]);
                if matches!(self.top().kind, Kind::Table { .. }) {
                    self.open(
                        Kind::Row {
                            cells: Vec::new(),
                            head: true,
                        },
                        Some(&OpenTag::named("tr")),
                    );
                }
                if !matches!(self.top().kind, Kind::Row { .. }) {
                    return;
                }
                Kind::Cell {
                    head: tag.name == "th",
                    cols: number("colspan").unwrap_or(1).clamp(1, 32),
                    rows: number("rowspan").unwrap_or(1).clamp(1, 1000),
                }
            }
            "details" => Kind::Details {
                open: tag.attr("open").is_some(),
                summary: Vec::new(),
            },
            "summary" => Kind::Summary,
            "b" | "strong" => Kind::Strong,
            "i" | "em" | "cite" | "dfn" | "var" => Kind::Emphasis,
            "s" | "strike" | "del" => Kind::Strike,
            "ins" => Kind::Inserted,
            "sub" => Kind::Sub,
            "sup" => Kind::Sup,
            "kbd" => Kind::Kbd,
            "code" | "tt" | "samp" => Kind::InlineCode,
            "a" => match tag.attr("href") {
                Some(href) => Kind::Link(href.to_owned()),
                None => return,
            },
            "picture" => Kind::Picture {
                dark: None,
                light: None,
            },
            "source" => return self.html_source(tag),
            "img" => return self.html_image(tag),
            "br" => return self.push_inline(Inline::LineBreak),
            "hr" => return self.rule(),
            "script" | "style" | "iframe" | "title" | "textarea" | "svg" | "math" | "noscript"
            | "template" | "object" | "video" | "audio" | "xmp" | "noembed" | "noframes" => {
                Kind::Skip
            }
            // Only what is inside.
            _ => return,
        };
        self.open(kind, Some(tag));
    }

    /// A tag that ends the ones before it: `<li>` after `<li>`.
    fn close_implied(&mut self, names: &[&str], stop: &[&str]) {
        if let Some(at) = self.find_html(stop, |name| names.contains(&name)) {
            self.close_to(at);
        }
    }

    fn html_close(&mut self, name: &str, raw: &str) {
        let is_heading = |n: &str| n.len() == 2 && n.starts_with('h') && n != "hr";
        let same = |open: &str| open == name || (is_heading(open) && is_heading(name));
        if let Some(at) = self.find_html(&[], same) {
            self.close_to(at);
        } else if self.is_mdx && raw[2..].starts_with(|c: char| c.is_ascii_uppercase()) {
            self.push_inline(Inline::Code(raw.to_owned()));
        }
    }

    fn html_source(&mut self, tag: &OpenTag<'_>) {
        let media: String = tag.attr("media").unwrap_or_default().to_ascii_lowercase();
        let url = tag
            .attr("srcset")
            .and_then(|set| set.split_ascii_whitespace().next())
            .map(|url| ImageSrc::from_raw(url.trim_end_matches(',')));
        let picture = self.stack.iter_mut().rev().find_map(|f| match &mut f.kind {
            Kind::Picture { dark, light } => Some((dark, light)),
            _ => None,
        });
        if let Some((dark, light)) = picture
            && media.contains("prefers-color-scheme")
        {
            let slot = if media.contains("dark") { dark } else { light };
            *slot = slot.take().or(url);
        }
    }

    fn html_image(&mut self, tag: &OpenTag<'_>) {
        let alt = tag.attr("alt").unwrap_or_default().to_owned();
        let Some(mut img) = tag.attr("src").and_then(|src| image_at(src, alt)) else {
            return;
        };
        img.width = tag.attr("width").and_then(length_of);
        img.height = tag.attr("height").and_then(length_of);
        match tag.attr("align").map(str::to_ascii_lowercase).as_deref() {
            Some("left") => img.float = Align::Left,
            Some("right") => img.float = Align::Right,
            Some("middle" | "center" | "absmiddle") => img.middle = true,
            _ => {}
        }
        for frame in self.stack.iter().rev() {
            if let Kind::Picture { dark, light } = &frame.kind {
                img.dark = dark.clone();
                img.light = light.clone();
                break;
            }
        }
        self.push_inline(Inline::Image(img));
    }

    fn rule(&mut self) {
        self.start_block();
        let line = self.line;
        self.push_block(MdBlock {
            kind: MdBlockKind::Rule,
            source_lines: (line, line),
            align: Align::None,
        });
    }

    /// The document and its anchors, each with the block it is in.
    fn finish(mut self) -> (Vec<MdBlock>, Vec<(String, usize)>) {
        self.close_to(1);
        let blocks = match self.stack.pop() {
            Some(root) => root.into_blocks(),
            None => Vec::new(),
        };
        let mut anchors = Vec::new();
        for (name, line) in self.anchors {
            let at = blocks.iter().position(|b| b.source_lines.1 >= line);
            if let Some(at) = at.or(blocks.len().checked_sub(1)) {
                anchors.push((name, at));
            }
        }
        (blocks, anchors)
    }
}

fn align_of(value: &str) -> Option<Align> {
    match value.to_ascii_lowercase().as_str() {
        "left" => Some(Align::Left),
        "center" | "middle" => Some(Align::Center),
        "right" => Some(Align::Right),
        _ => None,
    }
}

/// `120`, `120px` or `50%`.
fn length_of(raw: &str) -> Option<Length> {
    let raw = raw.trim();
    let positive = |s: &str| {
        let value = s.trim().parse::<f32>().ok()?;
        (value.is_finite() && value > 0.0).then_some(value)
    };
    match raw.strip_suffix('%') {
        Some(percent) => positive(percent).map(Length::Percent),
        None => positive(raw.strip_suffix("px").unwrap_or(raw)).map(Length::Px),
    }
}

fn image_at(raw: &str, alt: String) -> Option<ImageRef> {
    let raw = raw.trim();
    let (url, only_dark) = if let Some(url) = raw.strip_suffix("#gh-dark-mode-only") {
        (url, Some(true))
    } else if let Some(url) = raw.strip_suffix("#gh-light-mode-only") {
        (url, Some(false))
    } else {
        (raw, None)
    };
    (!url.is_empty()).then(|| ImageRef {
        only_dark,
        ..ImageRef::new(ImageSrc::from_raw(url), alt)
    })
}

/// `inlines` without the space at its ends, nor a line break at the last one.
fn trimmed(mut inlines: Vec<Inline>) -> Vec<Inline> {
    while let Some(Inline::Text(text)) = inlines.first_mut() {
        let kept = text.trim_ascii_start();
        if kept.is_empty() {
            inlines.remove(0);
            continue;
        }
        *text = kept.to_owned();
        break;
    }
    loop {
        match inlines.last_mut() {
            Some(Inline::Text(text)) => {
                text.truncate(text.trim_ascii_end().len());
                if !text.is_empty() {
                    break;
                }
            }
            Some(Inline::LineBreak) => {}
            _ => break,
        }
        inlines.pop();
    }
    inlines
}

/// Puts what each paragraph and heading of `blocks` says inside `wrap`.
fn map_inlines(blocks: &mut [MdBlock], wrap: &dyn Fn(Vec<Inline>) -> Inline) {
    for block in blocks {
        match &mut block.kind {
            MdBlockKind::Heading { inlines, .. } | MdBlockKind::Paragraph(inlines) => {
                *inlines = vec![wrap(std::mem::take(inlines))];
            }
            MdBlockKind::Quote(blocks)
            | MdBlockKind::Alert { blocks, .. }
            | MdBlockKind::Details { blocks, .. }
            | MdBlockKind::FootnoteDef { blocks, .. } => map_inlines(blocks, wrap),
            MdBlockKind::List { items, .. } => {
                for item in items {
                    map_inlines(&mut item.blocks, wrap);
                }
            }
            MdBlockKind::Table { head, rows } => {
                for cell in head.iter_mut().chain(rows.iter_mut().flatten()) {
                    map_inlines(&mut cell.blocks, wrap);
                }
            }
            MdBlockKind::Code { .. } | MdBlockKind::Mermaid { .. } | MdBlockKind::Rule => {}
        }
    }
}

fn build(input: &str, is_mdx: bool) -> (Vec<MdBlock>, Vec<(String, usize)>) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_GFM;
    let lines = LineIndex::new(input);
    let mut b = Builder::new(is_mdx);
    // A block of HTML arrives by lines: a tag can take several.
    let mut raw_html: Option<(u32, String)> = None;

    for (event, range) in Parser::new_ext(input, options).into_offset_iter() {
        let (start, end) = lines.range_to_lines(input, range);
        b.line = start;
        match event {
            Event::Start(tag) => {
                let kind = match tag {
                    Tag::Paragraph => Kind::Paragraph,
                    Tag::Heading { level, id, .. } => Kind::Heading {
                        level: level as u8,
                        id: id.map(|s| s.to_string()),
                    },
                    Tag::CodeBlock(kind) => Kind::Code {
                        lang: match kind {
                            CodeBlockKind::Fenced(info) => {
                                info.split_whitespace().next().map(str::to_owned)
                            }
                            CodeBlockKind::Indented => None,
                        },
                        text: String::new(),
                    },
                    Tag::BlockQuote(alert) => Kind::Quote(alert.map(map_alert_kind)),
                    Tag::List(ordered) => Kind::List {
                        ordered,
                        items: Vec::new(),
                    },
                    Tag::Item => Kind::Item(None),
                    Tag::Table(aligns) => Kind::Table {
                        aligns: aligns.into_iter().map(map_align).collect(),
                        head: Vec::new(),
                        rows: Vec::new(),
                        taken: Vec::new(),
                    },
                    Tag::TableHead => Kind::Row {
                        cells: Vec::new(),
                        head: true,
                    },
                    Tag::TableRow => Kind::Row {
                        cells: Vec::new(),
                        head: false,
                    },
                    Tag::TableCell => Kind::Cell {
                        head: true,
                        cols: 1,
                        rows: 1,
                    },
                    Tag::FootnoteDefinition(label) => Kind::Footnote(label.to_string()),
                    Tag::Strong => Kind::Strong,
                    Tag::Emphasis => Kind::Emphasis,
                    Tag::Strikethrough => Kind::Strike,
                    Tag::Link { dest_url, .. } => Kind::Link(dest_url.to_string()),
                    Tag::Image { dest_url, .. } => Kind::Image(dest_url.to_string()),
                    Tag::HtmlBlock => {
                        raw_html = Some((start, String::new()));
                        continue;
                    }
                    // Not asked for in `options`.
                    _ => Kind::Group,
                };
                b.open(kind, None);
            }
            Event::End(TagEnd::HtmlBlock) => {
                if let Some((line, raw)) = raw_html.take() {
                    b.html(&raw, line);
                    if matches!(b.top().kind, Kind::Skip) {
                        b.close();
                    }
                }
            }
            Event::End(_) => {
                b.line = end;
                b.close_markdown();
            }
            Event::Text(text) => match &mut b.top().kind {
                Kind::Code { text: code, .. } => code.push_str(&text),
                _ => b.push_text(&text),
            },
            Event::Code(code) => {
                b.heading.push_str(&code);
                b.push_inline(Inline::Code(code.to_string()));
            }
            Event::SoftBreak => b.push_text(" "),
            Event::HardBreak => b.push_inline(Inline::LineBreak),
            Event::Rule => b.rule(),
            Event::TaskListMarker(checked) => {
                let item = b.stack.iter_mut().rev().find_map(|f| match &mut f.kind {
                    Kind::Item(task) => Some(task),
                    _ => None,
                });
                if let Some(task) = item {
                    *task = Some(checked);
                }
            }
            Event::FootnoteReference(label) => {
                b.anchors.push((format!("fnref-{label}"), start));
                b.push_inline(Inline::FootnoteRef(label.to_string()));
            }
            Event::Html(chunk) => match &mut raw_html {
                Some((_, raw)) => raw.push_str(&chunk),
                None => b.html(&chunk, start),
            },
            Event::InlineHtml(chunk) => b.html(&chunk, start),
            _ => {}
        }
    }
    b.finish()
}

fn map_alert_kind(kind: BlockQuoteKind) -> AlertKind {
    match kind {
        BlockQuoteKind::Note => AlertKind::Note,
        BlockQuoteKind::Tip => AlertKind::Tip,
        BlockQuoteKind::Important => AlertKind::Important,
        BlockQuoteKind::Warning => AlertKind::Warning,
        BlockQuoteKind::Caution => AlertKind::Caution,
    }
}

fn map_align(align: Alignment) -> Align {
    match align {
        Alignment::None => Align::None,
        Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

/// Detects manual `> [!NOTE]` / `[!TIP]` / etc. in a `BlockQuote` if
/// `pulldown-cmark` did not classify it as a GFM alert.
fn extract_manual_alert(blocks: &mut Vec<MdBlock>) -> Option<AlertKind> {
    let first = blocks.first_mut()?;
    let MdBlockKind::Paragraph(inlines) = &mut first.kind else {
        return None;
    };
    let Inline::Text(first_text) = inlines.first()? else {
        return None;
    };
    let kind = AlertKind::from_marker(first_text)?;
    inlines.remove(0);
    // Drop a leading line break or space right after `[!KIND]`.
    if let Some(Inline::LineBreak) = inlines.first() {
        inlines.remove(0);
    } else if let Some(Inline::Text(t)) = inlines.first()
        && t.trim().is_empty()
    {
        inlines.remove(0);
    }
    if inlines.is_empty() {
        blocks.remove(0);
    }
    Some(kind)
}

/// Splits bare `http://` and `https://` URLs inside plain text into
/// [`Inline::Link`] nodes (GFM autolinks).
fn linkify_text(text: &str) -> Vec<Inline> {
    if !text.contains("http://") && !text.contains("https://") {
        return vec![Inline::Text(text.to_owned())];
    }
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = find_url_start(rest) {
        if pos > 0 {
            out.push(Inline::Text(rest[..pos].to_owned()));
        }
        let after = &rest[pos..];
        let raw_end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
            .unwrap_or(after.len());
        let url = trim_url_trailing(&after[..raw_end]);
        if url.len() > "https://".len() || (url.starts_with("http://") && url.len() > 7) {
            out.push(Inline::Link {
                href: url.to_owned(),
                children: vec![Inline::Text(url.to_owned())],
            });
            rest = &after[url.len()..];
        } else {
            out.push(Inline::Text(after[..raw_end].to_owned()));
            rest = &after[raw_end..];
        }
    }
    if !rest.is_empty() {
        out.push(Inline::Text(rest.to_owned()));
    }
    out
}

fn find_url_start(s: &str) -> Option<usize> {
    let a = s.find("https://");
    let b = s.find("http://");
    match (a, b) {
        (Some(i), Some(j)) => Some(i.min(j)),
        (Some(i), None) | (None, Some(i)) => Some(i),
        (None, None) => None,
    }
}

fn trim_url_trailing(mut url: &str) -> &str {
    loop {
        if let Some(stripped) = url.strip_suffix(['.', ',', ';', ':', '!', '?']) {
            url = stripped;
        } else if let Some(stripped) = url.strip_suffix(')') {
            let opens = stripped.bytes().filter(|&b| b == b'(').count();
            let closes = stripped.bytes().filter(|&b| b == b')').count();
            if closes >= opens {
                url = stripped;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn headings_slugs_and_deduplication() {
        let md = "# Hello World\n\n## Hello World\n\n### Sub-section 2!\n";
        let doc = parse_markdown(md, 1, false);
        assert_eq!(doc.version, 1);
        assert_eq!(doc.blocks.len(), 3);
        assert_eq!(
            doc.headings,
            vec![
                ("hello-world".to_owned(), 0),
                ("hello-world-1".to_owned(), 1),
                ("sub-section-2".to_owned(), 2),
            ]
        );
        assert_eq!(doc.blocks[0].source_lines, (0, 0));
        assert_eq!(doc.blocks[1].source_lines, (2, 2));
        assert_eq!(doc.blocks[2].source_lines, (4, 4));
    }

    #[test]
    fn inline_styles_autolinks_and_code() {
        let md = "Text **bold** *em* ~~strike~~ `code` https://example.com/a.\n";
        let doc = parse_markdown(md, 2, false);
        assert_eq!(doc.blocks.len(), 1);
        let MdBlockKind::Paragraph(inlines) = &doc.blocks[0].kind else {
            panic!("expected paragraph");
        };
        assert!(inlines.iter().any(|i| matches!(i, Inline::Strong(_))));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Emphasis(_))));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Strike(_))));
        assert!(
            inlines
                .iter()
                .any(|i| matches!(i, Inline::Code(c) if c == "code"))
        );
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Link { href, .. } if href == "https://example.com/a"
        )));
    }

    #[test]
    fn code_and_mermaid_blocks_with_line_ranges() {
        let md = "```rust\nfn main() {}\n```\n\n```mermaid\nflowchart TD\nA --> B\n```\n";
        let doc = parse_markdown(md, 3, false);
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.blocks[0].source_lines, (0, 2));
        assert!(matches!(
            &doc.blocks[0].kind,
            MdBlockKind::Code { lang: Some(l), text } if l == "rust" && text.as_ref() == "fn main() {}"
        ));
        assert_eq!(doc.blocks[1].source_lines, (4, 7));
        assert!(matches!(
            &doc.blocks[1].kind,
            MdBlockKind::Mermaid { source } if source.as_ref() == "flowchart TD\nA --> B"
        ));
    }

    #[test]
    fn github_alerts_and_regular_quotes() {
        let md = concat!(
            "> [!NOTE]\n> A note body.\n\n",
            "> [!TIP]\n> A tip.\n\n",
            "> [!IMPORTANT]\n> Crucial.\n\n",
            "> [!WARNING]\n> Careful.\n\n",
            "> [!CAUTION]\n> Danger.\n\n",
            "> Regular quote.\n",
        );
        let doc = parse_markdown(md, 4, false);
        assert_eq!(doc.blocks.len(), 6);
        let expected = [
            AlertKind::Note,
            AlertKind::Tip,
            AlertKind::Important,
            AlertKind::Warning,
            AlertKind::Caution,
        ];
        for (idx, exp) in expected.iter().enumerate() {
            assert!(
                matches!(&doc.blocks[idx].kind, MdBlockKind::Alert { kind, blocks } if kind == exp && !blocks.is_empty()),
                "block {idx} mismatch: {:?}",
                doc.blocks[idx]
            );
        }
        assert!(matches!(&doc.blocks[5].kind, MdBlockKind::Quote(b) if b.len() == 1));
    }

    #[test]
    fn a_tree_has_a_bottom() {
        for tag in [
            "> ",
            "- ",
            "*a ",
            "<b>",
            "<div>",
            "<details>",
            "[",
            "<table><tr><td>",
        ] {
            let md = format!("{}end", tag.repeat(20_000));
            let doc = parse_markdown(&md, 1, false);
            assert!(!doc.blocks.is_empty(), "{tag}");
        }
        let doc = parse_markdown(&format!("{}end", "> ".repeat(3)), 1, false);
        let depth = |mut blocks: &[MdBlock]| {
            let mut depth = 0;
            while let Some(MdBlockKind::Quote(inner)) = blocks.first().map(|b| &b.kind) {
                depth += 1;
                blocks = inner;
            }
            depth
        };
        assert_eq!(depth(&doc.blocks), 3);
        let doc = parse_markdown(&format!("{}end", "> ".repeat(500)), 1, false);
        assert_eq!(depth(&doc.blocks), MAX_NESTING);
    }

    #[test]
    fn lists_nested_and_tasks() {
        let md = "- [x] Done\n- [ ] Todo\n  1. Nested one\n  2. Nested two\n";
        let doc = parse_markdown(md, 5, false);
        assert_eq!(doc.blocks.len(), 1);
        let MdBlockKind::List { ordered, items } = &doc.blocks[0].kind else {
            panic!("expected list");
        };
        assert_eq!(*ordered, None);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task, Some(true));
        assert_eq!(items[1].task, Some(false));
        assert!(items[1].blocks.iter().any(|b| matches!(
            b.kind,
            MdBlockKind::List {
                ordered: Some(1),
                ..
            }
        )));
    }

    #[test]
    fn tables_with_alignment() {
        let md = "| A | B | C |\n| :--- | :---: | ---: |\n| 1 | 2 | 3 |\n";
        let doc = parse_markdown(md, 6, false);
        assert_eq!(doc.blocks.len(), 1);
        let MdBlockKind::Table { head, rows } = &doc.blocks[0].kind else {
            panic!("expected table");
        };
        let aligns: Vec<Align> = rows[0].iter().map(|c| c.align).collect();
        assert_eq!(aligns, [Align::Left, Align::Center, Align::Right]);
        assert_eq!(head.len(), 3);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 3);
        assert_eq!(doc.blocks[0].source_lines, (0, 2));
    }

    #[test]
    fn rules_and_footnotes() {
        let md = "See note[^1].\n\n---\n\n[^1]: Footnote body.\n";
        let doc = parse_markdown(md, 7, false);
        assert_eq!(doc.blocks.len(), 3);
        assert!(matches!(doc.blocks[1].kind, MdBlockKind::Rule));
        assert_eq!(doc.blocks[1].source_lines, (2, 2));
        assert!(matches!(
            &doc.blocks[2].kind,
            MdBlockKind::FootnoteDef { label, blocks } if label == "1" && blocks.len() == 1
        ));
    }

    fn blocks(md: &str) -> Vec<MdBlock> {
        parse_markdown(md, 1, false).blocks
    }

    /// The inlines of a document that is one paragraph.
    fn inlines(md: &str) -> Vec<Inline> {
        let mut blocks = blocks(md);
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        match blocks.remove(0).kind {
            MdBlockKind::Paragraph(inlines) => inlines,
            other => panic!("{other:?}"),
        }
    }

    fn text_of(block: &MdBlock) -> String {
        let mut out = String::new();
        crate::markdown::walk_blocks(std::slice::from_ref(block), &mut |i| match i {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::LineBreak => out.push('\n'),
            _ => {}
        });
        out
    }

    #[test]
    fn html_images_and_alignment() {
        let doc = blocks(concat!(
            "<p align=\"center\">\n  <img src=\"logo.png\" alt=\"Logo\" width=\"120\" height=\"50%\">\n</p>\n\n",
            "<div align=\"right\">\n\n## Right\n\nText\n\n</div>\n\nAfter\n",
        ));
        assert_eq!(doc.len(), 4);
        let img = ImageRef {
            width: Some(Length::Px(120.0)),
            height: Some(Length::Percent(50.0)),
            ..ImageRef::new(
                ImageSrc::Local(PathBuf::from("logo.png")),
                "Logo".to_owned(),
            )
        };
        assert_eq!(
            doc[0].kind,
            MdBlockKind::Paragraph(vec![Inline::Image(img)])
        );
        let aligns: Vec<Align> = doc.iter().map(|b| b.align).collect();
        assert_eq!(
            aligns,
            [Align::Center, Align::Right, Align::Right, Align::None]
        );
        // A paragraph of Markdown ends the one of HTML it is in.
        let doc = blocks("<p align=\"center\">\n\nText\n\n</p>\n");
        assert_eq!((doc.len(), doc[0].align), (1, Align::None));
    }

    #[test]
    fn a_picture_has_a_source_for_each_theme() {
        let src = |s: &str| ImageSrc::Remote(format!("https://a.b/{s}"));
        let got = inlines(concat!(
            "<picture>\n<source media=\"(prefers-color-scheme: dark)\" srcset=\"https://a.b/d.png 2x\">\n",
            "<source type=\"image/webp\" srcset=\"https://a.b/w.webp\">\n",
            "<img src=\"https://a.b/l.png\" alt=\"x\">\n</picture>\n",
        ));
        let [Inline::Image(img)] = &got[..] else {
            panic!("{got:?}");
        };
        assert_eq!(img.source(true), Some(&src("d.png")));
        assert_eq!(img.source(false), Some(&src("l.png")));
        let got = inlines(
            "![a](https://a.b/1.png#gh-dark-mode-only) ![b](https://a.b/2.png#gh-light-mode-only)\n",
        );
        let shown: Vec<Option<&ImageSrc>> = got
            .iter()
            .filter_map(|i| match i {
                Inline::Image(img) => Some(img.source(true)),
                _ => None,
            })
            .collect();
        assert_eq!(shown, [Some(&src("1.png")), None]);
    }

    #[test]
    fn details_with_markdown_and_nested() {
        let doc = blocks(concat!(
            "<details>\n<summary><b>More</b> info</summary>\n\nHidden **paragraph**.\n\n",
            "<details open>\n\n- item\n\n</details>\n\n</details>\n\nAfter\n",
        ));
        assert_eq!(doc.len(), 2, "{doc:?}");
        let MdBlockKind::Details {
            open,
            summary,
            blocks,
        } = &doc[0].kind
        else {
            panic!("{doc:?}");
        };
        assert!(!open);
        assert_eq!(plain_text(summary), "More info");
        assert_eq!(doc[0].source_lines, (0, 11));
        assert!(matches!(
            &blocks[1].kind,
            MdBlockKind::Details { open: true, blocks, .. } if blocks.len() == 1
        ));
        assert!(matches!(doc[1].kind, MdBlockKind::Paragraph(_)));
        // Never closed.
        assert_eq!(blocks_len("<details>\n\ntext\n"), 1);
    }

    fn blocks_len(md: &str) -> usize {
        blocks(md).len()
    }

    #[test]
    fn html_tables_and_lists() {
        let doc = blocks(concat!(
            "<table>\n<tr><th>A</th><th align=\"right\">B</th></tr>\n",
            "<tr><td rowspan=2>1</td><td>\n\n**two**\n\n</td></tr>\n<tr><td>3</td></tr>\n",
            "<tr><td colspan=2><img src=\"a.png\"></td></tr>\n</table>\n",
        ));
        let [
            MdBlock {
                kind: MdBlockKind::Table { head, rows },
                ..
            },
        ] = &doc[..]
        else {
            panic!("{doc:?}");
        };
        assert_eq!(head.len(), 2);
        assert_eq!(
            (head[0].align, head[1].align),
            (Align::Center, Align::Right)
        );
        assert!(rows.iter().all(|r| r.len() == 2), "{rows:?}");
        assert!(matches!(
            &rows[0][1].blocks[0].kind,
            MdBlockKind::Paragraph(i) if matches!(i[0], Inline::Strong(_))
        ));
        assert!(rows[1][0].blocks.is_empty());
        assert_eq!(text_of(&rows[1][1].blocks[0]), "3");

        let doc = blocks("<ol start=\"3\"><li>a<li>b<ul><li>c</li></ul></li></ol>\n");
        let MdBlockKind::List {
            ordered: Some(3),
            items,
        } = &doc[0].kind
        else {
            panic!("{doc:?}");
        };
        assert_eq!((items.len(), items[1].blocks.len()), (2, 2));
        // Inside a table of Markdown.
        let doc = blocks("| a |\n|---|\n| x<br>y <ul><li>z</li></ul> |\n");
        let MdBlockKind::Table { rows, .. } = &doc[0].kind else {
            panic!("{doc:?}");
        };
        assert_eq!(rows[0][0].blocks.len(), 2);
    }

    #[test]
    fn html_inside_text() {
        let got = inlines(
            "Press <kbd>Ctrl</kbd>, H<sub>2</sub>O, x<sup>2</sup>, <ins>i</ins> <del>d</del> <code>c &amp; d</code>\n",
        );
        let has = |is: fn(&Inline) -> bool| got.iter().any(is);
        assert!(has(|i| matches!(i, Inline::Kbd(_))));
        assert!(has(|i| matches!(i, Inline::Sub(_))));
        assert!(has(|i| matches!(i, Inline::Sup(_))));
        assert!(has(|i| matches!(i, Inline::Inserted(_))));
        assert!(has(|i| matches!(i, Inline::Strike(_))));
        assert!(has(|i| matches!(i, Inline::Code(c) if c == "c & d")));
        // Left open, it ends with its paragraph.
        assert_eq!(blocks("a <b>b\n\nc\n").len(), 2);
        let doc = blocks("<a href=\"https://a.b\"><h1 align=\"center\">Hi</h1></a>\n");
        assert!(matches!(
            &doc[0].kind,
            MdBlockKind::Heading { level: 1, inlines, .. } if matches!(inlines[0], Inline::Link { .. })
        ));
    }

    #[test]
    fn what_is_never_drawn_and_what_only_shows_its_inside() {
        for md in [
            "<script>\nif (a<b) \"x</p>\n\nalert(1)\n</script>\n",
            "<style>p { color: red }</style>\n",
            "<!-- a\n\ncomment -->\n",
            "<iframe src=\"x\"></iframe>\n",
        ] {
            assert_eq!(blocks(md), [], "{md}");
        }
        assert_eq!(text_of(&blocks("a <script>b()</script>c\n")[0]), "a c");
        assert_eq!(
            text_of(&blocks("<foo>in <bar>side</bar></foo>\n")[0]),
            "in side"
        );
        // Cut anywhere, it still reads.
        let md = "<table><tr><td><a href='x'>**a**\n\n<pre>x</pre></td><details><summary>s\n\n- <b>x</details></table>";
        for end in 0..md.len() {
            blocks(&md[..end]);
        }
    }

    #[test]
    fn code_keeps_its_text() {
        let doc = blocks("<pre>\na  <b>b</b>\n\n  &lt;c&gt; :rocket:\n</pre>\n");
        let MdBlockKind::Code { text, .. } = &doc[0].kind else {
            panic!("{doc:?}");
        };
        assert_eq!(text.as_ref(), "a  b\n\n  <c> :rocket:");
        let got = inlines("`:rocket:` :white_check_mark: https://a.b/x_y_z\n");
        assert_eq!(got[0], Inline::Code(":rocket:".to_owned()));
        assert_eq!(got[1], Inline::Text(" ✅ ".to_owned()));
        assert!(matches!(&got[2], Inline::Link { href, .. } if href == "https://a.b/x_y_z"));
    }

    #[test]
    fn anchors() {
        let doc = parse_markdown(
            "## :rocket: Quick start\n\n<a name=\"other\"></a>\n\ntext\n\n<div>\n\n## In a div\n\n</div>\n",
            1,
            false,
        );
        let at = |name: &str| doc.headings.iter().find(|(n, _)| n == name).map(|h| h.1);
        assert_eq!(at("rocket-quick-start"), Some(0));
        assert_eq!(at("other"), Some(1));
        assert_eq!(at("in-a-div"), Some(2));
    }

    #[test]
    fn mdx_omits_imports_preserves_line_numbers_and_renders_jsx_as_code() {
        let mdx = "import Button from './Button'\nexport const meta = {}\n\n# Title\n\nHello <Button /> world\n";
        let doc = parse_markdown(mdx, 9, true);
        assert_eq!(doc.blocks.len(), 2);
        // `# Title` is still on 0-based line 3!
        assert_eq!(doc.blocks[0].source_lines, (3, 3));
        assert_eq!(doc.blocks[1].source_lines, (5, 5));
        let MdBlockKind::Paragraph(inlines) = &doc.blocks[1].kind else {
            panic!("expected paragraph");
        };
        assert!(
            inlines
                .iter()
                .any(|i| matches!(i, Inline::Code(c) if c == "<Button />"))
        );
    }

    #[test]
    fn the_readme_of_xlr8() {
        let doc = parse_markdown(include_str!("../../README.md"), 1, false);
        // No tag is left as text.
        let mut shown = String::new();
        crate::markdown::walk_blocks(&doc.blocks, &mut |inline| {
            if let Inline::Text(text) = inline {
                shown.push_str(text);
                shown.push('\n');
            }
        });
        for tag in ["<p", "</p", "<a ", "<img", "<div", "<h1", "<br", "align="] {
            assert!(!shown.contains(tag), "{tag}");
        }
        // The badges are links in one centered paragraph.
        let badges = doc.blocks.iter().find_map(|block| {
            let MdBlockKind::Paragraph(inlines) = &block.kind else {
                return None;
            };
            let is_badge = |inline: &&Inline| {
                matches!(inline, Inline::Link { children, .. }
                    if matches!(children[..], [Inline::Image(_)]))
            };
            let count = inlines.iter().filter(is_badge).count();
            (count > 1).then_some((block.align, count))
        });
        assert!(matches!(badges, Some((Align::Center, 3..))), "{badges:?}");
    }
}
