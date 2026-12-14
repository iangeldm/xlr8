//! Markdown GFM parser using `pulldown-cmark` (SPEC 24).
//!
//! Converts raw Markdown (or MDX) source into an [`MdDocument`] whose blocks
//! carry 0-based inclusive source line ranges.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use super::{
    AlertKind, Align, ImageRef, ImageSrc, Inline, ListItem, MdBlock, MdBlockKind, MdDocument,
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

    let lines = LineIndex::new(input);
    let mut slugger = Slugger::default();
    let blocks = parse_blocks(input, &lines, 0, is_mdx, &mut slugger);

    let mut headings = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        if let MdBlockKind::Heading { id, .. } = &block.kind {
            headings.push((id.clone(), idx));
        }
    }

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

    fn range_to_lines(&self, text: &str, range: Range<usize>, line_offset: u32) -> (u32, u32) {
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
        (start + line_offset, end + line_offset)
    }
}

/// Generates unique GitHub-style heading anchor IDs.
#[derive(Default)]
struct Slugger {
    counts: HashMap<String, usize>,
}

impl Slugger {
    fn slug(&mut self, explicit_id: Option<&str>, inlines: &[Inline]) -> String {
        let base = if let Some(id) = explicit_id.filter(|s| !s.is_empty()) {
            id.to_owned()
        } else {
            slugify(&plain_text(inlines))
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
            Inline::Strong(c)
            | Inline::Emphasis(c)
            | Inline::Strike(c)
            | Inline::Link { children: c, .. } => collect_plain_text(c, out),
            Inline::Image(img) => out.push_str(&img.alt),
            Inline::FootnoteRef(label) => {
                out.push('[');
                out.push_str(label);
                out.push(']');
            }
            Inline::LineBreak => out.push(' '),
        }
    }
}

enum Container {
    Root(Vec<MdBlock>),
    Paragraph {
        start: usize,
        inlines: Vec<Inline>,
    },
    Heading {
        start: usize,
        level: u8,
        explicit_id: Option<String>,
        inlines: Vec<Inline>,
    },
    Code {
        start: usize,
        lang: Option<String>,
        text: String,
    },
    BlockQuote {
        start: usize,
        alert: Option<AlertKind>,
        blocks: Vec<MdBlock>,
    },
    List {
        start: usize,
        ordered: Option<u64>,
        items: Vec<ListItem>,
    },
    ListItem {
        start: usize,
        task: Option<bool>,
        blocks: Vec<MdBlock>,
        pending_inlines: Vec<Inline>,
        pending_start: Option<usize>,
    },
    Table {
        start: usize,
        align: Vec<Align>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
        in_head: bool,
    },
    TableRow {
        cells: Vec<Vec<Inline>>,
    },
    TableCell {
        inlines: Vec<Inline>,
    },
    FootnoteDef {
        start: usize,
        label: String,
        blocks: Vec<MdBlock>,
    },
    HtmlBlock {
        start: usize,
        raw: String,
    },
    Details {
        start_line: u32,
        summary: Vec<Inline>,
        blocks: Vec<MdBlock>,
    },
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strike(Vec<Inline>),
    Link {
        href: String,
        children: Vec<Inline>,
    },
    Image {
        src: ImageSrc,
        alt: String,
        center: bool,
    },
}

fn parse_blocks(
    input: &str,
    lines: &LineIndex,
    line_offset: u32,
    is_mdx: bool,
    slugger: &mut Slugger,
) -> Vec<MdBlock> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    options.insert(Options::ENABLE_GFM);

    let mut stack = vec![Container::Root(Vec::new())];
    let mut center_depth: usize = 0;

    for (event, range) in Parser::new_ext(input, options).into_offset_iter() {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::Paragraph {
                        start: range.start,
                        inlines: Vec::new(),
                    });
                }
                Tag::Heading { level, id, .. } => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::Heading {
                        start: range.start,
                        level: heading_level_u8(level),
                        explicit_id: id.map(|s| s.to_string()),
                        inlines: Vec::new(),
                    });
                }
                Tag::CodeBlock(kind) => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => {
                            let first = info.split_whitespace().next().unwrap_or("").trim();
                            if first.is_empty() {
                                None
                            } else {
                                Some(first.to_owned())
                            }
                        }
                        CodeBlockKind::Indented => None,
                    };
                    stack.push(Container::Code {
                        start: range.start,
                        lang,
                        text: String::new(),
                    });
                }
                Tag::BlockQuote(kind) => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::BlockQuote {
                        start: range.start,
                        alert: kind.map(map_alert_kind),
                        blocks: Vec::new(),
                    });
                }
                Tag::List(ordered) => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::List {
                        start: range.start,
                        ordered,
                        items: Vec::new(),
                    });
                }
                Tag::Item => {
                    stack.push(Container::ListItem {
                        start: range.start,
                        task: None,
                        blocks: Vec::new(),
                        pending_inlines: Vec::new(),
                        pending_start: None,
                    });
                }
                Tag::Table(aligns) => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::Table {
                        start: range.start,
                        align: aligns.into_iter().map(map_align).collect(),
                        head: Vec::new(),
                        rows: Vec::new(),
                        in_head: false,
                    });
                }
                Tag::TableHead => {
                    if let Some(Container::Table { in_head, .. }) = stack.last_mut() {
                        *in_head = true;
                    }
                    stack.push(Container::TableRow { cells: Vec::new() });
                }
                Tag::TableRow => {
                    stack.push(Container::TableRow { cells: Vec::new() });
                }
                Tag::TableCell => {
                    stack.push(Container::TableCell {
                        inlines: Vec::new(),
                    });
                }
                Tag::FootnoteDefinition(label) => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::FootnoteDef {
                        start: range.start,
                        label: label.to_string(),
                        blocks: Vec::new(),
                    });
                }
                Tag::HtmlBlock => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                    stack.push(Container::HtmlBlock {
                        start: range.start,
                        raw: String::new(),
                    });
                }
                Tag::Strong => stack.push(Container::Strong(Vec::new())),
                Tag::Emphasis => stack.push(Container::Emphasis(Vec::new())),
                Tag::Strikethrough => stack.push(Container::Strike(Vec::new())),
                Tag::Link { dest_url, .. } => stack.push(Container::Link {
                    href: dest_url.to_string(),
                    children: Vec::new(),
                }),
                Tag::Image { dest_url, .. } => stack.push(Container::Image {
                    src: ImageSrc::from_raw(&dest_url),
                    alt: String::new(),
                    center: center_depth > 0,
                }),
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Paragraph => {
                    if let Some(Container::Paragraph { start, inlines }) = stack.pop() {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        let block = paragraph_or_image(inlines, center_depth > 0, source_lines);
                        push_block(&mut stack, block);
                    }
                }
                TagEnd::Heading(_) => {
                    if let Some(Container::Heading {
                        start,
                        level,
                        explicit_id,
                        inlines,
                    }) = stack.pop()
                    {
                        let id = slugger.slug(explicit_id.as_deref(), &inlines);
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        push_block(
                            &mut stack,
                            MdBlock {
                                kind: MdBlockKind::Heading { level, id, inlines },
                                source_lines,
                            },
                        );
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some(Container::Code { start, lang, text }) = stack.pop() {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        let trimmed = text.strip_suffix('\n').unwrap_or(&text);
                        let kind = if lang
                            .as_deref()
                            .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
                        {
                            MdBlockKind::Mermaid {
                                source: Arc::from(trimmed),
                            }
                        } else {
                            MdBlockKind::Code {
                                lang,
                                text: Arc::from(trimmed),
                            }
                        };
                        push_block(&mut stack, MdBlock { kind, source_lines });
                    }
                }
                TagEnd::BlockQuote(_) => {
                    if let Some(Container::BlockQuote {
                        start,
                        alert,
                        mut blocks,
                    }) = stack.pop()
                    {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        let kind = if let Some(kind) = alert {
                            MdBlockKind::Alert { kind, blocks }
                        } else if let Some(kind) = extract_manual_alert(&mut blocks) {
                            MdBlockKind::Alert { kind, blocks }
                        } else {
                            MdBlockKind::Quote(blocks)
                        };
                        push_block(&mut stack, MdBlock { kind, source_lines });
                    }
                }
                TagEnd::List(_) => {
                    if let Some(Container::List {
                        start,
                        ordered,
                        items,
                    }) = stack.pop()
                    {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        push_block(
                            &mut stack,
                            MdBlock {
                                kind: MdBlockKind::List { ordered, items },
                                source_lines,
                            },
                        );
                    }
                }
                TagEnd::Item => {
                    flush_item_inlines(&mut stack, input, lines, line_offset, range.end);
                    if let Some(Container::ListItem { task, blocks, .. }) = stack.pop()
                        && let Some(Container::List { items, .. }) = stack.last_mut()
                    {
                        items.push(ListItem { task, blocks });
                    }
                }
                TagEnd::Table => {
                    if let Some(Container::Table {
                        start,
                        align,
                        head,
                        rows,
                        ..
                    }) = stack.pop()
                    {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        push_block(
                            &mut stack,
                            MdBlock {
                                kind: MdBlockKind::Table { align, head, rows },
                                source_lines,
                            },
                        );
                    }
                }
                TagEnd::TableHead => {
                    if let Some(Container::TableRow { cells }) = stack.pop()
                        && let Some(Container::Table { head, in_head, .. }) = stack.last_mut()
                    {
                        *head = cells;
                        *in_head = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(Container::TableRow { cells }) = stack.pop()
                        && let Some(Container::Table { rows, .. }) = stack.last_mut()
                    {
                        rows.push(cells);
                    }
                }
                TagEnd::TableCell => {
                    if let Some(Container::TableCell { inlines }) = stack.pop()
                        && let Some(Container::TableRow { cells }) = stack.last_mut()
                    {
                        cells.push(inlines);
                    }
                }
                TagEnd::FootnoteDefinition => {
                    if let Some(Container::FootnoteDef {
                        start,
                        label,
                        blocks,
                    }) = stack.pop()
                    {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        push_block(
                            &mut stack,
                            MdBlock {
                                kind: MdBlockKind::FootnoteDef { label, blocks },
                                source_lines,
                            },
                        );
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some(Container::HtmlBlock { start, raw }) = stack.pop() {
                        let source_lines =
                            lines.range_to_lines(input, start..range.end, line_offset);
                        handle_html_block(
                            &raw,
                            source_lines,
                            is_mdx,
                            &mut center_depth,
                            &mut stack,
                            slugger,
                        );
                    }
                }
                TagEnd::Strong => {
                    if let Some(Container::Strong(c)) = stack.pop() {
                        push_inline(&mut stack, Inline::Strong(c), range.start);
                    }
                }
                TagEnd::Emphasis => {
                    if let Some(Container::Emphasis(c)) = stack.pop() {
                        push_inline(&mut stack, Inline::Emphasis(c), range.start);
                    }
                }
                TagEnd::Strikethrough => {
                    if let Some(Container::Strike(c)) = stack.pop() {
                        push_inline(&mut stack, Inline::Strike(c), range.start);
                    }
                }
                TagEnd::Link => {
                    if let Some(Container::Link { href, children }) = stack.pop() {
                        push_inline(&mut stack, Inline::Link { href, children }, range.start);
                    }
                }
                TagEnd::Image => {
                    if let Some(Container::Image { src, alt, center }) = stack.pop() {
                        push_inline(
                            &mut stack,
                            Inline::Image(ImageRef {
                                src,
                                alt,
                                width: None,
                                height: None,
                                center,
                            }),
                            range.start,
                        );
                    }
                }
                _ => {}
            },
            Event::Text(text) => match stack.last_mut() {
                Some(Container::Code { text: buf, .. }) => buf.push_str(&text),
                Some(Container::Image { alt, .. }) => alt.push_str(&text),
                _ => {
                    let in_link = stack.iter().any(|c| matches!(c, Container::Link { .. }));
                    if in_link {
                        push_inline(&mut stack, Inline::Text(text.to_string()), range.start);
                    } else {
                        for inline in linkify_text(&text) {
                            push_inline(&mut stack, inline, range.start);
                        }
                    }
                }
            },
            Event::Code(code) => match stack.last_mut() {
                Some(Container::Image { alt, .. }) => alt.push_str(&code),
                _ => push_inline(&mut stack, Inline::Code(code.to_string()), range.start),
            },
            Event::SoftBreak => match stack.last_mut() {
                Some(Container::Image { alt, .. }) => alt.push(' '),
                _ => push_inline(&mut stack, Inline::Text(" ".to_owned()), range.start),
            },
            Event::HardBreak => {
                push_inline(&mut stack, Inline::LineBreak, range.start);
            }
            Event::Rule => {
                flush_item_inlines(&mut stack, input, lines, line_offset, range.start);
                let source_lines = lines.range_to_lines(input, range, line_offset);
                push_block(
                    &mut stack,
                    MdBlock {
                        kind: MdBlockKind::Rule,
                        source_lines,
                    },
                );
            }
            Event::TaskListMarker(checked) => {
                for frame in stack.iter_mut().rev() {
                    if let Container::ListItem { task, .. } = frame {
                        *task = Some(checked);
                        break;
                    }
                }
            }
            Event::FootnoteReference(label) => {
                push_inline(
                    &mut stack,
                    Inline::FootnoteRef(label.to_string()),
                    range.start,
                );
            }
            Event::Html(chunk) => {
                if let Some(Container::HtmlBlock { raw, .. }) = stack.last_mut() {
                    raw.push_str(&chunk);
                } else {
                    let source_lines = lines.range_to_lines(input, range, line_offset);
                    handle_html_block(
                        &chunk,
                        source_lines,
                        is_mdx,
                        &mut center_depth,
                        &mut stack,
                        slugger,
                    );
                }
            }
            Event::InlineHtml(chunk) => {
                handle_inline_html(&chunk, is_mdx, &mut center_depth, &mut stack, range.start);
            }
            _ => {}
        }
    }

    // Close any unclosed `<details>` frames gracefully.
    while stack.len() > 1 {
        if let Some(Container::Details {
            start_line,
            summary,
            blocks,
        }) = stack.pop()
        {
            let end_line = blocks
                .last()
                .map(|b| b.source_lines.1)
                .unwrap_or(start_line);
            push_block(
                &mut stack,
                MdBlock {
                    kind: MdBlockKind::Details { summary, blocks },
                    source_lines: (start_line, end_line),
                },
            );
        } else {
            break;
        }
    }

    match stack.into_iter().next() {
        Some(Container::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

fn heading_level_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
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

/// Promotes a paragraph containing only a single image (plus optional
/// whitespace) into a standalone `MdBlockKind::Image`.
fn paragraph_or_image(inlines: Vec<Inline>, center: bool, source_lines: (u32, u32)) -> MdBlock {
    let mut single_img = None;
    let mut non_ws = 0usize;
    for item in &inlines {
        match item {
            Inline::Text(t) if t.trim().is_empty() => {}
            Inline::Image(img) => {
                non_ws += 1;
                single_img = Some(img.clone());
            }
            _ => {
                non_ws += 2;
                break;
            }
        }
    }
    if non_ws == 1
        && let Some(mut img) = single_img
    {
        if center {
            img.center = true;
        }
        return MdBlock {
            kind: MdBlockKind::Image(img),
            source_lines,
        };
    }
    MdBlock {
        kind: MdBlockKind::Paragraph(inlines),
        source_lines,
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

fn push_block(stack: &mut [Container], block: MdBlock) {
    for frame in stack.iter_mut().rev() {
        match frame {
            Container::Root(blocks)
            | Container::BlockQuote { blocks, .. }
            | Container::ListItem { blocks, .. }
            | Container::FootnoteDef { blocks, .. }
            | Container::Details { blocks, .. } => {
                blocks.push(block);
                return;
            }
            _ => {}
        }
    }
}

fn push_inline(stack: &mut [Container], inline: Inline, start_byte: usize) {
    for frame in stack.iter_mut().rev() {
        match frame {
            Container::Paragraph { inlines, .. }
            | Container::Heading { inlines, .. }
            | Container::TableCell { inlines }
            | Container::Strong(inlines)
            | Container::Emphasis(inlines)
            | Container::Strike(inlines)
            | Container::Link {
                children: inlines, ..
            } => {
                merge_or_push_inline(inlines, inline);
                return;
            }
            Container::ListItem {
                pending_inlines,
                pending_start,
                ..
            } => {
                if pending_start.is_none() {
                    *pending_start = Some(start_byte);
                }
                merge_or_push_inline(pending_inlines, inline);
                return;
            }
            _ => {}
        }
    }
}

fn merge_or_push_inline(inlines: &mut Vec<Inline>, inline: Inline) {
    if let Inline::Text(text) = &inline
        && let Some(Inline::Text(prev)) = inlines.last_mut()
    {
        prev.push_str(text);
        return;
    }
    inlines.push(inline);
}

fn flush_item_inlines(
    stack: &mut [Container],
    input: &str,
    lines: &LineIndex,
    line_offset: u32,
    end_byte: usize,
) {
    if let Some(Container::ListItem {
        blocks,
        pending_inlines,
        pending_start,
        start,
        ..
    }) = stack.last_mut()
        && !pending_inlines.is_empty()
    {
        let start_b = pending_start.take().unwrap_or(*start);
        let source_lines = lines.range_to_lines(input, start_b..end_byte, line_offset);
        let inlines = std::mem::take(pending_inlines);
        blocks.push(MdBlock {
            kind: MdBlockKind::Paragraph(inlines),
            source_lines,
        });
    }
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

// ---------------------------------------------------------------------------
// Supported HTML subset: <img>, <br>, <p/div align="center">, <picture>,
// <details>/<summary>. Everything else becomes muted Html or MDX inline code.
// ---------------------------------------------------------------------------

fn handle_inline_html(
    raw: &str,
    is_mdx: bool,
    center_depth: &mut usize,
    stack: &mut [Container],
    start_byte: usize,
) {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    if lower == "<br>" || lower == "<br/>" || lower == "<br />" {
        push_inline(stack, Inline::LineBreak, start_byte);
        return;
    }
    if is_align_center_open(&lower) {
        *center_depth += 1;
        return;
    }
    if lower == "</p>" || lower == "</div>" {
        *center_depth = center_depth.saturating_sub(1);
        return;
    }
    if lower.starts_with("<picture") || lower == "</picture>" || lower.starts_with("<source") {
        return;
    }
    if lower.starts_with("<img")
        && let Some(img) = parse_img_tag(trimmed, *center_depth > 0)
    {
        push_inline(stack, Inline::Image(img), start_byte);
        return;
    }

    if is_mdx {
        push_inline(stack, Inline::Code(trimmed.to_owned()), start_byte);
    } else {
        push_inline(stack, Inline::Text(raw.to_owned()), start_byte);
    }
}

fn handle_html_block(
    raw: &str,
    source_lines: (u32, u32),
    is_mdx: bool,
    center_depth: &mut usize,
    stack: &mut Vec<Container>,
    slugger: &mut Slugger,
) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let lower = trimmed.to_ascii_lowercase();

    // Case 1: self-contained `<details>...</details>` in one HTML block.
    if lower.contains("<details") && lower.contains("</details>") {
        let (summary, body) = extract_details_parts(trimmed);
        let inner_lines = LineIndex::new(&body);
        let blocks = if body.trim().is_empty() {
            Vec::new()
        } else {
            parse_blocks(&body, &inner_lines, source_lines.0, is_mdx, slugger)
        };
        push_block(
            stack,
            MdBlock {
                kind: MdBlockKind::Details {
                    summary: parse_inline_snippet(&summary, is_mdx),
                    blocks,
                },
                source_lines,
            },
        );
        return;
    }

    // Case 2: opening `<details>` (possibly with `<summary>...</summary>`).
    if lower.starts_with("<details") {
        let summary = extract_summary(trimmed)
            .map(|s| parse_inline_snippet(&s, is_mdx))
            .unwrap_or_else(|| vec![Inline::Text("Details".to_owned())]);
        stack.push(Container::Details {
            start_line: source_lines.0,
            summary,
            blocks: Vec::new(),
        });
        return;
    }

    // Case 3: `<summary>...</summary>` directly inside an open `Details`.
    if lower.starts_with("<summary")
        && let Some(Container::Details { summary, .. }) = stack.last_mut()
    {
        if let Some(text) = extract_summary(trimmed) {
            *summary = parse_inline_snippet(&text, is_mdx);
        }
        return;
    }

    // Case 4: closing `</details>`.
    if lower.starts_with("</details>")
        && let Some(Container::Details {
            start_line,
            summary,
            blocks,
        }) = stack.pop()
    {
        push_block(
            stack,
            MdBlock {
                kind: MdBlockKind::Details { summary, blocks },
                source_lines: (start_line, source_lines.1),
            },
        );
        return;
    }

    // Case 5: `<p align="center">` / `<div align="center">` wrapper.
    let has_center_open = is_align_center_open(&lower)
        || lower.contains("<p align=\"center\"")
        || lower.contains("<p align='center'")
        || lower.contains("<div align=\"center\"")
        || lower.contains("<div align='center'");
    let has_center_close = lower.ends_with("</p>") || lower.ends_with("</div>");

    if has_center_open && !has_center_close && !lower.contains("<img") {
        *center_depth += 1;
        return;
    }
    if (lower == "</p>" || lower == "</div>") && *center_depth > 0 {
        *center_depth -= 1;
        return;
    }

    // Case 6: HTML block containing `<img>` (standalone, inside `<picture>`,
    // or inside `<p/div align="center">`).
    let centered = has_center_open || *center_depth > 0;
    let imgs = extract_all_img_tags(trimmed, centered);
    if !imgs.is_empty() {
        for img in imgs {
            push_block(
                stack,
                MdBlock {
                    kind: MdBlockKind::Image(img),
                    source_lines,
                },
            );
        }
        return;
    }

    // Case 7: fallback — JSX inline code in `.mdx`, muted raw HTML in `.md`.
    let kind = if is_mdx {
        MdBlockKind::Paragraph(vec![Inline::Code(trimmed.to_owned())])
    } else {
        MdBlockKind::Html(trimmed.to_owned())
    };
    push_block(stack, MdBlock { kind, source_lines });
}

fn parse_inline_snippet(snippet: &str, is_mdx: bool) -> Vec<Inline> {
    let lines = LineIndex::new(snippet);
    let mut slugger = Slugger::default();
    let blocks = parse_blocks(snippet, &lines, 0, is_mdx, &mut slugger);
    for block in blocks {
        if let MdBlockKind::Paragraph(inlines) = block.kind {
            return inlines;
        }
    }
    vec![Inline::Text(snippet.trim().to_owned())]
}

fn is_align_center_open(lower: &str) -> bool {
    (lower.starts_with("<p ") || lower.starts_with("<div "))
        && (lower.contains("align=\"center\"") || lower.contains("align='center'"))
}

fn extract_summary(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start_tag = lower.find("<summary")?;
    let after_open = html[start_tag..].find('>')? + start_tag + 1;
    let end_tag = lower[after_open..].find("</summary>")? + after_open;
    Some(html[after_open..end_tag].trim().to_owned())
}

fn extract_details_parts(html: &str) -> (String, String) {
    let lower = html.to_ascii_lowercase();
    let summary = extract_summary(html).unwrap_or_else(|| "Details".to_owned());
    let body_start = if let Some(pos) = lower.find("</summary>") {
        pos + "</summary>".len()
    } else if let Some(dpos) = lower.find("<details")
        && let Some(gt) = html[dpos..].find('>')
    {
        dpos + gt + 1
    } else {
        0
    };
    let body_end = lower.rfind("</details>").unwrap_or(html.len());
    let body = if body_start <= body_end {
        html[body_start..body_end].trim().to_owned()
    } else {
        String::new()
    };
    (summary, body)
}

fn extract_all_img_tags(html: &str, center: bool) -> Vec<ImageRef> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find("<img") {
        let start = cursor + rel;
        let next_ch = html.as_bytes().get(start + 4).copied();
        if !matches!(next_ch, Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')) {
            cursor = start + 4;
            continue;
        }
        let Some(end_rel) = html[start..].find('>') else {
            break;
        };
        let end = start + end_rel + 1;
        if let Some(img) = parse_img_tag(&html[start..end], center) {
            out.push(img);
        }
        cursor = end;
    }
    out
}

fn parse_img_tag(tag: &str, center: bool) -> Option<ImageRef> {
    let attrs = parse_html_attrs(tag);
    let src_raw = attrs.get("src")?.trim();
    if src_raw.is_empty() {
        return None;
    }
    let alt = attrs.get("alt").cloned().unwrap_or_default();
    let width = attrs.get("width").and_then(|v| parse_px(v));
    let height = attrs.get("height").and_then(|v| parse_px(v));
    Some(ImageRef {
        src: ImageSrc::from_raw(src_raw),
        alt,
        width,
        height,
        center,
    })
}

fn parse_px(raw: &str) -> Option<f32> {
    let s = raw.trim().strip_suffix("px").unwrap_or(raw.trim()).trim();
    let val: f32 = s.parse().ok()?;
    (val.is_finite() && val > 0.0).then_some(val)
}

/// Minimal attribute parser for single HTML tags like `<img src="..." width="120">`.
fn parse_html_attrs(tag: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let inner = tag
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim_end_matches('/')
        .trim();
    // Skip tag name.
    let mut rest = match inner.find(|c: char| c.is_whitespace()) {
        Some(idx) => inner[idx..].trim_start(),
        None => return attrs,
    };

    while !rest.is_empty() {
        let name_end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        if let Some(after_eq) = rest.strip_prefix('=') {
            rest = after_eq.trim_start();
            let (val, next) = if let Some(after_q) = rest.strip_prefix('"') {
                match after_q.find('"') {
                    Some(end) => (&after_q[..end], &after_q[end + 1..]),
                    None => (after_q, ""),
                }
            } else if let Some(after_q) = rest.strip_prefix('\'') {
                match after_q.find('\'') {
                    Some(end) => (&after_q[..end], &after_q[end + 1..]),
                    None => (after_q, ""),
                }
            } else {
                let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            };
            if !name.is_empty() {
                attrs.insert(name, val.to_owned());
            }
            rest = next.trim_start();
        } else if !name.is_empty() {
            attrs.insert(name, String::new());
        }
    }
    attrs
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
        let MdBlockKind::Table { align, head, rows } = &doc.blocks[0].kind else {
            panic!("expected table");
        };
        assert_eq!(align, &[Align::Left, Align::Center, Align::Right]);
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

    #[test]
    fn html_img_center_picture_details_and_fallback() {
        let md = concat!(
            "<p align=\"center\"><img src=\"logo.png\" alt=\"Logo\" width=\"120\" height=\"60\"></p>\n\n",
            "<picture><source srcset=\"dark.png\"><img src=\"https://example.com/a.svg\" alt=\"Badge\"></picture>\n\n",
            "<details>\n<summary>More info</summary>\n\nHidden **paragraph**.\n\n</details>\n\n",
            "<table><tr><td>raw</td></tr></table>\n",
        );
        let doc = parse_markdown(md, 8, false);
        assert_eq!(doc.blocks.len(), 4, "blocks: {:?}", doc.blocks);

        assert_eq!(
            doc.blocks[0].kind,
            MdBlockKind::Image(ImageRef {
                src: ImageSrc::Local(PathBuf::from("logo.png")),
                alt: "Logo".to_owned(),
                width: Some(120.0),
                height: Some(60.0),
                center: true,
            })
        );
        assert_eq!(
            doc.blocks[1].kind,
            MdBlockKind::Image(ImageRef {
                src: ImageSrc::Remote("https://example.com/a.svg".to_owned()),
                alt: "Badge".to_owned(),
                width: None,
                height: None,
                center: false,
            })
        );
        let MdBlockKind::Details { summary, blocks } = &doc.blocks[2].kind else {
            panic!("expected details, got {:?}", doc.blocks[2]);
        };
        assert_eq!(plain_text(summary), "More info");
        assert_eq!(blocks.len(), 1);
        assert_eq!(doc.blocks[2].source_lines, (4, 9));

        assert!(matches!(&doc.blocks[3].kind, MdBlockKind::Html(h) if h.contains("<table>")));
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
}
