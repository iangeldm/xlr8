//! Selecting the text of a terminal with the keyboard (SPEC 40), whatever
//! runs in it: from its cursor, by words and rows or up to the edges.
//!
//! The selection is the terminal's own, so drawing, copying and following
//! the text as it scrolls are those of the mouse. What is kept here is which
//! end the keys move.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::Flags;

use crate::editor::{CharClass, classify_char};
use crate::event::TabId;

/// How a key extends the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectStep {
    WordLeft,
    WordRight,
    RowUp,
    RowDown,
    RowStart,
    RowEnd,
    ScreenTop,
    ScreenBottom,
}

/// A place between two cells: before column `col` of `line`, which can be
/// one past the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Caret {
    line: i32,
    col: usize,
}

/// The selection being extended with the keys.
#[derive(Debug, Clone, Copy)]
pub struct KeySelection {
    pub tab: TabId,
    /// Where it started.
    anchor: Caret,
    /// The end the keys move.
    head: Caret,
    /// What it selected, `None` if it was empty. If it is somewhere else
    /// now, the text scrolled.
    range: Option<SelectionRange>,
}

impl KeySelection {
    /// Extends the selection of `term`: this one, `before`, if it is still
    /// there; else the mouse's; else a new one from the cursor.
    pub fn extend<T>(
        before: Option<Self>,
        tab: TabId,
        term: &mut Term<T>,
        how: SelectStep,
    ) -> Self {
        let range = term.selection.as_ref().and_then(|s| s.to_range(term));
        let cursor = &term.grid().cursor;
        // After the last cell of a row, the cursor waits on it.
        let cursor = Caret {
            line: cursor.point.line.0,
            col: cursor.point.column.0 + usize::from(cursor.input_needs_wrap),
        };
        let (anchor, head) = match (before.filter(|b| b.tab == tab), range) {
            (Some(b), Some(now)) if b.range.is_some() => {
                let moved = b.range.map_or(0, |was| now.start.line.0 - was.start.line.0);
                (b.anchor.moved(moved), b.head.moved(moved))
            }
            (Some(b), None) if b.range.is_none() => (b.anchor, b.head),
            (_, Some(range)) => (
                Caret {
                    line: range.start.line.0,
                    col: range.start.column.0,
                },
                Caret {
                    line: range.end.line.0,
                    col: range.end.column.0 + 1,
                },
            ),
            (_, None) => (cursor, cursor),
        };
        let head = Rows(term).step(head, how);
        term.selection = selection(anchor, head, term.columns());
        let range = term.selection.as_ref().and_then(|s| s.to_range(term));
        Self {
            tab,
            anchor,
            head,
            range,
        }
    }

    /// Lines to scroll (positive: up, into the history) so that the end the
    /// keys move shows.
    pub fn scroll_to_show<T>(&self, term: &Term<T>) -> i32 {
        let top = -(term.grid().display_offset() as i32);
        let bottom = top + term.screen_lines() as i32 - 1;
        if self.head.line < top {
            top - self.head.line
        } else if self.head.line > bottom {
            bottom - self.head.line
        } else {
            0
        }
    }
}

impl Caret {
    fn moved(self, lines: i32) -> Self {
        Self {
            line: self.line + lines,
            ..self
        }
    }
}

fn selection(a: Caret, b: Caret, columns: usize) -> Option<Selection> {
    if a == b || columns == 0 {
        return None;
    }
    let (start, end) = (a.min(b), a.max(b));
    let start = if start.col >= columns {
        Point::new(Line(start.line + 1), Column(0))
    } else {
        Point::new(Line(start.line), Column(start.col))
    };
    let end = match end.col.checked_sub(1) {
        Some(col) => Point::new(Line(end.line), Column(col)),
        None => Point::new(Line(end.line - 1), Column(columns - 1)),
    };
    // Between the edge of a row and the start of the next one, nothing.
    if start > end {
        return None;
    }
    let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
    selection.update(end, Side::Right);
    Some(selection)
}

/// The rows of a terminal, as text to walk over.
struct Rows<'a, T>(&'a Term<T>);

impl<T> Rows<'_, T> {
    fn step(&self, at: Caret, how: SelectStep) -> Caret {
        let (top, bottom) = (self.0.topmost_line().0, self.0.bottommost_line().0);
        let shown = -(self.0.grid().display_offset() as i32);
        match how {
            SelectStep::WordLeft => self.word(at, Self::left),
            SelectStep::WordRight => self.word(at, Self::right),
            SelectStep::RowUp if at.line == top => Caret { col: 0, ..at },
            SelectStep::RowUp => at.moved(-1),
            SelectStep::RowDown if at.line == bottom => Caret {
                col: self.0.columns(),
                ..at
            },
            SelectStep::RowDown => at.moved(1),
            SelectStep::RowStart => Caret { col: 0, ..at },
            // The end of the text, and then the edge.
            SelectStep::RowEnd => {
                let end = self.end(at.line);
                let col = if at.col < end { end } else { self.0.columns() };
                Caret { col, ..at }
            }
            SelectStep::ScreenTop => Caret {
                line: shown,
                col: 0,
            },
            SelectStep::ScreenBottom => Caret {
                line: shown + self.0.screen_lines() as i32 - 1,
                col: self.0.columns(),
            },
        }
    }

    /// Over the blanks, and then over one word. `at` if there is no word.
    fn word(&self, at: Caret, next: fn(&Self, Caret) -> Option<(Caret, CharClass)>) -> Caret {
        let mut here = at;
        let mut word = None;
        while let Some((there, class)) = next(self, here) {
            match (word, class) {
                (None, CharClass::Whitespace) => {}
                (None, class) => word = Some(class),
                (Some(word), class) if word == class => {}
                _ => break,
            }
            here = there;
        }
        if word.is_some() { here } else { at }
    }

    /// The caret one character to the left, and what it went over. A row
    /// that does not go on in the next ends with a blank.
    fn left(&self, at: Caret) -> Option<(Caret, CharClass)> {
        if at.col > 0 {
            let col = at.col - 1;
            return Some((Caret { col, ..at }, self.class(at.line, col)));
        }
        let line = at.line - 1;
        if line < self.0.topmost_line().0 {
            return None;
        }
        if self.wraps(line) {
            let col = self.0.columns() - 1;
            return Some((Caret { line, col }, self.class(line, col)));
        }
        let col = self.end(line);
        Some((Caret { line, col }, CharClass::Whitespace))
    }

    fn right(&self, at: Caret) -> Option<(Caret, CharClass)> {
        let wraps = self.wraps(at.line);
        let end = if wraps {
            self.0.columns()
        } else {
            self.end(at.line)
        };
        if at.col < end {
            let there = Caret {
                col: at.col + 1,
                ..at
            };
            return Some((there, self.class(at.line, at.col)));
        }
        let line = at.line + 1;
        if line > self.0.bottommost_line().0 {
            return None;
        }
        if wraps {
            return Some((Caret { line, col: 1 }, self.class(line, 0)));
        }
        Some((Caret { line, col: 0 }, CharClass::Whitespace))
    }

    fn class(&self, line: i32, col: usize) -> CharClass {
        let row = &self.0.grid()[Line(line)];
        let cell = &row[Column(col)];
        // The second half of a wide character is that character.
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) && col > 0 {
            return classify_char(row[Column(col - 1)].c);
        }
        classify_char(cell.c)
    }

    fn wraps(&self, line: i32) -> bool {
        let last = Column(self.0.columns() - 1);
        self.0.grid()[Line(line)][last]
            .flags
            .contains(Flags::WRAPLINE)
    }

    /// The column after the last character of the row that is not blank.
    fn end(&self, line: i32) -> usize {
        (0..self.0.columns())
            .rev()
            .find(|&col| self.class(line, col) != CharClass::Whitespace)
            .map_or(0, |col| col + 1)
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;
    use crate::session::TermSize;

    const TAB: TabId = TabId(1);

    fn feed(term: &mut Term<VoidListener>, input: &str) {
        let mut parser: Processor = Processor::new();
        parser.advance(term, input.replace('\n', "\r\n").as_bytes());
    }

    fn term(input: &str) -> Term<VoidListener> {
        let size = TermSize { cols: 20, rows: 4 };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        feed(&mut term, input);
        term
    }

    /// Presses the keys and returns what is selected after each.
    fn press(
        term: &mut Term<VoidListener>,
        state: &mut Option<KeySelection>,
        keys: &[SelectStep],
    ) -> Vec<String> {
        let mut out = Vec::new();
        for &how in keys {
            *state = Some(KeySelection::extend(state.take(), TAB, term, how));
            out.push(term.selection_to_string().unwrap_or_default());
        }
        out
    }

    #[test]
    fn words_from_the_cursor_and_back() {
        use SelectStep::{WordLeft, WordRight};
        let mut t = term("$ git commit --amend");
        let mut state = None;
        let got = press(&mut t, &mut state, &[WordLeft; 4]);
        assert_eq!(
            got,
            ["amend", "--amend", "commit --amend", "git commit --amend"]
        );
        let got = press(&mut t, &mut state, &[WordRight; 3]);
        assert_eq!(got[0], " commit --amend");
        assert_eq!(got[2], "amend");
        // Back where it started: nothing, and on to the other side.
        assert_eq!(press(&mut t, &mut state, &[WordRight]), [""]);
        assert!(t.selection.is_none());
        assert_eq!(press(&mut t, &mut state, &[WordRight]), [""]);
        assert_eq!(press(&mut t, &mut state, &[WordLeft]), ["amend"]);
    }

    #[test]
    fn a_word_goes_on_in_the_next_row_only_if_it_wraps() {
        let mut t = term("one\n0123456789 abcdefghijklmnop");
        let mut state = None;
        let keys = [SelectStep::WordLeft; 3];
        let got = press(&mut t, &mut state, &keys);
        assert_eq!(got[0], "abcdefghijklmnop");
        assert_eq!(got[1], "0123456789 abcdefghijklmnop");
        assert_eq!(got[2], "one\n0123456789 abcdefghijklmnop");
    }

    #[test]
    fn rows_and_edges() {
        use SelectStep::{RowDown, RowEnd, RowStart, RowUp, ScreenBottom, ScreenTop};
        let mut t = term("alpha beta\ngamma delta\nepsilon");
        let mut state = None;
        assert_eq!(press(&mut t, &mut state, &[RowStart]), ["epsilon"]);
        let got = press(&mut t, &mut state, &[RowUp, RowUp, RowUp]);
        assert_eq!(got[0], "gamma delta\nepsilon");
        assert_eq!(got[1], "alpha beta\ngamma delta\nepsilon");
        assert_eq!(got[2], got[1]);
        let got = press(&mut t, &mut state, &[RowEnd, RowDown]);
        assert_eq!(got[0].trim_start(), "gamma delta\nepsilon");
        assert_eq!(got[1].trim_start(), "a\nepsilon");
        let mut state = None;
        t.selection = None;
        assert_eq!(
            press(&mut t, &mut state, &[ScreenTop]),
            ["alpha beta\ngamma delta\nepsilon"]
        );
        assert_eq!(press(&mut t, &mut state, &[ScreenBottom])[0].trim(), "");
    }

    #[test]
    fn it_follows_the_text_that_scrolls() {
        let mut t = term("alpha beta");
        let mut state = None;
        press(&mut t, &mut state, &[SelectStep::WordLeft]);
        feed(&mut t, "\n1\n2\n3\n4\n5");
        assert_eq!(t.selection_to_string().as_deref(), Some("beta"));
        let got = press(&mut t, &mut state, &[SelectStep::WordLeft]);
        assert_eq!(got, ["alpha beta"]);
        // It is above the screen.
        assert!(state.unwrap().scroll_to_show(&t) > 0);
        // Once cleared, the next one starts at the cursor.
        t.selection = None;
        let got = press(&mut t, &mut state, &[SelectStep::WordLeft]);
        assert_eq!(got, ["5"]);
    }

    #[test]
    fn it_extends_what_the_mouse_selected() {
        let mut t = term("alpha beta gamma");
        let mut mouse = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(0)),
            Side::Left,
        );
        mouse.update(Point::new(Line(0), Column(4)), Side::Right);
        t.selection = Some(mouse);
        let got = press(&mut t, &mut None, &[SelectStep::WordRight]);
        assert_eq!(got, ["alpha beta"]);
    }
}
