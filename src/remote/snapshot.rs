//! A terminal as escape sequences: history, screen, cursor and modes
//! (SPEC 29). Fed to an empty terminal of the same size it reproduces the
//! grid.

use std::fmt::Write as _;
use std::sync::Arc;

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};

use super::tap::{Capture, Captured, RemoteTap};
use crate::restore::snapshot::{line_to_ansi, push_row, style_to_ansi};

/// History lines of a snapshot.
pub const HISTORY_LINES: usize = 1_000;

/// A session's grid and tap, for the `remote-write` thread.
pub struct TermCapture<T> {
    pub term: Arc<FairMutex<Term<T>>>,
    pub tap: Arc<RemoteTap>,
}

impl<T: Send> Capture for TermCapture<T> {
    fn capture(&self, then: &mut dyn FnMut(Captured)) {
        let term = self.term.lock();
        then(serialize(&term));
    }

    fn tap(&self) -> &Arc<RemoteTap> {
        &self.tap
    }
}

fn row<T>(term: &Term<T>, line: i32) -> Vec<Cell> {
    let row = &term.grid()[Line(line)];
    (0..term.columns())
        .map(|c| row[Column(c)].clone())
        .collect()
}

fn blank(row: &[Cell]) -> bool {
    row.iter().all(|c| {
        c.c == ' ' && c.flags.difference(Flags::WRAPLINE).is_empty() && c.bg == Cell::default().bg
    })
}

/// Writes the rows `first..rows`, wrapped ones joined so they wrap again.
fn write_rows<T>(term: &Term<T>, first: i32, out: &mut String) {
    let last = term.screen_lines() as i32 - 1;
    let mut line = Vec::new();
    for i in first..=last {
        let cells = row(term, i);
        // A wrap into an empty row would not be reproduced by its text.
        let wraps = push_row(&mut line, &cells) && i < last && !blank(&row(term, i + 1));
        if !wraps {
            line_to_ansi(&line, out);
            line.clear();
            if i < last {
                out.push_str("\r\n");
            }
        }
    }
}

pub fn serialize<T>(term: &Term<T>) -> Captured {
    let mode = *term.mode();
    let alt_screen = mode.contains(TermMode::ALT_SCREEN);
    let (cols, rows) = (term.columns(), term.screen_lines());
    // RIS: whatever the phone showed before goes away.
    let mut out = String::from("\x1bc");
    if alt_screen {
        out.push_str("\x1b[?1049h\x1b[H");
    }
    // The alternate screen has no history of its own.
    let history = term.grid().history_size().min(HISTORY_LINES);
    write_rows(term, -(history as i32), &mut out);

    let cursor = &term.grid().cursor;
    let (line, column) = (cursor.point.line.0.max(0), cursor.point.column.0);
    let _ = write!(out, "\x1b[{};{}H", line + 1, column + 1);
    // At the right edge with a wrap pending: print the last cell again.
    if cursor.input_needs_wrap {
        let cell = &term.grid()[Line(line)][Column(column)];
        if cell.c != ' ' && !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            style_to_ansi(cell, &mut out);
            out.push(cell.c);
        }
    }
    style_to_ansi(&cursor.template, &mut out);
    for (flag, sequence) in [
        (TermMode::APP_CURSOR, "\x1b[?1h"),
        (TermMode::APP_KEYPAD, "\x1b="),
        (TermMode::BRACKETED_PASTE, "\x1b[?2004h"),
        (TermMode::INSERT, "\x1b[4h"),
    ] {
        if mode.contains(flag) {
            out.push_str(sequence);
        }
    }
    if !mode.contains(TermMode::LINE_WRAP) {
        out.push_str("\x1b[?7l");
    }
    if !mode.contains(TermMode::SHOW_CURSOR) {
        out.push_str("\x1b[?25l");
    }
    Captured {
        cols,
        rows,
        alt_screen,
        bytes: out.into_bytes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::TermSize;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    const SIZE: TermSize = TermSize { cols: 20, rows: 6 };

    fn term() -> (Term<VoidListener>, Processor) {
        (
            Term::new(Config::default(), &SIZE, VoidListener),
            Processor::new(),
        )
    }

    fn grid(term: &Term<VoidListener>) -> Vec<Vec<(char, String, Flags)>> {
        let history = term.grid().history_size() as i32;
        (-history..SIZE.rows as i32)
            .map(|i| {
                row(term, i)
                    .into_iter()
                    .map(|c| (c.c, format!("{:?}{:?}", c.fg, c.bg), c.flags))
                    .collect()
            })
            .collect()
    }

    /// The snapshot of `before`, then `after` as live data, gives the same
    /// terminal as the original.
    fn reproduces(before: &str, after: &str) {
        let (mut original, mut parser) = term();
        parser.advance(&mut original, before.as_bytes());
        let captured = serialize(&original);
        let (mut copy, mut other) = term();
        other.advance(&mut copy, &captured.bytes);
        parser.advance(&mut original, after.as_bytes());
        other.advance(&mut copy, after.as_bytes());
        assert_eq!(grid(&copy), grid(&original), "{before:?}");
        assert_eq!(copy.grid().cursor.point, original.grid().cursor.point);
        assert_eq!(*copy.mode(), *original.mode());
    }

    #[test]
    fn screen_history_colors_and_wrapping() {
        reproduces("one\r\ntwo\r\n$ ", "ls\r\nfile\r\n$ ");
        let long: String = (0..30)
            .map(|i| format!("\x1b[3{}mline {i}\x1b[0m\r\n", i % 8))
            .collect();
        reproduces(&long, "after\r\n");
        reproduces(&"abcdefghij".repeat(5), "xyz");
        reproduces("\x1b[41mred", " still red\r\nnext");
        reproduces("wide 漢字 ok\r\n", "é\r\n");
        reproduces(&"x".repeat(20), "y");
    }

    #[test]
    fn alternate_screen_and_modes() {
        reproduces(
            "shell\r\n\x1b[?1049h\x1b[H\x1b[2J\x1b[?1h\x1b[?2004h\x1b[3;5Hmenu\x1b[?25l",
            "\x1b[4;5Hmore",
        );
    }

    #[test]
    fn history_is_limited() {
        let (mut original, mut parser) = term();
        let text: String = (0..1_500).map(|i| format!("{i}\r\n")).collect();
        parser.advance(&mut original, text.as_bytes());
        let captured = serialize(&original);
        let (mut copy, mut other) = term();
        other.advance(&mut copy, &captured.bytes);
        assert_eq!(copy.grid().history_size(), HISTORY_LINES);
    }
}
