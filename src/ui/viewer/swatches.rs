//! The color swatches of the code editor (SPEC 40): which colors each line on
//! screen has, and the two columns each one takes before its value.
//!
//! A column of text and the column it is drawn at differ only here:
//! [`drawn`], [`edge`] and [`undrawn`] translate, for the drawing, the cursor,
//! the clicks and the word wrap alike.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::FileView;
use crate::files::colors::{self, ColorFormat, ColorSpan, CssVariables};
use crate::lsp::protocol::LspRange;
use crate::lsp::utf16::utf16_to_byte_col;
use crate::ui::layout::Rect;
use crate::ui::widgets::Painter;

/// Columns a swatch takes.
pub const COLUMNS: usize = 2;
/// Lines read backwards to know whether a line is inside `<style>`.
const STYLE_LOOKBACK: usize = 2_000;
/// Pause in the typing before the variables are read again.
const VARIABLES_PAUSE: Duration = Duration::from_millis(200);
/// And before the server is asked for its colors.
const SERVER_PAUSE: Duration = Duration::from_millis(300);

/// Where text column `col` is drawn, after the swatch that starts at it.
/// `starts` are the text columns of the line's colors, in order.
pub fn drawn(starts: &[usize], col: usize) -> usize {
    col + COLUMNS * starts.partition_point(|&s| s <= col)
}

/// Where what goes before text column `col` ends: before the swatch that
/// starts at it.
pub fn edge(starts: &[usize], col: usize) -> usize {
    col + COLUMNS * starts.partition_point(|&s| s < col)
}

/// The text column drawn at `at`; a swatch belongs to the value after it.
pub fn undrawn(starts: &[usize], at: usize) -> usize {
    let mut taken = 0;
    for &start in starts {
        if at < start + taken {
            break;
        }
        if at < start + taken + COLUMNS {
            return start;
        }
        taken += COLUMNS;
    }
    at - taken
}

/// The colors of a line and their text columns.
#[derive(Debug, Clone, Default)]
pub struct LineColors {
    pub colors: Vec<ColorSpan>,
    pub starts: Vec<usize>,
}

/// The colors of the lines on screen, until the text or its highlighting
/// change.
#[derive(Debug, Default)]
pub struct Swatches {
    /// `code_editor.color_swatches`, as last drawn.
    on: bool,
    tab: usize,
    key: (u64, u64),
    pub lines: HashMap<usize, LineColors>,
    variables: Arc<CssVariables>,
    /// The colors of the server and their text, by line.
    server: HashMap<usize, Vec<(ColorSpan, String)>>,
    /// The text version the requests below are for.
    asked: Option<u64>,
    variables_due: Option<Instant>,
    server_due: Option<Instant>,
}

/// What [`FileView::colors_tick`] wants asked now, and when to come back.
#[derive(Debug, Default)]
pub struct ColorsTick {
    pub variables: bool,
    pub server: bool,
    pub next: Option<Instant>,
}

/// How the colors of a file are written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Css,
    /// Markup with style sheets inside.
    Blocks,
    Strings,
}

impl FileView {
    pub fn shows_swatches(&self) -> bool {
        self.swatches.on && self.buffer.is_some() && !self.hidden_values
    }

    /// Takes the option and the tab width the next columns count with.
    pub fn set_swatches(&mut self, on: bool, tab: usize) {
        if (self.swatches.on, self.swatches.tab) != (on, tab) {
            self.swatches = Swatches {
                on,
                tab,
                ..Swatches::default()
            };
        }
    }

    fn color_scope(&self) -> Option<Scope> {
        let ext = self.path.extension()?.to_str()?.to_ascii_lowercase();
        if colors::is_style_sheet(&ext) {
            Some(Scope::Css)
        } else if colors::has_style_blocks(&ext) {
            Some(Scope::Blocks)
        } else {
            // `.jsx` has no grammar, but it is code.
            (!self.highlight.plain || ext == "jsx").then_some(Scope::Strings)
        }
    }

    /// Whether `line` is inside a `<style>`.
    fn in_style(&self, line: usize) -> bool {
        let first = line.saturating_sub(STYLE_LOOKBACK);
        let tag = (first..line)
            .rev()
            .find_map(|i| style_after(self.line_str(i)));
        tag.unwrap_or(false)
    }

    /// The colors of `line`. Without `strict`, before its highlighting is
    /// known too.
    fn colors_of(&self, scope: Scope, line: usize, in_style: bool, strict: bool) -> LineColors {
        let spans = self.highlight.peek(line);
        if strict && spans.is_none() && !self.highlight.plain {
            // Its comments are not known yet.
            return LineColors::default();
        }
        let text = self.line_str(line);
        let css = scope == Scope::Css || in_style;
        let at = u32::try_from(line).unwrap_or(u32::MAX);
        let variables = &self.swatches.variables;
        let mut colors = colors::find(text, css, spans, &|name| variables.color(name, at));
        // The server's, only where there is none.
        for (color, value) in self.swatches.server.get(&line).into_iter().flatten() {
            let (start, end) = (color.start as usize, color.end as usize);
            let is_free = colors
                .iter()
                .all(|c| c.end <= color.start || c.start >= color.end);
            if is_free && text.get(start..end) == Some(value) {
                colors.push(*color);
            }
        }
        colors.sort_unstable_by_key(|c| c.start);
        let starts = colors
            .iter()
            .map(|c| super::code::column_of_byte_tab(text, c.start as usize, self.swatches.tab))
            .collect();
        LineColors { colors, starts }
    }

    /// The colors of `line`, on screen or not.
    pub fn colors_on(&self, line: usize) -> Vec<ColorSpan> {
        let key = (self.text_version(), self.highlight.revision);
        if self.swatches.key == key
            && let Some(known) = self.swatches.lines.get(&line)
        {
            return known.colors.clone();
        }
        let Some(scope) = self.color_scope() else {
            return Vec::new();
        };
        let in_style = scope == Scope::Blocks && self.in_style(line);
        self.colors_of(scope, line, in_style, true).colors
    }

    /// The value and the line of the `var()` in `text`, used at `line`.
    pub(super) fn definition_of(&self, text: &str, line: usize) -> Option<(String, usize)> {
        let name = text.split_once('(')?.1;
        let name = name.split([',', ')']).next()?.trim();
        let line = u32::try_from(line).ok()?;
        let (value, at) = self.swatches.variables.definition(name, line)?;
        Some((value.trim().to_owned(), at))
    }

    /// Whether what is at `byte` of `line` is CSS: a style sheet or a `style`
    /// attribute.
    pub(super) fn reads_css(&self, line: usize, byte: usize) -> bool {
        match self.color_scope() {
            Some(Scope::Css) => return true,
            Some(Scope::Blocks) if self.in_style(line) => return true,
            _ => {}
        }
        let before = self.line_str(line).get(..byte).unwrap_or("");
        let Some((_, value)) = before.rsplit_once("style=") else {
            return false;
        };
        match value.chars().next() {
            Some(quote @ ('"' | '\'')) => !value[1..].contains(quote),
            Some('{') => !value.contains('}'),
            _ => false,
        }
    }

    /// What to ask for the colors of the text as it is now.
    pub fn colors_tick(&mut self, now: Instant) -> ColorsTick {
        let mut tick = ColorsTick::default();
        if !self.shows_swatches() || self.git_output.is_some() {
            return tick;
        }
        let version = self.text_version();
        if self.swatches.asked != Some(version) {
            let is_first = self.swatches.asked.is_none();
            self.swatches.asked = Some(version);
            let pause = if is_first {
                Duration::ZERO
            } else {
                VARIABLES_PAUSE
            };
            let has_css = matches!(self.color_scope(), Some(Scope::Css | Scope::Blocks));
            self.swatches.variables_due = has_css.then(|| now + pause);
            self.swatches.server_due = Some(now + SERVER_PAUSE);
        }
        let mut fire = |due: &mut Option<Instant>| {
            let Some(at) = *due else { return false };
            if now >= at {
                *due = None;
                return true;
            }
            tick.next = Some(tick.next.map_or(at, |next| next.min(at)));
            false
        };
        let variables = fire(&mut self.swatches.variables_due);
        let server = fire(&mut self.swatches.server_due);
        ColorsTick {
            variables,
            server,
            ..tick
        }
    }

    /// The server is ready: its colors are asked for at the next tick.
    pub fn ask_server_colors(&mut self) {
        if self.swatches.asked.is_some() {
            self.swatches.server_due = Some(Instant::now());
        }
    }

    /// Takes the variables of the text; returns whether they changed.
    pub fn set_css_variables(&mut self, variables: &Arc<CssVariables>) -> bool {
        if self.swatches.variables == *variables {
            return false;
        }
        self.swatches.variables = Arc::clone(variables);
        self.swatches.lines.clear();
        true
    }

    /// Takes the colors the server found; returns whether they changed.
    pub fn set_server_colors(&mut self, found: &[(LspRange, [f32; 4])]) -> bool {
        let mut server: HashMap<usize, Vec<(ColorSpan, String)>> = HashMap::new();
        for (range, rgba) in found.iter().filter(|(r, _)| r.start.line == r.end.line) {
            let line = range.start.line as usize;
            let text = self.line_str(line);
            let start = utf16_to_byte_col(text, range.start.character);
            let end = utf16_to_byte_col(text, range.end.character);
            if let Some(value) = text.get(start..end).filter(|value| !value.is_empty()) {
                let color = ColorSpan {
                    start: start as u32,
                    end: end as u32,
                    rgba: *rgba,
                    format: ColorFormat::Server,
                };
                server.entry(line).or_default().push((color, value.into()));
            }
        }
        if self.swatches.server == server {
            return false;
        }
        self.swatches.server = server;
        self.swatches.lines.clear();
        true
    }

    /// Moves the server's colors below an edit at `line` that added `delta`
    /// lines.
    pub fn shift_server_colors(&mut self, line: usize, delta: isize) {
        if delta == 0 || self.swatches.server.is_empty() {
            return;
        }
        let server = std::mem::take(&mut self.swatches.server);
        self.swatches.server = server
            .into_iter()
            .filter_map(|(at, colors)| {
                let to = if at <= line {
                    at
                } else {
                    at.checked_add_signed(delta).filter(|&to| to > line)?
                };
                Some((to, colors))
            })
            .collect();
    }

    /// Brings the colors of `lines` up to date.
    pub fn sync_swatches(&mut self, lines: std::ops::RangeInclusive<usize>) {
        if !self.shows_swatches() {
            self.swatches.lines.clear();
            return;
        }
        let key = (self.text_version(), self.highlight.revision);
        if self.swatches.key != key {
            self.swatches.key = key;
            self.swatches.lines.clear();
        }
        let Some(scope) = self.color_scope() else {
            return;
        };
        let known = &self.swatches.lines;
        if lines.clone().all(|line| known.contains_key(&line)) {
            return;
        }
        let mut in_style = scope == Scope::Blocks && self.in_style(*lines.start());
        for line in lines {
            if !self.swatches.lines.contains_key(&line) {
                let colors = self.colors_of(scope, line, in_style, true);
                self.swatches.lines.insert(line, colors);
            }
            if scope == Scope::Blocks {
                in_style = style_after(self.line_str(line)).unwrap_or(in_style);
            }
        }
    }

    /// The text columns of the swatches of `line`.
    pub(super) fn swatch_starts(&self, line: usize) -> Vec<usize> {
        let key = (self.text_version(), self.highlight.revision);
        if self.swatches.key == key
            && let Some(known) = self.swatches.lines.get(&line)
        {
            return known.starts.clone();
        }
        if !self.shows_swatches() {
            return Vec::new();
        }
        let Some(scope) = self.color_scope() else {
            return Vec::new();
        };
        let in_style = scope == Scope::Blocks && self.in_style(line);
        self.colors_of(scope, line, in_style, true).starts
    }

    /// The columns the word wrap keeps for the swatches of `line`: it runs
    /// before the highlighting, so commented colors count.
    pub(super) fn wrap_starts(&self, line: usize, in_style: bool) -> Vec<usize> {
        self.color_scope().map_or_else(Vec::new, |scope| {
            self.colors_of(scope, line, in_style, false).starts
        })
    }

    /// Which lines are inside a `<style>`; empty when none can.
    pub(super) fn styled_lines(&self) -> Vec<bool> {
        if !self.shows_swatches() || self.color_scope() != Some(Scope::Blocks) {
            return Vec::new();
        }
        let mut in_style = false;
        (0..self.line_count())
            .map(|i| {
                let here = in_style;
                in_style = style_after(self.line_str(i)).unwrap_or(in_style);
                here
            })
            .collect()
    }
}

/// Whether what follows `line` is inside a `<style>`; `None` when it has no
/// such tag.
fn style_after(line: &str) -> Option<bool> {
    if !line.as_bytes().contains(&b'<') {
        return None;
    }
    match (line.rfind("<style"), line.rfind("</style")) {
        (None, None) => None,
        (open, close) => Some(open > close),
    }
}

/// Draws the swatch of `rgba` in the [`COLUMNS`] at `x`.
pub fn paint(
    p: &mut Painter,
    rgba: [f32; 4],
    x: f32,
    y: f32,
    char_w: f32,
    line_h: f32,
    clip: Rect,
) {
    let side = (char_w * 1.5).min(line_h * 0.7).round().max(4.0);
    let rect = Rect::new(x.round(), (y + (line_h - side) * 0.5).round(), side, side);
    if rect.right() < clip.x || rect.x > clip.right() {
        return;
    }
    checkers(p, rect, rgba[3], clip);
    let fg = p.theme.foreground;
    let border = crate::ui::layout::rgba(fg, 0.45);
    p.rect(rect, rgba, Some(border), p.s(2.0), clip);
}

/// The gray squares behind a color with transparency.
pub fn checkers(p: &mut Painter, rect: Rect, alpha: f32, clip: Rect) {
    if alpha >= 1.0 {
        return;
    }
    p.rect(rect, [0.85, 0.85, 0.85, 1.0], None, 0.0, clip);
    let cell = (rect.w.min(rect.h) * 0.5).clamp(2.0, p.s(5.0).max(2.0));
    let mut row = 0;
    let mut y = rect.y;
    while y < rect.bottom() {
        let mut x = rect.x + if row % 2 == 0 { 0.0 } else { cell };
        let h = cell.min(rect.bottom() - y);
        while x < rect.right() {
            let w = cell.min(rect.right() - x);
            p.rect(
                Rect::new(x, y, w, h),
                [0.55, 0.55, 0.55, 1.0],
                None,
                0.0,
                clip,
            );
            x += cell * 2.0;
        }
        y += cell;
        row += 1;
    }
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::files::code_buffer::{CodeBuffer, CursorPos};
    use crate::files::highlight::{StyledSpan, SyntaxColor};

    pub fn view(file: &str, text: &str) -> FileView {
        let mut v = FileView::new(PathBuf::from(file), file.into(), 1);
        let mut buf = CodeBuffer::from_str_with_meta(text, None);
        buf.set_cursor(CursorPos::new(0, 0), false);
        v.buffer = Some(buf);
        let count = v.line_count() as u32;
        v.highlight
            .insert((0..count).map(|i| (i, Vec::new())).collect());
        v.set_swatches(true, 4);
        v
    }

    #[test]
    fn columns_go_and_come_back() {
        let starts = [2, 5];
        let to: Vec<usize> = (0..8).map(|c| drawn(&starts, c)).collect();
        assert_eq!(to, [0, 1, 4, 5, 6, 9, 10, 11]);
        let edges: Vec<usize> = (0..8).map(|c| edge(&starts, c)).collect();
        assert_eq!(edges, [0, 1, 2, 5, 6, 7, 10, 11]);
        for col in 0..12 {
            assert_eq!(undrawn(&starts, drawn(&starts, col)), col);
        }
        // Inside a swatch: its value.
        let back: Vec<usize> = (0..11).map(|c| undrawn(&starts, c)).collect();
        assert_eq!(back, [0, 1, 2, 2, 2, 3, 4, 5, 5, 5, 6]);
        assert_eq!(undrawn(&[], 7), 7);
    }

    #[test]
    fn clicks_and_the_cursor_agree_with_tabs_and_emojis() {
        let text = "\ta: #fff; 🎨 b: red, #000;";
        let mut v = view("a.css", &format!("{text}\n{text}"));
        v.sync_swatches(0..=0);
        assert_eq!(v.swatches.lines[&0].colors.len(), 2);
        for wrap in [None, Some((16, 4))] {
            v.set_wrap(wrap);
            // The second line is not on screen: it is computed when asked.
            for line in 0..2 {
                for (byte, _) in text.char_indices() {
                    let buf = v.buffer.as_ref().unwrap();
                    let col = buf.visual_col(CursorPos::new(line, byte), 4);
                    let (row, at) = v.place_of(line, col);
                    assert_eq!(v.place_at(row, at), (line, col), "{wrap:?} {byte}");
                }
            }
        }
    }

    #[test]
    fn wrapped_rows_count_the_swatches() {
        // 18 columns of text, and 4 of its swatches.
        let mut v = view("a.css", "a:#fff b:#000 cccc");
        v.set_wrap(Some((18, 4)));
        assert_eq!(v.row_count(), 2);
        v.set_swatches(false, 4);
        v.set_wrap(Some((18, 4)));
        assert_eq!(v.row_count(), 1);
    }

    #[test]
    fn colors_change_with_the_text_and_its_comments() {
        let mut v = view("a.css", "a { color: #fff }");
        v.sync_swatches(0..=0);
        assert_eq!(v.swatches.lines[&0].starts, [11]);
        let comment = StyledSpan {
            byte_start: 0,
            byte_end: 17,
            color: SyntaxColor::Comment,
            bold: false,
        };
        v.highlight.insert(vec![(0, vec![comment])]);
        v.sync_swatches(0..=0);
        assert!(v.swatches.lines[&0].starts.is_empty());
        v.highlight.clear_lines();
        assert!(v.swatch_starts(0).is_empty() || v.highlight.plain);
    }

    #[test]
    fn style_blocks_are_css_and_hidden_or_big_files_have_none() {
        let text = "<p>red #fff</p>\n<style>\na { color: red }\n</style>\n<p>color: red</p>";
        let mut v = view("a.html", text);
        v.sync_swatches(0..=4);
        let found: Vec<usize> = (0..5).map(|i| v.swatches.lines[&i].colors.len()).collect();
        assert_eq!(found, [0, 0, 1, 0, 0]);
        // From the middle of the block.
        v.swatches.lines.clear();
        v.sync_swatches(2..=2);
        assert_eq!(v.swatches.lines[&2].colors.len(), 1);

        v.hidden_values = true;
        v.sync_swatches(0..=4);
        assert!(v.swatches.lines.is_empty());
        v.hidden_values = false;
        v.buffer = None;
        assert!(!v.shows_swatches());
    }

    #[test]
    fn variables_and_server_colors_come_later() {
        let mut v = view(
            "a.css",
            ":root { --a: #f00 }\na { color: var(--a) }\na { @apply bg-x }",
        );
        let start = Instant::now();
        let tick = v.colors_tick(start);
        assert!(tick.variables && !tick.server);
        assert_eq!(tick.next, Some(start + SERVER_PAUSE));
        assert!(v.colors_tick(start + SERVER_PAUSE).server);
        assert_eq!(v.colors_tick(start + SERVER_PAUSE).next, None, "idle");

        v.sync_swatches(0..=2);
        assert!(v.swatches.lines[&1].colors.is_empty());
        let lines: Vec<String> = (0..3).map(|i| v.line_str(i).to_owned()).collect();
        let vars = Arc::new(CssVariables::read(lines.iter().map(String::as_str)));
        assert!(v.set_css_variables(&vars));
        assert!(!v.set_css_variables(&vars));
        v.sync_swatches(0..=2);
        assert_eq!(v.swatches.lines[&1].colors[0].format, ColorFormat::Variable);

        let range = |line, from, to| LspRange {
            start: crate::lsp::protocol::LspPosition {
                line,
                character: from,
            },
            end: crate::lsp::protocol::LspPosition {
                line,
                character: to,
            },
        };
        let blue = [0.0, 0.0, 1.0, 1.0];
        let found = [(range(0, 13, 17), blue), (range(2, 11, 15), blue)];
        assert!(v.set_server_colors(&found));
        v.sync_swatches(0..=2);
        assert_eq!(v.swatches.lines[&0].colors.len(), 1);
        assert_eq!(v.swatches.lines[&0].colors[0].format, ColorFormat::Hex);
        assert_eq!(v.swatches.lines[&2].colors[0].format, ColorFormat::Server);

        // A new line above, then its text changes.
        v.shift_server_colors(1, 1);
        assert!(v.swatches.server.contains_key(&3));
        v.shift_server_colors(1, -1);
        v.buffer.as_mut().unwrap().cursor = CursorPos::new(2, 0);
        v.buffer.as_mut().unwrap().insert_text(" ");
        v.sync_swatches(2..=2);
        assert!(v.swatches.lines[&2].colors.is_empty());
        // And the server is asked again after the pause.
        let tick = v.colors_tick(start + SERVER_PAUSE);
        assert!(!tick.variables && !tick.server && tick.next.is_some());
    }

    #[test]
    #[ignore = "timing: run in release"]
    fn a_screen_of_colors_is_fast() {
        let line = "  .a { color: #fff; background: rgb(1 2 3 / 40%); border: 1px solid red }";
        let mut v = view("a.css", &vec![line; 60].join("\n"));
        let mut best = std::time::Duration::MAX;
        for _ in 0..50 {
            v.swatches.lines.clear();
            let start = std::time::Instant::now();
            v.sync_swatches(0..=59);
            best = best.min(start.elapsed());
        }
        assert!(best.as_micros() < 200, "{best:?}");
    }
}
