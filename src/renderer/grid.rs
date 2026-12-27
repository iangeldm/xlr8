//! Per-cell GPU instances of the visible grid, in fixed slots: the instance
//! of cell (`row`, `col`) is always at index `row * cols + col`.

use std::ops::Range;

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::TermDamage;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::search::Match;
use bytemuck::{Pod, Zeroable};

use super::CellMetrics;
use super::atlas::AtlasEntry;
use super::fonts::FontStyle;
use super::palette::{Palette, opaque};
use crate::blocks::abs_line_to_grid_line;
use crate::shell::record::AbsLine;
use crate::ui::primitives::{RectInstance, UiDrawList, UiGlyphInstance};

/// One cell background. An empty slot has `span == 0` (the cell shows the
/// clear color) and is discarded by the vertex shader.
#[repr(C)]
#[derive(Debug, Pod, Zeroable, Clone, Copy, PartialEq)]
pub struct BgInstance {
    /// Column and row.
    pub cell: [u16; 2],
    /// Cells covered.
    pub span: u16,
    pub _pad: u16,
    /// sRGB, opaque.
    pub color: [u8; 4],
}

impl BgInstance {
    // `span` and `_pad` are read as one `Uint16x2`; the shader uses `.x`.
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Uint16x2, 1 => Uint16x2, 2 => Unorm8x4];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One glyph quad. An empty slot has `size == [0, 0]` and is discarded by
/// the vertex shader.
#[repr(C)]
#[derive(Debug, Pod, Zeroable, Clone, Copy, PartialEq)]
pub struct GlyphInstance {
    /// Top-left of the bitmap, in physical pixels.
    pub pos: [f32; 2],
    pub uv: [u16; 2],
    pub size: [u16; 2],
    /// sRGB, straight alpha.
    pub color: [u8; 4],
}

impl GlyphInstance {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 4] =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Uint16x2, 2 => Uint16x2, 3 => Unorm8x4];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One underline or strikethrough rectangle. An empty slot has a zero
/// `rect` size and is discarded by the vertex shader.
#[repr(C)]
#[derive(Debug, Pod, Zeroable, Clone, Copy, PartialEq)]
pub struct DecoInstance {
    /// x, y, width, height in physical pixels.
    pub rect: [f32; 4],
    /// sRGB, straight alpha.
    pub color: [u8; 4],
    /// A [`DecoKind`].
    pub kind: u32,
}

impl DecoInstance {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x4, 1 => Unorm8x4, 2 => Uint32];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Decoration style; values match the constants in `deco.wgsl`.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoKind {
    Solid = 0,
    Double = 1,
    Curly = 2,
    Dotted = 3,
    Dashed = 4,
}

/// Height of a curly underline as a fraction of the cell height (at least
/// three strokes).
const CURLY_HEIGHT_FACTOR: f32 = 0.2;

/// Supplies atlas entries for cell text: `FontSet` + `GlyphAtlas` in the
/// app, a fake in tests.
pub trait GlyphSource {
    fn glyph(&mut self, cluster: &str, style: FontStyle) -> Option<AtlasEntry>;
}

/// Space reserved for chrome bars and sidebar outside the terminal viewport,
/// in physical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewportInsets {
    pub left: f32,
    pub top: f32,
    pub bottom: f32,
    /// The docked browser panel (SPEC 14).
    pub right: f32,
}

/// Where the grid sits on the surface, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridLayout {
    pub cell: CellMetrics,
    /// Top-left corner of cell `(0, 0)` in physical pixels
    /// (`[insets.left + padding, insets.top + padding]`).
    pub origin: [f32; 2],
}

pub struct GridInstances {
    cols: usize,
    rows: usize,
    bg: Vec<BgInstance>,
    glyphs: Vec<GlyphInstance>,
    /// Two slots per cell: underline at `2 * slot`, strikethrough at
    /// `2 * slot + 1`.
    deco: Vec<DecoInstance>,
    /// GPU copies of the slots; created on first upload, recreated when the
    /// grid size changes.
    bg_buf: Option<wgpu::Buffer>,
    glyph_buf: Option<wgpu::Buffer>,
    deco_buf: Option<wgpu::Buffer>,
    /// Rows rebuilt since the last upload.
    dirty: Vec<bool>,
    /// Scratch: rows to rebuild this frame.
    damaged: Vec<usize>,
    /// Lines rebuilt by the last [`GridInstances::rebuild`].
    last_rebuilt_lines: usize,
    /// Bytes written by the last [`GridInstances::upload`].
    last_uploaded_bytes: usize,
    /// How the line being rebuilt was.
    built: (Vec<BgInstance>, Vec<GlyphInstance>, Vec<DecoInstance>),
    /// Scratch for the text of one cell (base + zero-width characters).
    cluster: String,
    /// Highlights the slots were last built with.
    highlights: Highlights,
    /// Colors of the active theme.
    palette: Palette,
}

/// What the grid highlights besides the cells themselves. Computed by the
/// app before each rebuild.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Highlights {
    pub selection: Option<SelectionRange>,
    /// Search matches in the viewport.
    pub matches: Vec<Match>,
    /// The selected search match.
    pub current_match: Option<Match>,
    /// Link under the pointer with Ctrl/Cmd held: underlined.
    pub hover_link: Option<(Point, Point)>,
    /// Lines above this one hold a restored session (SPEC 14): drawn at
    /// [`RESTORED_ALPHA`] over the background.
    pub restored_before: Option<Line>,
}

/// Opacity of restored output over the background (SPEC 14).
pub const RESTORED_ALPHA: f32 = 0.6;

/// `color` at [`RESTORED_ALPHA`] over `background`.
fn faded(color: [u8; 4], background: [u8; 4]) -> [u8; 4] {
    let mix = |c: u8, b: u8| {
        (f32::from(b) + (f32::from(c) - f32::from(b)) * RESTORED_ALPHA).round() as u8
    };
    [
        mix(color[0], background[0]),
        mix(color[1], background[1]),
        mix(color[2], background[2]),
        color[3],
    ]
}

/// Highlighted columns of one line, per kind.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowSpans {
    /// The line is restored output.
    faded: bool,
    selection: Option<(usize, usize)>,
    hover: Option<(usize, usize)>,
    /// One span per match on the line; empty (no allocation) without a
    /// search.
    matches: Vec<(usize, usize)>,
    current: Option<(usize, usize)>,
}

impl Highlights {
    fn row_spans(&self, line: Line, cols: usize) -> RowSpans {
        RowSpans {
            faded: self.restored_before.is_some_and(|end| line < end),
            selection: self
                .selection
                .as_ref()
                .and_then(|range| row_span(range, line, cols)),
            hover: self.hover_link.and_then(|(start, end)| {
                row_span(&SelectionRange::new(start, end, false), line, cols)
            }),
            matches: self
                .matches
                .iter()
                .filter_map(|m| match_span(m, line, cols))
                .collect(),
            current: self
                .current_match
                .as_ref()
                .and_then(|m| match_span(m, line, cols)),
        }
    }
}

fn match_span(m: &Match, line: Line, cols: usize) -> Option<(usize, usize)> {
    row_span(
        &SelectionRange::new(*m.start(), *m.end(), false),
        line,
        cols,
    )
}

fn in_span(span: Option<(usize, usize)>, col: usize) -> bool {
    span.is_some_and(|(start, end)| (start..=end).contains(&col))
}

/// Columns (inclusive) of `line` covered by `range`, clamped to `cols`.
fn row_span(range: &SelectionRange, line: Line, cols: usize) -> Option<(usize, usize)> {
    if cols == 0 || line < range.start.line || line > range.end.line {
        return None;
    }
    let last = cols - 1;
    if range.is_block {
        return Some((range.start.column.0.min(last), range.end.column.0.min(last)));
    }
    let start = if line == range.start.line {
        range.start.column.0
    } else {
        0
    };
    let end = if line == range.end.line {
        range.end.column.0
    } else {
        last
    };
    Some((start.min(last), end.min(last)))
}

impl GridInstances {
    pub fn new() -> Self {
        Self {
            cols: 0,
            rows: 0,
            bg: Vec::new(),
            glyphs: Vec::new(),
            deco: Vec::new(),
            bg_buf: None,
            glyph_buf: None,
            deco_buf: None,
            dirty: Vec::new(),
            damaged: Vec::new(),
            last_rebuilt_lines: 0,
            last_uploaded_bytes: 0,
            built: Default::default(),
            cluster: String::new(),
            highlights: Highlights::default(),
            palette: Palette::default(),
        }
    }

    /// Number of slots (`rows * cols`); every pass draws this many instances.
    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    /// Colors used by the next rebuild. The caller requests a full rebuild
    /// so every line picks them up.
    pub fn set_palette(&mut self, palette: Palette) {
        super::palette::set_active(&palette);
        self.palette = palette;
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn last_rebuilt_lines(&self) -> usize {
        self.last_rebuilt_lines
    }

    pub fn last_uploaded_bytes(&self) -> usize {
        self.last_uploaded_bytes
    }

    pub fn bg_buffer(&self) -> Option<&wgpu::Buffer> {
        self.bg_buf.as_ref()
    }

    pub fn glyph_buffer(&self) -> Option<&wgpu::Buffer> {
        self.glyph_buf.as_ref()
    }

    /// Decoration buffer; holds `2 * len()` instances.
    pub fn deco_buffer(&self) -> Option<&wgpu::Buffer> {
        self.deco_buf.as_ref()
    }

    /// Rebuilds the slots of the lines `term` reports as damaged (every line
    /// if `full`, on the first call or after a grid resize) plus the rows
    /// whose highlights changed, then resets the damage of `term`.
    pub fn rebuild<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        highlights: &Highlights,
        glyphs: &mut impl GlyphSource,
        layout: GridLayout,
        full: bool,
    ) {
        let resized = self.set_size(term.columns(), term.screen_lines());
        let rows = self.rows;
        self.damaged.clear();
        match term.damage() {
            TermDamage::Partial(lines) if !(full || resized) => self
                .damaged
                .extend(lines.map(|damage| damage.line).filter(|&line| line < rows)),
            _ => self.damaged.extend(0..rows),
        }
        if *highlights != self.highlights {
            // Only rows whose highlighted columns changed.
            let offset = term.grid().display_offset() as i32;
            let cols = self.cols;
            for row in 0..rows {
                let line = Line(row as i32 - offset);
                if highlights.row_spans(line, cols) != self.highlights.row_spans(line, cols) {
                    self.damaged.push(row);
                }
            }
            self.damaged.sort_unstable();
            self.damaged.dedup();
            self.highlights.clone_from(highlights);
        }
        let damaged = std::mem::take(&mut self.damaged);
        for &row in &damaged {
            if full || resized {
                self.build_row(term, row, glyphs, layout);
                self.dirty[row] = true;
                continue;
            }
            // The line of the cursor is always among them: only what is not
            // the same is sent and painted again.
            let cells = row * self.cols..(row + 1) * self.cols;
            let strokes = cells.start * 2..cells.end * 2;
            let (bg, text, deco) = &mut self.built;
            bg.clear();
            bg.extend_from_slice(&self.bg[cells.clone()]);
            text.clear();
            text.extend_from_slice(&self.glyphs[cells.clone()]);
            deco.clear();
            deco.extend_from_slice(&self.deco[strokes.clone()]);
            self.build_row(term, row, glyphs, layout);
            let (bg, text, deco) = &self.built;
            self.dirty[row] |= bg[..] != self.bg[cells.clone()]
                || text[..] != self.glyphs[cells]
                || deco[..] != self.deco[strokes];
        }
        self.last_rebuilt_lines = damaged.len();
        self.damaged = damaged;
        term.reset_damage();
    }

    /// Rebuilds the slots of viewport row `row`.
    fn build_row<T: EventListener>(
        &mut self,
        term: &Term<T>,
        row: usize,
        glyphs: &mut impl GlyphSource,
        layout: GridLayout,
    ) {
        let grid = term.grid();
        let colors = term.colors();
        let cols = self.cols;
        let palette = &self.palette;
        let default_bg = opaque(palette.background);
        let line_index = Line(row as i32 - grid.display_offset() as i32);
        let line = &grid[line_index];
        let spans = self.highlights.row_spans(line_index, cols);
        for col in 0..cols {
            let slot = row * cols + col;
            let cell = &line[Column(col)];

            // The second half of a wide character is drawn by its first
            // cell, which spans both.
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                self.bg[slot] = BgInstance::zeroed();
                self.deco[2 * slot..2 * slot + 2].fill(DecoInstance::zeroed());
                self.glyphs[slot] = GlyphInstance::zeroed();
                continue;
            }
            let span = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };

            // Precedence: selected match > other matches > selection.
            let (bg, fg) = if in_span(spans.current, col) {
                (palette.current_match_bg, Some(palette.current_match_fg))
            } else if spans.matches.iter().any(|&span| in_span(Some(span), col)) {
                (palette.match_bg, Some(palette.match_fg))
            } else if in_span(spans.selection, col) {
                (palette.selection_bg, palette.selection_fg)
            } else {
                (palette.resolve_bg(cell, colors), None)
            };
            let bg = if spans.faded && bg != default_bg {
                faded(bg, default_bg)
            } else {
                bg
            };
            self.bg[slot] = if bg == default_bg {
                BgInstance::zeroed()
            } else {
                BgInstance {
                    cell: [cell_u16(col), cell_u16(row)],
                    span,
                    _pad: 0,
                    color: bg,
                }
            };

            self.deco[2 * slot..2 * slot + 2].copy_from_slice(&decorations(
                cell,
                col,
                row,
                span,
                layout,
                colors,
                palette,
                in_span(spans.hover, col),
            ));

            let glyph_slot = &mut self.glyphs[slot];
            *glyph_slot = GlyphInstance::zeroed();
            if cell
                .flags
                .intersects(Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN)
            {
                continue;
            }
            let zerowidth = cell.zerowidth();
            if zerowidth.is_none() && (cell.c == ' ' || cell.c == '\0') {
                continue;
            }
            self.cluster.clear();
            self.cluster.push(cell.c);
            if let Some(zerowidth) = zerowidth {
                self.cluster.extend(zerowidth);
            }
            let style = FontStyle::new(
                cell.flags.contains(Flags::BOLD),
                cell.flags.contains(Flags::ITALIC),
            );
            let Some(entry) = glyphs.glyph(&self.cluster, style) else {
                continue;
            };
            if entry.size[0] == 0 || entry.size[1] == 0 {
                continue;
            }
            let mut color = fg.unwrap_or_else(|| palette.resolve_fg(cell, colors));
            if spans.faded {
                color = faded(color, default_bg);
            }
            *glyph_slot = glyph_instance(entry, col, row, layout, color);
        }
    }

    /// Uploads the rows rebuilt since the last upload, one `write_buffer`
    /// per run of consecutive rows and pass. Recreated buffers (grid resize)
    /// get every row.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let slots = self.glyphs.len();
        let mut recreated = false;
        recreated |= ensure_buffer::<BgInstance>(device, &mut self.bg_buf, slots, "xlr8 bg");
        recreated |=
            ensure_buffer::<GlyphInstance>(device, &mut self.glyph_buf, slots, "xlr8 glyphs");
        recreated |=
            ensure_buffer::<DecoInstance>(device, &mut self.deco_buf, slots * 2, "xlr8 deco");
        if recreated {
            self.dirty.fill(true);
        }
        let (Some(bg_buf), Some(glyph_buf), Some(deco_buf)) =
            (&self.bg_buf, &self.glyph_buf, &self.deco_buf)
        else {
            self.last_uploaded_bytes = 0;
            return;
        };
        let cols = self.cols;
        let mut bytes = 0;
        for rows in dirty_runs(&self.dirty) {
            let cells = rows.start * cols..rows.end * cols;
            bytes += write_range(queue, bg_buf, &self.bg, cells.clone());
            bytes += write_range(queue, glyph_buf, &self.glyphs, cells.clone());
            bytes += write_range(queue, deco_buf, &self.deco, cells.start * 2..cells.end * 2);
        }
        self.dirty.fill(false);
        self.last_uploaded_bytes = bytes;
    }

    /// Resizes the slot arrays; returns whether the size changed.
    fn set_size(&mut self, cols: usize, rows: usize) -> bool {
        if (cols, rows) == (self.cols, self.rows) && !self.dirty.is_empty() {
            return false;
        }
        self.cols = cols;
        self.rows = rows;
        self.bg = vec![BgInstance::zeroed(); cols * rows];
        self.glyphs = vec![GlyphInstance::zeroed(); cols * rows];
        self.deco = vec![DecoInstance::zeroed(); cols * rows * 2];
        self.dirty = vec![false; rows];
        true
    }
}

/// Whether `term` has damage to draw. Called on PTY output so that output
/// that changes nothing visible does not cost a frame.
pub fn has_damage<T: EventListener>(term: &mut Term<T>) -> bool {
    match term.damage() {
        TermDamage::Full => true,
        TermDamage::Partial(mut lines) => lines.next().is_some(),
    }
}

/// Runs of consecutive `true` entries, as index ranges.
fn dirty_runs(dirty: &[bool]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut row = 0;
    std::iter::from_fn(move || {
        while row < dirty.len() && !dirty[row] {
            row += 1;
        }
        let start = row;
        while row < dirty.len() && dirty[row] {
            row += 1;
        }
        (start < row).then_some(start..row)
    })
}

/// (Re)creates `buf` for `slots` instances of `I` if its size differs;
/// returns whether it was recreated.
fn ensure_buffer<I>(
    device: &wgpu::Device,
    buf: &mut Option<wgpu::Buffer>,
    slots: usize,
    label: &str,
) -> bool {
    let size = (slots * std::mem::size_of::<I>()) as wgpu::BufferAddress;
    if size == 0 || buf.as_ref().is_some_and(|buf| buf.size() == size) {
        return false;
    }
    *buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }));
    true
}

/// Writes `items[range]` to the same range of `buf`; returns the bytes
/// written.
fn write_range<I: Pod>(
    queue: &wgpu::Queue,
    buf: &wgpu::Buffer,
    items: &[I],
    range: Range<usize>,
) -> usize {
    let offset = (range.start * std::mem::size_of::<I>()) as wgpu::BufferAddress;
    let bytes: &[u8] = bytemuck::cast_slice(&items[range]);
    queue.write_buffer(buf, offset, bytes);
    bytes.len()
}

/// Underline and strikethrough instances of a cell `span` cells wide (empty
/// when unset or hidden).
#[allow(clippy::too_many_arguments)] // hot path: plain arguments, no wrapper struct
fn decorations(
    cell: &Cell,
    col: usize,
    row: usize,
    span: u16,
    layout: GridLayout,
    colors: &Colors,
    palette: &Palette,
    hover_link: bool,
) -> [DecoInstance; 2] {
    let mut out = [DecoInstance::zeroed(); 2];
    let flags = cell.flags;
    if flags.contains(Flags::HIDDEN) {
        return out;
    }
    let metrics = layout.cell;
    let x = layout.origin[0] + col as f32 * metrics.width;
    let width = f32::from(span) * metrics.width;
    let top = layout.origin[1] + row as f32 * metrics.height;
    let t = metrics.underline_thickness;
    let underline = if flags.contains(Flags::DOUBLE_UNDERLINE) {
        Some((DecoKind::Double, metrics.underline_pos, 3.0 * t))
    } else if flags.contains(Flags::UNDERCURL) {
        let height = (metrics.height * CURLY_HEIGHT_FACTOR).round().max(3.0 * t);
        Some((DecoKind::Curly, metrics.underline_pos - t, height))
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        Some((DecoKind::Dotted, metrics.underline_pos, t))
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        Some((DecoKind::Dashed, metrics.underline_pos, t))
    } else if flags.contains(Flags::UNDERLINE) || hover_link {
        Some((DecoKind::Solid, metrics.underline_pos, t))
    } else {
        None
    };
    if let Some((kind, y, height)) = underline {
        // Keep the whole decoration inside its cell.
        let y = y.min(metrics.height - height).max(0.0);
        out[0] = DecoInstance {
            rect: [x, top + y, width, height],
            color: palette.resolve_underline(cell, colors),
            kind: kind as u32,
        };
    }
    if flags.contains(Flags::STRIKEOUT) {
        out[1] = DecoInstance {
            rect: [x, top + metrics.strikeout_pos, width, t],
            color: palette.resolve_fg(cell, colors),
            kind: DecoKind::Solid as u32,
        };
    }
    out
}

/// Grid coordinate as `u16` (grids never get near 65 535 cells per side).
pub fn cell_u16(v: usize) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// Bit 15 of [`GlyphInstance`]`.size[1]`: a built-in drawing character,
/// drawn without the text coverage correction. No bitmap is 32 768 px tall,
/// so the instance does not grow.
pub const BUILTIN_FLAG: u16 = 0x8000;

/// Added to the `y` atlas coordinates of a [`UiGlyphInstance`] that draws a
/// built-in drawing character (block mode); `ui_glyph.wgsl` removes it and
/// skips the coverage correction. Atlas sides never exceed 8192.
pub const UI_BUILTIN_UV_OFFSET: f32 = 65536.0;

/// Instance for `entry` drawn in cell (`col`, `row`). The pen sits at the
/// left edge of the cell on its baseline: `x = col * cell.width`, so shaping
/// never moves a glyph off its column.
pub fn glyph_instance(
    entry: AtlasEntry,
    col: usize,
    row: usize,
    layout: GridLayout,
    color: [u8; 4],
) -> GlyphInstance {
    let cell = layout.cell;
    let pen_x = layout.origin[0] + col as f32 * cell.width;
    let baseline = layout.origin[1] + row as f32 * cell.height + cell.baseline;
    GlyphInstance {
        pos: [
            pen_x + f32::from(entry.offset[0]),
            baseline - f32::from(entry.offset[1]),
        ],
        uv: entry.uv,
        size: [
            entry.size[0],
            entry.size[1] | if entry.builtin { BUILTIN_FLAG } else { 0 },
        ],
        color,
    }
}

/// One terminal row projected into virtual block coordinates (physical pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedRow {
    pub abs_line: AbsLine,
    pub x_px: f32,
    pub y_px: f32,
    pub clip: [f32; 4],
}

fn rgba_u8_to_f32(c: [u8; 4]) -> [f32; 4] {
    [
        f32::from(c[0]) / 255.0,
        f32::from(c[1]) / 255.0,
        f32::from(c[2]) / 255.0,
        f32::from(c[3]) / 255.0,
    ]
}

/// Projects only the requested visible `rows` directly from `term`'s grid and
/// scrollback into `out` without copying grid cells. Lines outside the current
/// scrollback/screen range (e.g. evicted or hidden `A–C` regions) are skipped.
#[allow(clippy::too_many_arguments)]
/// Snapshot of the visible projected terminal rows taken under a brief
/// `term.lock()`, so shaping, rasterization and GPU atlas uploads run lock-free
/// (SPEC 20).
pub struct ProjectedRowsSnapshot {
    cols: usize,
    colors: Box<alacritty_terminal::term::color::Colors>,
    rows: Vec<ProjectedSnapshotRow>,
}

struct ProjectedSnapshotRow {
    proj: ProjectedRow,
    line_index: Line,
    cells: Vec<Cell>,
}

/// Captures only the visible projected rows from `term` under lock (pure memory
/// copy, no shaping or GPU work).
pub fn snapshot_projected_rows<T: EventListener>(
    term: &Term<T>,
    rows: &[ProjectedRow],
    lines_to_history: u64,
) -> ProjectedRowsSnapshot {
    let grid = term.grid();
    let cols = term.columns();
    let history_size = grid.history_size();
    let screen_lines = term.screen_lines();
    let mut snapped = Vec::with_capacity(rows.len());
    for proj in rows {
        let Some(line_index) =
            abs_line_to_grid_line(proj.abs_line, lines_to_history, history_size, screen_lines)
        else {
            continue;
        };
        let line = &grid[line_index];
        let mut cells = Vec::with_capacity(cols);
        for col in 0..cols {
            cells.push(line[Column(col)].clone());
        }
        snapped.push(ProjectedSnapshotRow {
            proj: *proj,
            line_index,
            cells,
        });
    }
    ProjectedRowsSnapshot {
        cols,
        colors: Box::new(*term.colors()),
        rows: snapped,
    }
}

/// What the rows of a terminal drew, to draw them again while its cells are
/// the same and only their place or their clip changes: the terminal next to
/// a divider being dragged (SPEC 43).
pub struct DrawnRows {
    snapshot: ProjectedRowsSnapshot,
    /// Of the font and the theme, and of the atlas.
    look: (CellMetrics, u64),
    rects: Vec<RectInstance>,
    glyphs: Vec<UiGlyphInstance>,
}

impl DrawnRows {
    /// Keeps what `out` has from the instances `from`: rectangles and glyphs.
    pub fn new(
        snapshot: ProjectedRowsSnapshot,
        look: (CellMetrics, u64),
        out: &UiDrawList,
        from: (usize, usize),
    ) -> Self {
        Self {
            snapshot,
            look,
            rects: out.rects[from.0..].to_vec(),
            glyphs: out.glyphs[from.1..].to_vec(),
        }
    }

    /// Draws them where `rows` places them now. `false` if something else
    /// is different.
    pub fn repeat<T: EventListener>(
        &self,
        term: &Term<T>,
        rows: &[ProjectedRow],
        lines_to_history: u64,
        look: (CellMetrics, u64),
        out: &mut UiDrawList,
    ) -> bool {
        let old = &self.snapshot;
        let (Some(a), Some(b)) = (old.rows.first(), rows.first()) else {
            return false;
        };
        let (dx, dy) = (b.x_px - a.proj.x_px, b.y_px - a.proj.y_px);
        let clip = b.clip;
        let (grid, colors) = (term.grid(), term.colors());
        let moved = |(a, b): (&ProjectedSnapshotRow, &ProjectedRow)| {
            let line = abs_line_to_grid_line(
                b.abs_line,
                lines_to_history,
                grid.history_size(),
                term.screen_lines(),
            );
            b.x_px - a.proj.x_px == dx
                && b.y_px - a.proj.y_px == dy
                && b.clip == clip
                && line.is_some_and(|line| a.cells[..] == grid[line][..])
        };
        let same = self.look == look
            // Another fraction of a pixel rounds each letter anew.
            && dx.fract() == 0.0
            && dy.fract() == 0.0
            && (old.cols, old.rows.len()) == (term.columns(), rows.len())
            && (0..alacritty_terminal::term::color::COUNT).all(|i| old.colors[i] == colors[i])
            && old.rows.iter().zip(rows).all(moved);
        if !same {
            return false;
        }
        for rect in &self.rects {
            let pos = [rect.pos[0] + dx, rect.pos[1] + dy];
            out.push_rect(RectInstance { pos, clip, ..*rect });
        }
        for glyph in &self.glyphs {
            let pos = [glyph.pos[0] + dx, glyph.pos[1] + dy];
            out.push_glyph(UiGlyphInstance {
                pos,
                clip,
                ..*glyph
            });
        }
        true
    }
}

/// Emits UI primitives for a previously captured [`ProjectedRowsSnapshot`]
/// without holding `term.lock()`.
pub fn emit_projected_snapshot(
    snapshot: &ProjectedRowsSnapshot,
    highlights: &Highlights,
    cell_metrics: CellMetrics,
    palette: &Palette,
    glyphs: &mut impl GlyphSource,
    out: &mut UiDrawList,
) {
    if snapshot.rows.is_empty() {
        return;
    }
    let colors = &*snapshot.colors;
    let cols = snapshot.cols;
    let default_bg = opaque(palette.background);
    let mut cluster = String::new();

    for row in &snapshot.rows {
        let proj = &row.proj;
        let spans = highlights.row_spans(row.line_index, cols);
        let baseline = proj.y_px + cell_metrics.baseline;

        for (col, cell) in row.cells.iter().enumerate() {
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let span = if cell.flags.contains(Flags::WIDE_CHAR) {
                2.0
            } else {
                1.0
            };
            let cell_x = proj.x_px + col as f32 * cell_metrics.width;
            let cell_w = span * cell_metrics.width;

            let (bg, fg) = if in_span(spans.current, col) {
                (palette.current_match_bg, Some(palette.current_match_fg))
            } else if spans.matches.iter().any(|&s| in_span(Some(s), col)) {
                (palette.match_bg, Some(palette.match_fg))
            } else if in_span(spans.selection, col) {
                (palette.selection_bg, palette.selection_fg)
            } else {
                (palette.resolve_bg(cell, colors), None)
            };
            let bg = if spans.faded && bg != default_bg {
                faded(bg, default_bg)
            } else {
                bg
            };

            if bg != default_bg {
                let mut rect = RectInstance::solid(
                    [cell_x, proj.y_px],
                    [cell_w, cell_metrics.height],
                    rgba_u8_to_f32(bg),
                );
                rect.clip = proj.clip;
                out.push_rect(rect);
            }

            let flags = cell.flags;
            if !flags.contains(Flags::HIDDEN) {
                let hover = in_span(spans.hover, col);
                if flags.intersects(
                    Flags::UNDERLINE
                        | Flags::DOUBLE_UNDERLINE
                        | Flags::UNDERCURL
                        | Flags::DOTTED_UNDERLINE
                        | Flags::DASHED_UNDERLINE,
                ) || hover
                {
                    let t = cell_metrics.underline_thickness.max(1.0);
                    let uy = (proj.y_px + cell_metrics.underline_pos)
                        .min(proj.y_px + cell_metrics.height - t);
                    let mut u = RectInstance::solid(
                        [cell_x, uy],
                        [cell_w, t],
                        rgba_u8_to_f32(palette.resolve_underline(cell, colors)),
                    );
                    u.clip = proj.clip;
                    out.push_rect(u);
                }
                if flags.contains(Flags::STRIKEOUT) {
                    let t = cell_metrics.underline_thickness.max(1.0);
                    let mut s = RectInstance::solid(
                        [cell_x, proj.y_px + cell_metrics.strikeout_pos],
                        [cell_w, t],
                        rgba_u8_to_f32(palette.resolve_fg(cell, colors)),
                    );
                    s.clip = proj.clip;
                    out.push_rect(s);
                }
            }

            if flags.intersects(Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN) {
                continue;
            }
            let zerowidth = cell.zerowidth();
            if zerowidth.is_none() && (cell.c == ' ' || cell.c == '\0') {
                continue;
            }
            cluster.clear();
            cluster.push(cell.c);
            if let Some(zw) = zerowidth {
                cluster.extend(zw);
            }
            let style = FontStyle::new(flags.contains(Flags::BOLD), flags.contains(Flags::ITALIC));
            let Some(entry) = glyphs.glyph(&cluster, style) else {
                continue;
            };
            if entry.size[0] == 0 || entry.size[1] == 0 {
                continue;
            }
            let mut color = fg.unwrap_or_else(|| palette.resolve_fg(cell, colors));
            if spans.faded {
                color = faded(color, default_bg);
            }
            let gx = (cell_x + f32::from(entry.offset[0])).round();
            let gy = (baseline - f32::from(entry.offset[1])).round();
            let gw = f32::from(entry.size[0]);
            let gh = f32::from(entry.size[1]);
            let u0 = f32::from(entry.uv[0]);
            let mut v0 = f32::from(entry.uv[1]);
            if entry.builtin {
                v0 += UI_BUILTIN_UV_OFFSET;
            }
            out.push_glyph(UiGlyphInstance {
                pos: [gx, gy],
                size: [gw, gh],
                uv_min: [u0, v0],
                uv_max: [u0 + gw, v0 + gh],
                color: rgba_u8_to_f32(color),
                clip: proj.clip,
            });
        }
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn emit_projected_rows<T: EventListener>(
    term: &Term<T>,
    rows: &[ProjectedRow],
    lines_to_history: u64,
    highlights: &Highlights,
    cell_metrics: CellMetrics,
    palette: &Palette,
    glyphs: &mut impl GlyphSource,
    out: &mut UiDrawList,
) {
    let snap = snapshot_projected_rows(term, rows, lines_to_history);
    emit_projected_snapshot(&snap, highlights, cell_metrics, palette, glyphs, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use crate::session::TermSize;

    const LAYOUT: GridLayout = GridLayout {
        cell: CellMetrics {
            width: 9.0,
            height: 18.0,
            baseline: 14.0,
            underline_pos: 16.0,
            underline_thickness: 1.0,
            strikeout_pos: 10.0,
        },
        origin: [4.0, 4.0],
    };

    /// Every non-space cluster maps to a 5×7 bitmap at uv (char, style), 1 px
    /// right of the pen and 7 px above the baseline.
    struct FakeGlyphs;

    impl GlyphSource for FakeGlyphs {
        fn glyph(&mut self, cluster: &str, style: FontStyle) -> Option<AtlasEntry> {
            let c = cluster.chars().next()?;
            Some(AtlasEntry {
                uv: [c as u16, style as u16],
                size: [5, 7],
                offset: [1, 7],
                builtin: c == '█',
            })
        }
    }

    fn term_with(cols: usize, rows: usize, input: &[u8]) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize { cols, rows }, VoidListener);
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut term, input);
        term
    }

    fn rebuilt(mut term: Term<VoidListener>) -> GridInstances {
        let mut grid = GridInstances::new();
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        grid
    }

    fn type_bytes(term: &mut Term<VoidListener>, input: &[u8]) {
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(term, input);
    }

    #[test]
    fn drawn_rows_are_repeated_only_while_the_cells_are_the_same() {
        let palette = Palette::from(&crate::config::theme::Theme::base(
            crate::config::theme::Variant::Dark,
        ));
        let look = |number: u64| (LAYOUT.cell, number);
        let rows = |x: f32, w: f32| -> Vec<ProjectedRow> {
            let row = |i: u64| ProjectedRow {
                abs_line: AbsLine(i),
                x_px: x,
                y_px: 10.0 + i as f32 * LAYOUT.cell.height,
                clip: [x, 0.0, w, 100.0],
            };
            (0..2).map(row).collect()
        };
        let mut term = term_with(6, 2, b"ab\x1b[41mc\r\nd");
        let draw = |term: &Term<VoidListener>, x, w| {
            let snap = snapshot_projected_rows(term, &rows(x, w), 0);
            let mut out = UiDrawList::default();
            let none = Highlights::default();
            emit_projected_snapshot(
                &snap,
                &none,
                LAYOUT.cell,
                &palette,
                &mut FakeGlyphs,
                &mut out,
            );
            (snap, out)
        };
        let (snap, out) = draw(&term, 20.0, 50.0);
        let drawn = DrawnRows::new(snap, look(1), &out, (0, 0));
        // Moved and cut: the same as drawing them there.
        let (_, fresh) = draw(&term, 23.0, 40.0);
        let mut again = UiDrawList::default();
        let mut repeat = |term: &Term<VoidListener>, x, number| {
            drawn.repeat(term, &rows(x, 40.0), 0, look(number), &mut again)
        };
        assert!(repeat(&term, 23.0, 1));
        // Another atlas, half a pixel, or other cells.
        assert!(!repeat(&term, 23.0, 2));
        assert!(!repeat(&term, 23.5, 1));
        type_bytes(&mut term, b"e");
        assert!(!repeat(&term, 23.0, 1));
        assert_eq!(again.glyphs, fresh.glyphs);
        assert_eq!(again.rects, fresh.rects);
        assert!(!again.rects.is_empty());
    }

    #[test]
    fn slots_follow_row_major_cells() {
        let grid = rebuilt(term_with(4, 2, b"ab\r\nc"));
        assert_eq!(grid.len(), 8);
        assert_eq!(grid.glyphs[0].uv, ['a' as u16, 0]);
        assert_eq!(grid.glyphs[1].uv, ['b' as u16, 0]);
        assert_eq!(grid.glyphs[2].size, [0, 0]);
        assert_eq!(grid.glyphs[4].uv, ['c' as u16, 0]);
        assert_eq!(grid.glyphs[5].size, [0, 0]);
    }

    #[test]
    fn builtin_glyphs_carry_the_flag() {
        let grid = rebuilt(term_with(4, 1, "a█".as_bytes()));
        assert_eq!(grid.glyphs[0].size, [5, 7]);
        assert_eq!(grid.glyphs[1].size, [5, 7 | BUILTIN_FLAG]);
    }

    #[test]
    fn glyph_column_comes_from_the_grid() {
        let grid = rebuilt(term_with(4, 2, b"\r\n ab"));
        // Row 1, col 2 ('b'): x = 4 + 2 * 9 + 1, y = 4 + 18 + 14 - 7.
        assert_eq!(grid.glyphs[4 + 2].pos, [23.0, 29.0]);
        assert_eq!(grid.glyphs[4 + 1].pos, [14.0, 29.0]);
    }

    #[test]
    fn default_background_leaves_slot_empty() {
        let grid = rebuilt(term_with(4, 1, b"ab"));
        assert!(grid.bg.iter().all(|bg| bg.span == 0));
    }

    #[test]
    fn colored_background_fills_its_cell() {
        // SGR 44 (blue background) on "x", then reset.
        let grid = rebuilt(term_with(4, 2, b"\r\n \x1b[44mx\x1b[0my"));
        let blue = Palette::default().indexed(4);
        assert_eq!(
            grid.bg[4 + 1],
            BgInstance {
                cell: [1, 1],
                span: 1,
                _pad: 0,
                color: opaque(blue),
            }
        );
        assert_eq!(grid.bg[4 + 2].span, 0);
    }

    #[test]
    fn sgr_bold_and_italic_pick_font_style() {
        // Regular, bold, bold+italic, italic only.
        let grid = rebuilt(term_with(4, 1, b"r\x1b[1mb\x1b[3mx\x1b[22mi"));
        let styles: Vec<u16> = grid.glyphs.iter().map(|g| g.uv[1]).collect();
        assert_eq!(
            styles,
            [
                FontStyle::Regular as u16,
                FontStyle::Bold as u16,
                FontStyle::BoldItalic as u16,
                FontStyle::Italic as u16,
            ]
        );
    }

    #[test]
    fn dim_and_hidden() {
        let grid = rebuilt(term_with(4, 1, b"a\x1b[2mb\x1b[22;8mc"));
        let [r, g, b] = Palette::default().foreground;
        let dim = [r, g, b].map(|c| (f32::from(c) * 0.66).round() as u8);
        assert_eq!(grid.glyphs[0].color, opaque(Palette::default().foreground));
        assert_eq!(grid.glyphs[1].color, opaque(dim));
        assert_eq!(grid.glyphs[2].size, [0, 0], "hidden draws no glyph");
    }

    #[test]
    fn underline_styles_and_strikethrough() {
        // 4:1 single, 4:2 double, 4:3 curly, 4:4 dotted, 4:5 dashed, 9 strike.
        let input = b"\x1b[4:1ma\x1b[4:2mb\x1b[4:3mc\x1b[4:4md\x1b[4:5me\x1b[0;9mf";
        let grid = rebuilt(term_with(6, 1, input));
        let kinds: Vec<u32> = (0..5).map(|slot| grid.deco[2 * slot].kind).collect();
        assert_eq!(
            kinds,
            [
                DecoKind::Solid,
                DecoKind::Double,
                DecoKind::Curly,
                DecoKind::Dotted,
                DecoKind::Dashed,
            ]
            .map(|k| k as u32)
        );
        // Single underline: one stroke at underline_pos, full cell width.
        assert_eq!(grid.deco[0].rect, [4.0, 4.0 + 16.0, 9.0, 1.0]);
        // Double: three strokes high, pulled up to stay inside the cell.
        assert_eq!(grid.deco[2].rect, [13.0, 4.0 + 15.0, 9.0, 3.0]);
        // Strikethrough on 'f' only, at strikeout_pos.
        assert_eq!(grid.deco[2 * 5].rect[2], 0.0);
        assert_eq!(grid.deco[2 * 5 + 1].rect, [49.0, 4.0 + 10.0, 9.0, 1.0]);
        assert_eq!(grid.deco[1].rect[2], 0.0);
    }

    #[test]
    fn curly_red_underline_uses_sgr_58() {
        let grid = rebuilt(term_with(2, 1, b"\x1b[4:3m\x1b[58;2;255;0;0mx"));
        assert_eq!(grid.deco[0].kind, DecoKind::Curly as u32);
        assert_eq!(grid.deco[0].color, [255, 0, 0, 255]);
        let rect = grid.deco[0].rect;
        assert!(rect[1] + rect[3] <= 4.0 + 18.0, "curly stays in the cell");
    }

    #[test]
    fn wide_char_spans_two_cells_and_spacer_is_empty() {
        // Blue background, underlined; then a narrow 'x'.
        let grid = rebuilt(term_with(4, 1, "\x1b[44;4m日\x1b[0mx".as_bytes()));
        // Cell 0: glyph at its pen, background and underline 2 cells wide.
        assert_eq!(grid.glyphs[0].uv, ['日' as u16, 0]);
        assert_eq!(grid.bg[0].span, 2);
        assert_eq!(grid.deco[0].rect[2], 18.0);
        // Cell 1 (spacer): nothing at all.
        assert_eq!(grid.glyphs[1], GlyphInstance::zeroed());
        assert_eq!(grid.bg[1], BgInstance::zeroed());
        assert_eq!(grid.deco[2], DecoInstance::zeroed());
        // 'x' lands in cell 2.
        assert_eq!(grid.glyphs[2].uv, ['x' as u16, 0]);
        assert_eq!(grid.glyphs[2].pos[0], 4.0 + 2.0 * 9.0 + 1.0);
    }

    #[test]
    fn three_cjk_chars_take_six_cells() {
        let grid = rebuilt(term_with(8, 1, "日本語".as_bytes()));
        let drawn: Vec<usize> = (0..8).filter(|&i| grid.glyphs[i].size[0] > 0).collect();
        assert_eq!(drawn, [0, 2, 4]);
    }

    #[test]
    fn combining_marks_reach_the_glyph_source() {
        struct Recording(Vec<String>);
        impl GlyphSource for Recording {
            fn glyph(&mut self, cluster: &str, _style: FontStyle) -> Option<AtlasEntry> {
                self.0.push(cluster.to_owned());
                None
            }
        }
        let mut term = term_with(4, 1, "e\u{301}a".as_bytes());
        let mut source = Recording(Vec::new());
        GridInstances::new().rebuild(
            &mut term,
            &Highlights::default(),
            &mut source,
            LAYOUT,
            false,
        );
        assert_eq!(source.0, ["e\u{301}", "a"]);
    }

    #[test]
    fn typing_one_char_rebuilds_one_line() {
        let mut term = term_with(10, 5, b"$ ");
        let mut grid = GridInstances::new();
        // First rebuild draws everything (new grid, full damage).
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        assert_eq!(grid.last_rebuilt_lines(), 5);
        type_bytes(&mut term, b"a");
        assert!(has_damage(&mut term));
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        assert_eq!(grid.last_rebuilt_lines(), 1);
        assert_eq!(grid.glyphs[2].uv, ['a' as u16, 0]);
        assert_eq!(grid.dirty, [true, true, true, true, true]);
    }

    #[test]
    fn output_on_another_line_rebuilds_old_and_new_cursor_lines() {
        let mut term = term_with(10, 5, b"");
        let mut grid = GridInstances::new();
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        type_bytes(&mut term, b"\x1b[4;1Hz");
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        // Line 0 (old cursor) and line 3 (new text and cursor).
        assert_eq!(grid.damaged, [0, 3]);
    }

    #[test]
    fn forced_full_rebuild_covers_every_line() {
        let mut term = term_with(10, 5, b"");
        let mut grid = GridInstances::new();
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            true,
        );
        assert_eq!(grid.last_rebuilt_lines(), 5);
    }

    #[test]
    fn dirty_rows_group_into_runs() {
        let dirty = [true, true, false, true, false, false, true];
        let runs: Vec<_> = dirty_runs(&dirty).collect();
        assert_eq!(runs, [0..2, 3..4, 6..7]);
        assert_eq!(dirty_runs(&[false, false]).count(), 0);
    }

    #[test]
    fn inverse_uses_foreground_as_background() {
        let grid = rebuilt(term_with(4, 1, b"\x1b[7mx"));
        assert_eq!(grid.bg[0].color, opaque(Palette::default().foreground));
        assert_eq!(grid.glyphs[0].color, opaque(Palette::default().background));
    }

    fn selection(start: (i32, usize), end: (i32, usize)) -> Highlights {
        use alacritty_terminal::index::{Column, Point};
        Highlights {
            selection: Some(SelectionRange::new(
                Point::new(Line(start.0), Column(start.1)),
                Point::new(Line(end.0), Column(end.1)),
                false,
            )),
            hover_link: None,
            matches: Vec::new(),
            current_match: None,
            restored_before: None,
        }
    }

    #[test]
    fn moving_the_selection_rebuilds_only_old_and_new_rows() {
        let mut term = term_with(10, 8, b"");
        let mut grid = GridInstances::new();
        let row3 = selection((3, 0), (3, 4));
        grid.rebuild(&mut term, &row3, &mut FakeGlyphs, LAYOUT, false);
        // Unchanged highlights: only the cursor line (0), which alacritty
        // always reports as damaged.
        grid.rebuild(&mut term, &row3, &mut FakeGlyphs, LAYOUT, false);
        assert_eq!(grid.damaged, [0]);
        let row5 = selection((5, 0), (5, 4));
        grid.rebuild(&mut term, &row5, &mut FakeGlyphs, LAYOUT, false);
        assert_eq!(grid.damaged, [0, 3, 5]);
        assert_eq!(grid.last_rebuilt_lines(), 3);
    }

    #[test]
    fn selected_cells_get_the_selection_background() {
        let mut term = term_with(10, 3, b"hello");
        let mut grid = GridInstances::new();
        grid.rebuild(
            &mut term,
            &selection((0, 1), (0, 2)),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        assert_eq!(grid.bg[0].color, [0; 4]);
        assert_eq!(grid.bg[1].color, Palette::default().selection_bg);
        assert_eq!(grid.bg[2].color, Palette::default().selection_bg);
        assert_eq!(grid.bg[3].color, [0; 4]);
        // The glyph is unchanged.
        assert_eq!(grid.glyphs[1].uv, ['e' as u16, 0]);
        // Clearing the selection restores the default background.
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        assert_eq!(grid.damaged, [0]);
        assert_eq!(grid.bg[1].color, [0; 4]);
    }

    #[test]
    fn row_spans_of_multiline_and_block_ranges() {
        use alacritty_terminal::index::{Column, Point};
        let p = |l, c| Point::new(Line(l), Column(c));
        let range = SelectionRange::new(p(1, 4), p(3, 2), false);
        assert_eq!(row_span(&range, Line(0), 10), None);
        assert_eq!(row_span(&range, Line(1), 10), Some((4, 9)));
        assert_eq!(row_span(&range, Line(2), 10), Some((0, 9)));
        assert_eq!(row_span(&range, Line(3), 10), Some((0, 2)));
        let block = SelectionRange::new(p(1, 2), p(3, 5), true);
        assert_eq!(row_span(&block, Line(2), 10), Some((2, 5)));
    }

    #[test]
    fn hovered_link_is_underlined_and_only_its_row_rebuilt() {
        use alacritty_terminal::index::Point;
        let mut term = term_with(10, 3, b"\r\nlink here");
        let mut grid = GridInstances::new();
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        let hover = Highlights {
            selection: None,
            matches: Vec::new(),
            current_match: None,
            hover_link: Some((
                Point::new(Line(1), Column(0)),
                Point::new(Line(1), Column(3)),
            )),
            restored_before: None,
        };
        grid.rebuild(&mut term, &hover, &mut FakeGlyphs, LAYOUT, false);
        // Row 1 (the link, also the cursor row).
        assert_eq!(grid.damaged, [1]);
        let underline = |col: usize| grid.deco[2 * (10 + col)];
        assert_eq!(underline(0).kind, DecoKind::Solid as u32);
        assert!(underline(3).rect[2] > 0.0);
        assert_eq!(underline(4).rect, [0.0; 4]);
    }

    #[test]
    fn restored_lines_are_faded_over_the_background() {
        let mut term = term_with(10, 3, b"old\r\nnew");
        let mut grid = GridInstances::new();
        grid.rebuild(
            &mut term,
            &Highlights::default(),
            &mut FakeGlyphs,
            LAYOUT,
            false,
        );
        let plain = grid.glyphs[0].color;
        assert_eq!(grid.glyphs[10].color, plain);
        let restored = Highlights {
            restored_before: Some(Line(1)),
            ..Highlights::default()
        };
        grid.rebuild(&mut term, &restored, &mut FakeGlyphs, LAYOUT, false);
        // The row whose fading changed is rebuilt (the cursor's is damaged
        // anyway).
        assert!(grid.damaged.contains(&0), "{:?}", grid.damaged);
        let bg = Palette::default().background;
        assert_eq!(grid.glyphs[0].color, faded(plain, opaque(bg)));
        assert_ne!(grid.glyphs[0].color, plain);
        assert_eq!(grid.glyphs[10].color, plain);
    }

    #[test]
    fn search_matches_recolor_cells() {
        use alacritty_terminal::index::Point;
        let mut term = term_with(10, 3, b"ab ab ab");
        let mut grid = GridInstances::new();
        let m =
            |a: usize, b: usize| Point::new(Line(0), Column(a))..=Point::new(Line(0), Column(b));
        let highlights = Highlights {
            selection: None,
            matches: vec![m(0, 1), m(3, 4), m(6, 7)],
            current_match: Some(m(3, 4)),
            hover_link: None,
            restored_before: None,
        };
        grid.rebuild(&mut term, &highlights, &mut FakeGlyphs, LAYOUT, false);
        assert_eq!(grid.bg[0].color, Palette::default().match_bg);
        assert_eq!(grid.glyphs[0].color, Palette::default().match_fg);
        assert_eq!(grid.bg[2].color, [0; 4]);
        assert_eq!(grid.bg[3].color, Palette::default().current_match_bg);
        assert_eq!(grid.glyphs[4].color, Palette::default().current_match_fg);
        assert_eq!(grid.bg[7].color, Palette::default().match_bg);
    }

    #[test]
    fn emit_projected_rows_skips_prompt_and_respects_clip_and_highlights() {
        use alacritty_terminal::index::Point;
        let term = term_with(12, 4, b"prompt> cmd\r\nhello\r\nworld");
        let palette = Palette::default();
        let clip = [16.0, 40.0, 300.0, 200.0];
        let rows = [
            ProjectedRow {
                abs_line: AbsLine(1),
                x_px: 20.0,
                y_px: 80.0,
                clip,
            },
            // Out-of-bounds / evicted line is safely ignored.
            ProjectedRow {
                abs_line: AbsLine(999),
                x_px: 20.0,
                y_px: 100.0,
                clip,
            },
        ];
        let highlights = Highlights {
            selection: Some(SelectionRange::new(
                Point::new(Line(1), Column(0)),
                Point::new(Line(1), Column(1)),
                false,
            )),
            ..Highlights::default()
        };
        let mut out = UiDrawList::default();
        emit_projected_rows(
            &term,
            &rows,
            0,
            &highlights,
            LAYOUT.cell,
            &palette,
            &mut FakeGlyphs,
            &mut out,
        );
        // Only "hello" (5 glyphs) from AbsLine(1) is projected, not "prompt> cmd" (AbsLine(0)).
        assert_eq!(out.glyphs.len(), 5);
        assert!(out.glyphs.iter().all(|g| g.clip == clip));
        // Selection background emitted for cols 0..=1.
        assert_eq!(out.rects.len(), 2);
        assert!(out.rects.iter().all(|r| r.clip == clip));
        assert_eq!(out.rects[0].pos, [20.0, 80.0]);
    }
}
