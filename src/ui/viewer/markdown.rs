//! Markdown preview state, virtualized block layout and renderer (SPEC 24).
//!
//! Layout (word wrapping and text shaping) is computed lazily per block and
//! cached by `(block_index, column_width_px)`. Only blocks inside the visible
//! viewport plus a one-screen margin are laid out; distant blocks use a fast
//! height estimate until scrolled near.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::markdown::parse::plain_text;
use crate::markdown::{Inline, MdBlock, MdBlockKind, MdDocument};
use crate::ui::design::{BODY, CAPTION, RADIUS_SM, SPACE};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState};
use crate::ui::text::{ShapedText, UiFont};
use crate::ui::widgets::Painter;

/// Maximum logical width of the centered reading column (~860 px per SPEC 24).
pub const MAX_READING_WIDTH: f32 = 860.0;
/// Logical horizontal padding around the reading column.
const PAD_X: f32 = 24.0;
/// Logical vertical padding at the top and bottom of the document.
const PAD_Y: f32 = 20.0;
/// Base prose font size in logical pixels.
const BASE_FONT_SIZE: f32 = 14.5;
/// Line height multiplier for prose.
const LINE_HEIGHT_RATIO: f32 = 1.55;

/// Per-tab Markdown preview state stored on [`super::FileView`].
#[derive(Debug, Default)]
pub struct MarkdownPreview {
    /// Whether this tab is currently showing the preview instead of code.
    pub active: bool,
    /// Latest parsed Markdown document.
    pub doc: Option<Arc<MdDocument>>,
    /// Buffer version requested or currently displayed.
    pub doc_version: u64,
    /// Vertical scroll offset in physical pixels.
    pub scroll_y: f32,
    /// Last rendered viewport rectangle (physical pixels).
    pub body: Rect,
    /// Total document height in physical pixels (measured + estimated).
    pub total_height: f32,
    /// Cached block layouts keyed by `(block_index, column_width_px)`.
    pub layout_cache: HashMap<(usize, u32), BlockLayout>,
    /// Theme + scale fingerprint; changing either drops `layout_cache`.
    pub layout_theme_key: u64,
    /// Expanded `<details>` block indices (used in Step 4).
    #[allow(dead_code)]
    pub open_details: BTreeSet<usize>,
    /// Pending target 0-based source line to scroll to once `doc` arrives.
    pub pending_scroll_line: Option<u32>,
    /// Cached `(y_top, y_bottom)` of each top-level block from the last frame
    /// (in document-space physical pixels) for fast `top_source_line` lookup.
    block_spans: Vec<(f32, f32)>,
}

impl MarkdownPreview {
    /// Replaces the parsed document and drops stale cached layouts.
    pub fn set_doc(&mut self, document: Arc<MdDocument>, scale: f32) {
        self.doc_version = document.version;
        self.doc = Some(document);
        self.layout_cache.clear();
        self.block_spans.clear();
        if let Some(line) = self.pending_scroll_line.take() {
            self.scroll_to_source_line(line, scale);
        }
    }

    /// Maximum valid `scroll_y` in physical pixels.
    pub fn max_scroll(&self) -> f32 {
        (self.total_height - self.body.h).max(0.0)
    }

    /// Scrolls vertically by `dy_px` physical pixels, clamped to document bounds.
    pub fn scroll_by(&mut self, dy_px: f32) {
        self.scroll_y = (self.scroll_y + dy_px).clamp(0.0, self.max_scroll());
    }

    /// Scrolls vertically to `y_px` physical pixels, clamped to document bounds.
    pub fn scroll_to(&mut self, y_px: f32) {
        self.scroll_y = y_px.clamp(0.0, self.max_scroll());
    }

    /// Returns the 0-based source line of the block currently at the top of
    /// the preview viewport (used when switching Preview -> Code).
    pub fn top_source_line(&self) -> u32 {
        let Some(doc) = &self.doc else {
            return self.pending_scroll_line.unwrap_or(0);
        };
        if doc.blocks.is_empty() {
            return 0;
        }
        let target_y = self.scroll_y;
        if self.block_spans.len() == doc.blocks.len() {
            for (idx, &(_, bottom)) in self.block_spans.iter().enumerate() {
                if bottom > target_y {
                    return doc.blocks[idx].source_lines.0;
                }
            }
            return doc.blocks.last().map_or(0, |b| b.source_lines.0);
        }
        doc.blocks[0].source_lines.0
    }

    /// Scrolls the preview so the block covering `line` (0-based) is at the
    /// top of the viewport. If the document is not parsed yet, records it to
    /// apply on arrival.
    pub fn scroll_to_source_line(&mut self, line: u32, scale: f32) {
        let Some(doc) = &self.doc else {
            self.pending_scroll_line = Some(line);
            return;
        };
        if doc.blocks.is_empty() {
            self.scroll_y = 0.0;
            return;
        }
        let target_idx = find_block_for_line(&doc.blocks, line);
        if self.block_spans.len() == doc.blocks.len() {
            let y = self.block_spans[target_idx].0;
            self.scroll_y = (y - (PAD_Y * scale).round()).max(0.0);
            return;
        }
        // Estimate Y offset before the first layout pass runs.
        let mut y = (PAD_Y * scale).round();
        let gap = block_gap(scale);
        for block in &doc.blocks[..target_idx] {
            y += estimate_block_height(block, scale) + gap;
        }
        self.scroll_y = (y - (PAD_Y * scale).round()).max(0.0);
    }
}

/// Finds the block index whose `source_lines` contains `line`, or the nearest
/// block starting at or after `line`.
pub fn find_block_for_line(blocks: &[MdBlock], line: u32) -> usize {
    if blocks.is_empty() {
        return 0;
    }
    for (idx, block) in blocks.iter().enumerate() {
        if line >= block.source_lines.0 && line <= block.source_lines.1 {
            return idx;
        }
        if block.source_lines.0 > line {
            return idx;
        }
    }
    blocks.len() - 1
}

/// Cached layout for a single top-level block at a specific column width.
#[derive(Debug, Clone)]
pub struct BlockLayout {
    pub height: f32,
    pub lines: Vec<LayoutLine>,
    /// Optional horizontal rule drawn at the bottom of `h1` and `h2` headings.
    pub bottom_rule_y: Option<f32>,
}

/// One wrapped visual line inside a [`BlockLayout`].
#[derive(Debug, Clone)]
pub struct LayoutLine {
    /// Y offset from the top of the block (physical pixels).
    pub y: f32,
    /// Height of this line (physical pixels).
    pub height: f32,
    pub runs: Vec<LayoutRun>,
}

/// Color role of a text run, resolved from the app theme at paint time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunColor {
    Body,
    Muted,
    Accent,
    Code,
}

/// One shaped inline fragment positioned inside a [`LayoutLine`].
#[derive(Debug, Clone)]
pub struct LayoutRun {
    pub x: f32,
    pub shaped: ShapedText,
    pub color: RunColor,
    pub underline: bool,
    pub strike: bool,
    pub code_bg: bool,
    #[allow(dead_code)]
    pub href: Option<String>,
}

#[derive(Debug, Clone)]
struct InlineAtom {
    text: String,
    font: UiFont,
    weight: u16,
    color: RunColor,
    underline: bool,
    strike: bool,
    code_bg: bool,
    href: Option<String>,
    line_break: bool,
}

fn block_gap(scale: f32) -> f32 {
    (12.0 * scale).round()
}

fn hash_rgb(rgb: crate::config::theme::Rgb, h: &mut impl Hasher) {
    (rgb.0, rgb.1, rgb.2).hash(h);
}

fn theme_fingerprint(p: &Painter<'_>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let t = p.tokens();
    hash_rgb(p.theme.foreground, &mut hasher);
    hash_rgb(p.theme.background, &mut hasher);
    hash_rgb(t.text_muted, &mut hasher);
    hash_rgb(t.accent, &mut hasher);
    hash_rgb(t.border, &mut hasher);
    hash_rgb(t.surface, &mut hasher);
    p.scale.to_bits().hash(&mut hasher);
    hasher.finish()
}

/// Renders the Markdown preview into `body` with virtualized per-block layout.
pub(crate) fn render(
    p: &mut Painter<'_>,
    preview: &mut MarkdownPreview,
    _ui: &UiState,
    _hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    preview.body = body;
    let tokens = *p.tokens();
    let bg = p.theme.background;
    p.rect(body, rgba(bg, 1.0), None, 0.0, body);

    let fp = theme_fingerprint(p);
    if preview.layout_theme_key != fp {
        preview.layout_cache.clear();
        preview.layout_theme_key = fp;
    }

    let Some(doc) = preview.doc.clone() else {
        let msg = p.styled("Rendering preview…", BODY, Some(body.w));
        let x = body.x + ((body.w - msg.width) * 0.5).max(0.0);
        let y = body.y + p.s(PAD_Y);
        p.emit(&msg, x, y, rgba(tokens.text_muted, 1.0), body);
        preview.total_height = 0.0;
        preview.scroll_y = 0.0;
        return;
    };

    if doc.blocks.is_empty() {
        let msg = p.styled("Empty Markdown document", BODY, Some(body.w));
        let x = body.x + ((body.w - msg.width) * 0.5).max(0.0);
        let y = body.y + p.s(PAD_Y);
        p.emit(&msg, x, y, rgba(tokens.text_muted, 1.0), body);
        preview.total_height = 0.0;
        preview.scroll_y = 0.0;
        return;
    }

    let pad_x = p.s(PAD_X);
    let pad_y = p.s(PAD_Y);
    let max_col = p.s(MAX_READING_WIDTH);
    let col_w = (body.w - pad_x * 2.0).clamp(p.s(160.0), max_col);
    let col_w_px = col_w.round().max(1.0) as u32;
    let col_x = (body.x + ((body.w - col_w) * 0.5)).floor();

    let gap = block_gap(p.scale);
    let view_top = preview.scroll_y;
    let view_bottom = preview.scroll_y + body.h;
    // Virtualization margin: 1 screen above and 1 screen below the viewport.
    let margin_top = (view_top - body.h).max(0.0);
    let margin_bottom = view_bottom + body.h;

    preview.block_spans.clear();
    preview.block_spans.reserve(doc.blocks.len());

    let mut y = pad_y;
    for (idx, block) in doc.blocks.iter().enumerate() {
        let est_h = preview
            .layout_cache
            .get(&(idx, col_w_px))
            .map_or_else(|| estimate_block_height(block, p.scale), |l| l.height);
        let near_viewport = (y + est_h) >= margin_top && y <= margin_bottom;

        let height = if near_viewport {
            let layout = preview
                .layout_cache
                .entry((idx, col_w_px))
                .or_insert_with(|| layout_block(p, block, col_w));
            let h = layout.height;
            if (y + h) >= view_top && y <= view_bottom {
                let screen_y = body.y + y - preview.scroll_y;
                paint_block(p, layout, col_x, screen_y, col_w, body);
            }
            h
        } else {
            est_h
        };

        preview.block_spans.push((y, y + height));
        y += height + gap;
    }

    preview.total_height = (y - gap + pad_y).max(0.0);
    preview.scroll_y = preview.scroll_y.clamp(0.0, preview.max_scroll());

    // Thin vertical scrollbar when document overflows the viewport.
    if preview.total_height > body.h + 1.0 && body.h > 0.0 {
        let track_w = p.s(6.0).max(4.0);
        let margin = p.s(SPACE[1]);
        let track = Rect::new(
            body.right() - track_w - margin,
            body.y + margin,
            track_w,
            (body.h - margin * 2.0).max(1.0),
        );
        let ratio = (body.h / preview.total_height).clamp(0.05, 1.0);
        let thumb_h = (track.h * ratio).max(p.s(24.0)).min(track.h);
        let frac = if preview.max_scroll() > 0.0 {
            preview.scroll_y / preview.max_scroll()
        } else {
            0.0
        };
        let thumb_y = track.y + (track.h - thumb_h) * frac;
        let thumb = Rect::new(track.x, thumb_y, track.w, thumb_h);
        p.rect(
            thumb,
            rgba(tokens.text_muted, 0.35),
            None,
            track_w * 0.5,
            body,
        );
    }
}

/// Fast height estimate for off-screen blocks that have not been laid out yet.
fn estimate_block_height(block: &MdBlock, scale: f32) -> f32 {
    let lines = (block.source_lines.1.saturating_sub(block.source_lines.0) + 1) as f32;
    let line_h = (BASE_FONT_SIZE * LINE_HEIGHT_RATIO * scale).round();
    match &block.kind {
        MdBlockKind::Heading { level, .. } => {
            let size = heading_font_size(*level);
            (size * 1.45 * scale).round()
                + if *level <= 2 {
                    (8.0 * scale).round()
                } else {
                    0.0
                }
        }
        MdBlockKind::Rule => (16.0 * scale).round(),
        MdBlockKind::Image(img) => img
            .height
            .map_or((180.0 * scale).round(), |h| (h * scale).round()),
        MdBlockKind::Mermaid { .. } => (220.0 * scale).round(),
        MdBlockKind::Code { .. } => (lines * line_h + 24.0 * scale).round(),
        _ => (lines * line_h).max(line_h),
    }
}

fn heading_font_size(level: u8) -> f32 {
    match level {
        1 => 26.0,
        2 => 21.0,
        3 => 17.5,
        4 => 15.5,
        5 => 14.0,
        _ => 13.0,
    }
}

fn layout_block(p: &mut Painter<'_>, block: &MdBlock, col_w: f32) -> BlockLayout {
    match &block.kind {
        MdBlockKind::Heading { level, inlines, .. } => {
            let size = heading_font_size(*level);
            let top_pad = if *level <= 2 { p.s(8.0) } else { p.s(4.0) };
            let mut atoms = Vec::new();
            flatten_inlines(inlines, 700, RunColor::Body, false, false, None, &mut atoms);
            let (mut lines, text_h) = wrap_atoms(p, &atoms, size, col_w);
            for line in &mut lines {
                line.y += top_pad;
            }
            let (height, bottom_rule_y) = if *level <= 2 {
                let rule_y = top_pad + text_h + p.s(6.0);
                (rule_y + p.s(4.0), Some(rule_y))
            } else {
                (top_pad + text_h, None)
            };
            BlockLayout {
                height,
                lines,
                bottom_rule_y,
            }
        }
        MdBlockKind::Paragraph(inlines) => {
            let mut atoms = Vec::new();
            flatten_inlines(inlines, 400, RunColor::Body, false, false, None, &mut atoms);
            let (lines, height) = wrap_atoms(p, &atoms, BASE_FONT_SIZE, col_w);
            BlockLayout {
                height,
                lines,
                bottom_rule_y: None,
            }
        }
        MdBlockKind::Rule => BlockLayout {
            height: p.s(12.0),
            lines: Vec::new(),
            bottom_rule_y: Some(p.s(6.0)),
        },
        // Compact placeholders for block kinds expanded in Steps 4–9.
        MdBlockKind::Code { lang, text } => {
            let label = lang.as_deref().unwrap_or("code");
            let preview = format!("[{label}] {}", first_line_preview(text));
            layout_muted_placeholder(p, &preview, col_w)
        }
        MdBlockKind::Mermaid { .. } => layout_muted_placeholder(p, "[mermaid diagram]", col_w),
        MdBlockKind::Image(img) => {
            let label = if img.alt.is_empty() {
                "[image]".to_owned()
            } else {
                format!("[image: {}]", img.alt)
            };
            layout_muted_placeholder(p, &label, col_w)
        }
        MdBlockKind::Quote(blocks) => {
            let text = summarize_blocks(blocks);
            layout_muted_placeholder(p, &format!("▎ {text}"), col_w)
        }
        MdBlockKind::Alert { kind, blocks } => {
            let text = summarize_blocks(blocks);
            layout_muted_placeholder(p, &format!("[{}] {text}", kind.title()), col_w)
        }
        MdBlockKind::List { items, .. } => {
            let text = items
                .iter()
                .map(|i| format!("• {}", summarize_blocks(&i.blocks)))
                .collect::<Vec<_>>()
                .join("  ");
            layout_muted_placeholder(p, &text, col_w)
        }
        MdBlockKind::Table { head, rows, .. } => {
            let label = format!("[table: {} cols × {} rows]", head.len(), rows.len());
            layout_muted_placeholder(p, &label, col_w)
        }
        MdBlockKind::Details { summary, .. } => {
            layout_muted_placeholder(p, &format!("▸ {}", plain_text(summary)), col_w)
        }
        MdBlockKind::FootnoteDef { label, blocks } => {
            let text = summarize_blocks(blocks);
            layout_muted_placeholder(p, &format!("[^{label}]: {text}"), col_w)
        }
        MdBlockKind::Html(raw) => layout_muted_placeholder(p, first_line_preview(raw), col_w),
    }
}

fn layout_muted_placeholder(p: &mut Painter<'_>, text: &str, col_w: f32) -> BlockLayout {
    let atoms = vec![InlineAtom {
        text: text.to_owned(),
        font: UiFont::Sans,
        weight: 400,
        color: RunColor::Muted,
        underline: false,
        strike: false,
        code_bg: false,
        href: None,
        line_break: false,
    }];
    let (lines, height) = wrap_atoms(p, &atoms, CAPTION.size + 1.0, col_w);
    BlockLayout {
        height,
        lines,
        bottom_rule_y: None,
    }
}

fn first_line_preview(text: &str) -> &str {
    text.lines().next().unwrap_or("").trim()
}

fn summarize_blocks(blocks: &[MdBlock]) -> String {
    let mut parts = Vec::new();
    for b in blocks {
        match &b.kind {
            MdBlockKind::Paragraph(inlines) | MdBlockKind::Heading { inlines, .. } => {
                parts.push(plain_text(inlines));
            }
            _ => {}
        }
    }
    parts.join(" ")
}

fn flatten_inlines(
    inlines: &[Inline],
    weight: u16,
    color: RunColor,
    underline: bool,
    strike: bool,
    href: Option<&str>,
    out: &mut Vec<InlineAtom>,
) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                for piece in split_wrappable(text) {
                    out.push(InlineAtom {
                        text: piece.to_owned(),
                        font: UiFont::Sans,
                        weight,
                        color,
                        underline,
                        strike,
                        code_bg: false,
                        href: href.map(str::to_owned),
                        line_break: false,
                    });
                }
            }
            Inline::Strong(children) => {
                flatten_inlines(children, 700, color, underline, strike, href, out);
            }
            Inline::Emphasis(children) => {
                // Uses slightly muted/accented medium weight until italic font styling is added.
                let em_weight = if weight >= 700 { 700 } else { 500 };
                flatten_inlines(children, em_weight, color, underline, strike, href, out);
            }
            Inline::Strike(children) => {
                flatten_inlines(
                    children,
                    weight,
                    RunColor::Muted,
                    underline,
                    true,
                    href,
                    out,
                );
            }
            Inline::Code(code) => {
                out.push(InlineAtom {
                    text: code.clone(),
                    font: UiFont::Mono,
                    weight: 400,
                    color: RunColor::Code,
                    underline: false,
                    strike,
                    code_bg: true,
                    href: href.map(str::to_owned),
                    line_break: false,
                });
            }
            Inline::Link {
                href: link_href,
                children,
            } => {
                flatten_inlines(
                    children,
                    weight,
                    RunColor::Accent,
                    true,
                    strike,
                    Some(link_href.as_str()),
                    out,
                );
            }
            Inline::Image(img) => {
                let alt = if img.alt.is_empty() {
                    "[image]".to_owned()
                } else {
                    format!("[{}]", img.alt)
                };
                out.push(InlineAtom {
                    text: alt,
                    font: UiFont::Sans,
                    weight: 400,
                    color: RunColor::Muted,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: href.map(str::to_owned),
                    line_break: false,
                });
            }
            Inline::FootnoteRef(label) => {
                out.push(InlineAtom {
                    text: format!("[{label}]"),
                    font: UiFont::Sans,
                    weight: 600,
                    color: RunColor::Accent,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: Some(format!("#fn-{label}")),
                    line_break: false,
                });
            }
            Inline::LineBreak => {
                out.push(InlineAtom {
                    text: String::new(),
                    font: UiFont::Sans,
                    weight,
                    color,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: None,
                    line_break: true,
                });
            }
        }
    }
}

/// Splits text into word tokens preserving trailing whitespace so line wraps
/// happen naturally at word boundaries.
fn split_wrappable(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            parts.push(&text[start..i]);
            start = i;
        } else {
            i += 1;
        }
    }
    if start < text.len() {
        parts.push(&text[start..]);
    }
    parts
}

fn wrap_atoms(
    p: &mut Painter<'_>,
    atoms: &[InlineAtom],
    font_size: f32,
    max_w: f32,
) -> (Vec<LayoutLine>, f32) {
    let line_h = (font_size * LINE_HEIGHT_RATIO * p.scale).round().max(12.0);
    let code_pad_x = p.s(4.0);
    let mut lines = Vec::new();
    let mut cur_runs = Vec::new();
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;

    for atom in atoms {
        if atom.line_break {
            lines.push(LayoutLine {
                y: cur_y,
                height: line_h,
                runs: std::mem::take(&mut cur_runs),
            });
            cur_x = 0.0;
            cur_y += line_h;
            continue;
        }
        if atom.text.is_empty() {
            continue;
        }
        let atom_size = if atom.code_bg {
            (font_size * 0.9).max(11.0)
        } else {
            font_size
        };
        let shaped = p.text(&atom.text, atom.font, atom_size, atom.weight, None);
        let extra = if atom.code_bg { code_pad_x * 2.0 } else { 0.0 };
        let run_w = shaped.width + extra;

        if cur_x > 0.0 && cur_x + run_w > max_w {
            lines.push(LayoutLine {
                y: cur_y,
                height: line_h,
                runs: std::mem::take(&mut cur_runs),
            });
            cur_x = 0.0;
            cur_y += line_h;
            // Drop leading whitespace after a soft wrap.
            if atom.text.trim().is_empty() {
                continue;
            }
        }

        let draw_x = if atom.code_bg {
            cur_x + code_pad_x
        } else {
            cur_x
        };
        cur_runs.push(LayoutRun {
            x: draw_x,
            shaped,
            color: atom.color,
            underline: atom.underline,
            strike: atom.strike,
            code_bg: atom.code_bg,
            href: atom.href.clone(),
        });
        cur_x += run_w;
    }

    if !cur_runs.is_empty() || lines.is_empty() {
        lines.push(LayoutLine {
            y: cur_y,
            height: line_h,
            runs: cur_runs,
        });
        cur_y += line_h;
    }

    (lines, cur_y)
}

fn paint_block(
    p: &mut Painter<'_>,
    layout: &BlockLayout,
    col_x: f32,
    block_y: f32,
    col_w: f32,
    clip: Rect,
) {
    let tokens = *p.tokens();
    let hairline = p.hairline();
    let code_pad_x = p.s(3.0);
    let code_pad_y = p.s(1.0);
    let radius = p.s(RADIUS_SM);

    for line in &layout.lines {
        let ly = block_y + line.y;
        if ly + line.height < clip.y || ly > clip.bottom() {
            continue;
        }
        for run in &line.runs {
            let rx = col_x + run.x;
            let ty = ly + ((line.height - run.shaped.height) * 0.5).floor();
            if run.code_bg {
                let bg = Rect::new(
                    rx - code_pad_x,
                    ty - code_pad_y,
                    run.shaped.width + code_pad_x * 2.0,
                    run.shaped.height + code_pad_y * 2.0,
                );
                p.rect(
                    bg,
                    rgba(tokens.surface, 0.9),
                    Some(rgba(tokens.border, 0.6)),
                    radius,
                    clip,
                );
            }
            let fg = p.theme.foreground;
            let color = match run.color {
                RunColor::Body => rgba(fg, 1.0),
                RunColor::Muted => rgba(tokens.text_muted, 1.0),
                RunColor::Accent => rgba(tokens.accent, 1.0),
                RunColor::Code => rgba(fg, 0.95),
            };
            p.emit(&run.shaped, rx, ty, color, clip);
            if run.underline {
                let uy = (ty + run.shaped.height - hairline).round();
                p.rect(
                    Rect::new(rx, uy, run.shaped.width, hairline),
                    color,
                    None,
                    0.0,
                    clip,
                );
            }
            if run.strike {
                let sy = (ty + run.shaped.height * 0.52).round();
                p.rect(
                    Rect::new(rx, sy, run.shaped.width, hairline),
                    color,
                    None,
                    0.0,
                    clip,
                );
            }
        }
    }

    if let Some(rule_y) = layout.bottom_rule_y {
        let ry = (block_y + rule_y).round();
        p.rect(
            Rect::new(col_x, ry, col_w, hairline),
            rgba(tokens.border, 0.8),
            None,
            0.0,
            clip,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse::parse_markdown;

    #[test]
    fn find_block_for_line_matches_and_clamps() {
        let doc = parse_markdown("# Top\n\nPara 1\nline 2\n\n## Next\n", 1, false);
        assert_eq!(find_block_for_line(&doc.blocks, 0), 0);
        assert_eq!(find_block_for_line(&doc.blocks, 1), 1);
        assert_eq!(find_block_for_line(&doc.blocks, 2), 1);
        assert_eq!(find_block_for_line(&doc.blocks, 3), 1);
        assert_eq!(find_block_for_line(&doc.blocks, 5), 2);
        assert_eq!(find_block_for_line(&doc.blocks, 99), 2);
    }

    #[test]
    fn preview_position_sync_roundtrips_within_one_block() {
        let md = "# Title\n\nParagraph one.\n\n## Section\n\nParagraph two.\n";
        let doc = Arc::new(parse_markdown(md, 1, false));
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            ..Default::default()
        };
        // Simulate a pending line scroll before doc arrives.
        preview.scroll_to_source_line(4, 1.0);
        assert_eq!(preview.pending_scroll_line, Some(4));
        preview.set_doc(doc.clone(), 1.0);
        assert_eq!(preview.pending_scroll_line, None);
        assert!(preview.scroll_y > 0.0);

        // Simulate recorded block spans and verify top_source_line.
        preview.block_spans = vec![(20.0, 60.0), (72.0, 100.0), (112.0, 150.0), (162.0, 190.0)];
        preview.scroll_y = 115.0;
        assert_eq!(preview.top_source_line(), doc.blocks[2].source_lines.0);
    }

    #[test]
    fn scroll_clamps_to_bounds() {
        let mut preview = MarkdownPreview {
            body: Rect::new(0.0, 0.0, 800.0, 300.0),
            total_height: 1000.0,
            ..Default::default()
        };
        preview.scroll_by(-50.0);
        assert_eq!(preview.scroll_y, 0.0);
        preview.scroll_by(9999.0);
        assert_eq!(preview.scroll_y, 700.0);
    }
}
