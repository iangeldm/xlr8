//! Editable line-based text buffer for the built-in code editor (SPEC 18).
//!
//! Stores lines as `Vec<String>` (without line endings, always at least one
//! line) and keeps line-range undo/redo deltas capped at [`MAX_UNDO_ENTRIES`]
//! so local edits stay O(1) in line length and memory stays bounded up to
//! 100 000 lines.
//!
//! Preserves original `LF`/`CRLF` line endings and encoding on round-trip,
//! tracks exact clean/dirty state via monotonic version ids across undo/redo,
//! and implements local coding aids: auto-close pairs, auto-indent,
//! `Tab`/`Shift+Tab`, language-aware comment toggling, move/duplicate lines,
//! matching bracket lookup, and single / Replace All operations.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Maximum number of undo entries kept per buffer.
pub const MAX_UNDO_ENTRIES: usize = 500;
/// Consecutive single-line character insertions within this window merge into
/// one undo entry.
const UNDO_COALESCE_WINDOW: Duration = Duration::from_millis(400);
/// Maximum number of lines scanned when looking for a matching bracket.
const BRACKET_SCAN_LIMIT: usize = 5_000;

/// How the text of a file is written on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Latin-1 and what Windows adds to it.
    Windows1252,
}

/// What Windows-1252 has from `0x80` to `0x9F`; the rest is as in Unicode.
/// The five bytes it leaves out stand for themselves, so every byte comes
/// back as it was.
const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

impl Encoding {
    /// The encoding of a whole file: what its byte order mark tells, or
    /// UTF-8, unless its bytes are not.
    pub fn of(bytes: &[u8]) -> Self {
        match bytes {
            [0xEF, 0xBB, 0xBF, ..] => Self::Utf8Bom,
            [0xFF, 0xFE, ..] => Self::Utf16Le,
            [0xFE, 0xFF, ..] => Self::Utf16Be,
            _ if std::str::from_utf8(bytes).is_ok() => Self::Utf8,
            _ => {
                // UTF-8 with a few damaged bytes is still read as such.
                let (mut good, mut bad) = (0usize, 0usize);
                for chunk in bytes.utf8_chunks() {
                    good += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
                    bad += usize::from(!chunk.invalid().is_empty());
                }
                if good > bad {
                    Self::Utf8
                } else {
                    Self::Windows1252
                }
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Windows1252 => "Windows-1252",
        }
    }
}

pub fn from_windows_1252(bytes: &[u8]) -> String {
    let char_of = |&b: &u8| match b {
        0x80..=0x9F => WINDOWS_1252[usize::from(b - 0x80)],
        _ => char::from(b),
    };
    bytes.iter().map(char_of).collect()
}

/// `None` if a character of `text` is not in Windows-1252.
pub fn to_windows_1252(text: &str) -> Option<Vec<u8>> {
    let byte_of = |c: char| match u32::from(c) {
        code @ (0..=0x7F | 0xA0..=0xFF) => u8::try_from(code).ok(),
        _ => {
            let at = WINDOWS_1252.iter().position(|&w| w == c)?;
            u8::try_from(0x80 + at).ok()
        }
    };
    text.chars().map(byte_of).collect()
}

/// Line ending style preserved across load and save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::Crlf => "\r\n",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
        }
    }
}

/// Cursor or selection endpoint inside a [`CodeBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct CursorPos {
    pub line: usize,
    /// Byte offset inside `lines[line]` (always on a valid UTF-8 char boundary).
    pub byte_col: usize,
}

impl CursorPos {
    pub const fn new(line: usize, byte_col: usize) -> Self {
        Self { line, byte_col }
    }
}

/// Sync state of an open buffer relative to the file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExternalFileState {
    #[default]
    Synced,
    ChangedOnDisk,
    DeletedOnDisk,
}

/// Editing behavior preferences passed into buffer editing operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditOptions {
    pub tab_size: u8,
    pub insert_spaces: bool,
    pub auto_close_brackets: bool,
}

impl Default for EditOptions {
    fn default() -> Self {
        Self {
            tab_size: 4,
            insert_spaces: true,
            auto_close_brackets: true,
        }
    }
}

impl EditOptions {
    pub fn indent_unit(self) -> String {
        if self.insert_spaces {
            " ".repeat(usize::from(self.tab_size.clamp(1, 8)))
        } else {
            "\t".to_owned()
        }
    }

    pub fn tab_width(self) -> usize {
        usize::from(self.tab_size.clamp(1, 8))
    }
}

/// Comment syntax used by [`CodeBuffer::toggle_comment`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentStyle {
    Line(&'static str),
    Block(&'static str, &'static str),
}

/// Detects the comment syntax for `path` based on extension or filename.
pub fn comment_style_for_path(path: &Path) -> CommentStyle {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match name.as_str() {
        "dockerfile" | "containerfile" | "makefile" | "gnumakefile" | "justfile" | ".gitignore"
        | ".gitattributes" | ".gitmodules" | ".dockerignore" | ".env" | ".npmrc"
        | ".editorconfig" => {
            return CommentStyle::Line("#");
        }
        _ if name.starts_with(".env.") || name.starts_with("dockerfile.") => {
            return CommentStyle::Line("#");
        }
        _ => {}
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "py" | "pyi" | "pyw" | "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "toml" | "yml"
        | "yaml" | "rb" | "pl" | "r" | "jl" | "ex" | "exs" | "nix" | "conf" | "ini" | "cfg"
        | "env" => CommentStyle::Line("#"),
        "sql" | "lua" | "hs" | "elm" => CommentStyle::Line("--"),
        "html" | "htm" | "xml" | "svg" | "md" | "markdown" | "vue" | "svelte" | "astro" => {
            CommentStyle::Block("<!--", "-->")
        }
        "mdx" => CommentStyle::Block("{/*", "*/}"),
        "dockerfile" => CommentStyle::Line("#"),
        "css" | "pcss" | "postcss" => CommentStyle::Block("/*", "*/"),
        "bat" | "cmd" => CommentStyle::Line("REM"),
        _ => CommentStyle::Line("//"),
    }
}

/// [`comment_style_for_path`] for the zone of `line`: an Astro file takes
/// `//` in its frontmatter, scripts and `{…}` expressions, CSS comments in
/// `<style>` and HTML ones in the markup (SPEC 22).
pub fn comment_style_at(path: &Path, lines: &[String], line: usize) -> CommentStyle {
    let astro = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("astro"));
    if !astro {
        return comment_style_for_path(path);
    }
    let above = &lines[..line.min(lines.len())];
    let mut rest = above.iter().skip_while(|l| l.trim().is_empty()).peekable();
    if rest.peek().is_some_and(|l| l.trim_end() == "---") {
        rest.next();
        if !rest.by_ref().any(|l| l.trim_end() == "---") {
            return CommentStyle::Line("//");
        }
    }
    let (mut script, mut style, mut depth) = (false, false, 0i32);
    for l in rest {
        if l.contains("<script") {
            script = true;
        }
        if l.contains("</script") {
            script = false;
        }
        if l.contains("<style") {
            style = true;
        }
        if l.contains("</style") {
            style = false;
        }
        if !script && !style {
            for c in l.chars() {
                match c {
                    '{' => depth += 1,
                    '}' => depth = (depth - 1).max(0),
                    _ => {}
                }
            }
        }
    }
    if style {
        CommentStyle::Block("/*", "*/")
    } else if script || depth > 0 {
        CommentStyle::Line("//")
    } else {
        CommentStyle::Block("<!--", "-->")
    }
}

#[derive(Debug, Clone)]
struct UndoEntry {
    start_line: usize,
    old_lines: Vec<String>,
    new_lines: Vec<String>,
    cursor_before: CursorPos,
    anchor_before: Option<CursorPos>,
    cursor_after: CursorPos,
    anchor_after: Option<CursorPos>,
    version_before: u64,
    version_after: u64,
    timestamp: Instant,
    coalescable: bool,
}

/// Undo and redo of a text. The buffers of one file share it (SPEC 40): undoing
/// in any of them takes back the last change, wherever it was made.
#[derive(Debug)]
struct History {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    next_version: u64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            next_version: 1,
        }
    }
}

/// Lines `start..start + removed` replaced by `added`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSplice {
    pub start: usize,
    pub removed: usize,
    pub added: Vec<String>,
}

/// What the buffers of a file have in common besides its lines.
#[derive(Debug, Clone, Copy)]
struct FileState {
    version: u64,
    saved_version: u64,
    disk_mtime: Option<SystemTime>,
    external_state: ExternalFileState,
    line_ending: LineEnding,
    encoding: Encoding,
}

/// Changes of a buffer for the others of its file.
#[derive(Debug)]
pub struct SharedEdit {
    pub splices: Vec<LineSplice>,
    state: FileState,
}

/// Editable line-based code buffer.
#[derive(Debug)]
pub struct CodeBuffer {
    pub lines: Vec<String>,
    pub line_ending: LineEnding,
    pub encoding: Encoding,
    pub cursor: CursorPos,
    pub anchor: Option<CursorPos>,
    pub preferred_col: Option<usize>,
    pub version: u64,
    pub saved_version: u64,
    pub disk_mtime: Option<SystemTime>,
    pub external_state: ExternalFileState,
    history: Rc<RefCell<History>>,
    /// Someone else than the other buffers of the file follows the changes:
    /// the rows of a diff.
    pub watched: bool,
    /// Changes the other buffers of the file have not seen; none are kept
    /// while there is no other.
    pending_splices: Vec<LineSplice>,
    /// The snippet being filled in: its stops move with every edit.
    pub snippet: Option<super::snippets::ActiveSnippetSession>,
    /// Queued incremental LSP deltas emitted by buffer mutations (SPEC 26).
    pending_lsp_deltas: Vec<crate::lsp::protocol::TextDocumentContentChangeEvent>,
}

impl Default for CodeBuffer {
    fn default() -> Self {
        Self::empty()
    }
}

impl CodeBuffer {
    /// Creates an empty, clean LF buffer.
    pub fn empty() -> Self {
        Self {
            lines: vec![String::new()],
            line_ending: LineEnding::Lf,
            encoding: Encoding::Utf8,
            cursor: CursorPos::default(),
            anchor: None,
            preferred_col: None,
            version: 0,
            saved_version: 0,
            disk_mtime: None,
            external_state: ExternalFileState::Synced,
            history: Rc::default(),
            watched: false,
            pending_splices: Vec::new(),
            snippet: None,
            pending_lsp_deltas: Vec::new(),
        }
    }

    /// Parses UTF-8 text (detecting optional BOM and `LF`/`CRLF` line endings).
    #[cfg(test)]
    pub fn from_str_with_meta(raw: &str, disk_mtime: Option<SystemTime>) -> Self {
        let (encoding, text) = match raw.strip_prefix('\u{FEFF}') {
            Some(stripped) => (Encoding::Utf8Bom, stripped),
            None => (Encoding::Utf8, raw),
        };
        let line_ending = if text.contains("\r\n") {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        };
        Self::from_normalized(text, line_ending, encoding, disk_mtime)
    }

    /// Parses raw UTF-8 bytes into a [`CodeBuffer`].
    #[cfg(test)]
    pub fn from_bytes(
        bytes: &[u8],
        disk_mtime: Option<SystemTime>,
    ) -> Result<Self, std::str::Utf8Error> {
        let raw = std::str::from_utf8(bytes)?;
        Ok(Self::from_str_with_meta(raw, disk_mtime))
    }

    /// Creates a [`CodeBuffer`] from already-normalized `\n`-delimited text
    /// plus preserved line ending and BOM metadata (e.g. from `Document`).
    pub fn from_normalized(
        text: &str,
        line_ending: LineEnding,
        encoding: Encoding,
        disk_mtime: Option<SystemTime>,
    ) -> Self {
        Self {
            lines: split_lines_preserving_trailing(text),
            line_ending,
            encoding,
            disk_mtime,
            ..Self::empty()
        }
    }

    /// Another buffer of the same file: the same text and history, with a
    /// cursor of its own.
    pub fn share(&self) -> Self {
        Self {
            lines: self.lines.clone(),
            line_ending: self.line_ending,
            encoding: self.encoding,
            version: self.version,
            saved_version: self.saved_version,
            disk_mtime: self.disk_mtime,
            external_state: self.external_state,
            history: Rc::clone(&self.history),
            ..Self::empty()
        }
    }

    fn is_shared(&self) -> bool {
        Rc::strong_count(&self.history) > 1
    }

    fn note_splice(&mut self, start: usize, removed: usize, added: &[String]) {
        if self.watched || self.is_shared() {
            self.pending_splices.push(LineSplice {
                start,
                removed,
                added: added.to_vec(),
            });
        }
    }

    /// The changes since the last call, for the other buffers of the file.
    pub fn take_shared_edit(&mut self) -> Option<SharedEdit> {
        if self.pending_splices.is_empty() {
            return None;
        }
        Some(SharedEdit {
            splices: std::mem::take(&mut self.pending_splices),
            state: FileState {
                version: self.version,
                saved_version: self.saved_version,
                disk_mtime: self.disk_mtime,
                external_state: self.external_state,
                line_ending: self.line_ending,
                encoding: self.encoding,
            },
        })
    }

    /// Takes the changes another buffer of the file made. The cursor stays in
    /// its text.
    pub fn follow(&mut self, edit: &SharedEdit) {
        self.snippet = None;
        for splice in &edit.splices {
            let start = splice.start.min(self.lines.len());
            let end = (start + splice.removed).min(self.lines.len());
            self.cursor = self.moved_by_splice(self.cursor, splice);
            self.anchor = self.anchor.map(|a| self.moved_by_splice(a, splice));
            self.lines.splice(start..end, splice.added.iter().cloned());
            if self.lines.is_empty() {
                self.lines.push(String::new());
            }
        }
        let state = edit.state;
        self.version = state.version;
        self.saved_version = state.saved_version;
        self.disk_mtime = state.disk_mtime;
        self.external_state = state.external_state;
        self.line_ending = state.line_ending;
        self.encoding = state.encoding;
        self.cursor = self.clamp_pos(self.cursor);
        self.anchor = self.anchor.map(|a| self.clamp_pos(a));
    }

    /// Where `pos` is once `splice` applies, before it does.
    fn moved_by_splice(&self, pos: CursorPos, splice: &LineSplice) -> CursorPos {
        let old = &self.lines[splice.start.min(self.lines.len())..];
        let old = &old[..splice.removed.min(old.len())];
        let new = &splice.added;
        let at = match pos.line.checked_sub(splice.start) {
            None => return pos,
            Some(i) if i >= old.len() => {
                return CursorPos::new(pos.line + new.len() - old.len(), pos.byte_col);
            }
            Some(i) => i,
        };
        let same = |(a, b): &(&String, &String)| a == b;
        let before = old.iter().zip(new).take_while(same).count();
        if at < before {
            return pos;
        }
        let after = old.iter().rev().zip(new.iter().rev());
        if old.len() - at <= after.take_while(same).count().min(new.len() - before) {
            return CursorPos::new(pos.line + new.len() - old.len(), pos.byte_col);
        }
        if old.len() != new.len() {
            let line = splice.start + at.min(new.len().saturating_sub(1));
            return CursorPos::new(line, pos.byte_col);
        }
        // The same line, changed: after the change it moves with its end.
        let (a, b) = (old[at].as_bytes(), new[at].as_bytes());
        let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let col = if pos.byte_col <= prefix {
            pos.byte_col
        } else {
            (pos.byte_col + b.len()).saturating_sub(a.len()).max(prefix)
        };
        CursorPos::new(pos.line, col)
    }

    /// Takes the text on disk, without unsaved changes to lose. The cursor
    /// stays; what could be undone is forgotten.
    pub fn reload(
        &mut self,
        text: &str,
        line_ending: LineEnding,
        encoding: Encoding,
        disk_mtime: Option<SystemTime>,
    ) {
        let lines = split_lines_preserving_trailing(text);
        let same = |(a, b): &(&String, &String)| a == b;
        let start = self.lines.iter().zip(&lines).take_while(same).count();
        let most = self.lines.len().min(lines.len()) - start;
        let rest = self.lines.iter().rev().zip(lines.iter().rev());
        let end = rest.take(most).take_while(same).count();
        let splice = LineSplice {
            start,
            removed: self.lines.len() - end - start,
            added: lines[start..lines.len() - end].to_vec(),
        };
        self.cursor = self.moved_by_splice(self.cursor, &splice);
        self.note_splice(start, splice.removed, &splice.added);
        self.lines = lines;
        self.cursor = self.clamp_pos(self.cursor);
        self.anchor = None;
        self.preferred_col = None;
        {
            let mut history = self.history.borrow_mut();
            history.undo.clear();
            history.redo.clear();
            self.version = history.next_version;
            history.next_version += 1;
        }
        self.pending_lsp_deltas.clear();
        self.line_ending = line_ending;
        self.encoding = encoding;
        self.mark_saved(self.version, disk_mtime);
    }

    /// Whether the buffer differs from the last saved state on disk.
    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
    }

    /// Marks `version` as saved on disk with `mtime`.
    pub fn mark_saved(&mut self, version: u64, mtime: Option<SystemTime>) {
        self.saved_version = version;
        if mtime.is_some() {
            self.disk_mtime = mtime;
        }
        self.external_state = ExternalFileState::Synced;
    }

    /// Number of lines in the buffer (always >= 1).
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Returns line `i` or `""` if out of range.
    pub fn line(&self, i: usize) -> &str {
        self.lines.get(i).map_or("", String::as_str)
    }

    /// True when the buffer's lines match `normalized` (`\n`-separated text)
    /// without allocating.
    pub fn equals_normalized(&self, normalized: &str) -> bool {
        let mut iter = normalized.split('\n');
        for line in &self.lines {
            if iter.next() != Some(line.as_str()) {
                return false;
            }
        }
        iter.next().is_none()
    }

    /// Moves to UTF-8 a text that no longer fits in Windows-1252, before it is
    /// saved: `true` when it did.
    pub fn widen_encoding(&mut self) -> bool {
        let fits = |line: &String| line.is_ascii() || to_windows_1252(line).is_some();
        let widen = self.encoding == Encoding::Windows1252 && !self.lines.iter().all(fits);
        if widen {
            self.encoding = Encoding::Utf8;
        }
        widen
    }

    /// Serializes the buffer back to bytes, preserving `line_ending` and
    /// `encoding`, and optionally trimming trailing spaces/tabs per line. What
    /// does not fit in Windows-1252 is written in UTF-8.
    pub fn serialize_bytes(&self, trim_trailing_whitespace: bool) -> Vec<u8> {
        let out = self.utf8_bytes(trim_trailing_whitespace);
        let to_bytes: fn(u16) -> [u8; 2] = match self.encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => return out,
            Encoding::Utf16Le => u16::to_le_bytes,
            Encoding::Utf16Be => u16::to_be_bytes,
            Encoding::Windows1252 => {
                return to_windows_1252(&String::from_utf8_lossy(&out)).unwrap_or(out);
            }
        };
        let text = String::from_utf8_lossy(&out);
        text.encode_utf16().flat_map(to_bytes).collect()
    }

    /// The text in UTF-8 whatever its encoding, so its bytes are those of
    /// `lines`; with the mark of those that have one.
    pub fn utf8_bytes(&self, trim_trailing_whitespace: bool) -> Vec<u8> {
        let sep = self.line_ending.as_str().as_bytes();
        let approx: usize =
            self.lines.iter().map(String::len).sum::<usize>() + self.lines.len() * sep.len() + 3;
        let mut out = Vec::with_capacity(approx);
        if !matches!(self.encoding, Encoding::Utf8 | Encoding::Windows1252) {
            out.extend_from_slice("\u{FEFF}".as_bytes());
        }
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.extend_from_slice(sep);
            }
            let slice = if trim_trailing_whitespace {
                line.trim_end_matches([' ', '\t'])
            } else {
                line.as_str()
            };
            out.extend_from_slice(slice.as_bytes());
        }
        out
    }

    /// Produces `\n`-joined text and line start byte offsets for syntax
    /// highlighting and search.
    pub fn to_arc_text_and_line_starts(&self) -> (Arc<str>, Arc<[u32]>) {
        let total: usize =
            self.lines.iter().map(String::len).sum::<usize>() + self.lines.len().saturating_sub(1);
        let mut text = String::with_capacity(total);
        let mut starts = Vec::with_capacity(self.lines.len());
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                text.push('\n');
            }
            starts.push(u32::try_from(text.len()).unwrap_or(u32::MAX));
            text.push_str(line);
        }
        (Arc::from(text), Arc::from(starts))
    }

    // -----------------------------------------------------------------------
    // Cursor, selection & coordinate helpers
    // -----------------------------------------------------------------------

    /// Clamps `pos` to a valid line and UTF-8 char boundary.
    pub fn clamp_pos(&self, pos: CursorPos) -> CursorPos {
        let line = pos.line.min(self.lines.len().saturating_sub(1));
        let s = &self.lines[line];
        let mut col = pos.byte_col.min(s.len());
        while col > 0 && !s.is_char_boundary(col) {
            col -= 1;
        }
        CursorPos::new(line, col)
    }

    /// Ordered `(start, end)` selection range if a non-empty selection exists.
    pub fn selection(&self) -> Option<(CursorPos, CursorPos)> {
        let a = self.anchor?;
        if a == self.cursor {
            return None;
        }
        if a < self.cursor {
            Some((a, self.cursor))
        } else {
            Some((self.cursor, a))
        }
    }

    /// Returns the selected text (joined with `\n`), or `None` if empty.
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        if start.line == end.line {
            return Some(self.lines[start.line][start.byte_col..end.byte_col].to_owned());
        }
        let mut out = String::new();
        out.push_str(&self.lines[start.line][start.byte_col..]);
        for line in &self.lines[start.line + 1..end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[end.line][..end.byte_col]);
        Some(out)
    }

    /// Visual column (0-based, expanding tabs to `tab_size` stops) of `pos`.
    pub fn visual_col(&self, pos: CursorPos, tab_size: usize) -> usize {
        let tab = tab_size.max(1);
        let line = self.line(pos.line);
        let end = pos.byte_col.min(line.len());
        let mut col = 0usize;
        for ch in line[..end].chars() {
            if ch == '\t' {
                col += tab - (col % tab);
            } else {
                col += 1;
            }
        }
        col
    }

    /// Byte offset inside `lines[line]` closest to `target_visual_col`.
    pub fn byte_col_at_visual(
        &self,
        line: usize,
        target_visual_col: usize,
        tab_size: usize,
    ) -> usize {
        let tab = tab_size.max(1);
        let s = self.line(line);
        let mut col = 0usize;
        for (byte_idx, ch) in s.char_indices() {
            if col >= target_visual_col {
                return byte_idx;
            }
            let step = if ch == '\t' { tab - (col % tab) } else { 1 };
            if target_visual_col < col + step {
                return if target_visual_col - col < step.div_ceil(2) {
                    byte_idx
                } else {
                    byte_idx + ch.len_utf8()
                };
            }
            col += step;
        }
        s.len()
    }

    /// Moves cursor to `pos`, extending selection when `extend` is true.
    pub fn set_cursor(&mut self, pos: CursorPos, extend: bool) {
        let pos = self.clamp_pos(pos);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = pos;
        self.preferred_col = None;
    }

    pub fn select_all(&mut self) {
        let last_line = self.lines.len().saturating_sub(1);
        let last_col = self.lines[last_line].len();
        self.anchor = Some(CursorPos::new(0, 0));
        self.cursor = CursorPos::new(last_line, last_col);
        self.preferred_col = None;
    }

    /// Double-click word selection around `pos`.
    pub fn select_word_at(&mut self, pos: CursorPos) {
        let pos = self.clamp_pos(pos);
        let line = &self.lines[pos.line];
        if line.is_empty() {
            self.cursor = pos;
            self.anchor = None;
            return;
        }
        let mut at = pos.byte_col;
        if at == line.len() {
            at = prev_char(line, at);
        }
        let target_class = char_class(line[at..].chars().next().unwrap_or(' '));
        let mut start = at;
        while start > 0 {
            let p = prev_char(line, start);
            if char_class(line[p..].chars().next().unwrap_or(' ')) != target_class {
                break;
            }
            start = p;
        }
        let mut end = next_char(line, at);
        while end < line.len() {
            if char_class(line[end..].chars().next().unwrap_or(' ')) != target_class {
                break;
            }
            end = next_char(line, end);
        }
        self.anchor = Some(CursorPos::new(pos.line, start));
        self.cursor = CursorPos::new(pos.line, end);
        self.preferred_col = None;
    }

    /// Triple-click line selection (selects the whole line, including the
    /// newline into the next line when not the last line).
    pub fn select_line(&mut self, line: usize) {
        let line = line.min(self.lines.len().saturating_sub(1));
        self.anchor = Some(CursorPos::new(line, 0));
        if line + 1 < self.lines.len() {
            self.cursor = CursorPos::new(line + 1, 0);
        } else {
            self.cursor = CursorPos::new(line, self.lines[line].len());
        }
        self.preferred_col = None;
    }

    pub fn move_left(&mut self, select: bool) {
        if !select && let Some((start, _)) = self.selection() {
            self.cursor = start;
            self.anchor = None;
            self.preferred_col = None;
            return;
        }
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        if self.cursor.byte_col > 0 {
            self.cursor.byte_col = prev_char(&self.lines[self.cursor.line], self.cursor.byte_col);
        } else if self.cursor.line > 0 {
            self.cursor.line -= 1;
            self.cursor.byte_col = self.lines[self.cursor.line].len();
        }
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_right(&mut self, select: bool) {
        if !select && let Some((_, end)) = self.selection() {
            self.cursor = end;
            self.anchor = None;
            self.preferred_col = None;
            return;
        }
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        let len = self.lines[self.cursor.line].len();
        if self.cursor.byte_col < len {
            self.cursor.byte_col = next_char(&self.lines[self.cursor.line], self.cursor.byte_col);
        } else if self.cursor.line + 1 < self.lines.len() {
            self.cursor.line += 1;
            self.cursor.byte_col = 0;
        }
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_word_left(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        if self.cursor.byte_col == 0 {
            if self.cursor.line > 0 {
                self.cursor.line -= 1;
                self.cursor.byte_col = self.lines[self.cursor.line].len();
            }
        } else {
            let line = &self.lines[self.cursor.line];
            let mut col = self.cursor.byte_col;
            while col > 0 {
                let p = prev_char(line, col);
                if !line[p..col].chars().all(char::is_whitespace) {
                    break;
                }
                col = p;
            }
            if col > 0 {
                let p = prev_char(line, col);
                let cls = char_class(line[p..].chars().next().unwrap_or(' '));
                col = p;
                while col > 0 {
                    let prev = prev_char(line, col);
                    if char_class(line[prev..].chars().next().unwrap_or(' ')) != cls {
                        break;
                    }
                    col = prev;
                }
            }
            self.cursor.byte_col = col;
        }
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_word_right(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        let len = self.lines[self.cursor.line].len();
        if self.cursor.byte_col >= len {
            if self.cursor.line + 1 < self.lines.len() {
                self.cursor.line += 1;
                self.cursor.byte_col = 0;
            }
        } else {
            let line = &self.lines[self.cursor.line];
            let mut col = self.cursor.byte_col;
            while col < len && line[col..].chars().next().is_some_and(char::is_whitespace) {
                col = next_char(line, col);
            }
            if col < len {
                let cls = char_class(line[col..].chars().next().unwrap_or(' '));
                while col < len
                    && line[col..]
                        .chars()
                        .next()
                        .is_some_and(|c| char_class(c) == cls)
                {
                    col = next_char(line, col);
                }
            }
            self.cursor.byte_col = col;
        }
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_vertical(&mut self, delta: isize, select: bool, tab_size: usize) {
        if !select && let Some((start, end)) = self.selection() {
            self.cursor = if delta < 0 { start } else { end };
            self.anchor = None;
        }
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        let pref = self
            .preferred_col
            .unwrap_or_else(|| self.visual_col(self.cursor, tab_size));
        let last = self.lines.len().saturating_sub(1);
        let next_line = self.cursor.line.saturating_add_signed(delta).min(last);
        let next_col = self.byte_col_at_visual(next_line, pref, tab_size);
        self.cursor = CursorPos::new(next_line, next_col);
        self.preferred_col = Some(pref);
        if !select {
            self.anchor = None;
        }
    }

    /// Smart Home: toggles between the first non-whitespace byte of the line
    /// and column 0.
    pub fn move_home(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        let line = &self.lines[self.cursor.line];
        let first_non_ws = line
            .char_indices()
            .find(|(_, c)| !matches!(c, ' ' | '\t'))
            .map_or(0, |(i, _)| i);
        self.cursor.byte_col = if self.cursor.byte_col == first_non_ws {
            0
        } else {
            first_non_ws
        };
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    /// To the first column, before the indentation (`Alt+Shift+←`).
    pub fn move_line_start(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor.byte_col = 0;
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_end(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor.byte_col = self.lines[self.cursor.line].len();
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_doc_start(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor = CursorPos::new(0, 0);
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    pub fn move_doc_end(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        let last = self.lines.len().saturating_sub(1);
        self.cursor = CursorPos::new(last, self.lines[last].len());
        if !select {
            self.anchor = None;
        }
        self.preferred_col = None;
    }

    // -----------------------------------------------------------------------
    // Undo / Redo engine
    // -----------------------------------------------------------------------

    /// Applies a line-range replacement `[start_line..end_line_excl)` →
    /// `new_lines` and records a delta undo entry. Returns `Some(start_line)`.
    #[allow(clippy::too_many_arguments)]
    fn apply_line_edit(
        &mut self,
        start_line: usize,
        end_line_excl: usize,
        new_lines: Vec<String>,
        cursor_after: CursorPos,
        anchor_after: Option<CursorPos>,
        coalescable: bool,
    ) -> usize {
        let now = Instant::now();
        let cursor_before = self.cursor;
        let anchor_before = self.anchor;
        let version_before = self.version;
        let new_version = {
            let mut history = self.history.borrow_mut();
            history.redo.clear();
            history.next_version += 1;
            history.next_version - 1
        };

        let after = (cursor_after, anchor_after, new_version);
        let old_lines = self.splice_lines(start_line..end_line_excl, &new_lines, after);

        // Coalesce consecutive single-line typing within 400 ms unless the
        // previous entry marks the exact saved version on disk.
        let mut history = self.history.borrow_mut();
        let can_merge = coalescable
            && old_lines.len() == 1
            && new_lines.len() == 1
            && history.undo.last().is_some_and(|top| {
                top.coalescable
                    && top.start_line == start_line
                    && top.new_lines.len() == 1
                    && top.version_after != self.saved_version
                    && now.saturating_duration_since(top.timestamp) <= UNDO_COALESCE_WINDOW
            });
        if can_merge && let Some(top) = history.undo.last_mut() {
            top.new_lines = new_lines;
            top.cursor_after = self.cursor;
            top.anchor_after = self.anchor;
            top.version_after = new_version;
            top.timestamp = now;
        } else {
            history.undo.push(UndoEntry {
                start_line,
                old_lines,
                new_lines,
                cursor_before,
                anchor_before,
                cursor_after: self.cursor,
                anchor_after: self.anchor,
                version_before,
                version_after: new_version,
                timestamp: now,
                coalescable,
            });
            if history.undo.len() > MAX_UNDO_ENTRIES {
                let overflow = history.undo.len() - MAX_UNDO_ENTRIES;
                history.undo.drain(0..overflow);
            }
        }
        start_line
    }

    /// Puts `new_lines` in the place of `range`, tells the language server,
    /// the other views and the snippet, and leaves the cursor, the anchor and
    /// the version of `after`. Answers the lines there were.
    fn splice_lines(
        &mut self,
        range: std::ops::Range<usize>,
        new_lines: &[String],
        after: (CursorPos, Option<CursorPos>, u64),
    ) -> Vec<String> {
        let start = range.start;
        let old_total_lines = self.lines.len();
        let old_lines: Vec<String> = self
            .lines
            .splice(range, new_lines.iter().cloned())
            .collect();
        if old_total_lines <= crate::bench::SPEC26_MAX_LSP_FILE_LINES {
            self.pending_lsp_deltas
                .push(crate::lsp::sync::delta_from_line_splice(
                    start,
                    &old_lines,
                    old_total_lines,
                    new_lines,
                ));
        }
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        let (cursor, anchor, version) = after;
        self.cursor = self.clamp_pos(cursor);
        self.anchor = anchor.map(|a| self.clamp_pos(a));
        self.preferred_col = None;
        self.version = version;
        self.note_splice(start, old_lines.len(), new_lines);
        self.move_snippet(start, &old_lines, new_lines);
        old_lines
    }

    /// Undoes the last edit. Returns the earliest modified line if an undo
    /// step was applied.
    pub fn undo(&mut self) -> Option<usize> {
        let entry = self.history.borrow_mut().undo.pop()?;
        let start = entry.start_line;
        let end = (start + entry.new_lines.len()).min(self.lines.len());
        let before = (
            entry.cursor_before,
            entry.anchor_before,
            entry.version_before,
        );
        self.splice_lines(start..end, &entry.old_lines, before);
        self.history.borrow_mut().redo.push(entry);
        Some(start)
    }

    /// Redoes the last undone edit. Returns the earliest modified line if a
    /// redo step was applied.
    pub fn redo(&mut self) -> Option<usize> {
        let entry = self.history.borrow_mut().redo.pop()?;
        let start = entry.start_line;
        let end = (start + entry.old_lines.len()).min(self.lines.len());
        let after = (entry.cursor_after, entry.anchor_after, entry.version_after);
        self.splice_lines(start..end, &entry.new_lines, after);
        self.history.borrow_mut().undo.push(entry);
        Some(start)
    }

    /// Moves the stops of the snippet being filled in with an edit, or ends
    /// it when the edit is outside.
    fn move_snippet(&mut self, line: usize, old: &[String], new: &[String]) {
        if let Some(session) = &mut self.snippet {
            let (start, old_end, new_end) = changed_span(line, old, new);
            if !session.adjust_for_edit(start, old_end, new_end) {
                self.snippet = None;
            }
        }
    }

    /// `Tab` (or `Shift+Tab`, `back`) inside a snippet: selects its next stop.
    /// `false` without one, or with the cursor out of it.
    pub fn snippet_jump(&mut self, back: bool) -> bool {
        let Some(session) = &mut self.snippet else {
            return false;
        };
        if !session.contains(self.cursor) {
            self.snippet = None;
            return false;
        }
        let stop = if back {
            session.retreat()
        } else {
            match session.advance() {
                Some((stop, true)) => Some(stop),
                last => {
                    self.snippet = None;
                    last.map(|(stop, _)| stop)
                }
            }
        };
        if let Some(stop) = stop {
            self.apply_snippet_stop(stop);
        }
        stop.is_some()
    }

    /// Prevents the next edit from coalescing with the previous undo entry.
    pub fn break_undo_group(&mut self) {
        if let Some(top) = self.history.borrow_mut().undo.last_mut() {
            top.coalescable = false;
        }
    }

    /// Drains pending incremental LSP document change deltas recorded since the
    /// last call (SPEC 26).
    pub fn take_lsp_deltas(&mut self) -> Vec<crate::lsp::protocol::TextDocumentContentChangeEvent> {
        std::mem::take(&mut self.pending_lsp_deltas)
    }

    /// Replaces `[start..end)` with `text` as a single non-coalescing undo step.
    pub fn replace_range_atomic(&mut self, start: CursorPos, end: CursorPos, text: &str) -> usize {
        self.break_undo_group();
        let start = self.clamp_pos(start);
        let end = self.clamp_pos(end);
        let (a, b) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let line = self.replace_span(a, b, text, false);
        self.break_undo_group();
        line
    }

    /// [`Self::replace_range_atomic`] for a change made away from the cursor,
    /// which stays in its text.
    pub fn replace_elsewhere(&mut self, start: CursorPos, end: CursorPos, text: &str) -> usize {
        let cursor = moved_by_edit(self.cursor, start, end, text);
        let anchor = self.anchor.map(|a| moved_by_edit(a, start, end, text));
        let line = self.replace_range_atomic(start, end, text);
        self.cursor = self.clamp_pos(cursor);
        self.anchor = anchor.map(|a| self.clamp_pos(a));
        if let Some(top) = self.history.borrow_mut().undo.last_mut() {
            top.cursor_after = self.cursor;
            top.anchor_after = self.anchor;
        }
        line
    }

    /// Applies multiple non-overlapping `(start, end, new_text)` edits in a
    /// **single atomic Undo step** (used for LSP auto-imports and quick fixes,
    /// SPEC 26). Returns the earliest modified line.
    pub fn apply_edits_atomic(
        &mut self,
        mut edits: Vec<(CursorPos, CursorPos, String)>,
    ) -> Option<usize> {
        if edits.is_empty() {
            return None;
        }
        for (a, b, _) in &mut edits {
            *a = self.clamp_pos(*a);
            *b = self.clamp_pos(*b);
            if *a > *b {
                std::mem::swap(a, b);
            }
        }
        // Sort ascending first to validate non-overlap and find bounding line span.
        edits.sort_by_key(|(a, b, _)| (*a, *b));
        for pair in edits.windows(2) {
            if pair[0].1 > pair[1].0 {
                return None;
            }
        }

        let min_line = edits.first()?.0.line;
        let max_line = edits.last()?.1.line;
        let mut working: Vec<String> = self.lines[min_line..=max_line].to_vec();

        // Apply from bottom to top so earlier line/byte offsets remain valid.
        let mut cursor = self.cursor;
        for (start, end, text) in edits.into_iter().rev() {
            cursor = moved_by_edit(cursor, start, end, &text);
            let rel_start_line = start.line - min_line;
            let rel_end_line = end.line - min_line;
            let parts = split_lines_preserving_trailing(&text);
            let prefix = working[rel_start_line][..start.byte_col].to_owned();
            let suffix = working[rel_end_line][end.byte_col..].to_owned();
            let replacement = if parts.len() == 1 {
                let mut merged =
                    String::with_capacity(prefix.len() + parts[0].len() + suffix.len());
                merged.push_str(&prefix);
                merged.push_str(&parts[0]);
                merged.push_str(&suffix);
                vec![merged]
            } else {
                let mut out = Vec::with_capacity(parts.len());
                let mut first = String::with_capacity(prefix.len() + parts[0].len());
                first.push_str(&prefix);
                first.push_str(&parts[0]);
                out.push(first);
                for mid in &parts[1..parts.len() - 1] {
                    out.push(mid.clone());
                }
                let last_part = parts.last().map_or("", String::as_str);
                let mut last = String::with_capacity(last_part.len() + suffix.len());
                last.push_str(last_part);
                last.push_str(&suffix);
                out.push(last);
                out
            };
            working.splice(rel_start_line..=rel_end_line, replacement);
        }

        self.break_undo_group();
        let line = self.apply_line_edit(min_line, max_line + 1, working, cursor, None, false);
        self.break_undo_group();
        Some(line)
    }

    /// Expands a snippet template replacing `[start..end)` in a single atomic
    /// Undo step, with the edits that come with it (an `import`), selects the first tabstop (or places the cursor at `$0`), and
    /// follows it in [`Self::snippet`] when additional tabstops remain.
    pub fn expand_snippet(
        &mut self,
        start: CursorPos,
        end: CursorPos,
        body: &str,
        options: EditOptions,
        with: Vec<(CursorPos, CursorPos, String)>,
    ) {
        self.snippet = None;
        let replaced_from = self.clamp_pos(start);
        let end = self.clamp_pos(end);
        // Where it lands once the other edits push it.
        let mut with = with;
        with.sort_by_key(|(a, b, _)| (*a, *b));
        let start = with
            .iter()
            .filter(|(_, b, _)| *b <= replaced_from)
            .rev()
            .fold(replaced_from, |pos, (a, b, text)| {
                moved_by_edit(pos, *a, *b, text)
            });
        let base_indent: String = self
            .line(replaced_from.line)
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let expanded = super::snippets::expand_snippet_template(body, start, &base_indent, options);
        if with.is_empty() {
            self.replace_range_atomic(start, end, &expanded.text);
        } else {
            let mut edits = with;
            edits.push((replaced_from, end, expanded.text.clone()));
            if self.apply_edits_atomic(edits).is_none() {
                return;
            }
        }

        if let Some(first) = expanded.stops.first().copied() {
            self.apply_snippet_stop(first);
            if expanded.stops.len() > 1 && first.index != 0 {
                self.snippet = Some(super::snippets::ActiveSnippetSession {
                    start,
                    end: expanded.end,
                    stops: expanded.stops,
                    current: 0,
                });
            }
        }
    }

    /// Moves cursor (and selection if non-empty) to `stop`.
    pub fn apply_snippet_stop(&mut self, stop: super::snippets::SnippetTabstop) {
        let start = self.clamp_pos(stop.start);
        let end = self.clamp_pos(stop.end);
        if start == end {
            self.anchor = None;
            self.cursor = start;
        } else {
            self.anchor = Some(start);
            self.cursor = end;
        }
        self.preferred_col = None;
    }

    // -----------------------------------------------------------------------
    // Core text mutations
    // -----------------------------------------------------------------------

    /// Replaces range `(start..end)` with `text` (normalizing `\r\n`/`\r`).
    fn replace_span(
        &mut self,
        start: CursorPos,
        end: CursorPos,
        text: &str,
        coalescable: bool,
    ) -> usize {
        let parts = split_lines_preserving_trailing(text);
        let prefix = &self.lines[start.line][..start.byte_col];
        let suffix = &self.lines[end.line][end.byte_col..];
        let (new_lines, cursor_after) = if parts.len() == 1 {
            let mut merged = String::with_capacity(prefix.len() + parts[0].len() + suffix.len());
            merged.push_str(prefix);
            merged.push_str(&parts[0]);
            let col = merged.len();
            merged.push_str(suffix);
            (vec![merged], CursorPos::new(start.line, col))
        } else {
            let mut out = Vec::with_capacity(parts.len());
            out.push(format!("{prefix}{}", parts[0]));
            for mid in &parts[1..parts.len() - 1] {
                out.push(mid.clone());
            }
            let last_part = parts.last().map_or("", String::as_str);
            let col = last_part.len();
            out.push(format!("{last_part}{suffix}"));
            let cursor_line = start.line + parts.len() - 1;
            (out, CursorPos::new(cursor_line, col))
        };
        let single_line = start.line == end.line && new_lines.len() == 1;
        self.apply_line_edit(
            start.line,
            end.line + 1,
            new_lines,
            cursor_after,
            None,
            coalescable && single_line,
        )
    }

    /// Inserts arbitrary (possibly multi-line) text at the cursor, replacing
    /// any active selection.
    pub fn insert_text(&mut self, text: &str) -> Option<usize> {
        if text.is_empty() && self.selection().is_none() {
            return None;
        }
        let (start, end) = self.selection().unwrap_or((self.cursor, self.cursor));
        let coalescable = !text.contains(['\n', '\r']) && text.chars().count() == 1;
        Some(self.replace_span(start, end, text, coalescable))
    }

    /// Deletes the active selection and returns the deleted text (for Cut).
    pub fn cut_selection(&mut self) -> Option<(String, usize)> {
        let (start, end) = self.selection()?;
        let cut = self.selected_text()?;
        let line = self.replace_span(start, end, "", false);
        Some((cut, line))
    }

    /// Types a single character with optional auto-closing pairs, selection
    /// wrapping, and closing-delimiter skip-over.
    pub fn type_char(&mut self, ch: char, opts: EditOptions) -> Option<usize> {
        if !opts.auto_close_brackets {
            let mut buf = [0u8; 4];
            return self.insert_text(ch.encode_utf8(&mut buf));
        }

        // 1. Wrap selection when typing an opening delimiter or quote.
        if let (Some((start, end)), Some(close)) = (self.selection(), closing_pair(ch)) {
            let selected = self.selected_text().unwrap_or_default();
            let mut wrapped = String::with_capacity(selected.len() + 2);
            wrapped.push(ch);
            wrapped.push_str(&selected);
            wrapped.push(close);
            let line = self.replace_span(start, end, &wrapped, false);
            // Keep the inner text selected.
            let open_len = ch.len_utf8();
            let inner_start = CursorPos::new(start.line, start.byte_col + open_len);
            let inner_end = if start.line == end.line {
                CursorPos::new(end.line, end.byte_col + open_len)
            } else {
                end
            };
            self.anchor = Some(inner_start);
            self.cursor = self.clamp_pos(inner_end);
            return Some(line);
        }

        // 2. Skip over an existing closing delimiter directly ahead of cursor.
        if self.selection().is_none() && is_closing_delimiter(ch) {
            let cur_line = &self.lines[self.cursor.line];
            if cur_line[self.cursor.byte_col..].starts_with(ch) {
                self.cursor.byte_col += ch.len_utf8();
                self.preferred_col = None;
                return None;
            }
        }

        // 3. Auto-insert matching closer when typing an opener in a clean spot.
        if self.selection().is_none()
            && let Some(close) = closing_pair(ch)
        {
            let cur_line = &self.lines[self.cursor.line];
            let next_ch = cur_line[self.cursor.byte_col..].chars().next();
            let prev_ch = cur_line[..self.cursor.byte_col].chars().next_back();
            let next_ok = next_ch.is_none_or(|c| {
                c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | ':')
            });
            let is_quote = matches!(ch, '"' | '\'' | '`');
            let prev_ok =
                !is_quote || prev_ch.is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '\\');
            if next_ok && prev_ok {
                let mut open = [0u8; 4];
                let mut shut = [0u8; 4];
                return Some(
                    self.insert_around(ch.encode_utf8(&mut open), close.encode_utf8(&mut shut)),
                );
            }
        }

        let mut buf = [0u8; 4];
        self.insert_text(ch.encode_utf8(&mut buf))
    }

    /// Inserts `before` and `after`, one line each, with the cursor between
    /// them, as one undo step.
    pub fn insert_around(&mut self, before: &str, after: &str) -> usize {
        let at = self.cursor;
        let line = self.replace_span(at, at, &format!("{before}{after}"), false);
        self.cursor = CursorPos::new(at.line, at.byte_col + before.len());
        // Undoing and redoing comes back to the middle.
        if let Some(top) = self.history.borrow_mut().undo.last_mut() {
            top.cursor_after = self.cursor;
        }
        line
    }

    /// Backspace: deletes selection, deletes an empty auto-closed pair
    /// (`(|)`, `{|}`, `"|"`…), or deletes the preceding character / newline.
    pub fn backspace(&mut self, opts: EditOptions) -> Option<usize> {
        if let Some((start, end)) = self.selection() {
            return Some(self.replace_span(start, end, "", false));
        }
        if self.cursor.line == 0 && self.cursor.byte_col == 0 {
            return None;
        }
        if opts.auto_close_brackets && self.cursor.byte_col > 0 {
            let line = &self.lines[self.cursor.line];
            let prev = prev_char(line, self.cursor.byte_col);
            let before = line[prev..self.cursor.byte_col].chars().next();
            let after = line[self.cursor.byte_col..].chars().next();
            if let (Some(b), Some(a)) = (before, after)
                && closing_pair(b) == Some(a)
            {
                let start = CursorPos::new(self.cursor.line, prev);
                let end = CursorPos::new(self.cursor.line, self.cursor.byte_col + a.len_utf8());
                return Some(self.replace_span(start, end, "", false));
            }
        }
        let end = self.cursor;
        let start = if end.byte_col > 0 {
            CursorPos::new(end.line, prev_char(&self.lines[end.line], end.byte_col))
        } else {
            let prev_line = end.line - 1;
            CursorPos::new(prev_line, self.lines[prev_line].len())
        };
        Some(self.replace_span(start, end, "", false))
    }

    /// Delete forward: deletes selection or the character / newline ahead.
    pub fn delete(&mut self) -> Option<usize> {
        if let Some((start, end)) = self.selection() {
            return Some(self.replace_span(start, end, "", false));
        }
        let start = self.cursor;
        let line_len = self.lines[start.line].len();
        let end = if start.byte_col < line_len {
            CursorPos::new(
                start.line,
                next_char(&self.lines[start.line], start.byte_col),
            )
        } else if start.line + 1 < self.lines.len() {
            CursorPos::new(start.line + 1, 0)
        } else {
            return None;
        };
        Some(self.replace_span(start, end, "", false))
    }

    /// Deletes from cursor back to the start of the previous word (`Ctrl+Backspace`).
    pub fn delete_word_backward(&mut self) -> Option<usize> {
        if let Some((start, end)) = self.selection() {
            return Some(self.replace_span(start, end, "", false));
        }
        let end = self.cursor;
        self.move_word_left(false);
        let start = self.cursor;
        self.cursor = end;
        if start == end {
            return None;
        }
        Some(self.replace_span(start, end, "", false))
    }

    /// Deletes from cursor forward to the end of the next word (`Ctrl+Delete`).
    pub fn delete_word_forward(&mut self) -> Option<usize> {
        if let Some((start, end)) = self.selection() {
            return Some(self.replace_span(start, end, "", false));
        }
        let start = self.cursor;
        self.move_word_right(false);
        let end = self.cursor;
        self.cursor = start;
        if start == end {
            return None;
        }
        Some(self.replace_span(start, end, "", false))
    }

    /// Deletes up to the start of the line; from the start, the line joins
    /// the one before (`Alt+Backspace`).
    pub fn delete_line_backward(&mut self) -> Option<usize> {
        if let Some((start, end)) = self.selection() {
            return Some(self.replace_span(start, end, "", false));
        }
        let end = self.cursor;
        let start = if end.byte_col > 0 {
            CursorPos::new(end.line, 0)
        } else {
            let before = end.line.checked_sub(1)?;
            CursorPos::new(before, self.lines[before].len())
        };
        Some(self.replace_span(start, end, "", false))
    }

    /// Deletes up to the end of the line (`Alt+Delete`).
    pub fn delete_line_forward(&mut self) -> Option<usize> {
        if let Some((start, end)) = self.selection() {
            return Some(self.replace_span(start, end, "", false));
        }
        let start = self.cursor;
        let end = CursorPos::new(start.line, self.lines[start.line].len());
        (start != end).then(|| self.replace_span(start, end, "", false))
    }

    /// Inserts a newline with auto-indentation: copies current leading
    /// whitespace, adds one level after `{`, `[`, `(`, `:`, and splits
    /// matching `{|}` / `[|]` / `(|)` onto three lines.
    pub fn insert_newline(&mut self, opts: EditOptions) -> usize {
        self.newline(opts, false)
    }

    /// `Enter` between two tags: as between two braces.
    pub fn insert_newline_between_tags(&mut self, opts: EditOptions) -> usize {
        self.newline(opts, true)
    }

    fn newline(&mut self, opts: EditOptions, between_tags: bool) -> usize {
        let (start, end) = self.selection().unwrap_or((self.cursor, self.cursor));
        let line_before = &self.lines[start.line][..start.byte_col];
        let line_after = &self.lines[end.line][end.byte_col..];
        let base_indent: String = line_before
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let prev_non_ws = line_before.trim_end().chars().next_back();
        let next_non_ws = line_after.trim_start().chars().next();
        let opens_block = between_tags || matches!(prev_non_ws, Some('{' | '[' | '(' | ':'));
        let between_pair = between_tags
            || matches!(
                (prev_non_ws, next_non_ws),
                (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')'))
            );

        let extra = if opens_block {
            opts.indent_unit()
        } else {
            String::new()
        };

        if between_pair {
            let trimmed_after = line_after.trim_start();
            let mid = format!("{base_indent}{extra}");
            let mid_col = mid.len();
            let new_lines = vec![
                line_before.to_owned(),
                mid,
                format!("{base_indent}{trimmed_after}"),
            ];
            return self.apply_line_edit(
                start.line,
                end.line + 1,
                new_lines,
                CursorPos::new(start.line + 1, mid_col),
                None,
                false,
            );
        }

        let next_indent = format!("{base_indent}{extra}");
        let next_col = next_indent.len();
        let new_lines = vec![line_before.to_owned(), format!("{next_indent}{line_after}")];
        self.apply_line_edit(
            start.line,
            end.line + 1,
            new_lines,
            CursorPos::new(start.line + 1, next_col),
            None,
            false,
        )
    }

    // -----------------------------------------------------------------------
    // Indentation (`Tab` / `Shift+Tab`)
    // -----------------------------------------------------------------------

    /// `Tab`: inserts spaces/tab at cursor when there is no multiline
    /// selection, or indents every selected line.
    pub fn indent(&mut self, opts: EditOptions) -> Option<usize> {
        let unit = opts.indent_unit();
        if let Some((start, end)) = self.selection() {
            if start.line != end.line {
                let (first, last) = selected_line_range(start, end);
                let mut new_lines = Vec::with_capacity(last - first + 1);
                for line in &self.lines[first..=last] {
                    if line.is_empty() {
                        new_lines.push(String::new());
                    } else {
                        new_lines.push(format!("{unit}{line}"));
                    }
                }
                let shift = |p: CursorPos| -> CursorPos {
                    if (first..=last).contains(&p.line) && !self.lines[p.line].is_empty() {
                        CursorPos::new(p.line, p.byte_col + unit.len())
                    } else {
                        p
                    }
                };
                let new_cursor = shift(self.cursor);
                let new_anchor = self.anchor.map(shift);
                return Some(self.apply_line_edit(
                    first,
                    last + 1,
                    new_lines,
                    new_cursor,
                    new_anchor,
                    false,
                ));
            }
            return Some(self.replace_span(start, end, &unit, false));
        }

        let insert = if opts.insert_spaces {
            let tab = opts.tab_width();
            let vcol = self.visual_col(self.cursor, tab);
            let spaces = tab - (vcol % tab);
            " ".repeat(spaces)
        } else {
            "\t".to_owned()
        };
        Some(self.replace_span(self.cursor, self.cursor, &insert, false))
    }

    /// `Shift+Tab`: removes one level of leading indentation from the current
    /// line or every selected line.
    pub fn unindent(&mut self, opts: EditOptions) -> Option<usize> {
        let tab = opts.tab_width();
        let (first, last) = match self.selection() {
            Some((start, end)) => selected_line_range(start, end),
            None => (self.cursor.line, self.cursor.line),
        };
        let mut new_lines = Vec::with_capacity(last - first + 1);
        let mut removed = Vec::with_capacity(last - first + 1);
        let mut any_change = false;
        for line in &self.lines[first..=last] {
            let strip = unindent_bytes(line, tab);
            if strip > 0 {
                any_change = true;
            }
            removed.push(strip);
            new_lines.push(line[strip..].to_owned());
        }
        if !any_change {
            return None;
        }
        let adjust = |p: CursorPos| -> CursorPos {
            if (first..=last).contains(&p.line) {
                let r = removed[p.line - first];
                CursorPos::new(p.line, p.byte_col.saturating_sub(r))
            } else {
                p
            }
        };
        let new_cursor = adjust(self.cursor);
        let new_anchor = self.anchor.map(adjust);
        Some(self.apply_line_edit(first, last + 1, new_lines, new_cursor, new_anchor, false))
    }

    // -----------------------------------------------------------------------
    // Comment toggling (`Ctrl+/`)
    // -----------------------------------------------------------------------

    /// Comments or uncomments the active line or selected line range according
    /// to `style`.
    pub fn toggle_comment(&mut self, style: CommentStyle) -> Option<usize> {
        let (first, last) = match self.selection() {
            Some((start, end)) => selected_line_range(start, end),
            None => (self.cursor.line, self.cursor.line),
        };
        let slice = &self.lines[first..=last];
        let single = first == last;
        let (new_lines, deltas) = match style {
            CommentStyle::Line(prefix) => toggle_line_comments(slice, prefix, single),
            CommentStyle::Block(open, close) => toggle_block_comments(slice, open, close, single),
        };
        if new_lines == slice {
            return None;
        }
        let adjust = |p: CursorPos| -> CursorPos {
            if (first..=last).contains(&p.line) {
                let d = deltas[p.line - first];
                let col = (p.byte_col as isize + d).max(0) as usize;
                CursorPos::new(p.line, col.min(new_lines[p.line - first].len()))
            } else {
                p
            }
        };
        let new_cursor = adjust(self.cursor);
        let new_anchor = self.anchor.map(adjust);
        Some(self.apply_line_edit(first, last + 1, new_lines, new_cursor, new_anchor, false))
    }

    // -----------------------------------------------------------------------
    // Move & duplicate lines (`Alt+↑`, `Alt+↓`, `Shift+Alt+↓`)
    // -----------------------------------------------------------------------

    /// Moves the active line or selected line range up (`down == false`) or
    /// down (`down == true`) by one line.
    pub fn move_lines(&mut self, down: bool) -> Option<usize> {
        let (first, last) = match self.selection() {
            Some((start, end)) => selected_line_range(start, end),
            None => (self.cursor.line, self.cursor.line),
        };
        if !down {
            if first == 0 {
                return None;
            }
            let start = first - 1;
            let mut new_lines = Vec::with_capacity(last - start + 1);
            new_lines.extend(self.lines[first..=last].iter().cloned());
            new_lines.push(self.lines[start].clone());
            let new_cursor = CursorPos::new(self.cursor.line - 1, self.cursor.byte_col);
            let new_anchor = self
                .anchor
                .map(|a| CursorPos::new(a.line.saturating_sub(1), a.byte_col));
            return Some(self.apply_line_edit(
                start,
                last + 1,
                new_lines,
                new_cursor,
                new_anchor,
                false,
            ));
        }
        if last + 1 >= self.lines.len() {
            return None;
        }
        let end_excl = last + 2;
        let mut new_lines = Vec::with_capacity(end_excl - first);
        new_lines.push(self.lines[last + 1].clone());
        new_lines.extend(self.lines[first..=last].iter().cloned());
        let new_cursor = CursorPos::new(self.cursor.line + 1, self.cursor.byte_col);
        let new_anchor = self.anchor.map(|a| CursorPos::new(a.line + 1, a.byte_col));
        Some(self.apply_line_edit(first, end_excl, new_lines, new_cursor, new_anchor, false))
    }

    /// Duplicates the active line or selected line range directly below.
    pub fn duplicate_lines(&mut self) -> usize {
        let (first, last) = match self.selection() {
            Some((start, end)) => selected_line_range(start, end),
            None => (self.cursor.line, self.cursor.line),
        };
        let count = last - first + 1;
        let mut new_lines = Vec::with_capacity(count * 2);
        new_lines.extend(self.lines[first..=last].iter().cloned());
        new_lines.extend(self.lines[first..=last].iter().cloned());
        let new_cursor = CursorPos::new(self.cursor.line + count, self.cursor.byte_col);
        let new_anchor = self
            .anchor
            .map(|a| CursorPos::new(a.line + count, a.byte_col));
        self.apply_line_edit(first, last + 1, new_lines, new_cursor, new_anchor, false)
    }

    // -----------------------------------------------------------------------
    // Matching bracket lookup
    // -----------------------------------------------------------------------

    /// Returns `(bracket_pos, matching_pos)` when the cursor is adjacent to a
    /// `()`, `[]` or `{}` delimiter that has a balanced partner within
    /// [`BRACKET_SCAN_LIMIT`] lines. `quoted(line, byte)` says whether that
    /// byte is inside a string or a comment: a bracket there only pairs with
    /// another one there, and one in code only with code (SPEC 22).
    pub fn matching_bracket(
        &self,
        quoted: impl Fn(usize, usize) -> bool,
    ) -> Option<(CursorPos, CursorPos)> {
        let line = &self.lines[self.cursor.line];
        let at_cursor = line[self.cursor.byte_col..]
            .chars()
            .next()
            .and_then(|c| bracket_info(c).map(|info| (self.cursor, info)));
        let before_cursor = if self.cursor.byte_col > 0 {
            let prev = prev_char(line, self.cursor.byte_col);
            line[prev..].chars().next().and_then(|c| {
                bracket_info(c).map(|info| (CursorPos::new(self.cursor.line, prev), info))
            })
        } else {
            None
        };
        let (origin, (ch, partner, is_open)) = at_cursor.or(before_cursor)?;
        let class = quoted(origin.line, origin.byte_col);
        if is_open {
            let max_line = (origin.line + BRACKET_SCAN_LIMIT).min(self.lines.len() - 1);
            let mut depth = 0usize;
            for (l, s) in self
                .lines
                .iter()
                .enumerate()
                .take(max_line + 1)
                .skip(origin.line)
            {
                let start_b = if l == origin.line { origin.byte_col } else { 0 };
                for (off, c) in s[start_b..].char_indices() {
                    if (c == ch || c == partner) && quoted(l, start_b + off) != class {
                        continue;
                    }
                    if c == ch {
                        depth += 1;
                    } else if c == partner {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Some((origin, CursorPos::new(l, start_b + off)));
                        }
                    }
                }
            }
        } else {
            let min_line = origin.line.saturating_sub(BRACKET_SCAN_LIMIT);
            let mut depth = 0usize;
            for l in (min_line..=origin.line).rev() {
                let s = &self.lines[l];
                let end_b = if l == origin.line {
                    origin.byte_col + ch.len_utf8()
                } else {
                    s.len()
                };
                for (b, c) in s[..end_b].char_indices().rev() {
                    if (c == ch || c == partner) && quoted(l, b) != class {
                        continue;
                    }
                    if c == ch {
                        depth += 1;
                    } else if c == partner {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Some((origin, CursorPos::new(l, b)));
                        }
                    }
                }
            }
        }
        None
    }

    // -----------------------------------------------------------------------
    // Find & Replace
    // -----------------------------------------------------------------------

    /// Finds up to `limit` non-overlapping occurrences of `needle`, returning
    /// `(line, byte_start, byte_end)`.
    #[cfg(test)]
    pub fn find_matches(
        &self,
        needle: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> Vec<(u32, u32, u32)> {
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let needle_lower = (!case_sensitive).then(|| needle.to_lowercase());
        for (line_idx, line) in self.lines.iter().enumerate() {
            if out.len() >= limit {
                break;
            }
            if case_sensitive {
                let mut pos = 0usize;
                while let Some(found) = line[pos..].find(needle) {
                    let s = pos + found;
                    let e = s + needle.len();
                    out.push((line_idx as u32, s as u32, e as u32));
                    if out.len() >= limit {
                        break;
                    }
                    pos = e;
                }
            } else if let Some(nl) = &needle_lower {
                for (s, e) in find_case_insensitive_in_line(line, nl) {
                    out.push((line_idx as u32, s as u32, e as u32));
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }
        out
    }

    /// Replaces a single match `(line, byte_start..byte_end)` with
    /// `replacement` as one undo step.
    pub fn replace_match(
        &mut self,
        line: usize,
        byte_start: usize,
        byte_end: usize,
        replacement: &str,
    ) -> Option<usize> {
        if line >= self.lines.len() || byte_start > byte_end || byte_end > self.lines[line].len() {
            return None;
        }
        let start = CursorPos::new(line, byte_start);
        let end = CursorPos::new(line, byte_end);
        Some(self.replace_span(start, end, replacement, false))
    }

    /// Replaces the entire buffer with `formatted` as a **single undoable step**,
    /// preserving the approximate cursor line and clamping the column.
    /// Returns `true` if the buffer content actually changed.
    pub fn apply_formatted_text(&mut self, formatted: &str) -> bool {
        let normalized = formatted.replace("\r\n", "\n");
        let current = self.lines.join("\n");
        if current == normalized {
            return false;
        }
        let prev_line = self.cursor.line;
        let prev_byte_col = self.cursor.byte_col;
        let last_line = self.lines.len().saturating_sub(1);
        let end = CursorPos::new(last_line, self.lines[last_line].len());
        self.break_undo_group();
        self.replace_span(CursorPos::new(0, 0), end, &normalized, false);
        self.break_undo_group();
        let new_line = prev_line.min(self.lines.len().saturating_sub(1));
        let line_str = &self.lines[new_line];
        let mut new_col = prev_byte_col.min(line_str.len());
        while new_col > 0 && !line_str.is_char_boundary(new_col) {
            new_col -= 1;
        }
        self.cursor = CursorPos::new(new_line, new_col);
        self.anchor = None;
        true
    }

    /// Replaces the lines `start..start + removed` (from 0) with `added`, as
    /// one undo step; what they have in common is left alone. Returns the
    /// first line that changed.
    pub fn replace_lines(
        &mut self,
        start: usize,
        removed: usize,
        added: &[String],
    ) -> Option<usize> {
        let start = start.min(self.lines.len());
        let old = &self.lines[start..(start + removed).min(self.lines.len())];
        let same = |(a, b): &(&String, &String)| a == b;
        let head = old.iter().zip(added).take_while(same).count();
        let most = old.len().min(added.len()) - head;
        let rest = old.iter().rev().zip(added.iter().rev());
        let tail = rest.take(most).take_while(same).count();
        let (first, end) = (start + head, start + old.len() - tail);
        let added = &added[head..added.len() - tail];
        if first == end && added.is_empty() {
            return None;
        }
        let mut text = added.join("\n");
        let (from, to) = if end < self.lines.len() {
            if !added.is_empty() {
                text.push('\n');
            }
            (CursorPos::new(first, 0), CursorPos::new(end, 0))
        } else {
            let last = self.lines.len() - 1;
            let to = CursorPos::new(last, self.lines[last].len());
            match first.checked_sub(1) {
                // Up to the last line: the break before them goes too.
                Some(before) => {
                    if !added.is_empty() {
                        text.insert(0, '\n');
                    }
                    (CursorPos::new(before, self.lines[before].len()), to)
                }
                None => (CursorPos::new(0, 0), to),
            }
        };
        self.replace_range_atomic(from, to, &text);
        Some(first)
    }

    /// Replaces every non-overlapping occurrence of `needle` with
    /// `replacement` across the entire buffer in a **single undo step**.
    /// Returns `(replaced_count, earliest_edited_line)`.
    pub fn replace_all(
        &mut self,
        needle: &str,
        replacement: &str,
        case_sensitive: bool,
    ) -> (usize, Option<usize>) {
        if needle.is_empty() {
            return (0, None);
        }
        let needle_lower = (!case_sensitive).then(|| needle.to_lowercase());
        let mut first_line: Option<usize> = None;
        let mut last_line = 0usize;
        let mut count = 0usize;
        let mut replaced_lines: Vec<Option<Vec<String>>> = vec![None; self.lines.len()];

        for (i, line) in self.lines.iter().enumerate() {
            let ranges: Vec<(usize, usize)> = if case_sensitive {
                let mut r = Vec::new();
                let mut pos = 0;
                while let Some(found) = line[pos..].find(needle) {
                    let s = pos + found;
                    let e = s + needle.len();
                    r.push((s, e));
                    pos = e;
                }
                r
            } else if let Some(nl) = &needle_lower {
                find_case_insensitive_in_line(line, nl)
            } else {
                Vec::new()
            };
            if ranges.is_empty() {
                continue;
            }
            if first_line.is_none() {
                first_line = Some(i);
            }
            last_line = i;
            count += ranges.len();
            let mut rebuilt = String::with_capacity(line.len());
            let mut prev = 0usize;
            for (s, e) in ranges {
                rebuilt.push_str(&line[prev..s]);
                rebuilt.push_str(replacement);
                prev = e;
            }
            rebuilt.push_str(&line[prev..]);
            replaced_lines[i] = Some(split_lines_preserving_trailing(&rebuilt));
        }

        let Some(first) = first_line else {
            return (0, None);
        };
        let mut new_slice = Vec::new();
        for (i, orig) in self.lines[first..=last_line].iter().enumerate() {
            match replaced_lines[first + i].take() {
                Some(lines) => new_slice.extend(lines),
                None => new_slice.push(orig.clone()),
            }
        }
        let edited =
            self.apply_line_edit(first, last_line + 1, new_slice, self.cursor, None, false);
        (count, Some(edited))
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn split_lines_preserving_trailing(text: &str) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    let mut start = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let end = if i > start && bytes[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            lines.push(text[start..end].to_owned());
            start = i + 1;
        } else if bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            lines.push(text[start..i].to_owned());
            start = i + 1;
        }
        i += 1;
    }
    lines.push(text[start..].to_owned());
    lines
}

fn prev_char(s: &str, byte: usize) -> usize {
    let byte = byte.min(s.len());
    s[..byte].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next_char(s: &str, byte: usize) -> usize {
    let byte = byte.min(s.len());
    s[byte..]
        .chars()
        .next()
        .map_or(s.len(), |c| byte + c.len_utf8())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Punct
    }
}

fn closing_pair(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        _ => None,
    }
}

fn is_closing_delimiter(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}' | '"' | '\'' | '`')
}

/// Returns `(char, matching_partner, is_open)` for `()`, `[]`, `{}`.
fn bracket_info(ch: char) -> Option<(char, char, bool)> {
    Some(match ch {
        '(' => ('(', ')', true),
        ')' => (')', '(', false),
        '[' => ('[', ']', true),
        ']' => (']', '[', false),
        '{' => ('{', '}', true),
        '}' => ('}', '{', false),
        _ => return None,
    })
}

/// Inclusive line range touched by an ordered selection `(start, end)`.
/// When the selection ends at column 0 of a subsequent line, that trailing
/// line is excluded (matches standard editor behavior).
fn selected_line_range(start: CursorPos, end: CursorPos) -> (usize, usize) {
    if end.line > start.line && end.byte_col == 0 {
        (start.line, end.line - 1)
    } else {
        (start.line, end.line)
    }
}

fn unindent_bytes(line: &str, tab_width: usize) -> usize {
    let bytes = line.as_bytes();
    if bytes.first() == Some(&b'\t') {
        return 1;
    }
    let spaces = bytes.iter().take_while(|&&b| b == b' ').count();
    spaces.min(tab_width)
}

fn toggle_line_comments(
    lines: &[String],
    prefix: &str,
    include_empty_single: bool,
) -> (Vec<String>, Vec<isize>) {
    let has_non_empty = lines.iter().any(|l| !l.trim().is_empty());
    let all_commented = if has_non_empty {
        lines
            .iter()
            .filter(|l| !l.trim().is_empty())
            .all(|l| l.trim_start().starts_with(prefix))
    } else {
        false
    };

    if all_commented {
        let mut out = Vec::with_capacity(lines.len());
        let mut deltas = Vec::with_capacity(lines.len());
        for line in lines {
            if line.trim().is_empty() {
                out.push(line.clone());
                deltas.push(0);
                continue;
            }
            let lead = line.len() - line.trim_start().len();
            let rest = &line[lead..];
            let after_prefix = rest.strip_prefix(prefix).unwrap_or(rest);
            let remove = if after_prefix.starts_with(' ') {
                prefix.len() + 1
            } else {
                prefix.len()
            };
            let mut rebuilt = String::with_capacity(line.len().saturating_sub(remove));
            rebuilt.push_str(&line[..lead]);
            rebuilt.push_str(&line[lead + remove..]);
            out.push(rebuilt);
            deltas.push(-(remove as isize));
        }
        return (out, deltas);
    }

    let min_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let insert = format!("{prefix} ");
    let mut out = Vec::with_capacity(lines.len());
    let mut deltas = Vec::with_capacity(lines.len());
    for line in lines {
        if line.trim().is_empty() && !include_empty_single {
            out.push(line.clone());
            deltas.push(0);
            continue;
        }
        let at = min_indent.min(line.len());
        let mut rebuilt = String::with_capacity(line.len() + insert.len());
        rebuilt.push_str(&line[..at]);
        rebuilt.push_str(&insert);
        rebuilt.push_str(&line[at..]);
        out.push(rebuilt);
        deltas.push(insert.len() as isize);
    }
    (out, deltas)
}

fn toggle_block_comments(
    lines: &[String],
    open: &str,
    close: &str,
    include_empty_single: bool,
) -> (Vec<String>, Vec<isize>) {
    let has_non_empty = lines.iter().any(|l| !l.trim().is_empty());
    let all_commented = if has_non_empty {
        lines.iter().filter(|l| !l.trim().is_empty()).all(|l| {
            let trimmed = l.trim();
            trimmed.starts_with(open)
                && trimmed.ends_with(close)
                && trimmed.len() >= open.len() + close.len()
        })
    } else {
        false
    };

    let mut out = Vec::with_capacity(lines.len());
    let mut deltas = Vec::with_capacity(lines.len());
    for line in lines {
        if line.trim().is_empty() && !include_empty_single {
            out.push(line.clone());
            deltas.push(0);
            continue;
        }
        let lead = line.len() - line.trim_start().len();
        let trimmed = line[lead..].trim_end();
        if all_commented {
            let inner = trimmed
                .strip_prefix(open)
                .and_then(|s| s.strip_suffix(close))
                .unwrap_or(trimmed);
            let inner = inner
                .strip_prefix(' ')
                .unwrap_or(inner)
                .strip_suffix(' ')
                .unwrap_or(inner);
            let mut rebuilt = String::with_capacity(lead + inner.len());
            rebuilt.push_str(&line[..lead]);
            rebuilt.push_str(inner);
            let delta = rebuilt.len() as isize - line.len() as isize;
            out.push(rebuilt);
            deltas.push(delta);
        } else {
            let mut rebuilt = String::with_capacity(line.len() + open.len() + close.len() + 2);
            rebuilt.push_str(&line[..lead]);
            rebuilt.push_str(open);
            rebuilt.push(' ');
            rebuilt.push_str(trimmed);
            rebuilt.push(' ');
            rebuilt.push_str(close);
            out.push(rebuilt);
            deltas.push((open.len() + 1) as isize);
        }
    }
    (out, deltas)
}

/// Case-insensitive substring search returning byte ranges in the original
/// `line` (safe for ASCII and multi-byte Unicode).
fn find_case_insensitive_in_line(line: &str, needle_lower: &str) -> Vec<(usize, usize)> {
    if needle_lower.is_empty() {
        return Vec::new();
    }
    if line.is_ascii() && needle_lower.is_ascii() {
        let lower = line.to_ascii_lowercase();
        let mut out = Vec::new();
        let mut pos = 0usize;
        while let Some(found) = lower[pos..].find(needle_lower) {
            let s = pos + found;
            let e = s + needle_lower.len();
            out.push((s, e));
            pos = e;
        }
        return out;
    }
    let needle_chars: Vec<char> = needle_lower.chars().collect();
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let mut j = i;
        let mut k = 0usize;
        let mut matched = true;
        while k < needle_chars.len() {
            if j >= chars.len() {
                matched = false;
                break;
            }
            let lower_chunk: Vec<char> = chars[j].1.to_lowercase().collect();
            if k + lower_chunk.len() > needle_chars.len()
                || lower_chunk != needle_chars[k..k + lower_chunk.len()]
            {
                matched = false;
                break;
            }
            k += lower_chunk.len();
            j += 1;
        }
        if matched && j > i {
            let start = chars[i].0;
            let end = chars.get(j).map_or(line.len(), |(b, _)| *b);
            out.push((start, end));
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// What changes when `old` becomes `new`, both from line `line`: where it
/// starts, and where it ends before and after.
fn changed_span(line: usize, old: &[String], new: &[String]) -> (CursorPos, CursorPos, CursorPos) {
    let (old, new) = (old.join("\n"), new.join("\n"));
    let same = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
        a.take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum()
    };
    let head = same(&mut old.chars().zip(new.chars()));
    let tail = same(&mut old[head..].chars().rev().zip(new[head..].chars().rev()));
    let at = |text: &str, offset: usize| {
        let before = &text[..offset];
        let col = before.rfind('\n').map_or(offset, |i| offset - i - 1);
        CursorPos::new(line + before.matches('\n').count(), col)
    };
    (
        at(&old, head),
        at(&old, old.len() - tail),
        at(&new, new.len() - tail),
    )
}

/// Where `pos` ends up once `start..end` becomes `text`.
fn moved_by_edit(pos: CursorPos, start: CursorPos, end: CursorPos, text: &str) -> CursorPos {
    if pos < start || (pos == start && start < end) {
        return pos;
    }
    let last = text.rsplit('\n').next().unwrap_or("");
    let added = text.matches('\n').count();
    let col = if added == 0 {
        start.byte_col + last.len()
    } else {
        last.len()
    };
    if pos.line > end.line {
        return CursorPos::new(start.line + added + pos.line - end.line, pos.byte_col);
    }
    // Inside the replaced text: after what replaces it.
    let past = pos.byte_col.saturating_sub(end.byte_col);
    CursorPos::new(start.line + added, col + if pos >= end { past } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `for (${1:i} = 0; ${2:n}) { $0 }`, on a line of its own.
    fn filling_a_snippet() -> (CodeBuffer, EditOptions) {
        let opts = EditOptions {
            tab_size: 4,
            insert_spaces: true,
            auto_close_brackets: false,
        };
        let mut buf = CodeBuffer::from_str_with_meta("\nlast", None);
        let at = CursorPos::new(0, 0);
        let body = "for (${1:i} = 0; ${2:n}) {\n$0\n}";
        buf.expand_snippet(at, at, body, opts, Vec::new());
        assert_eq!(buf.selected_text().as_deref(), Some("i"));
        (buf, opts)
    }

    #[test]
    fn the_stops_of_a_snippet_follow_what_is_typed() {
        let (mut buf, opts) = filling_a_snippet();
        for ch in "index".chars() {
            buf.type_char(ch, opts);
        }
        assert!(buf.snippet_jump(false));
        assert_eq!(buf.selected_text().as_deref(), Some("n"));
        assert!(buf.snippet_jump(true));
        assert_eq!(buf.selected_text().as_deref(), Some("index"));
        buf.insert_text("a\nb");
        assert!(buf.snippet_jump(false));
        assert_eq!(buf.selected_text().as_deref(), Some("n"));
        buf.undo();
        assert_eq!(buf.line(0), "for (index = 0; n) {");
        assert!(buf.snippet_jump(true));
        assert_eq!(buf.selected_text().as_deref(), Some("index"));
        assert!(buf.snippet_jump(false));
        // `$0` is the last one: the snippet ends there.
        assert!(buf.snippet_jump(false));
        assert_eq!(buf.cursor, CursorPos::new(1, 0));
        assert!(buf.snippet.is_none());
        assert!(!buf.snippet_jump(false));
    }

    #[test]
    fn a_snippet_ends_when_the_cursor_or_an_edit_leaves_it() {
        let (mut buf, _) = filling_a_snippet();
        buf.move_doc_end(false);
        assert!(!buf.snippet_jump(false));
        assert!(buf.snippet.is_none());
        let (mut buf, _) = filling_a_snippet();
        buf.move_doc_end(false);
        buf.insert_text("x");
        assert!(buf.snippet.is_none());
        // Undoing it, too: `Tab` indents again.
        let (mut buf, _) = filling_a_snippet();
        buf.undo();
        assert_eq!(buf.line(0), "");
        assert!(buf.snippet.is_none());
    }

    #[test]
    fn deleting_and_selecting_up_to_the_edges_of_the_line() {
        let mut buf = CodeBuffer::from_str_with_meta("  one two\n  three", None);
        buf.set_cursor(CursorPos::new(0, 6), false);
        // Past the indentation, unlike `Home`.
        buf.move_line_start(true);
        let selected = buf.selection();
        assert_eq!(selected, Some((CursorPos::new(0, 0), CursorPos::new(0, 6))));
        buf.set_cursor(CursorPos::new(0, 6), false);
        assert_eq!(buf.delete_line_forward(), Some(0));
        assert_eq!(buf.lines, ["  one ", "  three"]);
        assert_eq!(buf.delete_line_forward(), None);
        assert_eq!(buf.delete_line_backward(), Some(0));
        assert_eq!(buf.lines, ["", "  three"]);
        assert_eq!(buf.delete_line_backward(), None);
        buf.set_cursor(CursorPos::new(1, 0), false);
        assert_eq!(buf.delete_line_backward(), Some(0));
        assert_eq!(buf.lines, ["  three"]);
        buf.undo();
        assert_eq!(buf.lines, ["", "  three"]);
    }

    #[test]
    fn preserves_lf_crlf_and_utf8_bom_on_round_trip() {
        let raw_crlf = "\u{FEFF}first line  \r\nsecond\t\r\n";
        let buf = CodeBuffer::from_bytes(raw_crlf.as_bytes(), None).expect("utf8");
        assert_eq!(buf.encoding, Encoding::Utf8Bom);
        assert_eq!(buf.line_ending, LineEnding::Crlf);
        assert_eq!(buf.lines, vec!["first line  ", "second\t", ""]);
        assert_eq!(buf.serialize_bytes(false), raw_crlf.as_bytes());
        assert_eq!(
            buf.serialize_bytes(true),
            "\u{FEFF}first line\r\nsecond\r\n".as_bytes()
        );

        let raw_lf = "a\nb\n";
        let buf_lf = CodeBuffer::from_str_with_meta(raw_lf, None);
        assert_eq!(buf_lf.encoding, Encoding::Utf8);
        assert_eq!(buf_lf.line_ending, LineEnding::Lf);
        assert_eq!(buf_lf.serialize_bytes(false), raw_lf.as_bytes());
    }

    #[test]
    fn unicode_editing_cursor_selection_and_smart_home() {
        let mut buf = CodeBuffer::from_str_with_meta("    héllo wörld\n🚀 rust", None);
        // Smart Home toggles between col 4 (first non-ws) and col 0.
        buf.set_cursor(CursorPos::new(0, buf.lines[0].len()), false);
        buf.move_home(false);
        assert_eq!(buf.cursor, CursorPos::new(0, 4));
        buf.move_home(false);
        assert_eq!(buf.cursor, CursorPos::new(0, 0));
        buf.move_home(false);
        assert_eq!(buf.cursor, CursorPos::new(0, 4));

        // Select word on Unicode text.
        buf.select_word_at(CursorPos::new(0, 5));
        assert_eq!(buf.selected_text().as_deref(), Some("héllo"));
        buf.insert_text("hola");
        assert_eq!(buf.lines[0], "    hola wörld");

        // Triple-click line selection includes newline into line 1.
        buf.select_line(0);
        assert_eq!(buf.selected_text().as_deref(), Some("    hola wörld\n"));

        // Move across emoji safely on char boundaries.
        buf.set_cursor(CursorPos::new(1, 0), false);
        buf.move_right(false);
        assert_eq!(buf.cursor, CursorPos::new(1, '🚀'.len_utf8()));
    }

    #[test]
    fn undo_redo_coalesces_typing_and_tracks_exact_clean_state() {
        let mut buf = CodeBuffer::from_str_with_meta("let x = 1;", None);
        assert!(!buf.is_dirty());
        buf.set_cursor(CursorPos::new(0, buf.lines[0].len()), false);
        let opts = EditOptions {
            auto_close_brackets: false,
            ..Default::default()
        };
        buf.type_char(' ', opts);
        buf.type_char('/', opts);
        buf.type_char('/', opts);
        assert!(buf.is_dirty());
        assert_eq!(buf.lines[0], "let x = 1; //");
        // Single coalesced undo returns straight to saved_version (clean!).
        assert_eq!(buf.undo(), Some(0));
        assert_eq!(buf.lines[0], "let x = 1;");
        assert!(!buf.is_dirty());

        // Redo restores dirty edit, then mark_saved makes it clean.
        assert_eq!(buf.redo(), Some(0));
        assert!(buf.is_dirty());
        let saved_v = buf.version;
        buf.mark_saved(saved_v, None);
        assert!(!buf.is_dirty());

        // Undo past saved state -> dirty, then typing a NEW edit must stay
        // dirty (monotonic version never collides with saved_version!).
        assert_eq!(buf.undo(), Some(0));
        assert!(buf.is_dirty());
        buf.insert_text("!");
        assert!(buf.is_dirty());
        assert_ne!(buf.version, buf.saved_version);
    }

    #[test]
    fn undo_stack_respects_500_entry_cap() {
        let mut buf = CodeBuffer::empty();
        for i in 0..550 {
            buf.break_undo_group();
            buf.insert_text(&format!("{i}\n"));
        }
        let mut undone = 0;
        while buf.undo().is_some() {
            undone += 1;
        }
        assert_eq!(undone, MAX_UNDO_ENTRIES);
    }

    #[test]
    fn auto_close_pairs_skip_over_wrap_and_paired_backspace() {
        let mut buf = CodeBuffer::empty();
        let opts = EditOptions::default();

        // Auto-close inserts `()` and puts cursor in the middle.
        buf.type_char('(', opts);
        assert_eq!(buf.lines[0], "()");
        assert_eq!(buf.cursor, CursorPos::new(0, 1));

        // Paired backspace deletes both `(` and `)`.
        buf.backspace(opts);
        assert_eq!(buf.lines[0], "");
        assert_eq!(buf.cursor, CursorPos::new(0, 0));

        // Typing closer skips over existing closer.
        buf.type_char('[', opts);
        buf.type_char('1', opts);
        buf.type_char(']', opts);
        assert_eq!(buf.lines[0], "[1]");
        assert_eq!(buf.cursor, CursorPos::new(0, 3));

        // Wrapping a selection keeps inner text selected.
        buf.select_all();
        buf.type_char('{', opts);
        assert_eq!(buf.lines[0], "{[1]}");
        assert_eq!(buf.selected_text().as_deref(), Some("[1]"));
    }

    #[test]
    fn auto_indent_on_enter_and_split_braces() {
        let mut buf = CodeBuffer::from_str_with_meta("  fn f() {}", None);
        let opts = EditOptions {
            tab_size: 4,
            insert_spaces: true,
            auto_close_brackets: true,
        };
        // Cursor directly between `{` and `}`.
        buf.set_cursor(CursorPos::new(0, 10), false);
        buf.insert_newline(opts);
        assert_eq!(buf.lines, vec!["  fn f() {", "      ", "  }"]);
        assert_eq!(buf.cursor, CursorPos::new(1, 6));

        // Python colon adds one level of indentation.
        let mut py = CodeBuffer::from_str_with_meta("  if ok:", None);
        py.set_cursor(CursorPos::new(0, 8), false);
        py.insert_newline(opts);
        assert_eq!(py.lines, vec!["  if ok:", "      "]);
        assert_eq!(py.cursor, CursorPos::new(1, 6));
    }

    #[test]
    fn tab_and_shift_tab_single_and_multiline() {
        let mut buf = CodeBuffer::from_str_with_meta("fn a() {\nlet x = 1;\nlet y = 2;\n}", None);
        let opts = EditOptions {
            tab_size: 2,
            insert_spaces: true,
            auto_close_brackets: true,
        };
        // Select lines 1 and 2 (ending at col 0 of line 3 excludes line 3).
        buf.set_cursor(CursorPos::new(1, 0), false);
        buf.set_cursor(CursorPos::new(3, 0), true);
        buf.indent(opts);
        assert_eq!(
            buf.lines,
            vec!["fn a() {", "  let x = 1;", "  let y = 2;", "}"]
        );
        buf.unindent(opts);
        assert_eq!(buf.lines, vec!["fn a() {", "let x = 1;", "let y = 2;", "}"]);
    }

    #[test]
    fn toggle_comment_handles_line_and_block_styles() {
        assert_eq!(
            comment_style_for_path(Path::new("main.rs")),
            CommentStyle::Line("//")
        );
        assert_eq!(
            comment_style_for_path(Path::new("script.py")),
            CommentStyle::Line("#")
        );
        assert_eq!(
            comment_style_for_path(Path::new("query.sql")),
            CommentStyle::Line("--")
        );
        assert_eq!(
            comment_style_for_path(Path::new("index.html")),
            CommentStyle::Block("<!--", "-->")
        );
        assert_eq!(
            comment_style_for_path(Path::new("style.css")),
            CommentStyle::Block("/*", "*/")
        );

        let mut buf = CodeBuffer::from_str_with_meta("  let a = 1;\n    let b = 2;", None);
        buf.select_all();
        buf.toggle_comment(CommentStyle::Line("//"));
        assert_eq!(buf.lines, vec!["  // let a = 1;", "  //   let b = 2;"]);
        buf.toggle_comment(CommentStyle::Line("//"));
        assert_eq!(buf.lines, vec!["  let a = 1;", "    let b = 2;"]);

        let mut html = CodeBuffer::from_str_with_meta("  <div>hi</div>", None);
        html.toggle_comment(CommentStyle::Block("<!--", "-->"));
        assert_eq!(html.lines, vec!["  <!-- <div>hi</div> -->"]);
        html.toggle_comment(CommentStyle::Block("<!--", "-->"));
        assert_eq!(html.lines, vec!["  <div>hi</div>"]);
    }

    #[test]
    fn move_and_duplicate_lines() {
        let mut buf = CodeBuffer::from_str_with_meta("one\ntwo\nthree", None);
        buf.set_cursor(CursorPos::new(0, 1), false);
        buf.move_lines(true);
        assert_eq!(buf.lines, vec!["two", "one", "three"]);
        assert_eq!(buf.cursor, CursorPos::new(1, 1));
        buf.move_lines(false);
        assert_eq!(buf.lines, vec!["one", "two", "three"]);
        assert_eq!(buf.cursor, CursorPos::new(0, 1));

        buf.duplicate_lines();
        assert_eq!(buf.lines, vec!["one", "one", "two", "three"]);
        assert_eq!(buf.cursor, CursorPos::new(1, 1));
    }

    #[test]
    fn matching_bracket_finds_nested_pairs_forward_and_backward() {
        let mut buf = CodeBuffer::from_str_with_meta("fn f(a: [u8; 2]) {\n    (1 + (2))\n}", None);
        // At `{` (col 17) -> matches `}` on line 2 col 0.
        buf.set_cursor(CursorPos::new(0, 17), false);
        assert_eq!(
            buf.matching_bracket(|_, _| false),
            Some((CursorPos::new(0, 17), CursorPos::new(2, 0)))
        );
        // Right after `)` at end of `(1 + (2))` -> matches outer `(` at line 1 col 4.
        buf.set_cursor(CursorPos::new(1, 13), false);
        assert_eq!(
            buf.matching_bracket(|_, _| false),
            Some((CursorPos::new(1, 12), CursorPos::new(1, 4)))
        );
    }

    #[test]
    fn comment_prefixes_of_astro_mdx_and_prisma() {
        let astro: Vec<String> = "---\nconst a = 1;\n---\n<div>\n  {list.map((x) =>\n    x\n  )}\n</div>\n<style>\n  p {}\n</style>\n<script>\n  run();\n</script>"
            .lines()
            .map(str::to_owned)
            .collect();
        let at = |line| comment_style_at(Path::new("a.astro"), &astro, line);
        let html = CommentStyle::Block("<!--", "-->");
        assert_eq!(at(1), CommentStyle::Line("//"), "frontmatter");
        assert_eq!(at(3), html);
        assert_eq!(at(5), CommentStyle::Line("//"), "expression");
        assert_eq!(at(7), html);
        assert_eq!(at(9), CommentStyle::Block("/*", "*/"));
        assert_eq!(at(12), CommentStyle::Line("//"), "script");
        assert_eq!(
            comment_style_for_path(Path::new("a.mdx")),
            CommentStyle::Block("{/*", "*/}")
        );
        assert_eq!(
            comment_style_for_path(Path::new("schema.prisma")),
            CommentStyle::Line("//")
        );
    }

    #[test]
    fn matching_bracket_skips_strings_and_comments() {
        let mut buf = CodeBuffer::from_str_with_meta("f(\")\", // )\n  x)", None);
        // Bytes 2..5 are the string and everything after `//` the comment.
        let quoted = |line: usize, byte: usize| line == 0 && ((2..5).contains(&byte) || byte >= 7);
        buf.set_cursor(CursorPos::new(0, 1), false);
        assert_eq!(
            buf.matching_bracket(quoted),
            Some((CursorPos::new(0, 1), CursorPos::new(1, 3)))
        );
        // The one inside the string has no partner in code.
        buf.set_cursor(CursorPos::new(0, 3), false);
        assert_eq!(buf.matching_bracket(quoted), None);
    }

    #[test]
    fn find_replace_single_and_replace_all_in_one_undo_step() {
        let mut buf = CodeBuffer::from_str_with_meta("foo Bar\nFOO baz\nfoo", None);
        let hits = buf.find_matches("foo", false, 100);
        assert_eq!(hits, vec![(0, 0, 3), (1, 0, 3), (2, 0, 3)]);

        buf.replace_match(0, 0, 3, "qux");
        assert_eq!(buf.lines[0], "qux Bar");
        buf.undo();
        assert_eq!(buf.lines[0], "foo Bar");

        let (count, edited) = buf.replace_all("foo", "xyz", false);
        assert_eq!(count, 3);
        assert_eq!(edited, Some(0));
        assert_eq!(buf.lines, vec!["xyz Bar", "xyz baz", "xyz"]);
        // One undo restores all 3 replacements at once.
        buf.undo();
        assert_eq!(buf.lines, vec!["foo Bar", "FOO baz", "foo"]);
        assert!(!buf.is_dirty());
    }

    #[test]
    fn apply_formatted_text_is_single_undo_step() {
        let mut buf =
            CodeBuffer::from_str_with_meta("fn main(){let x=1;\nprintln!(\"{x}\");}\n", None);
        buf.set_cursor(CursorPos::new(1, 3), false);
        assert!(
            buf.apply_formatted_text("fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n")
        );
        assert_eq!(buf.cursor.line, 1);
        assert!(buf.is_dirty());
        // No-op when text is already formatted.
        assert!(
            !buf.apply_formatted_text("fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n")
        );
        // Single undo restores the unformatted buffer completely.
        buf.undo();
        assert_eq!(
            buf.lines,
            vec!["fn main(){let x=1;", "println!(\"{x}\");}", ""]
        );
        assert!(!buf.is_dirty());
    }

    /// Gives `from`'s changes to the others.
    fn spread(bufs: &mut [CodeBuffer], from: usize) {
        let Some(edit) = bufs[from].take_shared_edit() else {
            return;
        };
        for (i, buf) in bufs.iter_mut().enumerate() {
            if i != from {
                buf.follow(&edit);
            }
        }
    }

    #[test]
    fn views_of_a_file_are_never_apart() {
        // A small generator: the same edits in every run.
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut random = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let text = "uno\ndos ñandú 🚀\n\n{ tres }\ncuatro";
        let first = CodeBuffer::from_str_with_meta(text, None);
        let mut bufs = vec![first.share(), first.share(), first];
        let opts = EditOptions::default();
        for step in 0..4000 {
            let at = random(3);
            let buf = &mut bufs[at];
            let line = random(buf.line_count());
            let col = random(buf.line(line).len() + 1);
            let pos = buf.clamp_pos(CursorPos::new(line, col));
            buf.set_cursor(pos, random(4) == 0);
            match random(12) {
                0 => drop(buf.undo()),
                1 => drop(buf.redo()),
                2 => drop(buf.insert_newline(opts)),
                3 => drop(buf.backspace(opts)),
                4 => drop(buf.delete()),
                5 => drop(buf.insert_text("a\nñ🚀\n")),
                6 => drop(buf.move_lines(random(2) == 0)),
                7 => drop(buf.duplicate_lines()),
                8 => drop(buf.replace_all("a", "bb", false)),
                9 => buf.mark_saved(buf.version, None),
                10 if random(20) == 0 => {
                    buf.reload("uno\nnuevo\n\ncuatro", LineEnding::Lf, Encoding::Utf8, None)
                }
                _ => drop(buf.type_char(['x', '(', 'é'][random(3)], opts)),
            }
            let saved = bufs[at].saved_version;
            spread(&mut bufs, at);
            for buf in &mut bufs {
                // The app tells every view of a save.
                buf.saved_version = saved;
            }
            for buf in &bufs {
                assert_eq!(buf.lines, bufs[0].lines, "step {step}");
                assert_eq!(buf.version, bufs[0].version, "step {step}");
                assert_eq!(buf.is_dirty(), bufs[0].is_dirty(), "step {step}");
                assert_eq!(buf.clamp_pos(buf.cursor), buf.cursor, "step {step}");
            }
        }
    }

    /// What a language server holds after `deltas`.
    fn applied(
        text: &str,
        deltas: Vec<crate::lsp::protocol::TextDocumentContentChangeEvent>,
    ) -> String {
        let mut text = text.to_owned();
        for delta in deltas {
            let Some(range) = delta.range else {
                text = delta.text;
                continue;
            };
            let at = |pos: crate::lsp::protocol::LspPosition| {
                let mut start = 0;
                for _ in 0..pos.line {
                    start += text[start..]
                        .find('\n')
                        .map_or(text.len() - start, |i| i + 1);
                }
                let line = text[start..].split('\n').next().unwrap_or("");
                start + crate::lsp::utf16::utf16_to_byte_col(line, pos.character)
            };
            let (from, to) = (at(range.start), at(range.end));
            text.replace_range(from..to, &delta.text);
        }
        text
    }

    #[test]
    fn random_edits_undo_to_the_start_and_reach_the_language_server() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let start = "uno\n\tdos ñandú 🚀\n\n{ tres }\n  cuatro;\n";
        let slash = comment_style_for_path(Path::new("a.rs"));
        let opts = EditOptions::default();
        for round in 0..150 {
            let mut buf = CodeBuffer::from_str_with_meta(start, None);
            let mut server = start.to_owned();
            for step in 0..40 {
                let line = random(buf.line_count());
                let col = random(buf.line(line).len() + 1);
                let pos = buf.clamp_pos(CursorPos::new(line, col));
                buf.set_cursor(pos, random(3) == 0);
                match random(22) {
                    0 => drop(buf.undo()),
                    1 => drop(buf.redo()),
                    2 => drop(buf.insert_newline(opts)),
                    3 => drop(buf.backspace(opts)),
                    4 => drop(buf.delete()),
                    5 => drop(buf.insert_text("a\nñ🚀\n")),
                    6 => drop(buf.move_lines(random(2) == 0)),
                    7 => drop(buf.duplicate_lines()),
                    8 => drop(buf.replace_all("a", "bb", false)),
                    9 => drop(buf.indent(opts)),
                    10 => drop(buf.unindent(opts)),
                    11 => drop(buf.toggle_comment(slash)),
                    12 => drop(buf.delete_word_backward()),
                    13 => drop(buf.delete_word_forward()),
                    14 => drop(buf.delete_line_backward()),
                    15 => drop(buf.delete_line_forward()),
                    16 => drop(buf.cut_selection()),
                    17 => drop(buf.insert_around("<b>", "</b>")),
                    18 => drop(buf.insert_newline_between_tags(opts)),
                    19 => buf.select_all(),
                    _ => drop(buf.type_char(['x', '(', '"', ')'][random(4)], opts)),
                }
                server = applied(&server, buf.take_lsp_deltas());
                assert_eq!(server, buf.lines.join("\n"), "round {round}, step {step}");
                assert_eq!(buf.clamp_pos(buf.cursor), buf.cursor);
            }
            while buf.redo().is_some() {}
            let end = buf.lines.clone();
            while buf.undo().is_some() {}
            assert_eq!(buf.lines.join("\n"), start, "round {round}");
            assert!(!buf.is_dirty());
            while buf.redo().is_some() {}
            assert_eq!(buf.lines, end, "round {round}");
        }
    }

    #[test]
    fn undo_is_one_for_every_view_and_each_keeps_its_cursor() {
        let mut a = CodeBuffer::from_str_with_meta("uno\ndos\ntres", None);
        assert!(!a.is_shared());
        a.insert_text("x");
        assert!(a.take_shared_edit().is_none(), "nobody to tell");
        let mut bufs = vec![a.share(), a];
        bufs[0].set_cursor(CursorPos::new(2, 4), false);
        bufs[1].set_cursor(CursorPos::new(0, 0), false);
        bufs[1].insert_text("y\nz");
        spread(&mut bufs, 1);
        assert_eq!(bufs[0].lines, ["y", "zxuno", "dos", "tres"]);
        assert_eq!(bufs[0].cursor, CursorPos::new(3, 4));
        bufs[0].undo();
        spread(&mut bufs, 0);
        assert_eq!(bufs[1].lines, ["xuno", "dos", "tres"]);
        bufs[1].undo();
        spread(&mut bufs, 1);
        assert_eq!(bufs[0].lines, ["uno", "dos", "tres"]);
        assert!(!bufs[0].is_dirty());

        // On the same line, before and after the change.
        bufs[0].set_cursor(CursorPos::new(1, 3), false);
        bufs[1].set_cursor(CursorPos::new(1, 1), false);
        bufs[1].insert_text("--");
        spread(&mut bufs, 1);
        assert_eq!(bufs[0].cursor, CursorPos::new(1, 5));
        bufs.pop();
        bufs[0].insert_text("alone");
        assert!(bufs[0].take_shared_edit().is_none());
    }

    #[test]
    fn a_reload_keeps_the_place_and_forgets_the_history() {
        let mut buf = CodeBuffer::from_str_with_meta("a\nb\nc", None);
        buf.set_cursor(CursorPos::new(2, 1), false);
        buf.insert_text("!");
        buf.mark_saved(buf.version, None);
        buf.reload("new\na\nb\nc!", LineEnding::Crlf, Encoding::Utf8, None);
        assert_eq!(buf.cursor, CursorPos::new(3, 2));
        assert!(!buf.is_dirty() && buf.undo().is_none());
        assert_eq!(buf.serialize_bytes(false), b"new\r\na\r\nb\r\nc!");
        assert!(buf.take_lsp_deltas().is_empty());
        for text in ["", "a", "a\na\na", "a\n"] {
            buf.reload(text, LineEnding::Lf, Encoding::Utf8, None);
            assert_eq!(buf.lines.join("\n"), text);
        }
    }
}
