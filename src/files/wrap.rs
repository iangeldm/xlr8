//! Word wrap of the code editor (v1.10.0): which rows each long line takes.
//!
//! Only the lines wider than the view are kept, so a file without them costs
//! one length check per line when the text, the folds or the width change.

use super::columns::cells;
use super::document::MAX_PAINTED_CHARS;
use super::fold::Folds;
use crate::ui::viewer::swatches::{drawn, edge};

/// Narrowest width worth wrapping at, in columns.
const MIN_COLS: usize = 16;

/// What a map was computed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrapKey {
    /// Columns that fit in the view.
    pub cols: usize,
    pub tab: usize,
    pub text: u64,
    pub folds: u64,
    pub lines: usize,
    /// The colors take columns of their own (SPEC 40).
    pub swatches: bool,
}

/// A line that takes more than one row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wrapped {
    line: usize,
    /// Its row without wrapping, and the extra rows before it.
    row: usize,
    before: usize,
    /// Display column where each row after the first starts.
    starts: Vec<usize>,
    /// Columns the rows after the first are indented.
    hang: usize,
}

/// One row of a line: the display columns it shows and its indent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub start: usize,
    /// `usize::MAX` in the line's last row.
    pub end: usize,
    pub hang: usize,
}

impl Segment {
    /// A line in one row.
    const WHOLE: Segment = Segment {
        start: 0,
        end: usize::MAX,
        hang: 0,
    };

    pub fn is_last(&self) -> bool {
        self.end == usize::MAX
    }
}

#[derive(Debug, Default)]
pub struct WrapMap {
    key: Option<WrapKey>,
    wrapped: Vec<Wrapped>,
    extra: usize,
}

impl WrapMap {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_current(&self, key: WrapKey) -> bool {
        self.key == Some(key)
    }

    /// Computes the map of a text whose line `i` is `line(i)`, with swatches
    /// before the columns `swatches(i)`.
    pub fn rebuild<'a>(
        &mut self,
        key: WrapKey,
        folds: &Folds,
        line: impl Fn(usize) -> &'a str,
        swatches: impl Fn(usize) -> Vec<usize>,
    ) {
        self.key = Some(key);
        self.wrapped.clear();
        self.extra = 0;
        let cols = key.cols.max(MIN_COLS);
        let mut at = 0;
        while at < key.lines {
            let text = line(at);
            // Bytes are never fewer than columns, tabs aside.
            // One color in four characters, at most: `red`, `tan`.
            let widest = if key.swatches {
                text.len() + text.len() / 2 + 2
            } else {
                text.len()
            };
            let fits = widest <= cols && !text.as_bytes().contains(&b'\t');
            if !fits && !folds.is_hidden(u32::try_from(at).unwrap_or(u32::MAX)) {
                let (starts, hang) = if key.swatches {
                    breaks(text, cols, key.tab, &swatches(at))
                } else {
                    breaks(text, cols, key.tab, &[])
                };
                if !starts.is_empty() {
                    let before = self.extra;
                    self.extra += starts.len();
                    self.wrapped.push(Wrapped {
                        line: at,
                        row: folds.row_of(at),
                        before,
                        starts,
                        hang,
                    });
                }
            }
            at += 1;
        }
    }

    /// Rows the wrapped lines add.
    pub fn extra(&self) -> usize {
        self.extra
    }

    /// The row where `line` starts, which without wrapping is `row`.
    pub fn row_of(&self, line: usize, row: usize) -> usize {
        let after = self.wrapped.partition_point(|w| w.line < line);
        let before = after
            .checked_sub(1)
            .and_then(|i| self.wrapped.get(i))
            .map_or(0, |w| w.before + w.starts.len());
        row + before
    }

    /// The row without wrapping that visual row `row` belongs to, and which
    /// row of its line it is.
    pub fn unwrap_row(&self, row: usize) -> (usize, usize) {
        let after = self.wrapped.partition_point(|w| w.row + w.before <= row);
        let Some(w) = after.checked_sub(1).and_then(|i| self.wrapped.get(i)) else {
            return (row, 0);
        };
        let sub = row - (w.row + w.before);
        if sub <= w.starts.len() {
            (w.row, sub)
        } else {
            (row - w.before - w.starts.len(), 0)
        }
    }

    fn entry(&self, line: usize) -> Option<&Wrapped> {
        let i = self.wrapped.binary_search_by_key(&line, |w| w.line).ok()?;
        self.wrapped.get(i)
    }

    /// Row `sub` of `line`.
    pub fn segment(&self, line: usize, sub: usize) -> Segment {
        let Some(w) = self.entry(line) else {
            return Segment::WHOLE;
        };
        let sub = sub.min(w.starts.len());
        Segment {
            start: if sub == 0 { 0 } else { w.starts[sub - 1] },
            end: w.starts.get(sub).copied().unwrap_or(usize::MAX),
            hang: if sub == 0 { 0 } else { w.hang },
        }
    }

    /// Which row of `line` holds display column `col`.
    pub fn sub_of(&self, line: usize, col: usize) -> usize {
        self.entry(line)
            .map_or(0, |w| w.starts.partition_point(|&start| start <= col))
    }
}

/// Where `text` breaks to fit in `cols` columns, after a space or a
/// separator when there is one in the second half of the row, and the indent
/// of its next rows (the line's own, while it leaves half the width).
fn breaks(text: &str, cols: usize, tab: usize, swatches: &[usize]) -> (Vec<usize>, usize) {
    let mut starts = Vec::new();
    let mut hang = 0;
    let mut indented = true;
    let (mut col, mut start) = (0, 0);
    // The column after the last character a row may break after.
    let mut soft = None;
    for cell in cells(text, tab) {
        if col >= MAX_PAINTED_CHARS {
            break;
        }
        let c = cell.text.chars().next().unwrap_or(' ');
        let next = cell.end();
        if indented {
            if c.is_whitespace() {
                hang = next;
            } else {
                indented = false;
                hang = if hang * 2 > cols { 0 } else { hang };
            }
        }
        let width = if starts.is_empty() { cols } else { cols - hang };
        let used = drawn(swatches, col) + (next - col) - edge(swatches, start);
        if used > width && col > start {
            let at = if c == ' ' {
                // A space that does not fit hangs past the edge.
                next
            } else {
                soft.filter(|&soft| soft > start + width / 2 && soft <= col)
                    .unwrap_or(col)
            };
            if at == next && cell.byte + cell.text.len() == text.len() {
                break;
            }
            starts.push(at);
            start = at;
            soft = None;
        }
        if c.is_whitespace() || matches!(c, ',' | ';' | '-' | '/' | '\\' | '|' | ')' | ']' | '}') {
            soft = Some(next);
        }
        col = next;
    }
    if indented {
        hang = 0;
    }
    (starts, hang)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(lines: &[&str], cols: usize) -> WrapMap {
        let mut map = WrapMap::default();
        let key = WrapKey {
            cols,
            tab: 4,
            text: 0,
            folds: 0,
            lines: lines.len(),
            swatches: false,
        };
        map.rebuild(key, &Folds::default(), |i| lines[i], |_| Vec::new());
        map
    }

    #[test]
    fn breaks_after_words_and_keeps_the_indent() {
        assert_eq!(breaks("aaaa bbbb cccc dddd", 16, 4, &[]), (vec![15], 0));
        // The space after the last word that fits does not start a row.
        assert_eq!(breaks("aaaaaaaa bbbbbbb cc", 16, 4, &[]), (vec![17], 0));
        assert_eq!(breaks("aaaaaaaa bbbbbbb ", 16, 4, &[]), (vec![], 0));
        // No place to break: at the width.
        assert_eq!(breaks(&"x".repeat(40), 16, 4, &[]), (vec![16, 32], 0));
        let (starts, hang) = breaks("    aaaa bbbb cccc dddd", 16, 4, &[]);
        assert_eq!((starts, hang), (vec![14], 4));
        assert_eq!(breaks("short", 16, 4, &[]), (vec![], 0));
        // Two columns each, and never cut in half.
        assert_eq!(breaks(&"🚀".repeat(8), 16, 4, &[]), (vec![], 0));
        assert_eq!(breaks(&"🚀".repeat(9), 17, 4, &[]), (vec![16], 0));
    }

    #[test]
    fn rows_map_to_lines_and_back() {
        let long = "x".repeat(40);
        let m = map(&["a", &long, "b", &long, "c"], 16);
        assert_eq!(m.extra(), 4);
        // a:0, long:1..=3, b:4, long:5..=7, c:8
        let rows: Vec<usize> = (0..5).map(|line| m.row_of(line, line)).collect();
        assert_eq!(rows, [0, 1, 4, 5, 8]);
        let lines: Vec<(usize, usize)> = (0..9).map(|row| m.unwrap_row(row)).collect();
        assert_eq!(
            lines,
            [
                (0, 0),
                (1, 0),
                (1, 1),
                (1, 2),
                (2, 0),
                (3, 0),
                (3, 1),
                (3, 2),
                (4, 0)
            ]
        );
        assert_eq!(m.sub_of(1, 15), 0);
        assert_eq!(m.sub_of(1, 16), 1);
        assert_eq!(m.sub_of(1, 40), 2);
        assert!(m.segment(1, 2).is_last());
        assert_eq!(m.segment(1, 1).start, 16);
        assert_eq!(m.segment(0, 0), Segment::WHOLE);
    }

    #[test]
    fn an_empty_map_changes_nothing() {
        let m = WrapMap::default();
        assert_eq!(m.row_of(7, 5), 5);
        assert_eq!(m.unwrap_row(5), (5, 0));
        assert_eq!(m.segment(3, 0), Segment::WHOLE);
    }
}
