//! Absolute line numbers for shell marks.
//!
//! `alacritty_terminal` does not count the lines that scroll into the
//! history, and once the scrollback is full `history_size` stops changing.
//! [`LineTracker`] wraps `Term` as the vte `Handler`, forwards every call and
//! counts the lines each call pushes into the primary screen's history, so
//! `AbsLine = lines_to_history + cursor line` stays exact.
//!
//! The count mirrors `alacritty_terminal` 0.26: a line enters the history
//! when the grid scrolls up a region that starts at line 0 (linefeed at the
//! bottom of the region, autowrap, `CSI S`, `CSI M` on line 0) and when
//! `CSI 2 J` clears the primary screen (the content scrolls into the
//! history). `Term` keeps its scroll region private, so the tracker records
//! `set_scrolling_region` itself. Nothing is counted on the alternate
//! screen, which has no history.

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, GridCell};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::cursor_icon::CursorIcon;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
    KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, NamedPrivateMode,
    PrivateMode, Rgb, ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode,
};

use super::record::AbsLine;

/// Line counting state kept by the reader thread between reads.
#[derive(Debug, Default)]
pub struct LineCounter {
    /// Lines that entered the primary screen's history, ever.
    lines_to_history: u64,
    /// Scroll region `[start, end)` as `Term` has it; `None` = full screen.
    region: Option<(i32, i32)>,
    /// Grid size (columns, lines) and primary cursor line at the end of the
    /// last read: a resize in between resets the region and moves lines
    /// between the screen and the history.
    last: Option<((usize, usize), Option<i32>)>,
    /// The scrollback holds a restored session (SPEC 14) and no live command
    /// has finished yet: `CSI 3 J` (sent by `clear`/`cls`) is ignored so it
    /// does not wipe it.
    pub keep_history: bool,
}

impl LineCounter {
    pub fn lines_to_history(&self) -> u64 {
        self.lines_to_history
    }

    /// `lines_to_history` as it is for `term` now: a resize since the last
    /// read moved lines between the screen and the history, and the count
    /// only catches up at the next read (SPEC 14, the `session-store`
    /// thread reads the grid between reads).
    pub fn lines_to_history_now<T>(&self, term: &Term<T>) -> u64 {
        let dims = (term.columns(), term.screen_lines());
        match self.last {
            Some((last_dims, Some(before))) if last_dims != dims => {
                match primary_cursor_line(term) {
                    Some(now) => self
                        .lines_to_history
                        .saturating_add_signed(i64::from(before) - i64::from(now)),
                    None => self.lines_to_history,
                }
            }
            _ => self.lines_to_history,
        }
    }

    /// Synchronizes `lines_to_history` and resets the scroll region immediately
    /// after `Term::resize` so callers reading `CommandLog` do not observe a
    /// stale count before the next PTY read.
    pub fn sync_after_resize<T>(&mut self, term: &Term<T>) -> u64 {
        let dims = (term.columns(), term.screen_lines());
        let cursor = primary_cursor_line(term);
        if let Some((last_dims, last_line)) = self.last
            && last_dims != dims
        {
            // `Term::resize` resets the scroll region, and the reflow moves
            // lines between the screen and the history: the cursor keeps its
            // absolute line.
            self.region = None;
            if let (Some(before), Some(now)) = (last_line, cursor) {
                let moved = i64::from(before) - i64::from(now);
                self.lines_to_history = self.lines_to_history.saturating_add_signed(moved);
            }
        }
        self.last = Some((dims, cursor));
        self.lines_to_history
    }
}

/// `Term` as a vte `Handler` that counts the lines entering the history.
/// Built for each PTY read; every method forwards to `Term`.
pub struct LineTracker<'a, T> {
    term: &'a mut Term<T>,
    counter: &'a mut LineCounter,
}

impl<'a, T: EventListener> LineTracker<'a, T> {
    pub fn new(term: &'a mut Term<T>, counter: &'a mut LineCounter) -> Self {
        counter.sync_after_resize(term);
        Self { term, counter }
    }

    /// The terminal being fed.
    pub fn term(&self) -> &Term<T> {
        self.term
    }

    /// The cursor's absolute line.
    pub fn cursor_line(&self) -> AbsLine {
        let line = self.term.grid().cursor.point.line.0.max(0) as u64;
        AbsLine(self.counter.lines_to_history + line)
    }

    fn region(&self) -> (i32, i32) {
        self.counter
            .region
            .unwrap_or((0, self.term.screen_lines() as i32))
    }

    fn primary(&self) -> bool {
        !self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// `CSI ? 3 h` and `l` give the scroll region the whole screen.
    fn column_mode(&mut self, mode: PrivateMode) {
        if mode == PrivateMode::Named(NamedPrivateMode::ColumnMode) {
            self.counter.region = None;
        }
    }

    fn count(&mut self, lines: usize) {
        self.counter.lines_to_history += lines as u64;
    }

    /// A linefeed now would scroll the history: primary screen, region at
    /// the top, cursor on its last line.
    #[inline]
    fn linefeed_scrolls(&self) -> bool {
        let (start, end) = self.region();
        start == 0 && self.term.grid().cursor.point.line.0 + 1 == end && self.primary()
    }

    /// Lines `CSI 2 J` moves into the history: down to the last non-empty
    /// line, as `Grid::clear_viewport` computes it. Its backward search
    /// stops at the first history line, or at line 0 when there is no
    /// history: an empty screen without history still scrolls one line.
    fn lines_cleared_into_history(&self) -> usize {
        let grid = self.term.grid();
        let last_used = (0..grid.screen_lines()).rev().find(|&line| {
            grid[Line(line as i32)][..]
                .iter()
                .any(|cell| !cell.is_empty())
        });
        match last_used {
            Some(line) => line + 1,
            None if grid.history_size() == 0 => 1,
            None => 0,
        }
    }
}

impl<T> Drop for LineTracker<'_, T> {
    fn drop(&mut self) {
        let dims = (self.term.columns(), self.term.screen_lines());
        self.counter.last = Some((dims, primary_cursor_line(self.term)));
    }
}

/// The cursor line, if the primary screen is active.
fn primary_cursor_line<T>(term: &Term<T>) -> Option<i32> {
    (!term.mode().contains(TermMode::ALT_SCREEN)).then(|| term.grid().cursor.point.line.0)
}

impl<T: EventListener> Handler for LineTracker<'_, T> {
    #[inline]
    fn set_title(&mut self, title: Option<String>) {
        self.term.set_title(title);
    }

    #[inline]
    fn set_cursor_style(&mut self, style: Option<CursorStyle>) {
        self.term.set_cursor_style(style);
    }

    #[inline]
    fn set_cursor_shape(&mut self, shape: CursorShape) {
        self.term.set_cursor_shape(shape);
    }

    #[inline]
    fn input(&mut self, c: char) {
        // Autowrap scrolls only from the last column of the region's last
        // line; anywhere else this is one comparison per character.
        if !self.linefeed_scrolls() || !self.term.mode().contains(TermMode::LINE_WRAP) {
            self.term.input(c);
            return;
        }
        let cursor = &self.term.grid().cursor;
        let (column, needs_wrap) = (cursor.point.column, cursor.input_needs_wrap);
        let last_column = column.0 + 1 >= self.term.columns();
        self.term.input(c);
        if needs_wrap || last_column {
            // Without a wrap the cursor stays put waiting for the next
            // character (zero-width or narrow char at the last column);
            // after one it moved to the start of the new line.
            let cursor = &self.term.grid().cursor;
            if !(cursor.input_needs_wrap && cursor.point.column == column) {
                self.count(1);
            }
        }
    }

    #[inline]
    fn goto(&mut self, line: i32, col: usize) {
        self.term.goto(line, col);
    }

    #[inline]
    fn goto_line(&mut self, line: i32) {
        self.term.goto_line(line);
    }

    #[inline]
    fn goto_col(&mut self, col: usize) {
        self.term.goto_col(col);
    }

    #[inline]
    fn insert_blank(&mut self, count: usize) {
        self.term.insert_blank(count);
    }

    #[inline]
    fn move_up(&mut self, lines: usize) {
        self.term.move_up(lines);
    }

    #[inline]
    fn move_down(&mut self, lines: usize) {
        self.term.move_down(lines);
    }

    #[inline]
    fn identify_terminal(&mut self, intermediate: Option<char>) {
        self.term.identify_terminal(intermediate);
    }

    #[inline]
    fn device_status(&mut self, arg: usize) {
        self.term.device_status(arg);
    }

    #[inline]
    fn move_forward(&mut self, col: usize) {
        self.term.move_forward(col);
    }

    #[inline]
    fn move_backward(&mut self, col: usize) {
        self.term.move_backward(col);
    }

    #[inline]
    fn move_down_and_cr(&mut self, row: usize) {
        self.term.move_down_and_cr(row);
    }

    #[inline]
    fn move_up_and_cr(&mut self, row: usize) {
        self.term.move_up_and_cr(row);
    }

    #[inline]
    fn put_tab(&mut self, count: u16) {
        self.term.put_tab(count);
    }

    #[inline]
    fn backspace(&mut self) {
        self.term.backspace();
    }

    #[inline]
    fn carriage_return(&mut self) {
        self.term.carriage_return();
    }

    #[inline]
    fn linefeed(&mut self) {
        if self.linefeed_scrolls() {
            self.count(1);
        }
        self.term.linefeed();
    }

    #[inline]
    fn bell(&mut self) {
        self.term.bell();
    }

    #[inline]
    fn substitute(&mut self) {
        self.term.substitute();
    }

    #[inline]
    fn newline(&mut self) {
        if self.linefeed_scrolls() {
            self.count(1);
        }
        self.term.newline();
    }

    #[inline]
    fn set_horizontal_tabstop(&mut self) {
        self.term.set_horizontal_tabstop();
    }

    #[inline]
    fn scroll_up(&mut self, lines: usize) {
        let (start, end) = self.region();
        if start == 0 && self.primary() {
            self.count(lines.min(end.max(0) as usize));
        }
        self.term.scroll_up(lines);
    }

    #[inline]
    fn scroll_down(&mut self, lines: usize) {
        self.term.scroll_down(lines);
    }

    #[inline]
    fn insert_blank_lines(&mut self, lines: usize) {
        self.term.insert_blank_lines(lines);
    }

    #[inline]
    fn delete_lines(&mut self, lines: usize) {
        // Deleting from line 0 of a region at the top scrolls it up.
        let (start, end) = self.region();
        if start == 0 && self.term.grid().cursor.point.line.0 == 0 && self.primary() {
            let lines = lines.min(self.term.screen_lines()).min(end.max(0) as usize);
            self.count(lines);
        }
        self.term.delete_lines(lines);
    }

    #[inline]
    fn erase_chars(&mut self, count: usize) {
        self.term.erase_chars(count);
    }

    #[inline]
    fn delete_chars(&mut self, count: usize) {
        self.term.delete_chars(count);
    }

    #[inline]
    fn move_backward_tabs(&mut self, count: u16) {
        self.term.move_backward_tabs(count);
    }

    #[inline]
    fn move_forward_tabs(&mut self, count: u16) {
        self.term.move_forward_tabs(count);
    }

    #[inline]
    fn save_cursor_position(&mut self) {
        self.term.save_cursor_position();
    }

    #[inline]
    fn restore_cursor_position(&mut self) {
        self.term.restore_cursor_position();
    }

    #[inline]
    fn clear_line(&mut self, mode: LineClearMode) {
        self.term.clear_line(mode);
    }

    #[inline]
    fn clear_screen(&mut self, mode: ClearMode) {
        if matches!(mode, ClearMode::Saved) && self.counter.keep_history {
            log::debug!("CSI 3 J ignored: the scrollback holds the restored session");
            return;
        }
        // `CSI 3 J` drops the history but not the count: those lines are
        // evicted, not forgotten.
        if matches!(mode, ClearMode::All) && self.primary() {
            let lines = self.lines_cleared_into_history();
            self.count(lines);
        }
        self.term.clear_screen(mode);
    }

    #[inline]
    fn clear_tabs(&mut self, mode: TabulationClearMode) {
        self.term.clear_tabs(mode);
    }

    #[inline]
    fn set_tabs(&mut self, interval: u16) {
        self.term.set_tabs(interval);
    }

    #[inline]
    fn reset_state(&mut self) {
        // RIS drops the history (evicted, still counted) and the region.
        self.counter.region = None;
        self.term.reset_state();
    }

    #[inline]
    fn reverse_index(&mut self) {
        self.term.reverse_index();
    }

    #[inline]
    fn terminal_attribute(&mut self, attr: Attr) {
        self.term.terminal_attribute(attr);
    }

    #[inline]
    fn set_mode(&mut self, mode: Mode) {
        self.term.set_mode(mode);
    }

    #[inline]
    fn unset_mode(&mut self, mode: Mode) {
        self.term.unset_mode(mode);
    }

    #[inline]
    fn report_mode(&mut self, mode: Mode) {
        self.term.report_mode(mode);
    }

    #[inline]
    fn set_private_mode(&mut self, mode: PrivateMode) {
        self.column_mode(mode);
        self.term.set_private_mode(mode);
    }

    #[inline]
    fn unset_private_mode(&mut self, mode: PrivateMode) {
        self.column_mode(mode);
        self.term.unset_private_mode(mode);
    }

    #[inline]
    fn report_private_mode(&mut self, mode: PrivateMode) {
        self.term.report_private_mode(mode);
    }

    #[inline]
    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        // Same rules as `Term::set_scrolling_region`.
        let screen = self.term.screen_lines();
        let bottom = bottom.unwrap_or(screen);
        if top < bottom {
            let screen = screen as i32;
            let start = (top as i32 - 1).min(screen);
            let end = (bottom as i32).min(screen);
            self.counter.region = Some((start, end));
        }
        self.term.set_scrolling_region(top, Some(bottom));
    }

    #[inline]
    fn set_keypad_application_mode(&mut self) {
        self.term.set_keypad_application_mode();
    }

    #[inline]
    fn unset_keypad_application_mode(&mut self) {
        self.term.unset_keypad_application_mode();
    }

    #[inline]
    fn set_active_charset(&mut self, index: CharsetIndex) {
        self.term.set_active_charset(index);
    }

    #[inline]
    fn configure_charset(&mut self, index: CharsetIndex, charset: StandardCharset) {
        self.term.configure_charset(index, charset);
    }

    #[inline]
    fn set_color(&mut self, index: usize, color: Rgb) {
        self.term.set_color(index, color);
    }

    #[inline]
    fn dynamic_color_sequence(&mut self, prefix: String, index: usize, terminator: &str) {
        self.term.dynamic_color_sequence(prefix, index, terminator);
    }

    #[inline]
    fn reset_color(&mut self, index: usize) {
        self.term.reset_color(index);
    }

    #[inline]
    fn clipboard_store(&mut self, clipboard: u8, base64: &[u8]) {
        self.term.clipboard_store(clipboard, base64);
    }

    #[inline]
    fn clipboard_load(&mut self, clipboard: u8, terminator: &str) {
        self.term.clipboard_load(clipboard, terminator);
    }

    #[inline]
    fn decaln(&mut self) {
        self.term.decaln();
    }

    #[inline]
    fn push_title(&mut self) {
        self.term.push_title();
    }

    #[inline]
    fn pop_title(&mut self) {
        self.term.pop_title();
    }

    #[inline]
    fn text_area_size_pixels(&mut self) {
        self.term.text_area_size_pixels();
    }

    #[inline]
    fn text_area_size_chars(&mut self) {
        self.term.text_area_size_chars();
    }

    #[inline]
    fn set_hyperlink(&mut self, link: Option<Hyperlink>) {
        self.term.set_hyperlink(link);
    }

    #[inline]
    fn set_mouse_cursor_icon(&mut self, icon: CursorIcon) {
        self.term.set_mouse_cursor_icon(icon);
    }

    #[inline]
    fn report_keyboard_mode(&mut self) {
        self.term.report_keyboard_mode();
    }

    #[inline]
    fn push_keyboard_mode(&mut self, mode: KeyboardModes) {
        self.term.push_keyboard_mode(mode);
    }

    #[inline]
    fn pop_keyboard_modes(&mut self, to_pop: u16) {
        self.term.pop_keyboard_modes(to_pop);
    }

    #[inline]
    fn set_keyboard_mode(&mut self, mode: KeyboardModes, behavior: KeyboardModesApplyBehavior) {
        self.term.set_keyboard_mode(mode, behavior);
    }

    #[inline]
    fn set_modify_other_keys(&mut self, mode: ModifyOtherKeys) {
        self.term.set_modify_other_keys(mode);
    }

    #[inline]
    fn report_modify_other_keys(&mut self) {
        self.term.report_modify_other_keys();
    }

    #[inline]
    fn set_scp(&mut self, char_path: ScpCharPath, update_mode: ScpUpdateMode) {
        self.term.set_scp(char_path, update_mode);
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;
    use crate::session::TermSize;

    struct Fixture {
        term: Term<VoidListener>,
        counter: LineCounter,
        processor: Processor,
    }

    impl Fixture {
        fn new(rows: usize, scrollback: usize) -> Self {
            Self::sized(80, rows, scrollback)
        }

        fn sized(cols: usize, rows: usize, scrollback: usize) -> Self {
            let config = Config {
                scrolling_history: scrollback,
                ..Config::default()
            };
            Self {
                term: Term::new(config, &TermSize { cols, rows }, VoidListener),
                counter: LineCounter::default(),
                processor: Processor::new(),
            }
        }

        fn feed(&mut self, bytes: &[u8]) {
            let mut tracker = LineTracker::new(&mut self.term, &mut self.counter);
            self.processor.advance(&mut tracker, bytes);
        }

        fn count(&self) -> u64 {
            self.counter.lines_to_history()
        }

        fn history(&self) -> u64 {
            self.term.grid().history_size() as u64
        }

        fn resize(&mut self, rows: usize) {
            let cols = self.term.columns();
            self.term.resize(TermSize { cols, rows });
        }
    }

    /// `n` numbered lines separated by CRLF, without a trailing one.
    fn lines(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\r\n")
            .into_bytes()
    }

    #[test]
    fn hundred_lines_on_24_rows() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(&lines(100));
        assert_eq!(f.count(), 76);
        assert_eq!(f.history(), 76);
        let tracker = LineTracker::new(&mut f.term, &mut f.counter);
        assert_eq!(tracker.cursor_line(), AbsLine(76 + 23));
    }

    #[test]
    fn count_stays_exact_with_full_scrollback() {
        let mut f = Fixture::new(24, 10);
        f.feed(&lines(100));
        assert_eq!(f.count(), 76);
        f.feed(b"\r\n");
        f.feed(&lines(50));
        assert_eq!(f.count(), 76 + 50);
        assert_eq!(f.history(), 10);
    }

    #[test]
    fn region_below_the_top_does_not_count() {
        let mut f = Fixture::new(24, 10_000);
        // Region lines 5..10; DECSTBM homes the cursor, move into the region.
        f.feed(b"\x1b[5;10r\x1b[7;1H");
        f.feed(&lines(30));
        assert_eq!(f.count(), 0);
        assert_eq!(f.history(), 0);
        // Reset the region: full screen again.
        f.feed(b"\x1b[r\x1b[24;1H\r\n\r\n");
        assert_eq!(f.count(), 2);
    }

    #[test]
    fn region_at_the_top_counts() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(b"\x1b[1;10r\x1b[10;1H");
        f.feed(b"\n\n\n");
        assert_eq!(f.count(), 3);
        assert_eq!(f.history(), 3);
    }

    #[test]
    fn alternate_screen_does_not_count() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(b"\x1b[?1049h");
        f.feed(&lines(200));
        f.feed(b"\x1b[5S\x1b[2J");
        assert_eq!(f.count(), 0);
        f.feed(b"\x1b[?1049l");
        assert_eq!(f.history(), 0);
    }

    #[test]
    fn clearing_the_history_keeps_the_count() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(&lines(100));
        f.feed(b"\x1b[3J");
        assert_eq!(f.history(), 0);
        assert_eq!(f.count(), 76);
        f.feed(b"\r\nx");
        assert_eq!(f.count(), 77);
    }

    #[test]
    fn reset_keeps_the_count() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(&lines(100));
        f.feed(b"\x1bc");
        assert_eq!(f.count(), 76);
        assert_eq!(f.history(), 0);
    }

    /// Each sequence must push exactly as many lines into the history as
    /// the tracker counts (scrollback large enough to see them all).
    #[test]
    fn count_matches_history_growth() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("lf", lines(60)),
            ("ind/nel", [lines(30), b"\x1bD\x1bD\x1bE".to_vec()].concat()),
            ("csi S", [lines(10), b"\x1b[3S".to_vec()].concat()),
            ("csi S big", [lines(10), b"\x1b[100S".to_vec()].concat()),
            ("csi S region", b"\x1b[1;5r\x1b[2S".to_vec()),
            ("csi M top", [lines(30), b"\x1b[H\x1b[2M".to_vec()].concat()),
            (
                "csi M middle",
                [lines(30), b"\x1b[5H\x1b[2M".to_vec()].concat(),
            ),
            ("clear", [lines(10), b"\x1b[2J".to_vec()].concat()),
            ("clear empty", b"\x1b[2J".to_vec()),
            (
                "clear twice",
                [lines(40), b"\x1b[2J\x1b[2J".to_vec()].concat(),
            ),
            ("clear full", [lines(40), b"\x1b[2J".to_vec()].concat()),
            (
                "column mode",
                [b"\x1b[5;10r\x1b[?3h\x1b[24;1H".to_vec(), lines(30)].concat(),
            ),
            ("wrap", "x".repeat(80 * 40).into_bytes()),
            ("wrap wide", "界".repeat(40 * 30).into_bytes()),
            (
                "wrap combining",
                [
                    lines(23),
                    "\r\n".into(),
                    "x".repeat(80).into_bytes(),
                    "\u{301}".into(),
                ]
                .concat(),
            ),
            (
                "no wrap mode",
                [
                    b"\x1b[?7l".to_vec(),
                    lines(23),
                    "x".repeat(200).into_bytes(),
                ]
                .concat(),
            ),
            ("ri", [lines(30), b"\x1b[H\x1bM\x1bM".to_vec()].concat()),
            ("csi T", [lines(30), b"\x1b[3T".to_vec()].concat()),
        ];
        for (name, bytes) in cases {
            let mut f = Fixture::new(24, 10_000);
            f.feed(&bytes);
            assert_eq!(f.count(), f.history(), "{name}");
        }
    }

    #[test]
    fn split_reads_count_the_same() {
        let bytes = [
            lines(50),
            b"\x1b[1;10r\x1b[10H\n\n\x1b[r\x1b[2J".to_vec(),
            "y".repeat(500).into_bytes(),
        ]
        .concat();
        let mut whole = Fixture::new(24, 10_000);
        whole.feed(&bytes);
        let mut split = Fixture::new(24, 10_000);
        for chunk in bytes.chunks(7) {
            split.feed(chunk);
        }
        assert_eq!(whole.count(), split.count());
        assert_eq!(whole.count(), whole.history());
    }

    #[test]
    fn resize_keeps_the_cursor_absolute_line() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(&lines(100));
        let before = LineTracker::new(&mut f.term, &mut f.counter).cursor_line();
        f.resize(10);
        let shrunk = LineTracker::new(&mut f.term, &mut f.counter).cursor_line();
        assert_eq!(shrunk, before);
        assert_eq!(f.count(), f.history());
        f.resize(30);
        let grown = LineTracker::new(&mut f.term, &mut f.counter).cursor_line();
        assert_eq!(grown, before);
        assert_eq!(f.count(), f.history());
    }

    #[test]
    fn resize_resets_the_scroll_region() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(b"\x1b[5;10r");
        f.resize(20);
        f.feed(&lines(40));
        assert_eq!(f.count(), f.history());
        assert!(f.count() > 0);
    }

    #[test]
    fn sync_after_resize_updates_immediately_without_double_counting() {
        let mut f = Fixture::new(24, 10_000);
        f.feed(&lines(100));
        let before_cursor = LineTracker::new(&mut f.term, &mut f.counter).cursor_line();
        f.resize(10);
        // Immediate sync matches history before any subsequent PTY read.
        let synced = f.counter.sync_after_resize(&f.term);
        assert_eq!(synced, f.history());
        // The next LineTracker::new must not double-count the resize.
        let after_cursor = LineTracker::new(&mut f.term, &mut f.counter).cursor_line();
        assert_eq!(after_cursor, before_cursor);
        assert_eq!(f.count(), f.history());
    }
}
