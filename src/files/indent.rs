//! Indentation levels for the editor's guides (SPEC 22). Pure and bounded:
//! the painter only asks for the lines on screen and the block around the
//! cursor.

/// Lines searched above and below for the neighbors of a blank line or the
/// ends of the cursor's block.
const SCAN_LIMIT: usize = 5_000;

/// The active guide: its level (0 is the column of unindented code) and the
/// lines (inclusive) of the block it marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveGuide {
    pub level: usize,
    pub first: usize,
    pub last: usize,
}

/// Indentation level of `line` for tab stops of `tab_size` columns; `None`
/// when the line is blank.
fn own_level(line: &str, tab_size: usize) -> Option<usize> {
    let tab = tab_size.max(1);
    let mut col = 0;
    for c in line.chars() {
        match c {
            ' ' => col += 1,
            '\t' => col = (col / tab + 1) * tab,
            c if c.is_whitespace() => col += 1,
            // A partly indented line still belongs to the level it starts.
            _ => return Some(col.div_ceil(tab)),
        }
    }
    None
}

/// Levels of the lines of a document, read through `line`.
pub struct Indents<'a, F: Fn(usize) -> &'a str> {
    line: F,
    count: usize,
    tab_size: usize,
}

impl<'a, F: Fn(usize) -> &'a str> Indents<'a, F> {
    pub fn new(line: F, count: usize, tab_size: usize) -> Self {
        Self {
            line,
            count,
            tab_size,
        }
    }

    fn own(&self, i: usize) -> Option<usize> {
        own_level((self.line)(i), self.tab_size)
    }

    /// Number of guides of line `i`. A blank line takes the deeper of its
    /// nearest non blank neighbors.
    pub fn level(&self, i: usize) -> usize {
        if i >= self.count {
            return 0;
        }
        if let Some(level) = self.own(i) {
            return level;
        }
        let above = (i.saturating_sub(SCAN_LIMIT)..i)
            .rev()
            .find_map(|j| self.own(j));
        let below = (i + 1..self.count.min(i + SCAN_LIMIT)).find_map(|j| self.own(j));
        above.max(below).unwrap_or(0)
    }

    /// The guide of the block holding the cursor's line: the block it opens,
    /// or else the one it is inside. `None` at the top level.
    pub fn active(&self, cursor: usize) -> Option<ActiveGuide> {
        if cursor >= self.count {
            return None;
        }
        let own = self.level(cursor);
        let opens = (cursor + 1..self.count.min(cursor + SCAN_LIMIT))
            .find(|&j| self.own(j).is_some())
            .filter(|&j| self.level(j) > own);
        let (level, anchor) = match opens {
            Some(next) => (own, next),
            None => (own.checked_sub(1)?, cursor),
        };
        let inside = |i: usize| self.level(i) > level;
        let mut first = anchor;
        while first > 0 && anchor - first < SCAN_LIMIT && inside(first - 1) {
            first -= 1;
        }
        let mut last = anchor;
        while last + 1 < self.count && last - anchor < SCAN_LIMIT && inside(last + 1) {
            last += 1;
        }
        Some(ActiveGuide { level, first, last })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: [&str; 6] = [
        "fn main() {",
        "    if x {",
        "",
        "        y();",
        "    }",
        "}",
    ];

    fn indents() -> Indents<'static, impl Fn(usize) -> &'static str> {
        Indents::new(|i| CODE[i], CODE.len(), 4)
    }

    #[test]
    fn levels_count_tab_stops_and_blank_lines_take_the_deeper_neighbor() {
        let levels: Vec<_> = (0..CODE.len()).map(|i| indents().level(i)).collect();
        assert_eq!(levels, [0, 1, 2, 2, 1, 0]);
        assert_eq!(own_level("  x", 4), Some(1));
        assert_eq!(own_level("\t\tx", 4), Some(2));
        assert_eq!(own_level("   ", 4), None);
    }

    #[test]
    fn the_active_guide_is_the_block_the_cursor_opens_or_is_in() {
        let active = |line| indents().active(line);
        let guide = |level, first, last| Some(ActiveGuide { level, first, last });
        // On `fn main() {`: the body it opens.
        assert_eq!(active(0), guide(0, 1, 4));
        // On `if x {`: the inner block.
        assert_eq!(active(1), guide(1, 2, 3));
        assert_eq!(active(3), guide(1, 2, 3));
        // On the closing brace of the `if`: the function's body.
        assert_eq!(active(4), guide(0, 1, 4));
        assert_eq!(active(5), None);
    }
}
