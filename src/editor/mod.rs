//! Built-in multiline input editor model (SPEC 08).
//!
//! Pure data and editing logic with no GPU or windowing dependencies:
//! multiline insertion/deletion, word movement/deletion, Home/End, keyboard
//! and mouse selection, undo/redo, clipboard helpers, session history
//! navigation preserving the current draft, PTY byte formatting (with
//! bracketed paste for multiline commands), and the SPEC 09
//! [`CompletionProvider`] extension point.

pub mod highlight;
pub mod json;
mod quotes;
pub mod render;

use std::ops::Range;
use std::path::PathBuf;

use crate::input::reach::Reach;
use crate::shell::profiles::ShellKind;
use crate::ui::layout::Rect;

pub use quotes::{QuoteOptions, closing_quote_ahead};

/// Maximum number of undo snapshots retained per editor instance.
const MAX_UNDO_HISTORY: usize = 200;

/// Snapshot passed to completion providers (SPEC 09 extension point).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct EditorSnapshot {
    pub text: String,
    pub cursor_byte: usize,
    pub cwd: Option<PathBuf>,
    pub shell: ShellKind,
    /// Git root of the tab's `cwd` (frecency project bonus, SPEC 09).
    pub project: Option<PathBuf>,
    pub has_selection: bool,
}

/// One completion candidate returned by a [`CompletionProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub detail: Option<String>,
    /// Source, shown as a tag in the popup (SPEC 09).
    pub kind: CompletionKind,
    /// Byte range of the editor text replaced on accept.
    pub replace: Range<usize>,
}

/// Where a [`CompletionItem`] comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    History,
    Command,
    File,
    Dir,
    Git,
    Branch,
    Script,
}

impl CompletionKind {
    /// Tag shown next to the label in the popup.
    pub fn tag(self) -> &'static str {
        match self {
            Self::History => "history",
            Self::Command => "command",
            Self::File => "file",
            Self::Dir => "dir",
            Self::Git => "git",
            Self::Branch => "branch",
            Self::Script => "script",
        }
    }
}

/// Extension contract for SPEC 09 (ghost text + popup suggestions).
#[allow(dead_code)]
pub trait CompletionProvider: Send {
    fn ghost_text(&self, snapshot: &EditorSnapshot) -> Option<String>;
    fn completions(&self, snapshot: &EditorSnapshot) -> Vec<CompletionItem>;
}

/// Default no-op completion provider used in SPEC 08.
#[derive(Debug, Default)]
#[allow(dead_code)]
pub struct NullCompletionProvider;

impl CompletionProvider for NullCompletionProvider {
    fn ghost_text(&self, _snapshot: &EditorSnapshot) -> Option<String> {
        None
    }

    fn completions(&self, _snapshot: &EditorSnapshot) -> Vec<CompletionItem> {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EditSnapshot {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
}

/// Measures of one frame, in physical pixels, for [`InputEditor::update_view`].
#[derive(Debug, Clone, Copy)]
pub struct ViewFit {
    /// The cursor, from the start of its line.
    pub cursor_x: f32,
    /// Width of the longest line. Only read while the view is scrolled
    /// horizontally.
    pub content_w: f32,
    /// Room for the text (the caret not included).
    pub view_w: f32,
    pub cell_w: f32,
    pub max_lines: usize,
}

/// Cells left between the cursor and the edge it moves towards.
const SCROLL_MARGIN_CELLS: f32 = 4.0;

/// Pure multiline command editor state.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct InputEditor {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    undo_stack: Vec<EditSnapshot>,
    redo_stack: Vec<EditSnapshot>,
    history_cursor: Option<usize>,
    draft_backup: String,
    scroll_line: usize,
    /// Horizontal scroll in physical pixels, shared by every line.
    scroll_x: f32,
    /// The view moves to the cursor on the next frame.
    follow: bool,
    /// Size of the view in the last frame: another one follows the cursor.
    view_size: (f32, f32, usize),
    cursor_rect: Rect,
    preferred_col: Option<usize>,
    /// Explicit command paths already asked about.
    pub(crate) path_checks: highlight::PathChecks,
}

impl Default for InputEditor {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(dead_code)]
impl InputEditor {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            history_cursor: None,
            draft_backup: String::new(),
            scroll_line: 0,
            scroll_x: 0.0,
            follow: true,
            view_size: (0.0, 0.0, 0),
            cursor_rect: Rect::default(),
            preferred_col: None,
            path_checks: highlight::PathChecks::default(),
        }
    }

    /// An editor that starts with `text` and nothing to undo; the cursor at
    /// its end.
    pub fn with_text(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            cursor: text.len(),
            ..Self::new()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Ordered byte range `(start, end)` of the active selection, if non-empty.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            None
        } else if anchor < self.cursor {
            Some((anchor, self.cursor))
        } else {
            Some((self.cursor, anchor))
        }
    }

    pub fn has_selection(&self) -> bool {
        self.selection_range().is_some()
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection_range()?;
        Some(&self.text[start..end])
    }

    pub fn scroll_line(&self) -> usize {
        self.scroll_line
    }

    pub fn set_scroll_line(&mut self, line: usize) {
        let max_line = self.line_count().saturating_sub(1);
        self.scroll_line = line.min(max_line);
    }

    /// Horizontal scroll of every line (physical pixels).
    pub fn scroll_x(&self) -> f32 {
        self.scroll_x
    }

    /// Scrolls the view for a frame (SPEC 39). It moves to the cursor only
    /// after the text, the cursor or the size changed, so the wheel can
    /// leave the cursor out of view.
    pub fn update_view(&mut self, fit: ViewFit) {
        let size = (fit.view_w, fit.cell_w, fit.max_lines);
        if std::mem::replace(&mut self.view_size, size) != size {
            self.follow = true;
        }
        let margin = (fit.cell_w * SCROLL_MARGIN_CELLS).min(fit.view_w / 3.0);
        if std::mem::take(&mut self.follow) {
            self.ensure_cursor_visible(fit.max_lines);
            if fit.cursor_x < self.scroll_x {
                self.scroll_x = fit.cursor_x - margin;
            } else if fit.cursor_x > self.scroll_x + fit.view_w {
                self.scroll_x = fit.cursor_x - fit.view_w + margin;
            }
        }
        if self.scroll_x <= 0.0 {
            self.scroll_x = 0.0;
            return;
        }
        let content_w = fit.content_w.max(fit.cursor_x);
        self.scroll_x = if content_w <= fit.view_w {
            0.0
        } else {
            self.scroll_x
                .clamp(0.0, content_w - fit.view_w + margin)
                .round()
        };
    }

    /// Last rendered cursor rectangle in physical pixels (for SPEC 09 popup).
    pub fn cursor_pixel_rect(&self) -> Rect {
        self.cursor_rect
    }

    pub fn set_cursor_pixel_rect(&mut self, rect: Rect) {
        self.cursor_rect = rect;
    }

    /// Creates a snapshot for completion providers.
    pub fn snapshot(
        &self,
        cwd: Option<PathBuf>,
        project: Option<PathBuf>,
        shell: ShellKind,
    ) -> EditorSnapshot {
        EditorSnapshot {
            text: self.text.clone(),
            cursor_byte: self.cursor,
            cwd,
            shell,
            project,
            has_selection: self.has_selection(),
        }
    }

    /// Whether `↑`/`↓` is currently walking the history (the draft is saved).
    pub fn is_navigating_history(&self) -> bool {
        self.history_cursor.is_some()
    }

    /// Total number of logical lines (always >= 1).
    pub fn line_count(&self) -> usize {
        self.text.bytes().filter(|&b| b == b'\n').count() + 1
    }

    /// Logical lines (without trailing `\n`). Always returns at least one entry.
    pub fn lines(&self) -> Vec<&str> {
        self.text.split('\n').collect()
    }

    /// 0-based `(line, char_col)` of the cursor.
    pub fn cursor_line_col(&self) -> (usize, usize) {
        self.byte_to_line_col(self.cursor)
    }

    /// Converts a byte offset (on a char boundary) into 0-based `(line, char_col)`.
    pub fn byte_to_line_col(&self, byte: usize) -> (usize, usize) {
        let clamped = byte.min(self.text.len());
        let prefix = &self.text[..clamped];
        let line = prefix.bytes().filter(|&b| b == b'\n').count();
        let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
        let col = self.text[line_start..clamped].chars().count();
        (line, col)
    }

    /// Converts 0-based `(line, char_col)` into a byte offset clamped to the line.
    pub fn line_col_to_byte(&self, target_line: usize, target_col: usize) -> usize {
        let (line_start, line_end) = self.line_byte_bounds(target_line);
        let line_str = &self.text[line_start..line_end];
        for (col, (rel_byte, _)) in line_str.char_indices().enumerate() {
            if col == target_col {
                return line_start + rel_byte;
            }
        }
        line_end
    }

    /// Byte bounds `(start, end)` of logical `target_line` (excluding `\n`).
    pub fn line_byte_bounds(&self, target_line: usize) -> (usize, usize) {
        let mut line = 0;
        let mut start = 0;
        for (idx, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                if line == target_line {
                    return (start, idx);
                }
                line += 1;
                start = idx + 1;
            }
        }
        (start, self.text.len())
    }

    /// Adjusts `scroll_line` so the cursor line is visible within `max_visible_lines`.
    pub fn ensure_cursor_visible(&mut self, max_visible_lines: usize) {
        let max_vis = max_visible_lines.max(1);
        let (line, _) = self.cursor_line_col();
        if line < self.scroll_line {
            self.scroll_line = line;
        } else if line >= self.scroll_line + max_vis {
            self.scroll_line = line + 1 - max_vis;
        }
        let max_scroll = self.line_count().saturating_sub(max_vis);
        if self.scroll_line > max_scroll {
            self.scroll_line = max_scroll;
        }
    }

    // --- Editing ------------------------------------------------------------

    fn push_undo(&mut self) {
        self.follow = true;
        let snap = EditSnapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        };
        if self.undo_stack.last() != Some(&snap) {
            if self.undo_stack.len() >= MAX_UNDO_HISTORY {
                self.undo_stack.remove(0);
            }
            self.undo_stack.push(snap);
        }
        self.redo_stack.clear();
    }

    /// After an edit: the walk over the history and the column of `↑`/`↓`
    /// end.
    fn edited(&mut self) {
        self.preferred_col = None;
        self.history_cursor = None;
    }

    fn delete_selection_inner(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            self.anchor = None;
            return false;
        };
        self.text.replace_range(start..end, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    /// Inserts `s` (normalizing CRLF/CR to LF), replacing any active selection.
    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() && !self.has_selection() {
            return;
        }
        let normalized = normalize_newlines(s);
        self.push_undo();
        self.delete_selection_inner();
        self.text.insert_str(self.cursor, &normalized);
        self.cursor += normalized.len();
        self.preferred_col = None;
        self.history_cursor = None;
    }

    /// Replaces the bytes `range` with `s` (one undo step) and puts the
    /// cursor after it: accepting a completion (SPEC 09).
    pub fn replace_range(&mut self, range: std::ops::Range<usize>, s: &str) {
        let end = range.end.min(self.text.len());
        let start = range.start.min(end);
        if !self.text.is_char_boundary(start) || !self.text.is_char_boundary(end) {
            return;
        }
        let normalized = normalize_newlines(s);
        self.follow = true;
        if self.text[start..end] == *normalized {
            self.cursor = start + normalized.len();
            self.anchor = None;
            return;
        }
        self.push_undo();
        self.text.replace_range(start..end, &normalized);
        self.cursor = start + normalized.len();
        self.anchor = None;
        self.preferred_col = None;
        self.history_cursor = None;
    }

    pub fn insert_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        self.insert_str(s);
    }

    pub fn insert_newline(&mut self) {
        self.insert_str("\n");
    }

    /// Backspace: deletes selection, or the character before the cursor.
    pub fn backspace(&mut self) -> bool {
        if self.has_selection() {
            self.push_undo();
            self.delete_selection_inner();
            self.preferred_col = None;
            self.history_cursor = None;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.text, self.cursor);
        self.push_undo();
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        self.anchor = None;
        self.preferred_col = None;
        self.history_cursor = None;
        true
    }

    /// Delete: deletes selection, or the character after the cursor.
    pub fn delete_forward(&mut self) -> bool {
        if self.has_selection() {
            self.push_undo();
            self.delete_selection_inner();
            self.preferred_col = None;
            self.history_cursor = None;
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, self.cursor);
        self.push_undo();
        self.text.replace_range(self.cursor..next, "");
        self.anchor = None;
        self.preferred_col = None;
        self.history_cursor = None;
        true
    }

    /// Deletes from the previous word boundary to the cursor (or the selection).
    pub fn delete_word_backward(&mut self) -> bool {
        if self.has_selection() {
            return self.backspace();
        }
        if self.cursor == 0 {
            return false;
        }
        let start = prev_word_boundary(&self.text, self.cursor);
        if start == self.cursor {
            return false;
        }
        self.push_undo();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.anchor = None;
        self.preferred_col = None;
        self.history_cursor = None;
        true
    }

    /// Deletes from the cursor to the next word boundary (or the selection).
    pub fn delete_word_forward(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_forward();
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let end = next_word_boundary(&self.text, self.cursor);
        if end == self.cursor {
            return false;
        }
        self.push_undo();
        self.text.replace_range(self.cursor..end, "");
        self.anchor = None;
        self.preferred_col = None;
        self.history_cursor = None;
        true
    }

    /// `Backspace` with its modifiers: a character, a word or up to the start
    /// of the line (or the selection).
    pub fn erase_back(&mut self, reach: Reach) -> bool {
        match reach {
            Reach::Char => self.backspace(),
            Reach::Word => self.delete_word_backward(),
            Reach::Line if self.has_selection() => self.backspace(),
            Reach::Line => self.erase(reach.back(&self.text, self.cursor)..self.cursor),
        }
    }

    /// `Delete` with its modifiers.
    pub fn erase_forward(&mut self, reach: Reach) -> bool {
        match reach {
            Reach::Char => self.delete_forward(),
            Reach::Word => self.delete_word_forward(),
            Reach::Line if self.has_selection() => self.delete_forward(),
            Reach::Line => self.erase(self.cursor..reach.forward(&self.text, self.cursor)),
        }
    }

    fn erase(&mut self, range: std::ops::Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.push_undo();
        self.cursor = range.start;
        self.text.replace_range(range, "");
        self.anchor = None;
        self.edited();
        true
    }

    /// `←` with its modifiers.
    pub fn go_left(&mut self, reach: Reach, extend: bool) {
        match reach {
            Reach::Char => self.move_left(extend),
            Reach::Word => self.move_word_left(extend),
            Reach::Line => self.move_home(extend),
        }
    }

    /// `→` with its modifiers.
    pub fn go_right(&mut self, reach: Reach, extend: bool) {
        match reach {
            Reach::Char => self.move_right(extend),
            Reach::Word => self.move_word_right(extend),
            Reach::Line => self.move_end(extend),
        }
    }

    /// Clears the editor after submitting a command.
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.history_cursor = None;
        self.draft_backup.clear();
        self.scroll_line = 0;
        self.scroll_x = 0.0;
        self.follow = true;
        self.preferred_col = None;
    }

    // --- Movement & Selection -----------------------------------------------

    fn apply_cursor_move(&mut self, new_cursor: usize, extend: bool) {
        self.follow = true;
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = new_cursor;
        if self.anchor == Some(self.cursor) {
            self.anchor = None;
        }
    }

    pub fn move_left(&mut self, extend: bool) {
        self.follow = true;
        self.preferred_col = None;
        if !extend && let Some((start, _)) = self.selection_range() {
            self.cursor = start;
            self.anchor = None;
            return;
        }
        let target = prev_char_boundary(&self.text, self.cursor);
        self.apply_cursor_move(target, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        self.follow = true;
        self.preferred_col = None;
        if !extend && let Some((_, end)) = self.selection_range() {
            self.cursor = end;
            self.anchor = None;
            return;
        }
        let target = next_char_boundary(&self.text, self.cursor);
        self.apply_cursor_move(target, extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.preferred_col = None;
        let target = prev_word_boundary(&self.text, self.cursor);
        self.apply_cursor_move(target, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.preferred_col = None;
        let target = next_word_boundary(&self.text, self.cursor);
        self.apply_cursor_move(target, extend);
    }

    /// Moves cursor to the beginning of the current logical line.
    pub fn move_home(&mut self, extend: bool) {
        self.preferred_col = None;
        let (line, _) = self.cursor_line_col();
        let (start, _) = self.line_byte_bounds(line);
        self.apply_cursor_move(start, extend);
    }

    /// Moves cursor to the end of the current logical line.
    pub fn move_end(&mut self, extend: bool) {
        self.preferred_col = None;
        let (line, _) = self.cursor_line_col();
        let (_, end) = self.line_byte_bounds(line);
        self.apply_cursor_move(end, extend);
    }

    /// Moves cursor up one logical line. Returns `false` if already on line 0.
    pub fn move_up(&mut self, extend: bool) -> bool {
        let (line, col) = self.cursor_line_col();
        if line == 0 {
            return false;
        }
        let target_col = *self.preferred_col.get_or_insert(col);
        let target = self.line_col_to_byte(line - 1, target_col);
        self.apply_cursor_move(target, extend);
        true
    }

    /// Moves cursor down one logical line. Returns `false` if already on the last line.
    pub fn move_down(&mut self, extend: bool) -> bool {
        let (line, col) = self.cursor_line_col();
        if line + 1 >= self.line_count() {
            return false;
        }
        let target_col = *self.preferred_col.get_or_insert(col);
        let target = self.line_col_to_byte(line + 1, target_col);
        self.apply_cursor_move(target, extend);
        true
    }

    pub fn select_all(&mut self) {
        self.follow = true;
        self.preferred_col = None;
        if self.text.is_empty() {
            self.anchor = None;
            self.cursor = 0;
        } else {
            self.anchor = Some(0);
            self.cursor = self.text.len();
        }
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    // --- Mouse selection helpers --------------------------------------------

    /// Places cursor at `(line, col)`, optionally extending the selection (drag).
    pub fn set_cursor_at_line_col(&mut self, line: usize, col: usize, extend: bool) {
        self.preferred_col = None;
        let max_line = self.line_count().saturating_sub(1);
        let target = self.line_col_to_byte(line.min(max_line), col);
        self.apply_cursor_move(target, extend);
    }

    /// Double-click: selects the word (or whitespace run) containing `(line, col)`.
    pub fn select_word_at_line_col(&mut self, line: usize, col: usize) {
        self.follow = true;
        self.preferred_col = None;
        let max_line = self.line_count().saturating_sub(1);
        let byte = self.line_col_to_byte(line.min(max_line), col);
        if self.text.is_empty() {
            self.anchor = None;
            self.cursor = 0;
            return;
        }
        let (start, end) = word_bounds_at(&self.text, byte);
        self.anchor = (start != end).then_some(start);
        self.cursor = end;
    }

    /// Triple-click: selects the entire logical line `line`.
    pub fn select_line_at(&mut self, line: usize) {
        self.follow = true;
        self.preferred_col = None;
        let max_line = self.line_count().saturating_sub(1);
        let (start, end) = self.line_byte_bounds(line.min(max_line));
        self.anchor = (start != end).then_some(start);
        self.cursor = end;
    }

    // --- Clipboard helpers --------------------------------------------------

    pub fn copy(&self) -> Option<String> {
        self.selected_text().map(str::to_owned)
    }

    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?.to_owned();
        self.push_undo();
        self.delete_selection_inner();
        self.preferred_col = None;
        self.history_cursor = None;
        Some(text)
    }

    pub fn paste(&mut self, text: &str) {
        self.insert_str(text);
    }

    // --- Undo / Redo --------------------------------------------------------

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.follow = true;
        self.redo_stack.push(EditSnapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.text = prev.text;
        self.cursor = prev.cursor;
        self.anchor = prev.anchor;
        self.preferred_col = None;
        self.history_cursor = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.follow = true;
        self.undo_stack.push(EditSnapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.text = next.text;
        self.cursor = next.cursor;
        self.anchor = next.anchor;
        self.preferred_col = None;
        self.history_cursor = None;
        true
    }

    // --- History navigation -------------------------------------------------

    /// Handles Up arrow: moves up a line inside multiline text, or walks back
    /// through `history` (oldest..newest) when on the first line without Shift.
    pub fn move_up_or_history(&mut self, extend: bool, history: &[String]) -> bool {
        if self.move_up(extend) {
            return true;
        }
        if extend {
            return false;
        }
        self.history_up(history)
    }

    /// Handles Down arrow: moves down a line inside multiline text, or walks
    /// forward through `history` toward the saved draft when on the last line.
    pub fn move_down_or_history(&mut self, extend: bool, history: &[String]) -> bool {
        if self.move_down(extend) {
            return true;
        }
        if extend {
            return false;
        }
        self.history_down(history)
    }

    /// Walks backward in `history` (oldest..newest), saving the current draft on
    /// first entry. Cursor is placed at the end of line 0 so repeated Up presses
    /// continue traversing history even across multiline entries.
    pub fn history_up(&mut self, history: &[String]) -> bool {
        if history.is_empty() {
            return false;
        }
        let next_idx = match self.history_cursor {
            None => {
                self.draft_backup = self.text.clone();
                history.len() - 1
            }
            Some(0) => return false,
            Some(idx) => idx - 1,
        };
        self.push_undo();
        self.history_cursor = Some(next_idx);
        self.text = history[next_idx].clone();
        self.anchor = None;
        self.preferred_col = None;
        let (_, first_line_end) = self.line_byte_bounds(0);
        self.cursor = first_line_end;
        true
    }

    /// Walks forward in `history` (oldest..newest), restoring the saved draft
    /// when moving past the newest entry.
    pub fn history_down(&mut self, history: &[String]) -> bool {
        let Some(idx) = self.history_cursor else {
            return false;
        };
        self.push_undo();
        if idx + 1 < history.len() {
            let next_idx = idx + 1;
            self.history_cursor = Some(next_idx);
            self.text = history[next_idx].clone();
        } else {
            self.history_cursor = None;
            self.text = std::mem::take(&mut self.draft_backup);
        }
        self.anchor = None;
        self.preferred_col = None;
        self.cursor = self.text.len();
        true
    }
}

/// Whether pressing Enter (with `shift` held or not) should submit the command
/// rather than inserting a newline.
#[allow(dead_code)]
pub fn should_submit(submit_on_enter: bool, shift: bool) -> bool {
    submit_on_enter != shift
}

/// Builds a consecutively-deduplicated session history (oldest..newest) from
/// command strings, skipping empty/whitespace-only entries.
#[allow(dead_code)]
pub fn session_history<'a>(commands: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for cmd in commands {
        if cmd.trim().is_empty() {
            continue;
        }
        if out.last().map(String::as_str) == Some(cmd) {
            continue;
        }
        out.push(cmd.to_owned());
    }
    out
}

/// Prepends a NUL to `bytes` for a shell that loses the first key after a
/// resize, when the PTY was `resized` since the last input at the prompt.
///
/// Git Bash (MSYS bash) under ConPTY drops the first key that arrives after
/// the console is resized about half the time (`echo` runs as `cho`). The
/// NUL takes that loss; when it does arrive, readline reads it as
/// `set-mark` and the line is unchanged.
pub fn guard_after_resize(bytes: &mut Vec<u8>, shell: ShellKind, resized: bool) {
    if resized && cfg!(windows) && shell == ShellKind::Bash {
        bytes.insert(0, 0);
    }
}

/// Encodes `text` for writing to the PTY and executing it.
///
/// - Single-line commands are terminated with `\r`.
/// - Multiline commands are wrapped in bracketed paste (`ESC [ 200 ~` …
///   `ESC [ 201 ~`) before the trailing `\r` when `bracketed_paste` is active;
///   otherwise newlines are sent adapted to `shell`.
#[allow(dead_code)]
pub fn format_for_pty(text: &str, bracketed_paste: bool, shell: ShellKind) -> Vec<u8> {
    let normalized = normalize_newlines(text);
    if !normalized.contains('\n') {
        let mut out = Vec::with_capacity(normalized.len() + 1);
        out.extend_from_slice(normalized.as_bytes());
        out.push(b'\r');
        return out;
    }
    if bracketed_paste {
        let mut out = Vec::with_capacity(normalized.len() + 13);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(normalized.as_bytes());
        out.extend_from_slice(b"\x1b[201~\r");
        return out;
    }
    let mut out = Vec::with_capacity(normalized.len() + 4);
    match shell {
        ShellKind::Pwsh | ShellKind::PowerShell => {
            // Without bracketed paste, PSReadLine accepts LF as a literal newline
            // or executes on CR; send LF between lines and CR to submit.
            out.extend_from_slice(normalized.as_bytes());
            out.push(b'\r');
        }
        ShellKind::Bash | ShellKind::Zsh | ShellKind::Fish | ShellKind::Other => {
            out.extend_from_slice(normalized.as_bytes());
            out.push(b'\r');
        }
    }
    out
}

fn normalize_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_owned();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn prev_char_boundary(s: &str, byte: usize) -> usize {
    if byte == 0 {
        return 0;
    }
    let mut i = byte.min(s.len()) - 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub(crate) fn next_char_boundary(s: &str, byte: usize) -> usize {
    if byte >= s.len() {
        return s.len();
    }
    let mut i = byte + 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharClass {
    Whitespace,
    Word,
    Punct,
}

pub(crate) fn classify_char(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Whitespace
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

pub(crate) fn prev_word_boundary(s: &str, byte: usize) -> usize {
    let mut i = byte.min(s.len());
    if i == 0 {
        return 0;
    }
    // Skip any whitespace immediately to the left.
    while i > 0 {
        let prev = prev_char_boundary(s, i);
        let c = s[prev..i].chars().next().unwrap_or(' ');
        if classify_char(c) != CharClass::Whitespace {
            break;
        }
        i = prev;
    }
    if i == 0 {
        return 0;
    }
    // Consume a contiguous run of the same class (Word or Punct).
    let prev = prev_char_boundary(s, i);
    let target_class = classify_char(s[prev..i].chars().next().unwrap_or(' '));
    i = prev;
    while i > 0 {
        let p = prev_char_boundary(s, i);
        let c = s[p..i].chars().next().unwrap_or(' ');
        if classify_char(c) != target_class {
            break;
        }
        i = p;
    }
    i
}

pub(crate) fn next_word_boundary(s: &str, byte: usize) -> usize {
    let mut i = byte.min(s.len());
    if i >= s.len() {
        return s.len();
    }
    // Skip any whitespace immediately to the right.
    while i < s.len() {
        let next = next_char_boundary(s, i);
        let c = s[i..next].chars().next().unwrap_or(' ');
        if classify_char(c) != CharClass::Whitespace {
            break;
        }
        i = next;
    }
    if i >= s.len() {
        return s.len();
    }
    // Consume a contiguous run of the same class.
    let next = next_char_boundary(s, i);
    let target_class = classify_char(s[i..next].chars().next().unwrap_or(' '));
    i = next;
    while i < s.len() {
        let n = next_char_boundary(s, i);
        let c = s[i..n].chars().next().unwrap_or(' ');
        if classify_char(c) != target_class {
            break;
        }
        i = n;
    }
    i
}

fn word_bounds_at(s: &str, byte: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let idx = if byte >= s.len() {
        prev_char_boundary(s, s.len())
    } else {
        byte
    };
    let c = s[idx..].chars().next().unwrap_or(' ');
    if c == '\n' {
        return (idx, idx);
    }
    let class = classify_char(c);
    let mut start = idx;
    while start > 0 {
        let prev = prev_char_boundary(s, start);
        let ch = s[prev..start].chars().next().unwrap_or('\n');
        if ch == '\n' || classify_char(ch) != class {
            break;
        }
        start = prev;
    }
    let mut end = next_char_boundary(s, idx);
    while end < s.len() {
        let next = next_char_boundary(s, end);
        let ch = s[end..next].chars().next().unwrap_or('\n');
        if ch == '\n' || classify_char(ch) != class {
            break;
        }
        end = next;
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_and_selecting_up_to_the_edges_of_the_line() {
        let mut ed = InputEditor::with_text("one two\nthree four");
        ed.set_cursor_at_line_col(1, 6, false);
        ed.go_left(Reach::Line, true);
        assert_eq!(ed.selected_text(), Some("three "));
        ed.go_right(Reach::Line, true);
        assert_eq!(ed.selected_text(), Some("four"));
        // With a selection, only it goes.
        assert!(ed.erase_back(Reach::Line));
        assert_eq!(ed.text(), "one two\nthree ");
        assert!(ed.erase_back(Reach::Line));
        assert_eq!(ed.text(), "one two\n");
        // From the start of the line it joins the one before.
        assert!(ed.erase_back(Reach::Line));
        assert_eq!((ed.text(), ed.cursor()), ("one two", 7));
        assert!(!ed.erase_forward(Reach::Line));
        assert!(ed.undo() && ed.undo());
        assert_eq!(ed.text(), "one two\nthree ");
        ed.set_cursor_at_line_col(0, 3, false);
        assert!(ed.erase_forward(Reach::Line));
        assert_eq!((ed.text(), ed.cursor()), ("one\nthree ", 3));
        ed.set_cursor_at_line_col(0, 0, false);
        assert!(!ed.erase_back(Reach::Line));
    }

    #[test]
    fn insert_delete_and_unicode() {
        let mut ed = InputEditor::new();
        assert!(ed.is_empty());
        assert_eq!(ed.line_count(), 1);
        assert_eq!(ed.cursor_line_col(), (0, 0));

        ed.insert_str("echo café 🚀");
        assert_eq!(ed.text(), "echo café 🚀");
        assert_eq!(ed.cursor_line_col(), (0, 11));

        assert!(ed.backspace());
        assert_eq!(ed.text(), "echo café ");
        ed.move_left(false);
        assert!(ed.delete_forward());
        assert_eq!(ed.text(), "echo café");
        ed.move_left(false);
        assert!(ed.delete_forward());
        assert_eq!(ed.text(), "echo caf");
    }

    #[test]
    fn multiline_navigation_and_preferred_col() {
        let mut ed = InputEditor::new();
        ed.insert_str("first line\nhi\nthird line");
        assert_eq!(ed.line_count(), 3);
        assert_eq!(ed.cursor_line_col(), (2, 10));

        // Moving up clamps to "hi" (col 2), then moving up again restores col 10.
        assert!(ed.move_up(false));
        assert_eq!(ed.cursor_line_col(), (1, 2));
        assert!(ed.move_up(false));
        assert_eq!(ed.cursor_line_col(), (0, 10));
        assert!(!ed.move_up(false));

        // Down back to line 2.
        assert!(ed.move_down(false));
        assert_eq!(ed.cursor_line_col(), (1, 2));
        assert!(ed.move_down(false));
        assert_eq!(ed.cursor_line_col(), (2, 10));
        assert!(!ed.move_down(false));

        // Home / End stay on current logical line.
        ed.move_home(false);
        assert_eq!(ed.cursor_line_col(), (2, 0));
        ed.move_end(false);
        assert_eq!(ed.cursor_line_col(), (2, 10));
    }

    #[test]
    fn word_movement_and_deletion() {
        let mut ed = InputEditor::new();
        ed.insert_str("git commit -m \"hello world\"");
        ed.move_word_left(false);
        assert_eq!(&ed.text()[ed.cursor()..], "\"");
        ed.move_word_left(false);
        assert_eq!(&ed.text()[ed.cursor()..], "world\"");
        ed.move_word_left(false);
        assert_eq!(&ed.text()[ed.cursor()..], "hello world\"");

        assert!(ed.delete_word_forward());
        assert_eq!(ed.text(), "git commit -m \" world\"");
        assert!(ed.delete_word_backward());
        assert_eq!(ed.text(), "git commit -m  world\"");
        assert!(ed.delete_word_backward());
        assert_eq!(ed.text(), "git commit - world\"");
    }

    #[test]
    fn keyboard_and_mouse_selection_and_clipboard() {
        let mut ed = InputEditor::new();
        ed.insert_str("alpha beta\ngamma delta");

        // Double click selects word "beta".
        ed.select_word_at_line_col(0, 7);
        assert_eq!(ed.selected_text(), Some("beta"));
        assert_eq!(ed.copy().as_deref(), Some("beta"));

        // Cut removes selection.
        assert_eq!(ed.cut().as_deref(), Some("beta"));
        assert_eq!(ed.text(), "alpha \ngamma delta");

        // Paste multiline text (CRLF normalized to LF).
        ed.paste("one\r\ntwo");
        assert_eq!(ed.text(), "alpha one\ntwo\ngamma delta");

        // Triple click selects entire line 1 ("two").
        ed.select_line_at(1);
        assert_eq!(ed.selected_text(), Some("two"));

        // Drag selection with set_cursor_at_line_col.
        ed.set_cursor_at_line_col(0, 0, false);
        ed.set_cursor_at_line_col(0, 5, true);
        assert_eq!(ed.selected_text(), Some("alpha"));

        // Select all + replace.
        ed.select_all();
        assert_eq!(ed.selected_text(), Some("alpha one\ntwo\ngamma delta"));
        ed.insert_str("replaced");
        assert_eq!(ed.text(), "replaced");
        assert!(!ed.has_selection());
    }

    #[test]
    fn undo_and_redo_stack() {
        let mut ed = InputEditor::new();
        ed.insert_str("one");
        ed.insert_str(" two");
        ed.insert_str(" three");
        assert_eq!(ed.text(), "one two three");

        assert!(ed.undo());
        assert_eq!(ed.text(), "one two");
        assert!(ed.undo());
        assert_eq!(ed.text(), "one");
        assert!(ed.redo());
        assert_eq!(ed.text(), "one two");

        // New edit clears redo stack.
        ed.insert_str(" four");
        assert!(!ed.redo());
        assert_eq!(ed.text(), "one two four");
    }

    #[test]
    fn history_navigation_preserves_draft_and_deduplicates() {
        let hist = session_history(["ls", "ls", "  ", "git status", "echo a\necho b"]);
        assert_eq!(hist, ["ls", "git status", "echo a\necho b"]);

        let mut ed = InputEditor::new();
        ed.insert_str("my draft");

        // Up on line 0 enters history from newest.
        assert!(ed.move_up_or_history(false, &hist));
        assert_eq!(ed.text(), "echo a\necho b");
        // Cursor is on line 0 so another Up continues walking history.
        assert_eq!(ed.cursor_line_col().0, 0);
        assert!(ed.move_up_or_history(false, &hist));
        assert_eq!(ed.text(), "git status");
        assert!(ed.move_up_or_history(false, &hist));
        assert_eq!(ed.text(), "ls");
        // At oldest entry, further Up does nothing.
        assert!(!ed.move_up_or_history(false, &hist));

        // Down walks forward and restores the draft.
        assert!(ed.move_down_or_history(false, &hist));
        assert_eq!(ed.text(), "git status");
        assert!(ed.move_down_or_history(false, &hist));
        assert_eq!(ed.text(), "echo a\necho b");
        assert!(ed.move_down_or_history(false, &hist));
        assert_eq!(ed.text(), "my draft");
        assert!(!ed.move_down_or_history(false, &hist));
    }

    #[test]
    fn ensure_cursor_visible_scrolls_internally() {
        let mut ed = InputEditor::new();
        ed.insert_str("1\n2\n3\n4\n5\n6\n7\n8\n9\n10");
        ed.ensure_cursor_visible(4);
        assert_eq!(ed.scroll_line(), 6);

        ed.set_cursor_at_line_col(1, 0, false);
        ed.ensure_cursor_visible(4);
        assert_eq!(ed.scroll_line(), 1);
    }

    #[test]
    fn submit_on_enter_and_format_for_pty() {
        assert!(should_submit(true, false));
        assert!(!should_submit(true, true));
        assert!(!should_submit(false, false));
        assert!(should_submit(false, true));

        assert_eq!(format_for_pty("ls -la", true, ShellKind::Bash), b"ls -la\r");
        assert_eq!(
            format_for_pty("echo 1\necho 2", true, ShellKind::Bash),
            b"\x1b[200~echo 1\necho 2\x1b[201~\r"
        );
        assert_eq!(
            format_for_pty("echo 1\r\necho 2", false, ShellKind::Pwsh),
            b"echo 1\necho 2\r"
        );
    }

    #[test]
    fn nul_guard_only_for_bash_after_a_resize_on_windows() {
        let guarded = |shell, resized| {
            let mut bytes = b"ls\r".to_vec();
            guard_after_resize(&mut bytes, shell, resized);
            bytes
        };
        let expected: &[u8] = if cfg!(windows) { b"\0ls\r" } else { b"ls\r" };
        assert_eq!(guarded(ShellKind::Bash, true), expected);
        assert_eq!(guarded(ShellKind::Bash, false), b"ls\r");
        assert_eq!(guarded(ShellKind::Pwsh, true), b"ls\r");
        assert_eq!(guarded(ShellKind::Zsh, true), b"ls\r");
    }

    #[test]
    fn completion_provider_contract_and_cursor_rect() {
        struct MockProvider;
        impl CompletionProvider for MockProvider {
            fn ghost_text(&self, snapshot: &EditorSnapshot) -> Option<String> {
                snapshot
                    .text
                    .starts_with("git st")
                    .then(|| "atus".to_owned())
            }

            fn completions(&self, snapshot: &EditorSnapshot) -> Vec<CompletionItem> {
                if snapshot.text.starts_with("git ") {
                    vec![CompletionItem {
                        label: "status".to_owned(),
                        insert_text: "status".to_owned(),
                        detail: Some("Show working tree status".to_owned()),
                        kind: CompletionKind::Git,
                        replace: 4..snapshot.text.len(),
                    }]
                } else {
                    Vec::new()
                }
            }
        }

        let mut ed = InputEditor::new();
        ed.insert_str("git st");
        let rect = Rect::new(100.0, 420.0, 2.0, 18.0);
        ed.set_cursor_pixel_rect(rect);
        assert_eq!(ed.cursor_pixel_rect(), rect);

        let snap = ed.snapshot(Some(PathBuf::from("/repo")), None, ShellKind::Bash);
        let null = NullCompletionProvider;
        assert_eq!(null.ghost_text(&snap), None);
        assert!(null.completions(&snap).is_empty());

        let mock = MockProvider;
        assert_eq!(mock.ghost_text(&snap).as_deref(), Some("atus"));
        assert_eq!(mock.completions(&snap).len(), 1);
    }

    /// A frame with a mono font of 10 px in a view of `cols` cells.
    fn show(ed: &mut InputEditor, cols: f32) {
        let longest = ed.lines().iter().map(|l| l.chars().count()).max();
        ed.update_view(ViewFit {
            cursor_x: ed.cursor_line_col().1 as f32 * 10.0,
            content_w: longest.unwrap_or(0) as f32 * 10.0,
            view_w: cols * 10.0,
            cell_w: 10.0,
            max_lines: 8,
        });
    }

    /// Cursor position in the view, in cells.
    fn cursor_cell(ed: &InputEditor) -> f32 {
        ed.cursor_line_col().1 as f32 - ed.scroll_x() / 10.0
    }

    #[test]
    fn the_wheel_scrolls_a_long_input() {
        let mut ed = InputEditor::new();
        ed.insert_str(&vec!["line"; 20].join("\n"));
        show(&mut ed, 40.0);
        assert_eq!(ed.scroll_line(), 12);
        // The wheel goes up; the next frames keep it there.
        ed.set_scroll_line(3);
        show(&mut ed, 40.0);
        show(&mut ed, 40.0);
        assert_eq!(ed.scroll_line(), 3);
        // Typing goes back to the cursor.
        ed.insert_char('x');
        show(&mut ed, 40.0);
        assert_eq!(ed.scroll_line(), 12);
    }

    #[test]
    fn the_cursor_of_a_long_line_stays_in_view() {
        let long = "0123456789".repeat(12);
        type Step = fn(&mut InputEditor);
        let steps: [(&str, Step); 13] = [
            ("type", |ed| ed.insert_char('x')),
            ("paste", |ed| ed.paste("pasted text")),
            ("backspace", |ed| assert!(ed.backspace())),
            ("home", |ed| ed.move_home(false)),
            ("right", |ed| ed.move_right(false)),
            ("end", |ed| ed.move_end(false)),
            ("left", |ed| (0..60).for_each(|_| ed.move_left(false))),
            ("delete", |ed| assert!(ed.delete_forward())),
            ("word", |ed| ed.move_word_left(true)),
            ("undo", |ed| assert!(ed.undo())),
            ("redo", |ed| assert!(ed.redo())),
            ("history", |ed| {
                assert!(ed.history_up(&["y".repeat(200)]));
            }),
            ("back", |ed| assert!(ed.history_down(&[]))),
        ];
        let mut ed = InputEditor::new();
        ed.insert_str(&long);
        for (name, step) in steps {
            step(&mut ed);
            show(&mut ed, 40.0);
            let at = cursor_cell(&ed);
            assert!((0.0..=40.0).contains(&at), "{name}: {at}");
        }
        // Four cells of margin towards the side it moves to.
        ed.clear();
        ed.insert_str(&long);
        show(&mut ed, 40.0);
        assert_eq!(cursor_cell(&ed), 36.0);
        (0..40).for_each(|_| ed.move_left(false));
        show(&mut ed, 40.0);
        assert_eq!(cursor_cell(&ed), 4.0);
    }

    #[test]
    fn the_horizontal_scroll_ends_when_the_text_fits() {
        let mut ed = InputEditor::new();
        ed.insert_str(&"x".repeat(50));
        show(&mut ed, 40.0);
        assert!(ed.scroll_x() > 0.0);
        // Another line, longer than the view, keeps it.
        ed.insert_str("\n");
        ed.insert_str(&"y".repeat(50));
        show(&mut ed, 40.0);
        assert!(ed.scroll_x() > 0.0);
        // A wider view.
        show(&mut ed, 60.0);
        assert_eq!(ed.scroll_x(), 0.0);
        // A shorter text.
        show(&mut ed, 40.0);
        assert!(ed.scroll_x() > 0.0);
        ed.select_all();
        ed.insert_str("short");
        show(&mut ed, 40.0);
        assert_eq!(ed.scroll_x(), 0.0);
    }
}
