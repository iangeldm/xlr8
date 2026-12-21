//! The results table (SPEC 37): only the rows and columns on screen are
//! shaped and painted, so its cost does not grow with the result.

use crate::sql::result::ResultSet;
use crate::ui::design::{CAPTION, MONO, SPACE, TypeStyle, metric_row_compact_h};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::Painter;
use winit::window::CursorIcon;

use super::{SqlWidget, region};

/// Rows whose text sizes the columns.
const SAMPLE_ROWS: usize = 200;
/// Column widths, in characters.
const MIN_CHARS: usize = 4;
const MAX_CHARS: usize = 48;
/// Narrowest column a drag leaves, in logical pixels.
const MIN_WIDTH: f32 = 32.0;

/// `(row, column)`.
pub type CellAt = (usize, usize);

#[derive(Debug, Default, Clone)]
pub struct Grid {
    /// Physical pixels.
    pub scroll_x: f32,
    pub scroll_y: f32,
    /// Where the selection starts and where it ends.
    pub selection: Option<(CellAt, CellAt)>,
    /// Whole rows are selected (the row numbers were pressed).
    pub whole_rows: bool,
    /// The pointer is selecting.
    pub selecting: bool,
    /// Column being resized, and where the drag started: `(column, x, width)`.
    pub resizing: Option<(usize, f32, f32)>,
    /// Logical widths; empty until the first frame of a result.
    widths: Vec<f32>,
    /// Geometry of the last frame, in physical pixels.
    pub area: Rect,
    body: Rect,
    gutter: f32,
    row_h: f32,
    scale: f32,
    rows: usize,
}

/// The initial width of each column, in characters.
pub fn column_chars(set: &ResultSet) -> Vec<usize> {
    set.columns
        .iter()
        .enumerate()
        .map(|(c, column)| {
            let header = column.name.chars().count().max(column.type_name.len());
            let cells = (0..set.rows().min(SAMPLE_ROWS))
                .map(|r| {
                    set.cell(r, c).map_or(MIN_CHARS, |t| {
                        t.chars()
                            .take_while(|&ch| ch != '\n')
                            .take(MAX_CHARS)
                            .count()
                    })
                })
                .max()
                .unwrap_or(0);
            header.max(cells).clamp(MIN_CHARS, MAX_CHARS)
        })
        .collect()
}

/// A cell as painted: its first line, cut at `max` characters with `…`.
pub fn shown(text: &str, max: usize) -> std::borrow::Cow<'_, str> {
    let mut end = text.len();
    for (n, (i, ch)) in text.char_indices().enumerate() {
        if n >= max || ch == '\n' || ch == '\r' {
            end = i;
            break;
        }
    }
    if end == text.len() {
        text.into()
    } else {
        format!("{}\u{2026}", &text[..end]).into()
    }
}

impl Grid {
    /// A new result: everything back to the start.
    pub fn reset(&mut self) {
        let area = self.area;
        *self = Self {
            area,
            ..Self::default()
        };
    }

    fn max_scroll_y(&self) -> f32 {
        (self.rows as f32 * self.row_h - self.body.h).max(0.0)
    }

    fn content_width(&self) -> f32 {
        self.widths.iter().sum::<f32>() * self.scale
    }

    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        let max_x = (self.content_width() - (self.body.w - self.gutter)).max(0.0);
        self.scroll_x = (self.scroll_x + dx).clamp(0.0, max_x);
        self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll_y());
    }

    pub fn wheel(&mut self, rows: i32, sideways: bool) {
        let step = rows as f32 * self.row_h;
        if sideways {
            self.scroll_by(step * 3.0, 0.0);
        } else {
            self.scroll_by(0.0, step);
        }
    }

    /// The row and column under a point of the body; the column is `None`
    /// over the row numbers.
    pub fn at(&self, x: f32, y: f32) -> Option<(usize, Option<usize>)> {
        if self.rows == 0 || y < self.body.y || !self.area.contains(x, y) {
            return None;
        }
        let row = ((y - self.body.y + self.scroll_y) / self.row_h.max(1.0)) as usize;
        let row = row.min(self.rows - 1);
        if x < self.body.x + self.gutter {
            return Some((row, None));
        }
        let mut left = self.body.x + self.gutter - self.scroll_x;
        for (column, width) in self.widths.iter().enumerate() {
            left += width * self.scale;
            if x < left {
                return Some((row, Some(column)));
            }
        }
        Some((row, self.widths.len().checked_sub(1)))
    }

    /// A press on the table: selects, or extends with `shift`.
    pub fn press(&mut self, x: f32, y: f32, shift: bool) {
        let Some((row, column)) = self.at(x, y) else {
            return;
        };
        self.whole_rows = column.is_none();
        let at = (row, column.unwrap_or(0));
        self.selection = match self.selection {
            Some((start, _)) if shift => Some((start, at)),
            _ => Some((at, at)),
        };
        self.selecting = true;
    }

    /// The pointer moved with the button down.
    pub fn drag(&mut self, x: f32, y: f32) {
        if let Some((column, from, width)) = self.resizing {
            if let Some(w) = self.widths.get_mut(column) {
                *w = (width + (x - from) / self.scale.max(0.1)).max(MIN_WIDTH);
            }
            self.scroll_by(0.0, 0.0);
            return;
        }
        if !self.selecting {
            return;
        }
        // Dragging past an edge scrolls.
        if y > self.body.bottom() {
            self.scroll_by(0.0, self.row_h);
        } else if y < self.body.y {
            self.scroll_by(0.0, -self.row_h);
        }
        let x = x.clamp(self.area.x, self.area.right() - 1.0);
        let y = y.clamp(self.body.y, (self.body.bottom() - 1.0).max(self.body.y));
        if let (Some((row, column)), Some((start, _))) = (self.at(x, y), self.selection) {
            self.selection = Some((start, (row, column.unwrap_or(0))));
        }
    }

    pub fn release(&mut self) {
        self.selecting = false;
        self.resizing = None;
    }

    pub fn start_resize(&mut self, column: usize, x: f32) {
        if let Some(&width) = self.widths.get(column) {
            self.resizing = Some((column, x, width));
        }
    }

    /// Moves the selected cell, keeping it on screen; `extend` keeps the
    /// start.
    pub fn move_selection(&mut self, rows: isize, columns: isize, extend: bool) {
        if self.rows == 0 || self.widths.is_empty() {
            return;
        }
        let (start, end) = self.selection.unwrap_or(((0, 0), (0, 0)));
        let row = end.0.saturating_add_signed(rows).min(self.rows - 1);
        let column = end
            .1
            .saturating_add_signed(columns)
            .min(self.widths.len() - 1);
        self.selection = Some((if extend { start } else { (row, column) }, (row, column)));
        let top = row as f32 * self.row_h;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if top + self.row_h > self.scroll_y + self.body.h {
            self.scroll_y = top + self.row_h - self.body.h;
        }
        let left: f32 = self.widths[..column].iter().sum::<f32>() * self.scale;
        let width = self.widths[column] * self.scale;
        let view = self.body.w - self.gutter;
        if left < self.scroll_x {
            self.scroll_x = left;
        } else if left + width > self.scroll_x + view {
            self.scroll_x = (left + width - view).min(left);
        }
        self.scroll_by(0.0, 0.0);
    }

    pub fn select_all(&mut self) {
        if self.rows > 0 && !self.widths.is_empty() {
            self.selection = Some(((0, 0), (self.rows - 1, self.widths.len() - 1)));
            self.whole_rows = true;
        }
    }

    /// The selected rows and columns, both ends included.
    fn selected(&self, columns: usize) -> Option<(CellAt, CellAt)> {
        let (a, b) = self.selection?;
        let (first, last) = if self.whole_rows {
            (0, columns.saturating_sub(1))
        } else {
            (a.1.min(b.1), a.1.max(b.1))
        };
        Some(((a.0.min(b.0), first), (a.0.max(b.0), last)))
    }

    /// The selection as tab-separated values; `NULL` cells stay empty.
    pub fn copy(&self, set: &ResultSet) -> Option<String> {
        let (from, to) = self.selected(set.columns.len())?;
        let mut out = String::new();
        for row in from.0..=to.0.min(set.rows().saturating_sub(1)) {
            if row > from.0 {
                out.push('\n');
            }
            for column in from.1..=to.1 {
                if column > from.1 {
                    out.push('\t');
                }
                if let Some(text) = set.cell(row, column) {
                    // A tab or line break would move the cells.
                    out.extend(text.chars().map(|c| match c {
                        '\t' | '\n' | '\r' => ' ',
                        c => c,
                    }));
                }
            }
        }
        Some(out)
    }
}

/// What the table needs from the window's frame.
pub struct Draw<'a> {
    pub set: &'a ResultSet,
    /// `sql.max_cell_chars`.
    pub max_chars: usize,
    pub focused: bool,
}

/// Paints the table in `area`.
pub fn draw(
    p: &mut Painter,
    grid: &mut Grid,
    data: &Draw<'_>,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let t = *p.tokens();
    let set = data.set;
    let style = MONO;
    let char_w = p.styled("0000000000", style, None).width / 10.0;
    let pad = p.s(SPACE[3]);
    let row_h = p.s(metric_row_compact_h()).round().max(1.0);
    let header_h = (row_h * 1.7).floor();
    grid.area = area;
    grid.scale = p.scale;
    grid.row_h = row_h;
    grid.rows = set.rows();
    if grid.widths.len() != set.columns.len() {
        grid.widths = column_chars(set)
            .iter()
            .map(|&chars| (chars as f32 * char_w + pad * 2.0) / p.scale)
            .collect();
    }
    let digits = set.rows().max(1).ilog10() as f32 + 1.0;
    grid.gutter = (digits * char_w + pad * 2.0).ceil();
    let body = Rect::new(
        area.x,
        area.y + header_h,
        area.w,
        (area.h - header_h).max(0.0),
    );
    grid.body = body;
    grid.scroll_by(0.0, 0.0);
    region(hits, SqlWidget::Grid, area, CursorIcon::Default);

    let line = p.hairline();
    let border = rgba(t.border, 1.0);
    let muted = rgba(t.text_muted, 1.0);
    let foreground = rgba(p.theme.foreground, 1.0);
    let columns_x = area.x + grid.gutter;
    let columns_clip = Rect::new(columns_x, area.y, (area.w - grid.gutter).max(0.0), area.h);

    // The visible columns: index, left edge and width.
    let mut visible = Vec::new();
    let mut left = columns_x - grid.scroll_x;
    for (i, width) in grid.widths.iter().enumerate() {
        let width = width * p.scale;
        if left + width > columns_x && left < area.right() {
            visible.push((i, left, width));
        }
        left += width;
    }

    let first = (grid.scroll_y / row_h) as usize;
    let count = (body.h / row_h) as usize + 2;
    let selected = grid.selected(set.columns.len());
    for row in first..(first + count).min(set.rows()) {
        let y = body.y + row as f32 * row_h - grid.scroll_y;
        let band = Rect::new(area.x, y, area.w, row_h);
        if row % 2 == 1 {
            p.rect(band, rgba(t.fill, 0.5), None, 0.0, body);
        }
        let number = p.styled(&(row + 1).to_string(), style, None);
        p.emit_centered_y(
            &number,
            area.x + grid.gutter - pad - number.width,
            y,
            row_h,
            muted,
            body,
        );
        for &(column, x, width) in &visible {
            let cell = Rect::new(x, y, width, row_h);
            let clip = cell.intersect(columns_clip).intersect(body);
            if let Some((from, to)) = selected
                && (from.0..=to.0).contains(&row)
                && (from.1..=to.1).contains(&column)
            {
                let tint = if data.focused { 0.22 } else { 0.12 };
                p.rect(cell, rgba(t.accent, tint), None, 0.0, clip);
            }
            let (text, color) = match set.cell(row, column) {
                Some(text) => (shown(text, data.max_chars), foreground),
                None => ("NULL".into(), muted),
            };
            let shaped = p.styled(&text, style, Some((width - pad * 2.0).max(1.0)));
            p.emit_centered_y(&shaped, x + pad, y, row_h, color, clip);
        }
    }

    // The header stays.
    let header = Rect::new(area.x, area.y, area.w, header_h);
    p.rect(header, rgba(t.surface_elevated, 1.0), None, 0.0, header);
    let half = (header_h * 0.5).floor();
    for &(column, x, width) in &visible {
        let info = &set.columns[column];
        let cell = Rect::new(x, area.y, width, header_h);
        let clip = cell.intersect(columns_clip);
        let inner = (width - pad * 2.0).max(1.0);
        let name = p.styled(
            &info.name,
            TypeStyle {
                weight: crate::ui::design::WEIGHT_SEMIBOLD,
                ..style
            },
            Some(inner),
        );
        p.emit_centered_y(&name, x + pad, area.y + line, half, foreground, clip);
        let kind = p.styled(&info.type_name, CAPTION, Some(inner));
        p.emit_centered_y(&kind, x + pad, area.y + half - line, half, muted, clip);
        let edge = x + width;
        p.rect(
            Rect::new(edge - line, area.y, line, area.h),
            border,
            None,
            0.0,
            columns_clip,
        );
        let grab = p.s(8.0);
        let widget = SqlWidget::ColumnEdge(column.min(usize::from(u16::MAX)) as u16);
        region(
            hits,
            widget,
            Rect::new(edge - grab * 0.5, area.y, grab, header_h).intersect(columns_clip),
            CursorIcon::ColResize,
        );
        if ui.hovered == Some(WidgetId::Sql(widget)) || grid.resizing.is_some_and(|r| r.0 == column)
        {
            p.rect(
                Rect::new(edge - line * 2.0, area.y, line * 2.0, header_h),
                rgba(t.accent, 1.0),
                None,
                0.0,
                columns_clip,
            );
        }
    }
    p.rect(
        Rect::new(area.x, area.y + header_h - line, area.w, line),
        border,
        None,
        0.0,
        area,
    );
    p.rect(
        Rect::new(area.x + grid.gutter - line, area.y, line, area.h),
        border,
        None,
        0.0,
        area,
    );

    // Scroll thumbs.
    let thick = p.s(5.0);
    let thumb = rgba(t.text_muted, 0.45);
    let total_h = set.rows() as f32 * row_h;
    if total_h > body.h && body.h > 0.0 {
        let size = (body.h * body.h / total_h).max(p.s(24.0)).min(body.h);
        let at = body.y + (body.h - size) * (grid.scroll_y / (total_h - body.h));
        p.rect(
            Rect::new(area.right() - thick, at, thick, size),
            thumb,
            None,
            thick * 0.5,
            body,
        );
    }
    let total_w = grid.content_width();
    let view_w = area.w - grid.gutter;
    if total_w > view_w && view_w > 0.0 {
        let size = (view_w * view_w / total_w).max(p.s(24.0)).min(view_w);
        let at = columns_x + (view_w - size) * (grid.scroll_x / (total_w - view_w));
        p.rect(
            Rect::new(at, area.bottom() - thick, size, thick),
            thumb,
            None,
            thick * 0.5,
            columns_clip,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::result::{Cell, Collect, Column, RowSink};

    fn set() -> ResultSet {
        let mut collect = Collect::new(10);
        collect
            .columns(
                ["id", "name"]
                    .map(|n| Column {
                        name: n.into(),
                        type_name: "text".into(),
                    })
                    .to_vec(),
            )
            .expect("columns");
        collect
            .row(&[Cell::Text("1"), Cell::Text("a\tb")])
            .expect("row");
        collect.row(&[Cell::Text("2"), Cell::Null]).expect("row");
        collect.finish()
    }

    #[test]
    fn widths_cells_and_copy() {
        let set = set();
        assert_eq!(column_chars(&set), [4, 4]);
        assert_eq!(shown("abcdef", 3), "abc\u{2026}");
        assert_eq!(shown("ab\ncd", 30), "ab\u{2026}");
        assert_eq!(shown("ab", 2), "ab");
        let mut grid = Grid {
            selection: Some(((1, 1), (0, 0))),
            ..Grid::default()
        };
        assert_eq!(grid.copy(&set).as_deref(), Some("1\ta b\n2\t"));
        grid.selection = Some(((0, 1), (0, 1)));
        assert_eq!(grid.copy(&set).as_deref(), Some("a b"));
        grid.whole_rows = true;
        assert_eq!(grid.copy(&set).as_deref(), Some("1\ta b"));
    }
}
