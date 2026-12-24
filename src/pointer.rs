//! Mouse pointer state: pixel → cell conversion and multi-click detection.

use std::time::{Duration, Instant};

use alacritty_terminal::index::{Column, Line, Point, Side};
use winit::dpi::PhysicalPosition;

use crate::blocks::{BlockMetrics, BlockViewport, abs_line_to_grid_line};
use crate::input::mouse::MouseButton;
use crate::renderer::GridLayout;
use crate::session::TermSize;

/// Clicks on the same cell within this window count as double/triple.
pub const MULTI_CLICK_MS: u64 = 400;

/// Cell under a pixel position, and which half of it.
///
/// `(pos - padding) / cell`, clamped to the grid; `Side::Left` when the
/// pointer is in the left half of the cell (or left of the grid). The line
/// accounts for `display_offset`: negative lines are in the scrollback.
pub fn pixel_to_cell(
    pos: PhysicalPosition<f64>,
    layout: GridLayout,
    size: TermSize,
    display_offset: usize,
) -> (Point, Side) {
    let cell_w = f64::from(layout.cell.width).max(1.0);
    let cell_h = f64::from(layout.cell.height).max(1.0);
    let x = pos.x - f64::from(layout.origin[0]);
    let y = pos.y - f64::from(layout.origin[1]);

    let max_col = size.cols.saturating_sub(1);
    let max_row = size.rows.saturating_sub(1);
    let (col, side) = column_at(x, cell_w, max_col);
    let row = clamp_index((y / cell_h).floor(), max_row);

    let line = Line(row as i32 - display_offset as i32);
    (Point::new(line, Column(col)), side)
}

/// Maps a physical pixel position inside the block viewport to the
/// corresponding `alacritty_terminal` grid `(Point, Side)` for mouse selection
/// and link detection over projected block rows.
#[allow(clippy::too_many_arguments)]
pub fn pixel_to_block_cell(
    pos: PhysicalPosition<f64>,
    output_x: f32,
    viewport_top: f32,
    viewport_h: f32,
    cell_w: f32,
    cols: usize,
    viewport: &BlockViewport,
    metrics: BlockMetrics,
    lines_to_history: u64,
    history_size: usize,
    screen_lines: usize,
) -> Option<(Point, Side)> {
    let (_, abs_line) =
        viewport.screen_y_to_abs_line(pos.y as f32, viewport_top, viewport_h, metrics)?;
    let grid_line = abs_line_to_grid_line(abs_line, lines_to_history, history_size, screen_lines)?;
    let cell_w = f64::from(cell_w).max(1.0);
    let x = pos.x - f64::from(output_x);
    let max_col = cols.saturating_sub(1);
    let (col, side) = column_at(x, cell_w, max_col);
    Some((Point::new(grid_line, Column(col)), side))
}

/// The column `x` pixels into a row, and which half of its cell.
fn column_at(x: f64, cell_w: f64, max_col: usize) -> (usize, Side) {
    let raw = (x / cell_w).floor();
    let col = clamp_index(raw, max_col);
    let left = raw < 0.0 || (raw <= max_col as f64 && x - (col as f64) * cell_w < cell_w / 2.0);
    (col, if left { Side::Left } else { Side::Right })
}

fn clamp_index(value: f64, max: usize) -> usize {
    if value <= 0.0 {
        0
    } else {
        (value as usize).min(max)
    }
}

/// Counts consecutive clicks on the same cell: 1, 2 (double), 3 (triple),
/// then back to 1.
#[derive(Debug, Default)]
pub struct ClickTracker {
    last: Option<(Instant, Point)>,
    count: u8,
}

impl ClickTracker {
    /// Registers a press at `at` and returns the click count (1..=3).
    pub fn click(&mut self, now: Instant, at: Point) -> u8 {
        let window = Duration::from_millis(MULTI_CLICK_MS);
        let repeat = self.last.is_some_and(|(time, point)| {
            point == at && now.saturating_duration_since(time) < window
        });
        self.count = if repeat { self.count % 3 + 1 } else { 1 };
        self.last = Some((now, at));
        self.count
    }
}

/// Where the mouse is and what it is doing.
#[derive(Debug, Default)]
pub struct PointerState {
    pub position: PhysicalPosition<f64>,
    /// Cell under the pointer (line includes the display offset).
    pub cell: Option<(Point, Side)>,
    /// Button held down, if any.
    pub pressed: Option<MouseButton>,
    pub clicks: ClickTracker,
    /// Whether the held button's press went to the app, so its motion and
    /// release do too.
    pub press_reported: bool,
    /// Last viewport cell (column, row) reported to the app.
    pub last_reported: Option<(usize, usize)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::CellMetrics;

    const CELL: CellMetrics = CellMetrics {
        width: 10.0,
        height: 20.0,
        baseline: 15.0,
        underline_pos: 18.0,
        underline_thickness: 1.0,
        strikeout_pos: 10.0,
    };
    const SIZE: TermSize = TermSize { cols: 80, rows: 24 };

    fn layout(padding: f32) -> GridLayout {
        GridLayout {
            cell: CELL,
            origin: [padding, padding],
        }
    }

    #[test]
    fn pixel_to_cell_subtracts_left_and_top_insets() {
        let layout = GridLayout {
            cell: CELL,
            origin: [244.0, 38.0],
        };
        assert_eq!(
            pixel_to_cell(PhysicalPosition::new(254.0, 58.0), layout, SIZE, 0),
            (Point::new(Line(1), Column(1)), Side::Left)
        );
        assert_eq!(
            pixel_to_cell(PhysicalPosition::new(100.0, 10.0), layout, SIZE, 0),
            (Point::new(Line(0), Column(0)), Side::Left)
        );
    }

    fn at(x: f64, y: f64, padding: f32, offset: usize) -> (Point, Side) {
        pixel_to_cell(PhysicalPosition::new(x, y), layout(padding), SIZE, offset)
    }

    fn point(line: i32, col: usize) -> Point {
        Point::new(Line(line), Column(col))
    }

    #[test]
    fn converts_with_padding() {
        // 4 px padding: x 4..14 is column 0, y 4..24 is row 0.
        assert_eq!(at(5.0, 5.0, 4.0, 0), (point(0, 0), Side::Left));
        assert_eq!(at(10.0, 5.0, 4.0, 0), (point(0, 0), Side::Right));
        assert_eq!(at(14.0, 24.0, 4.0, 0), (point(1, 1), Side::Left));
        assert_eq!(
            at(4.0 + 34.0, 4.0 + 50.0, 4.0, 0),
            (point(2, 3), Side::Left)
        );
        assert_eq!(
            at(4.0 + 35.0, 4.0 + 50.0, 4.0, 0),
            (point(2, 3), Side::Right)
        );
    }

    #[test]
    fn clamps_to_the_grid() {
        assert_eq!(at(0.0, 0.0, 4.0, 0), (point(0, 0), Side::Left));
        assert_eq!(at(-50.0, -50.0, 4.0, 0), (point(0, 0), Side::Left));
        assert_eq!(at(10_000.0, 10_000.0, 4.0, 0), (point(23, 79), Side::Right));
    }

    #[test]
    fn display_offset_moves_into_scrollback() {
        // Row 0 of the viewport, 10 lines scrolled up → line -10.
        assert_eq!(at(5.0, 5.0, 0.0, 10).0, point(-10, 0));
        assert_eq!(at(5.0, 5.0 + 20.0 * 12.0, 0.0, 10).0, point(2, 0));
    }

    #[test]
    fn double_and_triple_click_in_window() {
        let mut clicks = ClickTracker::default();
        let t0 = Instant::now();
        let p = point(3, 4);
        let ms = Duration::from_millis;
        assert_eq!(clicks.click(t0, p), 1);
        assert_eq!(clicks.click(t0 + ms(200), p), 2);
        assert_eq!(clicks.click(t0 + ms(399), p), 3);
        // Cycles back after a triple click.
        assert_eq!(clicks.click(t0 + ms(500), p), 1);
    }

    #[test]
    fn slow_or_moved_click_starts_over() {
        let mut clicks = ClickTracker::default();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(clicks.click(t0, point(0, 0)), 1);
        assert_eq!(clicks.click(t0 + ms(MULTI_CLICK_MS), point(0, 0)), 1);
        assert_eq!(clicks.click(t0 + ms(MULTI_CLICK_MS + 100), point(0, 1)), 1);
        assert_eq!(clicks.click(t0 + ms(MULTI_CLICK_MS + 200), point(0, 1)), 2);
    }

    /// Range of a selection of `ty` started at `col` on line 0 of
    /// "hello world:x foo".
    fn selected(ty: alacritty_terminal::selection::SelectionType, col: usize) -> (usize, usize) {
        use alacritty_terminal::Term;
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::selection::Selection;
        use alacritty_terminal::term::Config;
        use alacritty_terminal::vte::ansi::Processor;

        let mut term = Term::new(
            Config::default(),
            &TermSize { cols: 20, rows: 3 },
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"hello world:x foo");
        let selection = Selection::new(ty, point(0, col), Side::Left);
        let range = selection.to_range(&term).expect("range");
        (range.start.column.0, range.end.column.0)
    }

    #[test]
    fn double_click_selects_a_word_and_triple_a_line() {
        use alacritty_terminal::selection::SelectionType;
        // ':' is a default separator: "world" only.
        assert_eq!(selected(SelectionType::Semantic, 7), (6, 10));
        assert_eq!(selected(SelectionType::Semantic, 1), (0, 4));
        assert_eq!(selected(SelectionType::Lines, 3), (0, 19));
    }
}
