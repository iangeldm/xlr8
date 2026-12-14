//! Terminal cursor: DECSCUSR shape, focus and visibility. The cursor is drawn
//! from its own instances, outside `GridInstances`, so moving it never
//! damages a line.

use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::CursorShape as TermShape;
use bytemuck::Zeroable;

use super::grid::{BgInstance, DecoInstance, DecoKind, GridLayout, cell_u16};

/// Shape actually drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Beam,
    Underline,
    /// Block outline, shown while the window is unfocused.
    HollowBlock,
    Hidden,
}

/// Time the cursor stays in each blink phase.
const BLINK_INTERVAL: Duration = Duration::from_millis(530);

/// Blinking stops (cursor stays visible) after this long without input or
/// output, so an idle terminal never wakes up.
const BLINK_TIMEOUT: Duration = Duration::from_secs(5);

/// Beam width as a fraction of the cell width (at least 1 px).
const BEAM_FACTOR: f32 = 0.12;

/// Underline cursor height as a fraction of the cell height (at least 1 px).
const UNDERLINE_FACTOR: f32 = 0.1;

pub struct CursorState {
    /// Column and row in the viewport; `None` when scrolled out of view.
    point: Option<(usize, usize)>,
    /// Cells covered: 2 on a wide character.
    width: usize,
    /// Shape requested by the terminal (DECSCUSR, `SHOW_CURSOR`).
    term_shape: TermShape,
    focused: bool,
    /// The terminal asked for a blinking cursor style (DECSCUSR).
    blinking: bool,
    /// Current blink phase: `false` while the cursor is blinked out.
    visible_phase: bool,
    /// Last keyboard input or PTY output; the blink phases count from here.
    last_activity: Instant,
}

/// Instances that draw the cursor this frame.
#[derive(Debug, Default, PartialEq)]
pub struct CursorInstances {
    /// Block cursor fill, drawn over the grid backgrounds.
    pub bg: Option<BgInstance>,
    /// Beam, underline or hollow-block strokes, drawn over the glyphs.
    pub deco: Vec<DecoInstance>,
}

impl CursorState {
    pub fn new() -> Self {
        Self {
            point: None,
            width: 1,
            term_shape: TermShape::Block,
            focused: true,
            blinking: false,
            visible_phase: true,
            last_activity: Instant::now(),
        }
    }

    /// Input or output happened at `now`: the cursor shows and the blink
    /// restarts.
    pub fn note_activity(&mut self, now: Instant) {
        self.last_activity = now;
        self.visible_phase = true;
    }

    /// Updates the blink phase for `now`. Returns when the phase changes
    /// next, or `None` when the cursor does not blink (no wakeups needed).
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let blinks = self.blinking && self.focused && self.shape() != CursorShape::Hidden;
        let (visible, next) = blink_phase(blinks, self.last_activity, now);
        self.visible_phase = visible;
        next
    }

    /// Reads position and shape from `term`.
    pub fn update<T: EventListener>(&mut self, term: &Term<T>) {
        let content = term.renderable_content();
        self.term_shape = content.cursor.shape;
        self.blinking = term.cursor_style().blinking;
        let point = content.cursor.point;
        let row = usize::try_from(point.line.0 + content.display_offset as i32)
            .ok()
            .filter(|&row| row < term.screen_lines());
        self.point = row.map(|row| (point.column.0, row));
        self.width = if term.grid()[point].flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    pub fn shape(&self) -> CursorShape {
        resolve_shape(self.term_shape, self.focused)
    }

    /// Cell under a block cursor, whose glyph takes the background color.
    /// Cell of the cursor while it is drawn (any shape).
    pub fn cell(&self) -> Option<(usize, usize)> {
        self.point
    }

    pub fn block_cell(&self) -> Option<(usize, usize)> {
        (self.visible_phase && self.shape() == CursorShape::Block)
            .then_some(self.point)
            .flatten()
    }

    /// Instances of the cursor drawn in `color` (the theme cursor color).
    pub fn instances(&self, layout: GridLayout, color: [u8; 4]) -> CursorInstances {
        match self.point {
            Some((col, row)) if self.visible_phase => {
                instances(self.shape(), col, row, self.width, layout, color)
            }
            _ => CursorInstances::default(),
        }
    }
}

/// Blink phase at `now` for a cursor last active at `last_activity`:
/// whether it is visible, and when the phase changes next. Phases alternate
/// every [`BLINK_INTERVAL`] starting visible; after [`BLINK_TIMEOUT`] the
/// cursor stays visible and no further wakeup is needed.
pub fn blink_phase(blinks: bool, last_activity: Instant, now: Instant) -> (bool, Option<Instant>) {
    if !blinks {
        return (true, None);
    }
    let elapsed = now.saturating_duration_since(last_activity);
    if elapsed >= BLINK_TIMEOUT {
        return (true, None);
    }
    let phase = elapsed.as_nanos() / BLINK_INTERVAL.as_nanos();
    let visible = phase.is_multiple_of(2);
    let next = BLINK_INTERVAL
        .checked_mul(u32::try_from(phase + 1).unwrap_or(u32::MAX))
        .map_or(BLINK_TIMEOUT, |next| next.min(BLINK_TIMEOUT));
    (visible, Some(last_activity + next))
}

/// Shape to draw for the terminal's requested shape: hidden stays hidden,
/// anything else becomes a hollow block without focus.
pub fn resolve_shape(term_shape: TermShape, focused: bool) -> CursorShape {
    match term_shape {
        TermShape::Hidden => CursorShape::Hidden,
        _ if !focused => CursorShape::HollowBlock,
        TermShape::Block => CursorShape::Block,
        TermShape::Beam => CursorShape::Beam,
        TermShape::Underline => CursorShape::Underline,
        TermShape::HollowBlock => CursorShape::HollowBlock,
    }
}

/// Cursor instances for `shape` at cell (`col`, `row`), `width` cells wide.
fn instances(
    shape: CursorShape,
    col: usize,
    row: usize,
    width: usize,
    layout: GridLayout,
    color: [u8; 4],
) -> CursorInstances {
    let cell = layout.cell;
    let x = layout.origin[0] + col as f32 * cell.width;
    let y = layout.origin[1] + row as f32 * cell.height;
    let w = width as f32 * cell.width;
    let h = cell.height;
    let rect = |rect: [f32; 4]| DecoInstance {
        rect,
        color,
        kind: DecoKind::Solid as u32,
    };
    match shape {
        CursorShape::Hidden => CursorInstances::default(),
        CursorShape::Block => CursorInstances {
            bg: Some(BgInstance {
                cell: [cell_u16(col), cell_u16(row)],
                span: cell_u16(width),
                _pad: 0,
                color,
            }),
            deco: Vec::new(),
        },
        CursorShape::Beam => {
            let beam = (cell.width * BEAM_FACTOR).round().max(1.0);
            CursorInstances {
                bg: None,
                deco: vec![rect([x, y, beam, h])],
            }
        }
        CursorShape::Underline => {
            let thick = (h * UNDERLINE_FACTOR).round().max(1.0);
            CursorInstances {
                bg: None,
                deco: vec![rect([x, y + h - thick, w, thick])],
            }
        }
        CursorShape::HollowBlock => {
            let t = cell.underline_thickness.max(1.0);
            CursorInstances {
                bg: None,
                deco: vec![
                    rect([x, y, w, t]),
                    rect([x, y + h - t, w, t]),
                    rect([x, y + t, t, h - 2.0 * t]),
                    rect([x + w - t, y + t, t, h - 2.0 * t]),
                ],
            }
        }
    }
}

impl CursorInstances {
    /// Moves the cursor `offset` physical pixels (a smooth cursor sliding
    /// to its cell). A block becomes a solid stroke, which can sit between
    /// cells; the glyph under it keeps its color while it slides.
    pub fn offset(&mut self, layout: GridLayout, offset: [f32; 2]) {
        if let Some(bg) = self.bg.take() {
            let cell = layout.cell;
            self.deco.push(DecoInstance {
                rect: [
                    layout.origin[0] + f32::from(bg.cell[0]) * cell.width,
                    layout.origin[1] + f32::from(bg.cell[1]) * cell.height,
                    f32::from(bg.span) * cell.width,
                    cell.height,
                ],
                color: bg.color,
                kind: DecoKind::Solid as u32,
            });
        }
        for d in &mut self.deco {
            d.rect[0] += offset[0];
            d.rect[1] += offset[1];
        }
    }
}

/// Most cursor stroke instances ever drawn (hollow block: 4 sides).
pub const MAX_DECO: usize = 4;

/// `deco` padded with empty instances to [`MAX_DECO`], for a fixed buffer.
pub fn padded_deco(deco: &[DecoInstance]) -> [DecoInstance; MAX_DECO] {
    let mut out = [DecoInstance::zeroed(); MAX_DECO];
    for (slot, d) in out.iter_mut().zip(deco) {
        *slot = *d;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::CellMetrics;

    const TEST_COLOR: [u8; 4] = [1, 2, 3, 255];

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

    #[test]
    fn offset_turns_a_block_into_a_stroke_and_moves_every_shape() {
        let layout = GridLayout {
            cell: CellMetrics {
                width: 10.0,
                height: 20.0,
                baseline: 15.0,
                underline_pos: 17.0,
                underline_thickness: 1.0,
                strikeout_pos: 10.0,
            },
            origin: [4.0, 40.0],
        };
        let mut block = instances(CursorShape::Block, 2, 3, 1, layout, [1, 2, 3, 255]);
        block.offset(layout, [-5.0, 8.0]);
        assert!(block.bg.is_none());
        assert_eq!(block.deco.len(), 1);
        assert_eq!(block.deco[0].rect, [19.0, 108.0, 10.0, 20.0]);
        let mut beam = instances(CursorShape::Beam, 0, 0, 1, layout, [0; 4]);
        let before = beam.deco[0].rect;
        beam.offset(layout, [3.0, -2.0]);
        assert_eq!(beam.deco[0].rect[0], before[0] + 3.0);
        assert_eq!(beam.deco[0].rect[1], before[1] - 2.0);
    }

    #[test]
    fn shape_follows_decscusr_and_focus() {
        assert_eq!(resolve_shape(TermShape::Beam, true), CursorShape::Beam);
        assert_eq!(
            resolve_shape(TermShape::Underline, true),
            CursorShape::Underline
        );
        assert_eq!(resolve_shape(TermShape::Block, true), CursorShape::Block);
        assert_eq!(
            resolve_shape(TermShape::Beam, false),
            CursorShape::HollowBlock
        );
        assert_eq!(resolve_shape(TermShape::Hidden, false), CursorShape::Hidden);
    }

    #[test]
    fn block_fills_cell_and_inverts_glyph() {
        let out = instances(CursorShape::Block, 2, 1, 1, LAYOUT, TEST_COLOR);
        assert_eq!(out.bg.map(|bg| (bg.cell, bg.span)), Some(([2, 1], 1)));
        assert!(out.deco.is_empty());
    }

    #[test]
    fn beam_is_a_thin_left_bar() {
        let out = instances(CursorShape::Beam, 2, 1, 1, LAYOUT, TEST_COLOR);
        assert_eq!(out.bg, None);
        assert_eq!(out.deco[0].rect, [4.0 + 18.0, 4.0 + 18.0, 1.0, 18.0]);
    }

    #[test]
    fn underline_sits_at_cell_bottom() {
        let out = instances(CursorShape::Underline, 0, 0, 2, LAYOUT, TEST_COLOR);
        assert_eq!(out.deco[0].rect, [4.0, 4.0 + 16.0, 18.0, 2.0]);
    }

    #[test]
    fn hollow_block_draws_four_sides() {
        let out = instances(CursorShape::HollowBlock, 0, 0, 1, LAYOUT, TEST_COLOR);
        assert_eq!(out.bg, None);
        assert_eq!(out.deco.len(), MAX_DECO);
        assert_eq!(out.deco[3].rect, [4.0 + 8.0, 5.0, 1.0, 16.0]);
    }

    #[test]
    fn steady_cursor_never_wakes_up() {
        let start = Instant::now();
        assert_eq!(blink_phase(false, start, start), (true, None));
        assert_eq!(
            blink_phase(false, start, start + Duration::from_secs(1)),
            (true, None)
        );
    }

    #[test]
    fn blink_alternates_every_530_ms() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(blink_phase(true, start, at(0)), (true, Some(at(530))));
        assert_eq!(blink_phase(true, start, at(529)), (true, Some(at(530))));
        assert_eq!(blink_phase(true, start, at(530)), (false, Some(at(1060))));
        assert_eq!(blink_phase(true, start, at(1100)), (true, Some(at(1590))));
    }

    #[test]
    fn blink_stops_visible_after_5_s_idle() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // Phase 9 (4770..5300 ms) is cut short at the 5 s timeout.
        assert_eq!(blink_phase(true, start, at(4800)), (false, Some(at(5000))));
        assert_eq!(blink_phase(true, start, at(5000)), (true, None));
        assert_eq!(blink_phase(true, start, at(60_000)), (true, None));
    }

    #[test]
    fn activity_restarts_blink_visible() {
        let start = Instant::now();
        let mut cursor = CursorState::new();
        cursor.blinking = true;
        cursor.note_activity(start);
        let next = cursor.tick(start + Duration::from_millis(600));
        assert!(!cursor.visible_phase);
        assert_eq!(next, Some(start + Duration::from_millis(1060)));
        cursor.note_activity(start + Duration::from_millis(700));
        assert!(cursor.visible_phase);
        // Without focus there is no blink and no wakeup.
        cursor.set_focused(false);
        assert_eq!(cursor.tick(start + Duration::from_millis(1300)), None);
        assert!(cursor.visible_phase);
    }

    #[test]
    fn hidden_draws_nothing() {
        assert_eq!(
            instances(CursorShape::Hidden, 0, 0, 1, LAYOUT, TEST_COLOR),
            CursorInstances::default()
        );
    }
}
