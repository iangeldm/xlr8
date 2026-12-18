//! Output snapshot (SPEC 14): each logical line of the main screen becomes
//! text with SGR colors and attributes and OSC 8 links, so feeding the saved
//! `.ansi` file to a new `Term` reproduces the same cells.
//!
//! Lines split by wrapping are joined into one logical line (the new `Term`
//! wraps them again at its own width). Lines already in the scrollback do
//! not change until a resize reflows them, so [`TabOutputCache`] keeps the
//! converted lines and only the new ones are converted.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Arc;

use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use crate::shell::record::AbsLine;

/// One logical line already converted to text with SGR and OSC 8.
pub type AnsiLine = Arc<str>;

/// Converted lines of one tab.
#[derive(Debug, Clone)]
pub struct TabOutputCache {
    /// Physical line where the first cached logical line starts.
    pub first_abs: AbsLine,
    /// Physical line after the last cached logical line: where the next
    /// conversion starts.
    pub end_abs: AbsLine,
    /// At most `max_lines_per_tab`.
    pub lines: VecDeque<AnsiLine>,
    /// Physical line where each cached logical line starts (same length
    /// as `lines`): maps block ranges to lines of the `.ansi` file.
    pub starts: VecDeque<AbsLine>,
    /// Width the lines were taken at; a resize (reflow) empties the cache.
    pub columns: usize,
}

impl TabOutputCache {
    pub fn new(columns: usize) -> Self {
        Self {
            first_abs: AbsLine(0),
            end_abs: AbsLine(0),
            lines: VecDeque::new(),
            starts: VecDeque::new(),
            columns,
        }
    }

    /// Empties the cache: the grid was reflowed to `columns`.
    pub fn invalidate(&mut self, columns: usize) {
        *self = Self::new(columns);
    }

    /// Appends the logical line that starts at `start` and ends before
    /// `end` (physical lines), keeping at most `max` lines.
    pub fn push(&mut self, start: AbsLine, end: AbsLine, line: AnsiLine, max: usize) {
        self.lines.push_back(line);
        self.starts.push_back(start);
        self.end_abs = end;
        while self.lines.len() > max {
            self.lines.pop_front();
            self.starts.pop_front();
        }
        self.first_abs = self.starts.front().copied().unwrap_or(end);
    }
}

/// Appends the cells of one physical row to the logical line `line`.
/// Returns `true` when the row wraps into the next one (the logical line
/// continues).
pub fn push_row(line: &mut Vec<Cell>, row: &[Cell]) -> bool {
    line.extend_from_slice(row);
    row.last()
        .is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE))
}

/// The main screen of `term` (scrollback and screen) as the text of a
/// `.ansi` file: one logical line per CRLF, the last `max_lines` of them,
/// trailing blank lines dropped. Empty on the alternate screen. Kept when a
/// terminal closes, for «Reopen Closed Terminal» (v0.17.0).
pub fn term_text<T>(term: &alacritty_terminal::Term<T>, max_lines: usize) -> String {
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line};
    use alacritty_terminal::term::TermMode;
    if term.mode().contains(TermMode::ALT_SCREEN) || max_lines == 0 {
        return String::new();
    }
    let grid = term.grid();
    let columns = grid.columns();
    let top = -(grid.history_size() as i32);
    let bottom = grid.screen_lines() as i32;
    let mut lines: VecDeque<String> = VecDeque::new();
    let mut logical: Vec<Cell> = Vec::new();
    for y in top..bottom {
        let row = &grid[Line(y)];
        let wraps = push_row(&mut logical, &row[..Column(columns)]);
        if wraps && y + 1 < bottom {
            continue;
        }
        let mut text = String::new();
        line_to_ansi(&logical, &mut text);
        logical.clear();
        lines.push_back(text);
        if lines.len() > max_lines {
            lines.pop_front();
        }
    }
    while lines.back().is_some_and(|l| is_blank_ansi(l)) {
        lines.pop_back();
    }
    let mut out = String::new();
    for line in lines {
        out.push_str(&line);
        out.push_str(CRLF);
    }
    out
}

/// Line break of the `.ansi` format.
const CRLF: &str = "\r\n";

/// A converted line that shows nothing (only resets).
fn is_blank_ansi(line: &str) -> bool {
    line.is_empty() || line == "\x1b[0m"
}

/// Flags written as SGR attributes.
const STYLE_FLAGS: Flags = Flags::BOLD
    .union(Flags::ITALIC)
    .union(Flags::DIM)
    .union(Flags::UNDERLINE)
    .union(Flags::DOUBLE_UNDERLINE)
    .union(Flags::UNDERCURL)
    .union(Flags::DOTTED_UNDERLINE)
    .union(Flags::DASHED_UNDERLINE)
    .union(Flags::INVERSE)
    .union(Flags::HIDDEN)
    .union(Flags::STRIKEOUT);

#[derive(Clone, PartialEq)]
struct Style {
    fg: Color,
    bg: Color,
    flags: Flags,
    underline: Option<Color>,
}

impl Style {
    const DEFAULT: Style = Style {
        fg: Color::Named(NamedColor::Foreground),
        bg: Color::Named(NamedColor::Background),
        flags: Flags::empty(),
        underline: None,
    };

    fn of(cell: &Cell) -> Style {
        Style {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags & STYLE_FLAGS,
            underline: cell.underline_color(),
        }
    }

    /// `ESC [ 0 ; … m`: a full reset followed by every attribute, so the
    /// result never depends on the previous style.
    fn write(&self, out: &mut String) {
        out.push_str("\x1b[0");
        let f = self.flags;
        for (flag, code) in [
            (Flags::BOLD, "1"),
            (Flags::DIM, "2"),
            (Flags::ITALIC, "3"),
            (Flags::UNDERLINE, "4"),
            (Flags::DOUBLE_UNDERLINE, "4:2"),
            (Flags::UNDERCURL, "4:3"),
            (Flags::DOTTED_UNDERLINE, "4:4"),
            (Flags::DASHED_UNDERLINE, "4:5"),
            (Flags::INVERSE, "7"),
            (Flags::HIDDEN, "8"),
            (Flags::STRIKEOUT, "9"),
        ] {
            if f.contains(flag) {
                out.push(';');
                out.push_str(code);
            }
        }
        write_color(out, self.fg, 30, 90, 38);
        write_color(out, self.bg, 40, 100, 48);
        match self.underline {
            Some(Color::Indexed(n)) => {
                let _ = write!(out, ";58;5;{n}");
            }
            Some(Color::Spec(rgb)) => {
                let _ = write!(out, ";58;2;{};{};{}", rgb.r, rgb.g, rgb.b);
            }
            Some(Color::Named(_)) | None => {}
        }
        out.push('m');
    }
}

/// The 16 named colors as `30–37`/`90–97` (or the background's), indexed
/// colors as `38;5;N`, RGB as `38;2;R;G;B`. The default color is not
/// written.
fn write_color(out: &mut String, color: Color, base: u8, bright: u8, extended: u8) {
    match color {
        Color::Named(named) => {
            let index = match named {
                NamedColor::DimBlack => 0,
                NamedColor::DimRed => 1,
                NamedColor::DimGreen => 2,
                NamedColor::DimYellow => 3,
                NamedColor::DimBlue => 4,
                NamedColor::DimMagenta => 5,
                NamedColor::DimCyan => 6,
                NamedColor::DimWhite => 7,
                n if (n as usize) < 16 => n as u8,
                // Foreground, Background, Cursor, BrightForeground,
                // DimForeground: the default.
                _ => return,
            };
            let code = if index < 8 {
                base + index
            } else {
                bright + index - 8
            };
            let _ = write!(out, ";{code}");
        }
        Color::Indexed(n) => {
            let _ = write!(out, ";{extended};5;{n}");
        }
        Color::Spec(rgb) => {
            let _ = write!(out, ";{extended};2;{};{};{}", rgb.r, rgb.g, rgb.b);
        }
    }
}

/// `true` for a cell a new `Term` would hold anyway at the end of a line.
fn is_blank(cell: &Cell) -> bool {
    cell.c == ' '
        && cell.fg == Color::Named(NamedColor::Foreground)
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell.flags.intersects(STYLE_FLAGS)
        && cell.underline_color().is_none()
        && cell.hyperlink().is_none()
        && cell.zerowidth().is_none()
}

/// OSC 8 parameters cannot hold control characters, and `;` or `:` would
/// split the id.
fn clean(text: &str, extra: &[char]) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !extra.contains(c))
        .collect()
}

fn write_link(out: &mut String, link: Option<&Hyperlink>) {
    match link {
        Some(link) => {
            let _ = write!(
                out,
                "\x1b]8;id={};{}\x1b\\",
                clean(link.id(), &[';', ':']),
                clean(link.uri(), &[])
            );
        }
        None => out.push_str("\x1b]8;;\x1b\\"),
    }
}

/// The SGR sequence for `cell`'s style, from a full reset (SPEC 29: the
/// cursor's style in a remote snapshot).
pub fn style_to_ansi(cell: &Cell, out: &mut String) {
    Style::of(cell).write(out);
}

/// Appends the logical line `cells` (its physical rows joined) to `out`:
/// SGR only where the style changes, OSC 8 around links, wide characters
/// once, trailing blank cells dropped, and `ESC [ 0 m` at the end. No line
/// break is written.
pub fn line_to_ansi(cells: &[Cell], out: &mut String) {
    let end = cells
        .iter()
        .rposition(|c| !is_blank(c))
        .map_or(0, |i| i + 1);
    let mut style = Style::DEFAULT;
    let mut link: Option<Hyperlink> = None;
    for cell in &cells[..end] {
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let cell_style = Style::of(cell);
        if cell_style != style {
            cell_style.write(out);
            style = cell_style;
        }
        let cell_link = cell.hyperlink();
        if cell_link != link {
            write_link(out, cell_link.as_ref());
            link = cell_link;
        }
        out.push(if cell.c.is_control() { ' ' } else { cell.c });
        if let Some(marks) = cell.zerowidth() {
            out.extend(marks.iter().filter(|c| !c.is_control()));
        }
    }
    if link.is_some() {
        write_link(out, None);
    }
    out.push_str("\x1b[0m");
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::Term;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    use crate::session::TermSize;

    const COLS: usize = 20;
    const ROWS: usize = 16;

    fn term(input: &[u8]) -> Term<VoidListener> {
        let mut term = Term::new(
            Config::default(),
            &TermSize {
                cols: COLS,
                rows: ROWS,
            },
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, input);
        term
    }

    fn row(term: &Term<VoidListener>, line: usize) -> Vec<Cell> {
        let row = &term.grid()[Line(line as i32)];
        (0..term.columns())
            .map(|c| row[Column(c)].clone())
            .collect()
    }

    /// Logical lines of the screen, wrapped rows joined.
    fn logical_lines(term: &Term<VoidListener>) -> Vec<Vec<Cell>> {
        let mut lines = Vec::new();
        let mut line = Vec::new();
        for i in 0..term.screen_lines() {
            if !push_row(&mut line, &row(term, i)) {
                lines.push(std::mem::take(&mut line));
            }
        }
        lines
    }

    fn snapshot(term: &Term<VoidListener>) -> String {
        let mut out = String::new();
        for (i, line) in logical_lines(term).iter().enumerate() {
            if i > 0 {
                out.push_str("\r\n");
            }
            line_to_ansi(line, &mut out);
        }
        out
    }

    fn one_line(input: &str) -> String {
        let term = term(input.as_bytes());
        let mut out = String::new();
        line_to_ansi(&logical_lines(&term)[0], &mut out);
        out
    }

    #[test]
    fn sgr_only_when_the_style_changes() {
        assert_eq!(one_line("plain"), "plain\x1b[0m");
        assert_eq!(
            one_line("a\x1b[1;31mbc\x1b[0md"),
            "a\x1b[0;1;31mbc\x1b[0md\x1b[0m"
        );
        assert_eq!(
            one_line("\x1b[38;5;208mx\x1b[48;2;1;2;3my"),
            "\x1b[0;38;5;208mx\x1b[0;38;5;208;48;2;1;2;3my\x1b[0m"
        );
        assert_eq!(one_line("\x1b[94;101mz"), "\x1b[0;94;101mz\x1b[0m");
    }

    #[test]
    fn trailing_blanks_are_dropped_but_styled_ones_kept() {
        assert_eq!(one_line("ab   "), "ab\x1b[0m");
        assert_eq!(one_line("ab\x1b[41m  "), "ab\x1b[0;41m  \x1b[0m");
        assert_eq!(one_line(""), "\x1b[0m");
    }

    #[test]
    fn wide_characters_once_and_links_closed() {
        assert_eq!(one_line("日本"), "日本\x1b[0m");
        let out = one_line("\x1b]8;id=k;https://a.b/\x1b\\go\x1b]8;;\x1b\\!");
        assert_eq!(
            out,
            "\x1b]8;id=k;https://a.b/\x1b\\go\x1b]8;;\x1b\\!\x1b[0m"
        );
    }

    #[test]
    fn wrapped_rows_are_one_logical_line() {
        let long = "0123456789".repeat(5);
        let term = term(long.as_bytes());
        let lines = logical_lines(&term);
        let mut out = String::new();
        line_to_ansi(&lines[0], &mut out);
        assert_eq!(out, format!("{long}\x1b[0m"));
    }

    #[test]
    fn feeding_the_snapshot_to_a_new_term_gives_the_same_cells() {
        let input = concat!(
            "plain text\r\n",
            "\x1b[1mbold\x1b[22m \x1b[3mitalic\x1b[23m \x1b[4munder\x1b[24m\r\n",
            "\x1b[7minv\x1b[27m \x1b[9mstrike\x1b[29m \x1b[2mdim\x1b[22m \x1b[8mhid\x1b[28m\r\n",
            "\x1b[4:2mdbl\x1b[4:3mcurl\x1b[4:4mdot\x1b[4:5mdash\x1b[24m\r\n",
            "\x1b[31mred\x1b[92mgreen\x1b[38;5;200mix\x1b[38;2;10;20;30mrgb\x1b[39m\r\n",
            "\x1b[44mblue bg\x1b[49m \x1b[48;5;17mix\x1b[48;2;9;8;7mrgb\x1b[0m\r\n",
            "\x1b[4;58;5;196mul color\x1b[58;2;1;2;3mrgb\x1b[0m\r\n",
            "wide: 日本語 ok\r\n",
            "\x1b]8;id=x;https://example.com/a\x1b\\link\x1b]8;;\x1b\\ ",
            "\x1b]8;;file:///tmp/f\x1b\\auto\x1b]8;;\x1b\\\r\n",
            "e\u{301}cole combining\r\n",
            "a line long enough to wrap over two rows\r\n",
            "123456789012345678日x\r\n",
            "\x1b[41mbg to the end     \x1b[0m\r\n",
            "last",
        );
        let source = term(input.as_bytes());
        let restored = term(snapshot(&source).as_bytes());
        for i in 0..ROWS {
            assert_eq!(row(&restored, i), row(&source, i), "row {i}");
        }
    }

    #[test]
    fn cache_keeps_at_most_max_lines_and_resets_on_resize() {
        let mut cache = TabOutputCache::new(80);
        // Line `i` takes two physical lines (it wrapped once).
        for i in 0..5u64 {
            cache.push(
                AbsLine(i * 2),
                AbsLine(i * 2 + 2),
                Arc::from(format!("{i}")),
                3,
            );
        }
        let lines: Vec<&str> = cache.lines.iter().map(|l| &**l).collect();
        assert_eq!(lines, ["2", "3", "4"]);
        assert_eq!(cache.first_abs, AbsLine(4));
        assert_eq!(cache.starts, [AbsLine(4), AbsLine(6), AbsLine(8)]);
        assert_eq!(cache.end_abs, AbsLine(10));
        cache.invalidate(100);
        assert!(cache.lines.is_empty());
        assert_eq!(cache.columns, 100);
        assert_eq!(cache.end_abs, AbsLine(0));
    }
}
