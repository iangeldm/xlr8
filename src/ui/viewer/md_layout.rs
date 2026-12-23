//! Where everything of a Markdown block goes (SPEC 24 and 40): words, images
//! and their lines, tables, lists and diagrams, for one width.
//!
//! Positions are physical pixels from the corner of the block.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::markdown::{DiagramSlot, ImageSlot};
use crate::config::MarkdownConfig;
use crate::files::highlight::{StyledSpan, SyntaxColor};
use crate::markdown::mermaid::{MermaidThemeColors, diagram_hash};
use crate::markdown::{
    AlertKind, Align, ImageKey, ImageRef, ImageSrc, Inline, Length, MdBlock, MdBlockKind, MdCell,
    MdImage,
};
use crate::media::ImageId;
use crate::ui::design::{CAPTION, radius_sm};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::text::{ShapedText, UiFont};
use crate::ui::widgets::Painter;

/// Base prose font size in logical pixels.
const BASE_FONT_SIZE: f32 = 14.5;
/// Line height multiplier for prose.
const LINE_HEIGHT_RATIO: f32 = 1.55;
/// From the middle of a line of text down to its baseline, in font sizes.
const BASELINE: f32 = 0.35;

/// Color role for block decorations resolved from the app or code theme at paint time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecorColor {
    Border,
    Surface,
    Accent,
    Success,
    Important,
    Warning,
    Error,
    CodeBg,
}

/// Geometric decoration positioned relative to `(col_x, block_y)`.
#[derive(Debug, Clone)]
pub enum BlockDecoration {
    Rect {
        rect: Rect,
        fill: Option<(DecorColor, f32)>,
        border: Option<(DecorColor, f32)>,
        radius: f32,
    },
    Rule {
        x: f32,
        y: f32,
        w: f32,
    },
    Bullet {
        rect: Rect,
        depth: usize,
    },
    Checkbox {
        rect: Rect,
        checked: bool,
    },
    Image {
        key: ImageKey,
        rect: Rect,
    },
    Diagram {
        hash: u64,
        rect: Rect,
    },
}

impl BlockDecoration {
    fn move_down(&mut self, dy: f32) {
        match self {
            Self::Rule { y, .. } => *y += dy,
            Self::Rect { rect, .. }
            | Self::Bullet { rect, .. }
            | Self::Checkbox { rect, .. }
            | Self::Image { rect, .. }
            | Self::Diagram { rect, .. } => rect.y += dy,
        }
    }
}

/// Cached layout for a single top-level block at a specific column width.
#[derive(Debug, Clone, Default)]
pub struct BlockLayout {
    pub height: f32,
    pub lines: Vec<LayoutLine>,
    pub decorations: Vec<BlockDecoration>,
    /// Set when something in it is wider than the column and scrolls.
    pub scroll_width: Option<f32>,
    /// The summaries of `<details>`, and the source line of each one.
    pub details: Vec<(Rect, u32)>,
    /// The «Copy» buttons of fenced code and what they copy.
    pub copies: Vec<(Rect, Arc<str>)>,
    /// The «Code» / «Diagram» buttons of Mermaid: whether it shows the code,
    /// and the source line.
    pub toggles: Vec<(Rect, bool, u32)>,
    /// Images that are links.
    pub links: Vec<(Rect, Arc<str>)>,
    /// What went wrong with an image, over its alternative text.
    pub tips: Vec<(Rect, Arc<str>)>,
    /// What it was laid out with, to do it again when one changes.
    pub snippets: Vec<u64>,
    pub image_keys: Vec<ImageKey>,
    pub diagrams: Vec<u64>,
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

/// Color role of a text run, resolved from the app or code theme at paint time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunColor {
    Body,
    Muted,
    Accent,
    Success,
    Important,
    Warning,
    Error,
    Code,
    Syntax(SyntaxColor),
}

/// The box around a piece of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    None,
    Code,
    /// A key (`<kbd>`).
    Key,
}

/// One shaped inline fragment positioned inside a [`LayoutLine`].
#[derive(Debug, Clone)]
pub struct LayoutRun {
    pub x: f32,
    /// Down from where the text of the line goes.
    pub dy: f32,
    pub text: String,
    pub shaped: ShapedText,
    pub color: RunColor,
    pub underline: bool,
    pub strike: bool,
    pub pill: Pill,
    pub href: Option<Arc<str>>,
}

impl LayoutRun {
    pub fn new(x: f32, text: impl Into<String>, shaped: ShapedText, color: RunColor) -> Self {
        Self {
            x,
            dy: 0.0,
            text: text.into(),
            shaped,
            color,
            underline: false,
            strike: false,
            pill: Pill::None,
            href: None,
        }
    }
}

/// What the workers have made for a document, and what is asked of them.
#[derive(Debug, Default)]
pub struct Assets {
    /// Syntax highlights for fenced code blocks keyed by `snippet_key(lang, text)`.
    /// `None` means a request is in flight on `highlight-worker`.
    pub code_highlights: HashMap<u64, Option<Vec<Vec<StyledSpan>>>>,
    pub pending_snippets: Vec<(u64, String, Arc<str>)>,
    /// Loaded/pending images keyed by resolved [`ImageKey`].
    pub images: HashMap<ImageKey, ImageSlot>,
    pub pending_local_images: Vec<(ImageKey, PathBuf, u32)>,
    pub pending_remote_images: Vec<(ImageKey, String, u32)>,
    /// Rendered/pending Mermaid diagrams keyed by `diagram_hash(source, theme)`.
    pub diagrams: HashMap<u64, DiagramSlot>,
    pub pending_diagrams: Vec<(u64, Arc<str>, MermaidThemeColors, u32)>,
    /// The root of the repository of the document, once an address asked.
    repo_root: Option<Option<PathBuf>>,
}

/// How a document is laid out, the same for all its blocks.
pub(super) struct Setup<'a> {
    pub base_dir: Option<&'a Path>,
    pub config: MarkdownConfig,
    pub mermaid_colors: &'a MermaidThemeColors,
    /// `<details>` that are not as the document says, by source line.
    pub toggled_details: &'a BTreeSet<u32>,
    /// Diagrams that show their code, by source line.
    pub mermaid_code: &'a BTreeSet<u32>,
    pub col_w: f32,
}

/// Lays out `block`.
pub(super) fn layout_block(
    p: &mut Painter<'_>,
    assets: &mut Assets,
    setup: &Setup<'_>,
    block: &MdBlock,
) -> BlockLayout {
    let mut layout = Layout {
        p,
        assets,
        setup,
        out: BlockLayout::default(),
        align: Align::None,
        weight: 400,
        color: RunColor::Body,
    };
    let height = layout.block(block, 0.0, 0.0, setup.col_w, 0);
    let mut out = layout.out;
    out.height = height;
    if out.scroll_width.is_some_and(|w| w <= setup.col_w + 1.0) {
        out.scroll_width = None;
    }
    out
}

/// Fast height estimate for off-screen blocks that have not been laid out yet.
pub(super) fn estimate_block_height(block: &MdBlock, scale: f32) -> f32 {
    let lines = (block.source_lines.1.saturating_sub(block.source_lines.0) + 1) as f32;
    let line_h = (BASE_FONT_SIZE * LINE_HEIGHT_RATIO * scale).round();
    match &block.kind {
        MdBlockKind::Heading { level, .. } => (heading_font_size(*level) * 2.0 * scale).round(),
        MdBlockKind::Paragraph(inlines) => {
            let image = inlines.iter().find_map(|inline| match inline {
                Inline::Image(img) => Some(match img.height {
                    Some(Length::Px(h)) => h * scale,
                    _ => line_h,
                }),
                _ => None,
            });
            (lines * line_h).max(image.unwrap_or(0.0)).round()
        }
        MdBlockKind::Rule => (16.0 * scale).round(),
        MdBlockKind::Mermaid { .. } => (220.0 * scale).round(),
        MdBlockKind::Code { .. } => (lines * line_h + 24.0 * scale).round(),
        MdBlockKind::Table { rows, .. } => {
            ((rows.len() as f32 + 1.0) * (line_h + 12.0 * scale)).round()
        }
        MdBlockKind::Details { .. } => line_h,
        _ => (lines * line_h).max(line_h),
    }
}

fn heading_font_size(level: u8) -> f32 {
    match level {
        1 => 28.0,
        2 => 21.5,
        3 => 18.0,
        4 => 14.5,
        5 => 13.0,
        _ => 12.5,
    }
}

/// Stable hash key for a fenced code snippet (`lang` + `text`).
pub fn snippet_key(lang: Option<&str>, text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    lang.unwrap_or("").to_ascii_lowercase().hash(&mut hasher);
    text.hash(&mut hasher);
    hasher.finish()
}

/// How a piece of text looks.
#[derive(Debug, Clone)]
struct Style {
    italic: bool,
    weight: u16,
    color: RunColor,
    underline: bool,
    strike: bool,
    pill: Pill,
    /// Of the size of the text around.
    size: f32,
    /// Down from it, in its font sizes.
    shift: f32,
    href: Option<Arc<str>>,
    tip: Option<Arc<str>>,
}

/// A piece of a paragraph that does not split between lines.
#[derive(Debug, Clone)]
enum Atom {
    Text {
        text: String,
        font: UiFont,
        style: Style,
    },
    /// An emoji with its colors.
    Emoji {
        text: String,
        key: ImageKey,
        size: (f32, f32),
        advance: f32,
        style: Style,
    },
    Image(ImageAtom),
    Break,
}

#[derive(Debug, Clone)]
struct ImageAtom {
    /// `None` while it loads: only its place.
    key: Option<ImageKey>,
    w: f32,
    h: f32,
    float: Align,
    middle: bool,
    href: Option<Arc<str>>,
}

/// An atom on the line being filled.
struct Piece {
    x: f32,
    /// What it takes, and without the space at its end.
    advance: f32,
    seen: f32,
    kind: PieceKind,
}

enum PieceKind {
    Run {
        run: LayoutRun,
        emoji: Option<(ImageKey, f32, f32)>,
        tip: Option<Arc<str>>,
    },
    Image(ImageAtom),
}

/// The lines of a paragraph as they fill.
struct Flow {
    x: f32,
    y: f32,
    w: f32,
    align: Align,
    font_px: f32,
    line_h: f32,
    /// Top of the current line, from `y`.
    top: f32,
    pieces: Vec<Piece>,
    cursor: f32,
    /// The pieces from here on are one word.
    word: usize,
    /// A space here would not be seen.
    space: bool,
    /// Images with the text around: what they take of the width, and to
    /// where.
    left: (f32, f32),
    right: (f32, f32),
}

impl Flow {
    fn indent(&self) -> f32 {
        if self.top < self.left.1 {
            self.left.0
        } else {
            0.0
        }
    }

    fn room(&self) -> f32 {
        let right = if self.top < self.right.1 {
            self.right.0
        } else {
            0.0
        };
        self.w - self.indent() - right
    }
}

/// Lengths of the parts of a layout, to move what comes after.
struct Mark {
    lines: usize,
    decorations: usize,
    details: usize,
    copies: usize,
    toggles: usize,
    links: usize,
    tips: usize,
}

struct Layout<'a, 'p> {
    p: &'a mut Painter<'p>,
    assets: &'a mut Assets,
    setup: &'a Setup<'a>,
    out: BlockLayout,
    /// Of the cell it is in.
    align: Align,
    weight: u16,
    color: RunColor,
}

impl Layout<'_, '_> {
    fn s(&self, v: f32) -> f32 {
        self.p.s(v)
    }

    fn line_h(&self) -> f32 {
        (BASE_FONT_SIZE * LINE_HEIGHT_RATIO * self.p.scale)
            .round()
            .max(12.0)
    }

    fn mark(&self) -> Mark {
        Mark {
            lines: self.out.lines.len(),
            decorations: self.out.decorations.len(),
            details: self.out.details.len(),
            copies: self.out.copies.len(),
            toggles: self.out.toggles.len(),
            links: self.out.links.len(),
            tips: self.out.tips.len(),
        }
    }

    /// Moves down what was laid out between two marks.
    fn move_down(&mut self, from: &Mark, to: &Mark, dy: f32) {
        let out = &mut self.out;
        for line in &mut out.lines[from.lines..to.lines] {
            line.y += dy;
        }
        for decoration in &mut out.decorations[from.decorations..to.decorations] {
            decoration.move_down(dy);
        }
        let rects = (out.details[from.details..to.details].iter_mut())
            .map(|(r, _)| r)
            .chain(
                out.copies[from.copies..to.copies]
                    .iter_mut()
                    .map(|(r, _)| r),
            )
            .chain(
                out.toggles[from.toggles..to.toggles]
                    .iter_mut()
                    .map(|(r, ..)| r),
            )
            .chain(out.links[from.links..to.links].iter_mut().map(|(r, _)| r))
            .chain(out.tips[from.tips..to.tips].iter_mut().map(|(r, _)| r));
        for rect in rects {
            rect.y += dy;
        }
    }

    fn rect(
        &mut self,
        rect: Rect,
        fill: Option<(DecorColor, f32)>,
        border: Option<(DecorColor, f32)>,
        radius: f32,
    ) {
        self.out.decorations.push(BlockDecoration::Rect {
            rect,
            fill,
            border,
            radius,
        });
    }

    fn rule(&mut self, x: f32, y: f32, w: f32) {
        self.out.decorations.push(BlockDecoration::Rule { x, y, w });
    }

    /// Something ends at `right`, maybe out of the column.
    fn reaches(&mut self, right: f32) {
        let widest = self.out.scroll_width.unwrap_or(0.0);
        self.out.scroll_width = Some(widest.max(right));
    }

    fn style(&self, weight: u16) -> Style {
        Style {
            italic: false,
            weight,
            color: self.color,
            underline: false,
            strike: false,
            pill: Pill::None,
            size: 1.0,
            shift: 0.0,
            href: None,
            tip: None,
        }
    }

    /// One below the other. Returns the height of all.
    fn blocks(
        &mut self,
        blocks: &[MdBlock],
        x: f32,
        y: f32,
        w: f32,
        gap: f32,
        depth: usize,
    ) -> f32 {
        let mut height = 0.0;
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                height += gap;
            }
            height += self.block(block, x, y + height, w, depth);
        }
        height
    }

    fn block(&mut self, block: &MdBlock, x: f32, y: f32, w: f32, depth: usize) -> f32 {
        let align = match block.align {
            Align::None => self.align,
            own => own,
        };
        let line = block.source_lines.0;
        match &block.kind {
            MdBlockKind::Heading { level, inlines, .. } => {
                let size = heading_font_size(*level);
                let above = if *level <= 2 {
                    self.s(10.0)
                } else {
                    self.s(6.0)
                };
                let style = Style {
                    color: if *level == 6 {
                        RunColor::Muted
                    } else {
                        self.color
                    },
                    ..self.style(600)
                };
                let text_h = self.inlines(inlines, &style, size, x, y + above, w, align);
                if *level > 2 {
                    return above + text_h;
                }
                let rule = above + text_h + self.s(6.0);
                self.rule(x, y + rule, w);
                rule + self.s(4.0)
            }
            MdBlockKind::Paragraph(inlines) => {
                let style = self.style(self.weight);
                self.inlines(inlines, &style, BASE_FONT_SIZE, x, y, w, align)
            }
            MdBlockKind::Rule => {
                let h = self.s(3.0).round();
                let above = self.s(8.0);
                self.rect(
                    Rect::new(x, y + above, w, h),
                    Some((DecorColor::Border, 0.8)),
                    None,
                    0.0,
                );
                above * 2.0 + h
            }
            MdBlockKind::Quote(blocks) => {
                let color = std::mem::replace(&mut self.color, RunColor::Muted);
                let h = self.barred(blocks, DecorColor::Border, x, y, w, 0.0, depth);
                self.color = color;
                h
            }
            MdBlockKind::Alert { kind, blocks } => self.alert(*kind, blocks, x, y, w, depth),
            MdBlockKind::Code { lang, text } => self.code(lang.as_deref(), text, x, y, w),
            MdBlockKind::List { ordered, items } => {
                let indent = self.s(26.0);
                let gap = self.s(4.0);
                let line_h = self.line_h();
                let mut height = 0.0;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        height += gap;
                    }
                    let top = y + height;
                    let centered = |size: f32| top + ((line_h - size) * 0.5).floor();
                    if let Some(checked) = item.task {
                        let size = self.s(13.0).max(10.0);
                        self.out.decorations.push(BlockDecoration::Checkbox {
                            rect: Rect::new(x + self.s(6.0), centered(size), size, size),
                            checked,
                        });
                    } else if let Some(start) = ordered {
                        let number = format!("{}.", start + i as u64);
                        let shaped =
                            self.p
                                .text(&number, UiFont::Sans, BASE_FONT_SIZE, self.weight, None);
                        let at = (x + indent - self.s(6.0) - shaped.width).max(x);
                        self.out.lines.push(LayoutLine {
                            y: top,
                            height: line_h,
                            runs: vec![LayoutRun::new(at, number, shaped, self.color)],
                        });
                    } else {
                        let size = self.s(5.0).max(4.0);
                        self.out.decorations.push(BlockDecoration::Bullet {
                            rect: Rect::new(x + self.s(10.0), centered(size), size, size),
                            depth,
                        });
                    }
                    let inner = (w - indent).max(self.s(80.0));
                    height += self
                        .blocks(&item.blocks, x + indent, top, inner, gap, depth + 1)
                        .max(line_h);
                }
                height
            }
            MdBlockKind::Table { head, rows } => self.table(head, rows, x, y, w, align, depth),
            MdBlockKind::FootnoteDef { label, blocks } => {
                let above = self.s(10.0);
                self.rule(x, y, w);
                let href: Arc<str> = format!("#fnref-{label}").into();
                let link = |x, text: String, shaped| LayoutRun {
                    href: Some(Arc::clone(&href)),
                    ..LayoutRun::new(x, text, shaped, RunColor::Accent)
                };
                let number = format!("{label}.");
                let shaped = self
                    .p
                    .text(&number, UiFont::Sans, BASE_FONT_SIZE, 400, None);
                let indent = (shaped.width + self.s(6.0)).max(self.s(26.0));
                let line_h = self.line_h();
                self.out.lines.push(LayoutLine {
                    y: y + above,
                    height: line_h,
                    runs: vec![link(x, number, shaped)],
                });
                let inner = (w - indent).max(self.s(80.0));
                let gap = self.s(4.0);
                let h = self.blocks(blocks, x + indent, y + above, inner, gap, depth);
                let back = self.p.text(" ↑", UiFont::Sans, BASE_FONT_SIZE, 400, None);
                if let Some(last) = self.out.lines.last_mut() {
                    let at = last
                        .runs
                        .last()
                        .map_or(x + indent, |r| r.x + r.shaped.width);
                    last.runs.push(link(at, " ↑".to_owned(), back));
                }
                above + h.max(line_h)
            }
            MdBlockKind::Details {
                open,
                summary,
                blocks,
            } => {
                let open = *open != self.setup.toggled_details.contains(&line);
                let style = self.style(self.weight);
                let mut atoms = vec![Atom::Text {
                    text: if open { "▾ " } else { "▸ " }.to_owned(),
                    font: UiFont::Sans,
                    style: style.clone(),
                }];
                self.flatten(summary, &style, BASE_FONT_SIZE, w, &mut atoms);
                let head = self.flow(atoms, BASE_FONT_SIZE, x, y, w, Align::None);
                self.out.details.push((Rect::new(x, y, w, head), line));
                if !open || blocks.is_empty() {
                    return head;
                }
                let gap = self.s(10.0);
                head + gap + self.blocks(blocks, x, y + head + gap, w, gap, depth)
            }
            MdBlockKind::Mermaid { source } => self.mermaid(source, line, x, y, w),
        }
    }

    /// `blocks` with a colored bar at their left.
    #[allow(clippy::too_many_arguments)]
    fn barred(
        &mut self,
        blocks: &[MdBlock],
        color: DecorColor,
        x: f32,
        y: f32,
        w: f32,
        above: f32,
        depth: usize,
    ) -> f32 {
        let bar = self.s(3.5).round().max(2.0);
        let indent = bar + self.s(14.0);
        let inner = (w - indent).max(self.s(80.0));
        let gap = self.s(10.0);
        let h = above + self.blocks(blocks, x + indent, y + above, inner, gap, depth);
        self.rect(Rect::new(x, y, bar, h), Some((color, 1.0)), None, 0.0);
        h
    }

    fn alert(
        &mut self,
        kind: AlertKind,
        blocks: &[MdBlock],
        x: f32,
        y: f32,
        w: f32,
        depth: usize,
    ) -> f32 {
        let (bar, color, icon) = match kind {
            AlertKind::Note => (DecorColor::Accent, RunColor::Accent, Icon::Info),
            AlertKind::Tip => (DecorColor::Success, RunColor::Success, Icon::Success),
            AlertKind::Important => (
                DecorColor::Important,
                RunColor::Important,
                Icon::AlertCircle,
            ),
            AlertKind::Warning => (DecorColor::Warning, RunColor::Warning, Icon::Warning),
            AlertKind::Caution => (DecorColor::Error, RunColor::Error, Icon::Error),
        };
        let icon = icon.codepoint().to_string();
        let icon = self.p.text(&icon, UiFont::Icon, BASE_FONT_SIZE, 400, None);
        let title = self
            .p
            .text(kind.title(), UiFont::Sans, BASE_FONT_SIZE, 600, None);
        let icon_x = x + self.s(18.0);
        let title_x = icon_x + icon.width + self.s(8.0);
        let line_h = self.line_h();
        self.out.lines.push(LayoutLine {
            y: y + self.s(4.0),
            height: line_h,
            runs: vec![
                LayoutRun::new(icon_x, "", icon, color),
                LayoutRun::new(title_x, kind.title(), title, color),
            ],
        });
        let above = line_h + self.s(12.0);
        self.barred(blocks, bar, x, y, w, above, depth)
    }

    fn code(&mut self, lang: Option<&str>, text: &Arc<str>, x: f32, y: f32, w: f32) -> f32 {
        let key = snippet_key(lang, text);
        self.out.snippets.push(key);
        let highlighted = match self.assets.code_highlights.get(&key) {
            Some(lines) => lines.clone(),
            None => {
                if let Some(lang) = lang.filter(|l| !l.is_empty()) {
                    self.assets.code_highlights.insert(key, None);
                    self.assets
                        .pending_snippets
                        .push((key, lang.to_owned(), Arc::clone(text)));
                }
                None
            }
        };

        let pad_x = self.s(12.0);
        let pad_y = self.s(10.0);
        let header_h = self.s(26.0);
        let font_size = BASE_FONT_SIZE - 1.5;
        let line_h = (font_size * 1.48 * self.p.scale).round().max(14.0);
        let first = self.out.decorations.len();

        self.label(lang.unwrap_or("text"), x + pad_x, y, header_h);
        let button = self.header_button(54.0, x, y, w, header_h);
        self.out.copies.push((button, Arc::clone(text)));
        self.rule(x, y + header_h, w);

        let mut height = header_h + pad_y;
        let mut widest = 0.0f32;
        for (i, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let spans = highlighted.as_ref().and_then(|lines| lines.get(i));
            let mut runs = Vec::new();
            let mut at = x + pad_x;
            for (piece, color, bold) in
                slice_highlighted_line(line, spans.map_or(&[], Vec::as_slice))
            {
                let weight = if bold { 700 } else { 400 };
                let shaped = self.p.text(piece, UiFont::Mono, font_size, weight, None);
                let width = shaped.width;
                runs.push(LayoutRun::new(at, piece, shaped, RunColor::Syntax(color)));
                at += width;
            }
            widest = widest.max(at + pad_x - x);
            self.out.lines.push(LayoutLine {
                y: y + height,
                height: line_h,
                runs,
            });
            height += line_h;
        }
        height += pad_y;
        self.reaches(x + widest);
        let radius = self.s(radius_sm());
        self.out.decorations.insert(
            first,
            BlockDecoration::Rect {
                rect: Rect::new(x, y, w.max(widest), height),
                fill: Some((DecorColor::CodeBg, 1.0)),
                border: Some((DecorColor::Border, 0.7)),
                radius,
            },
        );
        height
    }

    /// The name at the left of the header of a box.
    fn label(&mut self, text: &str, x: f32, y: f32, h: f32) {
        let shaped = self.p.text(text, UiFont::Mono, CAPTION.size, 500, None);
        self.out.lines.push(LayoutLine {
            y,
            height: h,
            runs: vec![LayoutRun::new(x, text, shaped, RunColor::Muted)],
        });
    }

    fn header_button(&self, width: f32, x: f32, y: f32, w: f32, header_h: f32) -> Rect {
        let (bw, bh) = (self.s(width), self.s(20.0));
        Rect::new(
            x + w - bw - self.s(6.0),
            y + ((header_h - bh) * 0.5).floor(),
            bw,
            bh,
        )
    }

    fn mermaid(&mut self, source: &Arc<str>, line: u32, x: f32, y: f32, w: f32) -> f32 {
        let enabled = self.setup.config.mermaid;
        let shows_code = self.setup.mermaid_code.contains(&line);
        if !enabled || shows_code {
            let h = self.code(Some("mermaid"), source, x, y, w);
            if enabled {
                // Left of «Copy».
                let button = self.header_button(64.0, x, y, w - self.s(60.0), self.s(26.0));
                self.out.toggles.push((button, true, line));
            }
            return h;
        }
        let hash = diagram_hash(source, self.setup.mermaid_colors);
        self.out.diagrams.push(hash);
        let assets = &mut *self.assets;
        if let std::collections::hash_map::Entry::Vacant(slot) = assets.diagrams.entry(hash) {
            slot.insert(DiagramSlot::Pending);
            assets.pending_diagrams.push((
                hash,
                Arc::clone(source),
                self.setup.mermaid_colors.clone(),
                (w.max(640.0) * 2.0).round() as u32,
            ));
        }
        let size = match assets.diagrams.get(&hash) {
            Some(DiagramSlot::Decoded { image, .. }) => Some((image.width, image.height)),
            Some(DiagramSlot::Ready { width, height, .. }) => Some((*width, *height)),
            Some(DiagramSlot::Failed(error)) => {
                let error = format!("Mermaid: {error}");
                let h = self.code(Some("mermaid"), source, x, y, w) + self.s(4.0);
                return h + self.muted(&error, x + self.s(4.0), y + h, w - self.s(8.0));
            }
            Some(DiagramSlot::Pending) | None => None,
        };

        let header_h = self.s(26.0);
        let pad = self.s(12.0);
        let inner = (w - pad * 2.0).max(64.0);
        let first = self.out.decorations.len();
        self.label("mermaid", x + pad, y, header_h);
        let button = self.header_button(48.0, x, y, w, header_h);
        self.out.toggles.push((button, false, line));
        self.rule(x, y + header_h, w);
        let top = y + header_h + pad;
        let h = match size {
            None => self.muted("Rendering Mermaid diagram…", x + pad, top, inner),
            Some((width, height)) => {
                // Drawn at twice its size.
                let half = |px: u32| (px.max(1) as f32 * 0.5 * self.p.scale).round();
                let (dw, dh) = fit(half(width), half(height), inner);
                self.out.decorations.push(BlockDecoration::Diagram {
                    hash,
                    rect: Rect::new(x + pad + ((inner - dw) * 0.5).floor(), top, dw, dh),
                });
                dh
            }
        };
        let height = header_h + h + pad * 2.0;
        let radius = self.s(radius_sm());
        self.out.decorations.insert(
            first,
            BlockDecoration::Rect {
                rect: Rect::new(x, y, w, height),
                fill: Some((DecorColor::Surface, 0.35)),
                border: Some((DecorColor::Border, 0.7)),
                radius,
            },
        );
        height
    }

    fn muted(&mut self, text: &str, x: f32, y: f32, w: f32) -> f32 {
        let style = Style {
            color: RunColor::Muted,
            ..self.style(400)
        };
        let mut atoms = Vec::new();
        push_words(text, UiFont::Sans, &style, &mut atoms);
        self.flow(atoms, CAPTION.size + 1.0, x, y, w, Align::None)
    }

    #[allow(clippy::too_many_arguments)]
    fn table(
        &mut self,
        head: &[MdCell],
        rows: &[Vec<MdCell>],
        x: f32,
        y: f32,
        w: f32,
        align: Align,
        depth: usize,
    ) -> f32 {
        let all = || {
            std::iter::once(head)
                .filter(|h| !h.is_empty())
                .chain(rows.iter().map(Vec::as_slice))
        };
        let columns = all().map(<[MdCell]>::len).max().unwrap_or(0);
        if columns == 0 {
            return 0.0;
        }
        let (pad_x, pad_y) = (self.s(12.0), self.s(6.0));
        let weight = self.weight;
        let mut sizes = vec![(self.s(12.0), self.s(12.0)); columns];
        for (i, cells) in all().enumerate() {
            self.weight = if i == 0 && !head.is_empty() {
                600
            } else {
                weight
            };
            for (cell, size) in cells.iter().zip(&mut sizes) {
                let (min, max) = self.measure(&cell.blocks, w);
                *size = (size.0.max(min), size.1.max(max));
            }
        }
        let room = (w - pad_x * 2.0 * columns as f32).max(0.0);
        let widths: Vec<f32> = column_widths(&sizes, room)
            .into_iter()
            .map(|c| (c + pad_x * 2.0).ceil())
            .collect();
        let table_w: f32 = widths.iter().sum();
        let x = x + aligned(align, w - table_w);
        self.reaches(x + table_w);

        let line_h = self.line_h();
        let hairline = self.p.hairline();
        let outer = std::mem::replace(&mut self.align, Align::None);
        let first = self.out.decorations.len();
        let mut backgrounds = Vec::new();
        let mut height = 0.0;
        for (i, cells) in all().enumerate() {
            let is_head = i == 0 && !head.is_empty();
            self.weight = if is_head { 600 } else { weight };
            let top = y + height + pad_y;
            let mut row_h = line_h;
            let mut placed = Vec::with_capacity(cells.len());
            let mut at = x;
            let gap = self.s(8.0);
            for (cell, col_w) in cells.iter().zip(&widths) {
                self.align = cell.align;
                let from = self.mark();
                let inner = col_w - pad_x * 2.0;
                let h = self.blocks(&cell.blocks, at + pad_x, top, inner, gap, depth);
                placed.push((from, self.mark(), h));
                row_h = row_h.max(h);
                at += col_w;
            }
            for (from, to, h) in placed {
                self.move_down(&from, &to, ((row_h - h) * 0.5).floor());
            }
            let row_h = row_h + pad_y * 2.0;
            let body_row = i - usize::from(!head.is_empty() && i > 0);
            if !is_head && body_row % 2 == 1 {
                backgrounds.push(BlockDecoration::Rect {
                    rect: Rect::new(x, y + height, table_w, row_h),
                    fill: Some((DecorColor::Surface, 0.7)),
                    border: None,
                    radius: 0.0,
                });
            }
            self.rule(x, y + height, table_w);
            height += row_h;
        }
        self.rule(x, y + height, table_w);
        let mut at = x;
        for col_w in std::iter::once(&0.0).chain(&widths) {
            at += col_w;
            let line = Rect::new(at.round(), y, hairline, height + hairline);
            self.rect(line, Some((DecorColor::Border, 0.8)), None, 0.0);
        }
        self.out.decorations.splice(first..first, backgrounds);
        self.align = outer;
        self.weight = weight;
        if table_w > w + 1.0 {
            // For its scroll bar.
            height += self.s(6.0);
        }
        height + hairline
    }

    /// The width `blocks` need at least, and the one they take with no limit.
    fn measure(&mut self, blocks: &[MdBlock], w: f32) -> (f32, f32) {
        let mut size = (0.0f32, 0.0f32);
        for block in blocks {
            let (min, max) = match &block.kind {
                MdBlockKind::Paragraph(inlines) => {
                    let style = self.style(self.weight);
                    self.measure_inlines(inlines, &style, BASE_FONT_SIZE, w)
                }
                MdBlockKind::Heading { level, inlines, .. } => {
                    let style = self.style(600);
                    self.measure_inlines(inlines, &style, heading_font_size(*level), w)
                }
                MdBlockKind::Code { text, .. } => {
                    let longest = text.lines().max_by_key(|l| l.len()).unwrap_or_default();
                    let size = BASE_FONT_SIZE - 1.5;
                    let line = self.p.text(longest, UiFont::Mono, size, 400, None);
                    let width = (line.width + self.s(24.0)).max(self.s(110.0));
                    (width, width)
                }
                MdBlockKind::Mermaid { .. } => (self.s(160.0), self.s(320.0)),
                MdBlockKind::Rule => (0.0, 0.0),
                MdBlockKind::Quote(blocks)
                | MdBlockKind::Alert { blocks, .. }
                | MdBlockKind::FootnoteDef { blocks, .. } => {
                    let (min, max) = self.measure(blocks, w);
                    let bar = self.s(26.0);
                    (min + bar, max + bar)
                }
                MdBlockKind::Details {
                    summary, blocks, ..
                } => {
                    let style = self.style(self.weight);
                    let head = self.measure_inlines(summary, &style, BASE_FONT_SIZE, w);
                    let body = self.measure(blocks, w);
                    let arrow = self.s(16.0);
                    (head.0.max(body.0) + arrow, head.1.max(body.1) + arrow)
                }
                MdBlockKind::List { items, .. } => {
                    let mut all = (0.0f32, 0.0f32);
                    for item in items {
                        let (min, max) = self.measure(&item.blocks, w);
                        all = (all.0.max(min), all.1.max(max));
                    }
                    let indent = self.s(26.0);
                    (all.0 + indent, all.1 + indent)
                }
                MdBlockKind::Table { head, rows } => {
                    let mut all = (0.0f32, 0.0f32);
                    for row in std::iter::once(head).chain(rows) {
                        let mut line = (0.0, 0.0);
                        for cell in row {
                            let (min, max) = self.measure(&cell.blocks, w);
                            let pad = self.s(24.0);
                            line = (line.0 + min + pad, line.1 + max + pad);
                        }
                        all = (all.0.max(line.0), all.1.max(line.1));
                    }
                    all
                }
            };
            size = (size.0.max(min), size.1.max(max));
        }
        size
    }

    fn measure_inlines(
        &mut self,
        inlines: &[Inline],
        style: &Style,
        size: f32,
        w: f32,
    ) -> (f32, f32) {
        let mut atoms = Vec::new();
        self.flatten(inlines, style, size, w, &mut atoms);
        // A longer word is cut.
        let longest = self.s(240.0);
        let (mut min, mut max) = (0.0f32, 0.0f32);
        let (mut word, mut line) = (0.0f32, 0.0f32);
        for atom in atoms {
            let (advance, seen, ends) = match atom {
                Atom::Break => {
                    (word, line) = (0.0, 0.0);
                    continue;
                }
                Atom::Image(img) => {
                    word = 0.0;
                    min = min.max(img.w.min(longest));
                    (img.w, img.w, true)
                }
                Atom::Emoji { advance, .. } => (advance, advance, false),
                Atom::Text { text, font, style } => {
                    let shaped = self.shape(&text, font, &style, size);
                    let pad = self.pill_pad(style.pill) * 2.0;
                    let ends = text.ends_with(|c: char| c.is_ascii_whitespace());
                    (shaped.width + pad, seen_width(&shaped, &text) + pad, ends)
                }
            };
            min = min.max((word + seen).min(longest));
            max = max.max(line + seen);
            word = if ends { 0.0 } else { word + advance };
            line += advance;
        }
        (min.ceil(), max.ceil() + 1.0)
    }

    fn shape(&mut self, text: &str, font: UiFont, style: &Style, size: f32) -> ShapedText {
        let size = match style.pill {
            Pill::None => size * style.size,
            Pill::Code | Pill::Key => size * style.size * 0.88,
        };
        self.p.text(text, font, size, style.weight, None)
    }

    fn pill_pad(&self, pill: Pill) -> f32 {
        match pill {
            Pill::None => 0.0,
            Pill::Code | Pill::Key => self.s(5.0).round(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn inlines(
        &mut self,
        inlines: &[Inline],
        style: &Style,
        size: f32,
        x: f32,
        y: f32,
        w: f32,
        align: Align,
    ) -> f32 {
        let mut atoms = Vec::new();
        self.flatten(inlines, style, size, w, &mut atoms);
        self.flow(atoms, size, x, y, w, align)
    }

    fn flatten(
        &mut self,
        inlines: &[Inline],
        style: &Style,
        size: f32,
        w: f32,
        out: &mut Vec<Atom>,
    ) {
        for inline in inlines {
            let mut inner = style.clone();
            match inline {
                Inline::Text(text) => {
                    self.text(text, style, size, out);
                    continue;
                }
                Inline::Code(text) => {
                    inner.pill = Pill::Code;
                    inner.underline = false;
                    if inner.href.is_none() {
                        inner.color = RunColor::Code;
                    }
                    out.push(Atom::Text {
                        text: text.clone(),
                        font: UiFont::Mono,
                        style: inner,
                    });
                    continue;
                }
                Inline::Image(img) => {
                    self.image(img, style, w, out);
                    continue;
                }
                Inline::FootnoteRef(label) => {
                    out.push(Atom::Text {
                        text: label.clone(),
                        font: UiFont::Sans,
                        style: Style {
                            color: RunColor::Accent,
                            size: 0.75,
                            shift: -0.4,
                            href: Some(format!("#fn-{label}").into()),
                            ..inner
                        },
                    });
                    continue;
                }
                Inline::LineBreak => {
                    out.push(Atom::Break);
                    continue;
                }
                Inline::Strong(_) => inner.weight = 700,
                Inline::Emphasis(_) => inner.italic = true,
                Inline::Strike(_) => inner.strike = true,
                Inline::Inserted(_) => inner.underline = true,
                Inline::Sub(_) => (inner.size, inner.shift) = (style.size * 0.75, 0.2),
                Inline::Sup(_) => (inner.size, inner.shift) = (style.size * 0.75, -0.4),
                Inline::Kbd(_) => inner.pill = Pill::Key,
                Inline::Link { href, .. } => {
                    inner.color = RunColor::Accent;
                    inner.underline = true;
                    inner.href = Some(href.as_str().into());
                }
            }
            self.flatten(inline.children(), &inner, size, w, out);
        }
    }

    fn text(&mut self, text: &str, style: &Style, size: f32, out: &mut Vec<Atom>) {
        let font = match (style.pill, style.italic) {
            (Pill::Key, _) => UiFont::Mono,
            (_, true) => UiFont::Italic,
            _ => UiFont::Sans,
        };
        let mut rest = text;
        while let Some((at, len)) = find_emoji(rest) {
            push_words(&rest[..at], font, style, out);
            let emoji = &rest[at..at + len];
            match self.emoji(emoji, style, size) {
                Some(atom) => out.push(atom),
                None => push_words(emoji, UiFont::Sans, style, out),
            }
            rest = &rest[at + len..];
        }
        push_words(rest, font, style, out);
    }

    /// The emoji as its font paints it; `None` if it has no colors there.
    fn emoji(&mut self, emoji: &str, style: &Style, size: f32) -> Option<Atom> {
        let shaped = self
            .p
            .text(emoji, UiFont::Sans, size * style.size, 400, None);
        let [glyph] = shaped.glyphs[..] else {
            return None;
        };
        let key = ImageKey::Emoji(emoji.to_owned(), glyph.size_px as u32);
        self.out.image_keys.push(key.clone());
        if !self.assets.images.contains_key(&key) {
            let fonts = self.p.renderer.fonts_mut();
            let slot = match fonts.color_glyph(glyph.font_id, glyph.glyph_id, glyph.size_px) {
                Some(image) => ImageSlot::Decoded {
                    id: ImageId::next(),
                    image: MdImage::from(image),
                },
                None => ImageSlot::Failed(String::new()),
            };
            self.assets.images.insert(key.clone(), slot);
        }
        let (w, h) = self.assets.images.get(&key)?.natural()?;
        Some(Atom::Emoji {
            text: emoji.to_owned(),
            key,
            size: (w as f32, h as f32),
            advance: shaped.width.max(w as f32),
            style: style.clone(),
        })
    }

    fn image(&mut self, img: &ImageRef, style: &Style, w: f32, out: &mut Vec<Atom>) {
        let Some(src) = img.source(self.setup.mermaid_colors.dark) else {
            return;
        };
        let key = self.assets.key_of(src, self.setup.base_dir);
        // Without permission no request: its text, as a link to it.
        if let ImageKey::Remote(url) = &key
            && !self.setup.config.remote_images
            && !crate::markdown::is_data_url(url)
        {
            let href = style.href.clone().unwrap_or_else(|| url.as_str().into());
            let style = Style {
                color: RunColor::Accent,
                underline: true,
                href: Some(href),
                ..style.clone()
            };
            let label = if img.alt.is_empty() { url } else { &img.alt };
            return push_words(label, UiFont::Sans, &style, out);
        }
        self.out.image_keys.push(key.clone());
        let side = (self.setup.col_w.max(512.0) * 2.0).round() as u32;
        self.assets.ask_image(&key, side);
        let atom = |key, (w, h)| {
            Atom::Image(ImageAtom {
                key,
                w,
                h,
                float: img.float,
                middle: img.middle,
                href: style.href.clone(),
            })
        };
        let scale = self.p.scale;
        let slot = self.assets.images.get(&key);
        let natural = slot.and_then(ImageSlot::natural);
        match (slot, natural) {
            (_, Some(natural)) => {
                out.push(atom(Some(key), image_size(img, natural, w, scale)));
            }
            (Some(ImageSlot::Failed(error)), _) => {
                let style = Style {
                    color: RunColor::Muted,
                    tip: Some(error.as_str().into()),
                    ..style.clone()
                };
                out.push(Atom::Text {
                    text: Icon::Warning.codepoint().to_string(),
                    font: UiFont::Icon,
                    style: Style {
                        color: RunColor::Warning,
                        underline: false,
                        ..style.clone()
                    },
                });
                let label = match src {
                    _ if !img.alt.is_empty() => img.alt.clone(),
                    ImageSrc::Local(path) => path.display().to_string(),
                    ImageSrc::Remote(url) => url.clone(),
                };
                push_words(&format!(" {label}"), UiFont::Sans, &style, out);
            }
            _ => {
                // Its place if it says it, so the text does not move later.
                if let (Some(Length::Px(iw)), Some(Length::Px(ih))) = (img.width, img.height) {
                    let size = fit((iw * scale).round(), (ih * scale).round(), w);
                    out.push(atom(None, size));
                } else {
                    let style = Style {
                        color: RunColor::Muted,
                        ..style.clone()
                    };
                    push_words(&img.alt, UiFont::Sans, &style, out);
                }
            }
        }
    }

    /// Puts `atoms` in lines of `w`. Returns their height.
    fn flow(&mut self, atoms: Vec<Atom>, size: f32, x: f32, y: f32, w: f32, align: Align) -> f32 {
        if atoms.is_empty() {
            return 0.0;
        }
        let mut flow = Flow {
            x,
            y,
            w,
            align,
            font_px: size * self.p.scale,
            line_h: (size * LINE_HEIGHT_RATIO * self.p.scale).round().max(12.0),
            top: 0.0,
            pieces: Vec::new(),
            cursor: 0.0,
            word: 0,
            space: true,
            left: (0.0, 0.0),
            right: (0.0, 0.0),
        };
        for atom in atoms {
            match atom {
                Atom::Break => self.end_line(&mut flow),
                Atom::Image(img) if img.float != Align::None => self.float(&mut flow, img),
                Atom::Image(img) => {
                    if flow.cursor > 0.0 && flow.cursor + img.w > flow.room() {
                        self.end_line(&mut flow);
                    }
                    let w = img.w;
                    self.place(&mut flow, w, w, true, PieceKind::Image(img));
                    flow.space = false;
                }
                Atom::Emoji {
                    text,
                    key,
                    size: (w, h),
                    advance,
                    style,
                } => {
                    self.make_room(&mut flow, advance);
                    let shaped = ShapedText {
                        width: advance,
                        height: h,
                        glyphs: Arc::from([]),
                        truncated: false,
                    };
                    let mut run = styled_run(text, shaped, &style, flow.font_px);
                    run.underline = false;
                    let kind = PieceKind::Run {
                        run,
                        emoji: Some((key, w, h)),
                        tip: None,
                    };
                    self.place(&mut flow, advance, advance, false, kind);
                }
                Atom::Text { text, font, style } => {
                    self.place_text(&mut flow, text, font, &style, size);
                }
            }
        }
        if !flow.pieces.is_empty() {
            self.end_line(&mut flow);
        }
        flow.top.max(flow.left.1).max(flow.right.1)
    }

    fn place_text(
        &mut self,
        flow: &mut Flow,
        mut text: String,
        font: UiFont,
        style: &Style,
        size: f32,
    ) {
        if flow.space && style.pill == Pill::None {
            text.drain(..text.len() - text.trim_ascii_start().len());
        }
        let pad = self.pill_pad(style.pill);
        while !text.is_empty() {
            let shaped = self.shape(&text, font, style, size);
            let seen = seen_width(&shaped, &text) + pad * 2.0;
            self.make_room(flow, seen);
            if flow.pieces.is_empty() && style.pill == Pill::None {
                // The space of a line that ended.
                let spaces = text.len() - text.trim_ascii_start().len();
                if spaces > 0 {
                    text.drain(..spaces);
                    continue;
                }
            }
            // A word longer than the line is cut where it ends.
            let room = flow.room() - flow.cursor - pad * 2.0;
            let cut = (flow.pieces.is_empty() && seen > flow.room())
                .then(|| chars_within(&shaped, &text, room))
                .flatten();
            let rest = cut.map(|at| text.split_off(at)).unwrap_or_default();
            let shaped = if rest.is_empty() {
                shaped
            } else {
                self.shape(&text, font, style, size)
            };
            let ends = text.ends_with(|c: char| c.is_ascii_whitespace());
            let seen = seen_width(&shaped, &text) + pad * 2.0;
            let advance = shaped.width + pad * 2.0;
            let run = styled_run(text, shaped, style, flow.font_px);
            let kind = PieceKind::Run {
                run,
                emoji: None,
                tip: style.tip.clone(),
            };
            self.place(flow, advance, seen, ends, kind);
            text = rest;
        }
    }

    fn place(&mut self, flow: &mut Flow, advance: f32, seen: f32, ends: bool, kind: PieceKind) {
        flow.pieces.push(Piece {
            x: flow.cursor,
            advance,
            seen,
            kind,
        });
        flow.cursor += advance;
        flow.space = ends;
        if ends {
            flow.word = flow.pieces.len();
        }
    }

    /// Ends the line if `width` does not fit in it, taking the start of its
    /// word along.
    fn make_room(&mut self, flow: &mut Flow, width: f32) {
        if flow.pieces.is_empty() || flow.cursor + width <= flow.room() {
            return;
        }
        let word = if flow.word > 0 {
            flow.pieces.split_off(flow.word)
        } else {
            Vec::new()
        };
        self.end_line(flow);
        for mut piece in word {
            piece.x = flow.cursor;
            flow.cursor += piece.advance;
            flow.space = false;
            flow.pieces.push(piece);
        }
        // It did not fit with its start either.
        if flow.cursor > 0.0 && flow.cursor + width > flow.room() {
            self.end_line(flow);
        }
    }

    /// An image at a side, with the text around.
    fn float(&mut self, flow: &mut Flow, img: ImageAtom) {
        let gap = self.s(16.0);
        let is_left = img.float == Align::Left;
        let side = if is_left {
            &mut flow.left
        } else {
            &mut flow.right
        };
        let top = flow.top.max(side.1);
        *side = (img.w + gap, top + img.h + gap * 0.5);
        let x = if is_left {
            flow.x
        } else {
            flow.x + flow.w - img.w
        };
        let rect = Rect::new(x.floor(), flow.y + top, img.w, img.h);
        self.draw_image(img, rect);
        // Too little is left at its side.
        if flow.room() < self.s(120.0) && flow.pieces.is_empty() {
            flow.top = flow.left.1.max(flow.right.1);
        }
    }

    fn draw_image(&mut self, img: ImageAtom, rect: Rect) {
        if let Some(href) = img.href {
            self.out.links.push((rect, href));
        }
        match img.key {
            Some(key) => self
                .out
                .decorations
                .push(BlockDecoration::Image { key, rect }),
            None => {
                let radius = self.s(radius_sm());
                self.rect(rect, Some((DecorColor::Surface, 0.6)), None, radius);
            }
        }
    }

    /// Places the pieces of the line: what is tall stands on the baseline of
    /// the text, and what is not is centered on it, as a badge.
    fn end_line(&mut self, flow: &mut Flow) {
        let line_h = flow.line_h;
        let baseline = (line_h * 0.5 + flow.font_px * BASELINE).round();
        let is_tall = |img: &ImageAtom| img.h > line_h * 1.25;
        let (mut above, mut below) = (0.0f32, 0.0f32);
        let mut width = 0.0f32;
        for piece in &flow.pieces {
            if piece.seen > 0.0 {
                width = piece.x + piece.seen;
            }
            match &piece.kind {
                PieceKind::Image(img) if is_tall(img) => {
                    let down = if img.middle {
                        (img.h * 0.5 - flow.font_px * BASELINE).round()
                    } else {
                        0.0
                    };
                    above = above.max(img.h - down);
                    below = below.max(down);
                }
                _ => {
                    above = above.max(baseline);
                    below = below.max(line_h - baseline);
                }
            }
        }
        if flow.pieces.is_empty() {
            (above, below) = (baseline, line_h - baseline);
        } else if below == 0.0 {
            // Only images: a little air between their lines.
            below = self.s(5.0).round();
        }
        let left = flow.x + flow.indent() + aligned(flow.align, flow.room() - width);
        let text_top = flow.y + flow.top + above - baseline;
        let mut runs = Vec::new();
        for piece in std::mem::take(&mut flow.pieces) {
            let x = left + piece.x;
            match piece.kind {
                PieceKind::Image(img) => {
                    let y = if is_tall(&img) && !img.middle {
                        text_top + baseline - img.h
                    } else {
                        text_top + ((line_h - img.h) * 0.5).round()
                    };
                    let rect = Rect::new(x.round(), y, img.w, img.h);
                    self.draw_image(img, rect);
                }
                PieceKind::Run {
                    mut run,
                    emoji,
                    tip,
                } => {
                    if let Some((key, w, h)) = emoji {
                        let at = x + ((piece.advance - w) * 0.5).floor();
                        let top = text_top + ((line_h - h) * 0.5).round();
                        let rect = Rect::new(at.round(), top, w, h);
                        self.out
                            .decorations
                            .push(BlockDecoration::Image { key, rect });
                    }
                    if let Some(tip) = tip {
                        let rect = Rect::new(x, text_top, piece.advance, line_h);
                        self.out.tips.push((rect, tip));
                    }
                    run.x = x + self.pill_pad(run.pill);
                    runs.push(run);
                }
            }
        }
        if !runs.is_empty() {
            self.out.lines.push(LayoutLine {
                y: text_top,
                height: line_h,
                runs,
            });
        }
        flow.top += (above + below).round();
        flow.cursor = 0.0;
        flow.word = 0;
        flow.space = true;
    }
}

fn styled_run(text: String, shaped: ShapedText, style: &Style, font_px: f32) -> LayoutRun {
    LayoutRun {
        dy: (style.shift * font_px).round(),
        underline: style.underline && style.pill == Pill::None,
        strike: style.strike,
        pill: style.pill,
        href: style.href.clone(),
        ..LayoutRun::new(0.0, text, shaped, style.color)
    }
}

/// How far from the left something goes that leaves `free` at its side.
fn aligned(align: Align, free: f32) -> f32 {
    match align {
        Align::None | Align::Left => 0.0,
        Align::Center => (free * 0.5).max(0.0).floor(),
        Align::Right => free.max(0.0).floor(),
    }
}

/// The width without the space at the end of `text`.
fn seen_width(shaped: &ShapedText, text: &str) -> f32 {
    if text.trim_ascii_end().is_empty() {
        0.0
    } else if text.ends_with(' ') {
        shaped.glyphs.last().map_or(shaped.width, |g| g.x)
    } else {
        shaped.width
    }
}

/// The byte where `text` has to be cut to take `width`, after one character
/// at least. `None` if it cannot be told.
fn chars_within(shaped: &ShapedText, text: &str, width: f32) -> Option<usize> {
    if shaped.glyphs.len() != text.chars().count() {
        return None;
    }
    let ends = shaped.glyphs.iter().skip(1).map(|g| g.x);
    let count = ends.take_while(|&x| x <= width).count().max(1);
    text.char_indices().nth(count).map(|(at, _)| at)
}

/// The columns of a table in `room`: as wide as they ask if they fit, or
/// each one between that and its longest word, or more than there is.
fn column_widths(sizes: &[(f32, f32)], room: f32) -> Vec<f32> {
    let min: f32 = sizes.iter().map(|s| s.0).sum();
    let max: f32 = sizes.iter().map(|s| s.1).sum();
    let share = if max <= room {
        1.0
    } else if min >= room {
        0.0
    } else {
        (room - min) / (max - min)
    };
    sizes
        .iter()
        .map(|(min, max)| (min + (max - min) * share).floor())
        .collect()
}

/// `w` × `h`, smaller if it is wider than `room`.
fn fit(w: f32, h: f32, room: f32) -> (f32, f32) {
    let ratio = if w > room && room > 0.0 {
        room / w
    } else {
        1.0
    };
    ((w * ratio).floor().max(1.0), (h * ratio).round().max(1.0))
}

/// The size of an image in physical pixels, from its own one and what the
/// document says.
pub(super) fn image_size(img: &ImageRef, natural: (u32, u32), room: f32, scale: f32) -> (f32, f32) {
    let (nw, nh) = (natural.0.max(1) as f32, natural.1.max(1) as f32);
    let width = img.width.map(|w| match w {
        Length::Px(px) => px * scale,
        Length::Percent(p) => room * p / 100.0,
    });
    let height = img.height.and_then(|h| match h {
        Length::Px(px) => Some(px * scale),
        // Of a height that nobody set.
        Length::Percent(_) => None,
    });
    let (w, h) = match (width, height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * nh / nw),
        (None, Some(h)) => (h * nw / nh, h),
        (None, None) => (nw * scale, nh * scale),
    };
    fit(w.round(), h.round(), room)
}

fn push_words(text: &str, font: UiFont, style: &Style, out: &mut Vec<Atom>) {
    if style.pill != Pill::None {
        if !text.is_empty() {
            out.push(Atom::Text {
                text: text.to_owned(),
                font,
                style: style.clone(),
            });
        }
        return;
    }
    out.extend(split_wrappable(text).map(|piece| Atom::Text {
        text: piece.to_owned(),
        font,
        style: style.clone(),
    }));
}

/// The words of `text`, each with the space after it.
fn split_wrappable(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let word = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let space = rest[word..].len() - rest[word..].trim_ascii_start().len();
        let (piece, after) = rest.split_at(word + space);
        rest = after;
        (!piece.is_empty()).then_some(piece)
    })
}

/// The first emoji of `text`: where it starts and its bytes, with its skin
/// tone, its variant and the ones joined to it.
fn find_emoji(text: &str) -> Option<(usize, usize)> {
    let is_base = |c: char| matches!(c, '\u{1F000}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}');
    let is_flag = |c: char| matches!(c, '\u{1F1E6}'..='\u{1F1FF}');
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let next = chars.peek().map(|&(_, c)| c);
        let is_plain = !is_base(c);
        if is_plain && (next != Some('\u{FE0F}') || c == '\u{200D}') {
            continue;
        }
        let mut end = start + c.len_utf8();
        let mut joined = false;
        let mut flag = is_flag(c);
        while let Some(&(at, c)) = chars.peek() {
            let belongs = matches!(c, '\u{FE0F}' | '\u{20E3}' | '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
                || joined
                || (flag && is_flag(c));
            if !belongs {
                break;
            }
            flag = false;
            joined = c == '\u{200D}';
            end = at + c.len_utf8();
            chars.next();
        }
        return Some((start, end - start));
    }
    None
}

/// Splits a code line into `(slice, SyntaxColor, bold)` segments from sorted
/// [`StyledSpan`]s, filling gaps with `SyntaxColor::Plain`.
fn slice_highlighted_line<'a>(
    line: &'a str,
    spans: &[StyledSpan],
) -> Vec<(&'a str, SyntaxColor, bool)> {
    let mut out = Vec::new();
    let len = line.len();
    let mut pos = 0usize;
    for span in spans {
        let s = (span.byte_start as usize).min(len);
        let e = (span.byte_end as usize).min(len);
        if s > pos && line.is_char_boundary(pos) && line.is_char_boundary(s) {
            out.push((&line[pos..s], SyntaxColor::Plain, false));
        }
        if e > s && line.is_char_boundary(s) && line.is_char_boundary(e) {
            out.push((&line[s..e], span.color, span.bold));
            pos = e;
        }
    }
    if pos < len && line.is_char_boundary(pos) {
        out.push((&line[pos..], SyntaxColor::Plain, false));
    }
    out
}

impl Assets {
    /// Resolves an [`ImageSrc`] against the folder of the document. A path
    /// that starts with `/` is from the root of its repository, as on GitHub.
    fn key_of(&mut self, src: &ImageSrc, base_dir: Option<&Path>) -> ImageKey {
        match src {
            ImageSrc::Remote(url) => ImageKey::Remote(url.clone()),
            ImageSrc::Local(path) => {
                let full = match base_dir {
                    Some(dir) => {
                        let root = path
                            .has_root()
                            .then(|| self.repo_root(dir))
                            .flatten()
                            .filter(|_| path.components().all(|c| !is_prefix(&c)));
                        match (root, path.strip_prefix("/")) {
                            (Some(root), Ok(inside)) => root.join(inside),
                            _ => dir.join(path),
                        }
                    }
                    None => path.clone(),
                };
                ImageKey::Local(super::markdown::normalize_path(&full))
            }
        }
    }

    fn repo_root(&mut self, dir: &Path) -> Option<PathBuf> {
        self.repo_root
            .get_or_insert_with(|| {
                dir.ancestors()
                    .find(|d| d.join(".git").exists())
                    .map(Path::to_path_buf)
            })
            .clone()
    }

    fn ask_image(&mut self, key: &ImageKey, side: u32) {
        if self.images.contains_key(key) {
            return;
        }
        match key {
            ImageKey::Local(path) => {
                self.pending_local_images
                    .push((key.clone(), path.clone(), side));
            }
            ImageKey::Remote(url) => {
                self.pending_remote_images
                    .push((key.clone(), url.clone(), side));
            }
            ImageKey::Emoji(..) => return,
        }
        self.images.insert(key.clone(), ImageSlot::Pending);
    }
}

fn is_prefix(component: &std::path::Component<'_>) -> bool {
    matches!(component, std::path::Component::Prefix(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_of_an_image() {
        let img = |width, height| ImageRef {
            width,
            height,
            ..ImageRef::new(ImageSrc::Remote(String::new()), String::new())
        };
        let px = |v| Some(Length::Px(v));
        let size = |i: &ImageRef, natural, scale| image_size(i, natural, 800.0, scale);
        assert_eq!(size(&img(px(120.0), None), (240, 120), 1.0), (120.0, 60.0));
        assert_eq!(size(&img(None, px(40.0)), (80, 20), 2.0), (320.0, 80.0));
        assert_eq!(size(&img(None, None), (80, 20), 1.5), (120.0, 30.0));
        let half = img(Some(Length::Percent(50.0)), None);
        assert_eq!(size(&half, (100, 100), 1.0), (400.0, 400.0));
        // Never wider than the column.
        assert_eq!(size(&img(None, None), (1600, 800), 1.0), (800.0, 400.0));
    }

    #[test]
    fn columns_share_the_room() {
        assert_eq!(
            column_widths(&[(10.0, 50.0), (10.0, 30.0)], 100.0),
            [50.0, 30.0]
        );
        assert_eq!(
            column_widths(&[(10.0, 50.0), (10.0, 90.0)], 80.0),
            [30.0, 50.0]
        );
        assert_eq!(
            column_widths(&[(60.0, 90.0), (60.0, 90.0)], 80.0),
            [60.0, 60.0]
        );
    }

    #[test]
    fn emoji_are_found_whole() {
        let find = |s: &str| find_emoji(s).map(|(at, len)| s[at..at + len].to_owned());
        for emoji in ["🚀", "👍🏽", "👩‍💻", "❤️", "1️⃣", "🇲🇽", "✅"] {
            assert_eq!(find(&format!("a {emoji} b")).as_deref(), Some(emoji));
        }
        assert_eq!(find("plain → text ™ 1"), None);
        assert_eq!(find("🚀🚀").as_deref(), Some("🚀"));
    }

    #[test]
    fn words_keep_their_space() {
        let words = |s: &'static str| split_wrappable(s).collect::<Vec<_>>();
        assert_eq!(words(" a  bc d"), [" ", "a  ", "bc ", "d"]);
        assert!(words("").is_empty());
    }

    #[test]
    fn images_from_the_root_of_the_repository() {
        let root = std::env::temp_dir().join(format!("xlr8-md-root-{}", std::process::id()));
        let docs = root.join("docs");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(&docs).unwrap();
        let mut assets = Assets::default();
        let mut key = |raw: &str| assets.key_of(&ImageSrc::from_raw(raw), Some(&docs));
        assert_eq!(
            key("/a/b.png"),
            ImageKey::Local(root.join("a").join("b.png"))
        );
        assert_eq!(
            key("../c%20d.png?raw=true"),
            ImageKey::Local(root.join("c d.png"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
