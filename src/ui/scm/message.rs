//! The commit message box of the Source Control panel (SPEC 17): the
//! multiline [`InputEditor`] of SPEC 08/10 (undo, selection, word moves)
//! drawn in a field in the interface's sans font, the text wrapped to the
//! box's width (no horizontal scroll), [`MIN_LINES`] to [`MAX_LINES`] lines
//! high and scrolling after that. `Ctrl+Enter` (`Cmd+Enter`) commits; it
//! does nothing anywhere else.

use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use crate::editor::InputEditor;
use crate::input::Mods;
use crate::ui::design::{CAPTION, SPACE};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, Painter};

/// Lines the box shows at least, and before it scrolls.
pub const MIN_LINES: usize = 3;
pub const MAX_LINES: usize = 10;
/// Inner padding, logical pixels.
const PAD_X: f32 = SPACE[3];
const PAD_Y: f32 = SPACE[2];

/// One repo's message draft and its view state (in memory only).
#[derive(Debug, Default, Clone)]
pub struct MessageBox {
    pub editor: InputEditor,
    /// First visual row shown.
    pub scroll_row: usize,
    /// The wrapped rows of the last frame (hit testing, `↑`/`↓`).
    pub rows: Vec<VisualRow>,
    /// The view follows the cursor on the next frame.
    pub follow: bool,
    /// «Message required»: a commit was asked with an empty message.
    pub required: bool,
    /// Geometry of the last frame (hit testing and wheel scrolling).
    pub box_rect: Rect,
    pub text_rect: Rect,
    pub line_h: f32,
}

/// What a key in the box asks for besides a redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxKey {
    Redraw,
    /// `Ctrl+Enter` / `Cmd+Enter`.
    Commit,
    Copy(String),
    Paste,
    /// `ContextMenu` key or `Shift+F10`: open the commit box context menu.
    ContextMenu,
    /// `Esc` (or `Tab`): the box gives the keyboard back.
    Leave,
}

impl MessageBox {
    pub fn text(&self) -> &str {
        self.editor.text()
    }

    /// Replaces the whole text as one undoable edit (a message back from
    /// Undo Last Commit, or the AI's): `Ctrl+Z` brings the old one back.
    pub fn set_text(&mut self, text: &str) {
        self.editor.select_all();
        self.editor.insert_str(text);
        self.required = false;
        self.follow = true;
    }

    /// Shows `text` while a message streams in (no undo step per piece).
    pub fn show_streaming(&mut self, text: &str) {
        self.editor = InputEditor::new();
        self.editor.insert_str(text);
        self.follow = true;
    }

    /// The generated `text` replaces `previous` as one edit: `Ctrl+Z`
    /// brings `previous` back.
    pub fn finish_generated(&mut self, previous: &str, text: &str) {
        self.editor = InputEditor::new();
        if !previous.is_empty() {
            self.editor.insert_str(previous);
        }
        self.set_text(text);
    }

    /// Empties the box after a commit (not undoable: a new message starts).
    pub fn clear(&mut self) {
        self.editor = InputEditor::new();
        self.scroll_row = 0;
        self.required = false;
    }

    pub fn paste(&mut self, text: &str) {
        self.editor.paste(text);
        self.required = false;
        self.follow = true;
    }

    /// Number of visual rows that fit in the box's last laid-out height.
    pub fn visible_rows(&self) -> usize {
        if self.line_h <= 0.0 {
            return 1;
        }
        ((self.text_rect.h / self.line_h).floor() as usize).max(1)
    }

    /// Whether the wrapped text overflows the box vertically.
    pub fn can_scroll(&self) -> bool {
        self.rows.len() > self.visible_rows()
    }

    /// Scrolls the message box vertically by `delta_rows` (positive = down,
    /// negative = up). Returns whether the scroll offset changed.
    pub fn scroll_by(&mut self, delta_rows: isize) -> bool {
        let max_scroll = self.rows.len().saturating_sub(self.visible_rows());
        if max_scroll == 0 || delta_rows == 0 {
            return false;
        }
        let next = (self.scroll_row as isize + delta_rows).clamp(0, max_scroll as isize) as usize;
        if next == self.scroll_row {
            return false;
        }
        self.scroll_row = next;
        self.follow = false;
        true
    }

    /// A click (`extend`: with `Shift`) at `(x, y)` places the cursor.
    pub fn pointer(&mut self, x: f32, y: f32, extend: bool) {
        let Some(byte) = self.byte_at(x, y) else {
            return;
        };
        self.set_cursor_byte(byte, extend);
        self.follow = true;
    }

    /// Dragging the pointer extends the selection and auto-scrolls vertically
    /// when `y` leaves `text_rect`.
    pub fn pointer_drag(&mut self, x: f32, y: f32) {
        if self.line_h <= 0.0 || self.rows.is_empty() {
            return;
        }
        if y < self.text_rect.y {
            self.scroll_by(-1);
        } else if y > self.text_rect.bottom() {
            self.scroll_by(1);
        }
        let clamped_y = y.clamp(
            self.text_rect.y,
            (self.text_rect.bottom() - 1.0).max(self.text_rect.y),
        );
        if let Some(byte) = self.byte_at(x, clamped_y) {
            self.set_cursor_byte(byte, true);
        }
    }

    /// Double-click at `(x, y)` selects the word under the pointer.
    pub fn select_word_at(&mut self, x: f32, y: f32) {
        let Some(byte) = self.byte_at(x, y) else {
            return;
        };
        let (line, col) = self.editor.byte_to_line_col(byte);
        self.editor.select_word_at_line_col(line, col);
        self.follow = true;
    }

    /// Triple-click at `(x, y)` selects the logical line under the pointer.
    pub fn select_line_at_pos(&mut self, x: f32, y: f32) {
        let Some(byte) = self.byte_at(x, y) else {
            return;
        };
        let (line, _) = self.editor.byte_to_line_col(byte);
        self.editor.select_line_at(line);
        self.follow = true;
    }

    pub fn has_selection(&self) -> bool {
        self.editor.has_selection()
    }

    pub fn can_undo(&self) -> bool {
        self.editor.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.editor.can_redo()
    }

    fn byte_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.line_h <= 0.0 || self.rows.is_empty() {
            return None;
        }
        let row = ((y - self.text_rect.y) / self.line_h).floor().max(0.0) as usize;
        let row = (self.scroll_row + row).min(self.rows.len() - 1);
        Some(self.rows[row].byte_at_x(x - self.text_rect.x))
    }

    fn set_cursor_byte(&mut self, byte: usize, extend: bool) {
        let (line, col) = self.editor.byte_to_line_col(byte);
        self.editor.set_cursor_at_line_col(line, col, extend);
    }

    /// `↑`/`↓` move one visual row, keeping the caret's x. Past the first
    /// (last) row the caret goes to the start (end).
    fn move_row(&mut self, down: bool, extend: bool) {
        if self.rows.is_empty() {
            if down {
                self.editor.move_down(extend);
            } else {
                self.editor.move_up(extend);
            }
            return;
        }
        let cursor = self.editor.cursor();
        let row = row_of(&self.rows, cursor);
        let x = self.rows[row].x_of(cursor);
        let target = if down {
            match self.rows.get(row + 1) {
                Some(next) => next.byte_at_x(x),
                None => self.editor.text().len(),
            }
        } else if row == 0 {
            0
        } else {
            self.rows[row - 1].byte_at_x(x)
        };
        self.set_cursor_byte(target, extend);
    }

    /// A key while the box has the keyboard.
    pub fn key(&mut self, key: &Key, text: Option<&str>, mods: Mods) -> BoxKey {
        let mac = cfg!(target_os = "macos");
        let cmd = if mac {
            mods.super_key() && !mods.ctrl() && !mods.alt()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let word = if mac {
            mods.alt() && !mods.ctrl() && !mods.super_key()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let shift = mods.shift();
        self.follow = true;
        let ed = &mut self.editor;
        if cmd {
            match key {
                Key::Named(NamedKey::Enter) => return BoxKey::Commit,
                Key::Character(c) => {
                    match c.to_ascii_lowercase().as_str() {
                        "a" => ed.select_all(),
                        "c" => return ed.copy().map_or(BoxKey::Redraw, BoxKey::Copy),
                        "x" => return ed.cut().map_or(BoxKey::Redraw, BoxKey::Copy),
                        "v" => return BoxKey::Paste,
                        "z" => {
                            if shift {
                                ed.redo();
                            } else {
                                ed.undo();
                            }
                        }
                        "y" if !mac => {
                            ed.redo();
                        }
                        _ => {}
                    }
                    return BoxKey::Redraw;
                }
                _ => {}
            }
        }
        let mut typed = false;
        match key {
            Key::Named(NamedKey::ContextMenu) => return BoxKey::ContextMenu,
            Key::Named(NamedKey::F10)
                if shift && !mods.ctrl() && !mods.alt() && !mods.super_key() =>
            {
                return BoxKey::ContextMenu;
            }
            Key::Named(NamedKey::Escape | NamedKey::Tab) => return BoxKey::Leave,
            Key::Named(NamedKey::Enter) => {
                ed.insert_newline();
                typed = true;
            }
            Key::Named(NamedKey::Backspace) => {
                typed = if word {
                    ed.delete_word_backward()
                } else {
                    ed.backspace()
                };
            }
            Key::Named(NamedKey::Delete) => {
                typed = if word {
                    ed.delete_word_forward()
                } else {
                    ed.delete_forward()
                };
            }
            Key::Named(NamedKey::ArrowLeft) if word => ed.move_word_left(shift),
            Key::Named(NamedKey::ArrowLeft) => ed.move_left(shift),
            Key::Named(NamedKey::ArrowRight) if word => ed.move_word_right(shift),
            Key::Named(NamedKey::ArrowRight) => ed.move_right(shift),
            Key::Named(NamedKey::ArrowUp) => {
                self.move_row(false, shift);
                return BoxKey::Redraw;
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.move_row(true, shift);
                return BoxKey::Redraw;
            }
            Key::Named(NamedKey::PageUp) => {
                let page = self.visible_rows().max(1) as isize;
                self.scroll_by(-page);
                return BoxKey::Redraw;
            }
            Key::Named(NamedKey::PageDown) => {
                let page = self.visible_rows().max(1) as isize;
                self.scroll_by(page);
                return BoxKey::Redraw;
            }
            Key::Named(NamedKey::Home) if mods.ctrl() || mods.super_key() => {
                ed.set_cursor_at_line_col(0, 0, shift);
            }
            Key::Named(NamedKey::End) if mods.ctrl() || mods.super_key() => {
                ed.set_cursor_at_line_col(usize::MAX, usize::MAX, shift);
            }
            Key::Named(NamedKey::Home) => ed.move_home(shift),
            Key::Named(NamedKey::End) => ed.move_end(shift),
            _ => {
                if let Some(t) = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                    && !mods.ctrl()
                    && !mods.super_key()
                {
                    ed.insert_str(t);
                    typed = true;
                }
            }
        }
        if typed {
            self.required = false;
        }
        BoxKey::Redraw
    }
}

/// One visual row of the wrapped text: bytes `start..end` of the text
/// (a logical line or part of one) and the x of every char boundary in
/// it, from the row's left edge (`xs.len()` = chars + 1).
#[derive(Debug, Clone, PartialEq)]
pub struct VisualRow {
    pub start: usize,
    pub end: usize,
    pub bytes: Vec<usize>,
    pub xs: Vec<f32>,
}

impl VisualRow {
    fn width(&self) -> f32 {
        self.xs.last().copied().unwrap_or(0.0)
    }

    /// The char boundary of this row closest to `x`.
    fn byte_at_x(&self, x: f32) -> usize {
        let mut best = (self.start, f32::MAX);
        for (b, bx) in self.bytes.iter().zip(&self.xs) {
            let d = (bx - x).abs();
            if d < best.1 {
                best = (*b, d);
            }
        }
        best.0
    }

    fn x_of(&self, byte: usize) -> f32 {
        self.bytes
            .iter()
            .position(|&b| b == byte)
            .and_then(|i| self.xs.get(i).copied())
            .unwrap_or_else(|| self.width())
    }
}

/// Wraps `text` into rows at most `width` wide (`advance` gives a char's
/// width): each logical line breaks after its last space that fits, or
/// between chars when a word is wider than the row. Always one row at
/// least.
pub fn wrap_rows(text: &str, width: f32, mut advance: impl FnMut(char) -> f32) -> Vec<VisualRow> {
    let mut rows = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let mut row = VisualRow {
            start: line_start,
            end: line_start,
            bytes: vec![line_start],
            xs: vec![0.0],
        };
        // Index in `row.bytes` just after the row's last space.
        let mut last_break: Option<usize> = None;
        for (rel, c) in line.char_indices() {
            let at = line_start + rel;
            let w = advance(c);
            let x = row.width();
            if x + w > width && row.bytes.len() > 1 && c != ' ' {
                // Break after the last space, or right here.
                let cut = last_break
                    .filter(|&i| i < row.bytes.len())
                    .unwrap_or(row.bytes.len() - 1);
                let cut_byte = row.bytes[cut];
                let cut_x = row.xs[cut];
                let rest_bytes: Vec<usize> = row.bytes[cut..].to_vec();
                let rest_xs: Vec<f32> = row.xs[cut..].iter().map(|v| v - cut_x).collect();
                row.bytes.truncate(cut + 1);
                row.xs.truncate(cut + 1);
                row.end = cut_byte;
                rows.push(row);
                row = VisualRow {
                    start: cut_byte,
                    end: at,
                    bytes: rest_bytes,
                    xs: rest_xs,
                };
                last_break = None;
            }
            let next = at + c.len_utf8();
            let x = row.width();
            row.bytes.push(next);
            row.xs.push(x + w);
            row.end = next;
            if c == ' ' {
                last_break = Some(row.bytes.len() - 1);
            }
        }
        row.end = line_start + line.len();
        rows.push(row);
        line_start += line.len() + 1;
    }
    rows
}

/// Index of the row the caret at `byte` is drawn on: a boundary shared by
/// two rows of one line belongs to the second (the wrapped one).
pub fn row_of(rows: &[VisualRow], byte: usize) -> usize {
    let mut found = 0;
    for (i, r) in rows.iter().enumerate() {
        if r.start <= byte && byte <= r.end {
            found = i;
            let wrapped_next = rows
                .get(i + 1)
                .is_some_and(|n| n.start == byte && n.start == r.end);
            if !wrapped_next {
                return i;
            }
        }
    }
    found
}

/// Font size and line height of the box's text: `CAPTION`, the style of its
/// placeholder (SPEC 39).
fn metrics(scale: f32) -> (f32, f32) {
    let font_px = CAPTION.size * crate::ui::design::shape().text_scale() * scale;
    (font_px, (CAPTION.line() * scale).round())
}

/// Height of a box with `rows` rows of text.
fn height_for(rows: usize, scale: f32) -> f32 {
    let lines = rows.clamp(MIN_LINES, MAX_LINES) as f32;
    (lines * metrics(scale).1 + (PAD_Y * scale).round() * 2.0).ceil()
}

/// Lays the text out for a box `box_w` wide (`right_pad` kept for the
/// button inside): stores the rows and returns them.
pub fn layout(p: &mut Painter, mb: &mut MessageBox, box_w: f32, right_pad: f32) {
    let (font_px, _) = metrics(p.scale);
    let pad = p.s(PAD_X);
    let width = (box_w - pad * 2.0 - right_pad).max(1.0);
    let text = mb.editor.text().to_owned();
    let mut cache: std::collections::HashMap<char, f32> = std::collections::HashMap::new();
    mb.rows = wrap_rows(&text, width, |c| {
        *cache.entry(c).or_insert_with(|| {
            let mut buf = [0u8; 4];
            p.text(c.encode_utf8(&mut buf), UiFont::Sans, font_px, 400, None)
                .width
        })
    });
}

/// Height the box wants for `mb`'s rows (laid out by [`layout`]):
/// [`MIN_LINES`] to [`MAX_LINES`] lines plus padding.
pub fn box_height(p: &Painter, mb: &MessageBox) -> f32 {
    height_for(mb.rows.len(), p.scale)
}

/// Draws the box in `rect` with the rows of [`layout`]: field, text (or
/// `placeholder`), selection and the caret while `focused`. `right_pad`
/// keeps room for a button inside.
pub fn render(
    p: &mut Painter,
    mb: &mut MessageBox,
    rect: Rect,
    placeholder: &str,
    focused: bool,
    right_pad: f32,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    widgets::field_box(p, rect, focused, mb.required, rect);
    let (font_px, line_h) = metrics(p.scale);
    let (pad_x, pad_y) = (p.s(PAD_X), p.s(PAD_Y));
    let text_rect = Rect::new(
        rect.x + pad_x,
        rect.y + pad_y,
        (rect.w - pad_x * 2.0 - right_pad).max(0.0),
        (rect.h - pad_y * 2.0).max(0.0),
    );
    mb.box_rect = rect;
    mb.text_rect = text_rect;
    mb.line_h = line_h;
    hits.push(HitRegion {
        id: WidgetId::ScmMessageBox,
        rect,
        cursor: CursorIcon::Text,
        tooltip: None,
        enabled: true,
    });
    let visible = ((text_rect.h / line_h).floor() as usize).max(1);
    let cursor = mb.editor.cursor();
    let cur_row = row_of(&mb.rows, cursor);
    if mb.follow {
        if cur_row < mb.scroll_row {
            mb.scroll_row = cur_row;
        } else if cur_row >= mb.scroll_row + visible {
            mb.scroll_row = cur_row + 1 - visible;
        }
        mb.follow = false;
    }
    mb.scroll_row = mb.scroll_row.min(mb.rows.len().saturating_sub(visible));

    if mb.editor.is_empty() {
        // Small and quiet: a hint, not content.
        let shaped = p.styled(placeholder, CAPTION, Some(text_rect.w));
        p.emit_centered_y(
            &shaped,
            text_rect.x,
            text_rect.y,
            line_h,
            rgba(t.text_muted, 1.0),
            text_rect,
        );
    }
    let selection = mb.editor.selection_range();
    let text = mb.editor.text().to_owned();
    let fg = p.fg(0.95);
    // Every char is placed at its measured x, so the caret, the selection
    // and the glyphs always agree.
    let probe = p.text("Ag", UiFont::Sans, font_px, 400, None);
    let glyph_dy = ((line_h - probe.height) * 0.5).round();
    let first = mb.scroll_row;
    let last = (first + visible).min(mb.rows.len());
    for (row_i, row) in mb.rows[first..last].iter().enumerate() {
        let y = text_rect.y + row_i as f32 * line_h;
        let x0 = text_rect.x;
        if let Some((s, e)) = selection {
            let (from, to) = (s.max(row.start), e.min(row.end));
            // A selection going past this row's end shows a little past it.
            let past_end = e > row.end && s <= row.end;
            if from < to || past_end {
                let a = row.x_of(from.min(row.end));
                let b = row.x_of(to.max(from)) + if past_end { p.s(4.0) } else { 0.0 };
                p.rect(
                    Rect::new(x0 + a, y, (b - a).max(1.0), line_h),
                    rgba(p.theme.selection_background, 0.9),
                    None,
                    0.0,
                    text_rect,
                );
            }
        }
        for (i, c) in text[row.start..row.end].char_indices() {
            if c == ' ' {
                continue;
            }
            let at = row.start + i;
            let x = row.x_of(at);
            let mut buf = [0u8; 4];
            let shaped = p.text(c.encode_utf8(&mut buf), UiFont::Sans, font_px, 400, None);
            p.emit(&shaped, x0 + x, y + glyph_dy, fg, text_rect);
        }
        if focused && first + row_i == cur_row {
            let caret_w = p.s(1.5).max(1.0);
            p.rect(
                Rect::new(x0 + row.x_of(cursor), y, caret_w, line_h),
                rgba(t.accent, 1.0),
                None,
                0.0,
                text_rect,
            );
        }
    }
    // Vertical scrollbar indicator when the wrapped message overflows the box.
    if mb.rows.len() > visible {
        let total = mb.rows.len() as f32;
        let vis = visible as f32;
        let track_h = (rect.h - p.s(SPACE[1]) * 2.0).max(0.0);
        if track_h > 0.0 {
            let bar_w = p.s(3.0).max(2.0);
            let thumb_h = (track_h * (vis / total)).max(p.s(16.0)).min(track_h);
            let max_scroll = (mb.rows.len() - visible) as f32;
            let frac = (mb.scroll_row as f32 / max_scroll).clamp(0.0, 1.0);
            let thumb_y = rect.y + p.s(SPACE[1]) + (track_h - thumb_h) * frac;
            let thumb_x = rect.right() - bar_w - p.s(1.5).max(1.0);
            p.rect(
                Rect::new(thumb_x, thumb_y, bar_w, thumb_h),
                p.fg(0.32),
                None,
                bar_w * 0.5,
                rect,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_message_is_one_undoable_edit() {
        let mut mb = MessageBox::default();
        mb.editor.insert_str("my draft");
        mb.show_streaming("feat: par");
        assert_eq!(mb.text(), "feat: par");
        mb.finish_generated("my draft", "feat: parse things");
        assert_eq!(mb.text(), "feat: parse things");
        assert!(mb.editor.undo());
        assert_eq!(mb.text(), "my draft", "Ctrl+Z brings the old text back");

        let mut empty = MessageBox::default();
        empty.finish_generated("", "fix: x");
        assert_eq!(empty.text(), "fix: x");
        empty.clear();
        assert!(empty.text().is_empty());
    }

    /// Every char 1 wide.
    fn unit(_: char) -> f32 {
        1.0
    }

    fn texts<'a>(text: &'a str, rows: &[VisualRow]) -> Vec<&'a str> {
        rows.iter().map(|r| &text[r.start..r.end]).collect()
    }

    #[test]
    fn long_lines_wrap_at_spaces_and_keep_every_byte() {
        let text = "feat(scm): wrap the message box\n\n- one two";
        let rows = wrap_rows(text, 12.0, unit);
        assert_eq!(
            texts(text, &rows),
            ["feat(scm): ", "wrap the ", "message box", "", "- one two"]
        );
        for r in &rows {
            assert!(r.width() <= 12.0, "{r:?}");
            assert_eq!(r.bytes.len(), r.xs.len());
        }
        // A word wider than the row breaks between chars.
        let rows = wrap_rows("abcdefghij", 4.0, unit);
        assert_eq!(texts("abcdefghij", &rows), ["abcd", "efgh", "ij"]);
        // Empty text is one empty row.
        assert_eq!(wrap_rows("", 10.0, unit).len(), 1);
    }

    #[test]
    fn the_caret_at_a_wrap_is_drawn_on_the_next_row() {
        let text = "aaaa bbbb\ncc";
        let rows = wrap_rows(text, 6.0, unit);
        assert_eq!(texts(text, &rows), ["aaaa ", "bbbb", "cc"]);
        assert_eq!(row_of(&rows, 0), 0);
        assert_eq!(row_of(&rows, 5), 1, "the start of the wrapped row");
        assert_eq!(row_of(&rows, 9), 1, "the end of the logical line");
        assert_eq!(row_of(&rows, 10), 2);
    }

    #[test]
    fn arrows_move_by_visual_rows() {
        let mut mb = MessageBox::default();
        mb.editor.insert_str("aaaa bbbb cccc");
        mb.rows = wrap_rows(mb.text(), 6.0, unit);
        mb.text_rect = Rect::new(0.0, 0.0, 6.0, 60.0);
        mb.line_h = 10.0;
        // Click on the second row, x 2: byte 7 ("bb|bb").
        mb.pointer(2.0, 15.0, false);
        assert_eq!(mb.editor.cursor(), 7);
        mb.move_row(true, false);
        assert_eq!(mb.editor.cursor(), 12, "same x on the next row");
        mb.move_row(false, false);
        mb.move_row(false, false);
        assert_eq!(mb.editor.cursor(), 2);
        mb.move_row(false, false);
        assert_eq!(mb.editor.cursor(), 0, "past the first row: the start");
    }

    #[test]
    fn scroll_by_moves_within_overflow_bounds() {
        let mut mb = MessageBox::default();
        let long = (0..15)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        mb.editor.insert_str(&long);
        mb.rows = wrap_rows(mb.text(), 40.0, unit);
        mb.text_rect = Rect::new(0.0, 0.0, 40.0, 50.0);
        mb.line_h = 10.0;
        assert!(mb.can_scroll());
        assert_eq!(mb.visible_rows(), 5);
        assert!(mb.scroll_by(3));
        assert_eq!(mb.scroll_row, 3);
        assert!(mb.scroll_by(100));
        assert_eq!(mb.scroll_row, 10);
        assert!(!mb.scroll_by(1));
        assert!(mb.scroll_by(-4));
        assert_eq!(mb.scroll_row, 6);
        assert!(mb.scroll_by(-100));
        assert_eq!(mb.scroll_row, 0);
        assert!(!mb.scroll_by(-1));
    }

    #[test]
    fn pointer_drag_autoscrolls_and_double_triple_click_select() {
        let mut mb = MessageBox::default();
        let text = (0..8)
            .map(|i| format!("hello world_{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        mb.editor.insert_str(&text);
        mb.rows = wrap_rows(mb.text(), 40.0, unit);
        mb.text_rect = Rect::new(0.0, 10.0, 40.0, 30.0);
        mb.line_h = 10.0;

        // Double-click selects the word under pointer ("world_0").
        mb.select_word_at(8.0, 15.0);
        assert_eq!(mb.editor.copy().as_deref(), Some("world_0"));

        // Triple-click selects the full line ("hello world_0").
        mb.select_line_at_pos(2.0, 15.0);
        assert_eq!(mb.editor.copy().as_deref(), Some("hello world_0"));

        // Click at start and drag below text_rect: auto-scrolls down and extends selection.
        mb.pointer(0.0, 15.0, false);
        assert!(!mb.has_selection());
        mb.pointer_drag(10.0, 55.0);
        assert_eq!(mb.scroll_row, 1);
        assert!(mb.has_selection());

        // Dragging above text_rect auto-scrolls back up.
        mb.pointer_drag(0.0, 0.0);
        assert_eq!(mb.scroll_row, 0);

        // ContextMenu and Shift+F10 request the context menu.
        assert_eq!(
            mb.key(&Key::Named(NamedKey::ContextMenu), None, Mods::default()),
            BoxKey::ContextMenu
        );
        assert_eq!(
            mb.key(
                &Key::Named(NamedKey::F10),
                None,
                Mods {
                    lshift: true,
                    ..Mods::default()
                }
            ),
            BoxKey::ContextMenu
        );
        assert!(mb.can_undo());
        assert!(!mb.can_redo());
    }

    #[test]
    fn the_text_is_as_big_as_the_placeholder_and_the_box_has_3_to_10_lines() {
        for scale in [1.0, 1.5, 2.0] {
            let (font, line) = metrics(scale);
            let text_scale = crate::ui::design::shape().text_scale();
            assert_eq!(font, CAPTION.size * text_scale * scale);
            assert_eq!(line, (CAPTION.line() * scale).round());
            let lines = |rows| (height_for(rows, scale) - (PAD_Y * scale).round() * 2.0) / line;
            assert_eq!(lines(1).floor(), 3.0, "empty");
            assert_eq!(lines(5).floor(), 5.0);
            assert_eq!(lines(40).floor(), 10.0);
        }
    }
}
