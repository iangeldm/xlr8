//! Editing the new side of a diff (SPEC 40). The file on disk is a
//! [`FileView`] like the ones of the Files window, drawn over the rows of the
//! diff: a [`RowMap`] says which of its lines each row shows. Typing moves
//! the rows at once; the diff itself comes back from `diff-worker` a moment
//! later.

use std::time::{Duration, Instant};

use crate::files::code_buffer::{CodeBuffer, LineSplice, SharedEdit};
use crate::files::diff::{DiffMode, DiffRow, DiffRowKind, fold_part, unfold};

use super::diff::{DiffLayout, DiffView};
use super::{FileView, OnChange};

/// How long after the last key the diff is computed again.
const DIFF_DEBOUNCE: Duration = Duration::from_millis(150);

/// The row shows no line of the file: a deleted line, the blank side of one,
/// or a folded stretch.
const GAP: u32 = 1 << 31;

/// Which line of the file each row of a diff shows (both from 0).
#[derive(Debug, Default)]
pub struct RowMap {
    /// Of each row; of a [`GAP`], the first line hidden there or after it.
    lines: Vec<u32>,
    /// Of each line: its row, or the fold that hides it.
    rows: Vec<u32>,
}

impl RowMap {
    /// The map of the rows `cells` (the new side of each) over a file of
    /// `count` lines.
    fn new<'a>(cells: impl Iterator<Item = Option<&'a DiffRow>>, count: usize) -> Self {
        let mut lines = Vec::new();
        let mut rows = vec![0; count];
        for cell in cells {
            let row = lines.len() as u32;
            let line = cell.and_then(|c| Some((c.kind, c.new_line?.checked_sub(1)?)));
            lines.push(match line {
                None => u32::MAX,
                Some((DiffRowKind::Folded { lines: hidden }, line)) => {
                    let end = ((line + hidden) as usize).min(count);
                    if let Some(rows) = rows.get_mut(line as usize..end) {
                        rows.fill(row);
                    }
                    line | GAP
                }
                Some((_, line)) => {
                    if let Some(slot) = rows.get_mut(line as usize) {
                        *slot = row;
                    }
                    line
                }
            });
        }
        let mut next = count.saturating_sub(1) as u32;
        for line in lines.iter_mut().rev() {
            if *line == u32::MAX {
                *line = next | GAP;
            }
            next = *line & !GAP;
        }
        Self { lines, rows }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn line_at(&self, row: usize) -> usize {
        let line = self.lines.get(row).or(self.lines.last());
        line.map_or(0, |line| (line & !GAP) as usize)
    }

    /// Whether `row` shows a line of the file.
    pub fn shows(&self, row: usize) -> bool {
        self.lines.get(row).is_some_and(|line| line & GAP == 0)
    }

    pub fn row_of(&self, line: usize) -> usize {
        let row = self.rows.get(line).or(self.rows.last());
        row.map_or(0, |row| *row as usize)
    }
}

/// What stays at the same height while the rows change.
#[derive(Debug, Clone, Copy)]
pub struct Anchor {
    line: AnchorLine,
    /// Its row, from the top of the view.
    offset: f32,
}

#[derive(Debug, Clone, Copy)]
enum AnchorLine {
    /// The line of the cursor.
    Cursor,
    /// A line of the new or of the old side, from 1.
    New(u32),
    Old(u32),
}

/// `anchor`, after `splices` moved the lines of the file.
fn moved_anchor(anchor: Option<Anchor>, splices: &[LineSplice]) -> Option<Anchor> {
    let mut anchor = anchor?;
    if let AnchorLine::New(line) = &mut anchor.line {
        for splice in splices {
            if *line as usize > splice.start + splice.removed {
                *line = (*line as usize + splice.added.len() - splice.removed) as u32;
            }
        }
    }
    Some(anchor)
}

/// The folded `row` without the stretches of the old side the user opened.
pub(super) fn unfold_opened(row: &DiffRow, opened: &[(u32, u32)], out: &mut Vec<DiffRow>) {
    let (DiffRowKind::Folded { lines }, Some(first)) = (row.kind, row.old_line) else {
        out.push(row.clone());
        return;
    };
    let mut ranges: Vec<(u32, u32)> = opened
        .iter()
        .map(|&(from, to)| (from.max(first), to.min(first + lines)))
        .filter(|(from, to)| from < to)
        .collect();
    ranges.sort_unstable();
    let mut at = first;
    for (from, to) in ranges {
        out.extend(fold_part(row, at - first, from.saturating_sub(at)));
        let from = from.max(at);
        if let Some(part) = fold_part(row, from - first, to.saturating_sub(from)) {
            out.extend(unfold(&part));
        }
        at = at.max(to);
    }
    out.extend(fold_part(row, at - first, first + lines - at));
}

impl DiffView {
    /// Whether the new side is the file on disk.
    pub fn shows_file(&self) -> bool {
        !self.texts && matches!(self.mode, DiffMode::All | DiffMode::Unstaged)
    }

    /// The text of the file, once it is read, if the diff shows it.
    pub fn buffer(&self) -> Option<&CodeBuffer> {
        let editor = self.editor.as_deref().filter(|_| self.shows_file())?;
        editor.buffer.as_ref()
    }

    /// The editor that draws the new side.
    pub fn live_editor(&self) -> Option<&FileView> {
        self.editor.as_deref().filter(|_| self.live)
    }

    /// The editor while it has the keyboard: not under a preview.
    pub fn edited(&self) -> Option<&FileView> {
        self.live_editor().filter(|_| self.has_keyboard())
    }

    fn has_keyboard(&self) -> bool {
        self.live && self.editing && self.preview.is_none()
    }

    pub fn edited_mut(&mut self) -> Option<&mut FileView> {
        let editing = self.has_keyboard();
        self.editor.as_deref_mut().filter(|_| editing)
    }

    /// Whether the text changed since the diff on screen.
    pub fn is_stale(&self) -> bool {
        let version = self.buffer().map(|b| b.version);
        self.live && version != self.model_version
    }

    /// Whether the new side has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.editor.as_deref().is_some_and(FileView::is_dirty)
    }

    pub fn scroll(&self) -> f32 {
        self.live_editor()
            .map_or(self.scroll_row, |editor| editor.scroll_line)
    }

    pub fn set_scroll(&mut self, row: f32) {
        self.scroll_row = row;
        if let Some(editor) = &mut self.editor {
            editor.scroll_line = row;
        }
    }

    pub fn scroll_x(&self) -> f32 {
        self.live_editor()
            .map_or(self.scroll_x, |editor| editor.scroll_x)
    }

    pub fn set_scroll_x(&mut self, x: f32) {
        self.scroll_x = x;
        if let Some(editor) = &mut self.editor {
            editor.scroll_x = x;
        }
    }

    /// Puts the file under the new side, before it is read.
    pub fn set_editor(&mut self, mut editor: FileView) {
        editor.in_diff = true;
        editor.hidden_values = self.hidden_values;
        editor.scroll_line = self.scroll_row;
        self.editor = Some(Box::new(editor));
    }

    /// Back to the text git gave, read-only.
    pub fn drop_editor(&mut self) -> Option<Box<FileView>> {
        self.scroll_row = self.scroll();
        self.scroll_x = self.scroll_x();
        self.live = false;
        self.editing = false;
        self.was_edited = false;
        self.diff_due = None;
        self.editor.take()
    }

    /// Whether the file was read and there is nothing to edit: it was
    /// deleted, is a folder or is too large.
    pub fn has_no_text(&self) -> bool {
        let editor = self.editor.as_deref();
        editor.is_some_and(|e| e.buffer.is_none() || e.read_only)
    }

    /// The text of the file was read. Returns whether the diff on screen is
    /// of another one.
    pub fn file_loaded(&mut self) -> bool {
        let (live, shows_file) = (self.live, self.shows_file());
        let Some(editor) = &mut self.editor else {
            return false;
        };
        let Some(buffer) = &mut editor.buffer else {
            return false;
        };
        buffer.watched = true;
        let version = buffer.version;
        editor.hidden_values = self.hidden_values;
        if live || !shows_file {
            return false;
        }
        let Some(model) = self.model.as_ref().filter(|m| m.mode == self.mode) else {
            return false;
        };
        if !buffer.equals_normalized(&model.new_text) {
            return true;
        }
        let anchor = self.anchor();
        self.go_live(version);
        self.rebuild();
        self.restore(anchor);
        false
    }

    /// The editor draws the new side of the diff, whose text it has.
    fn go_live(&mut self, version: u64) {
        let (row, x) = (self.scroll(), self.scroll_x());
        self.live = true;
        self.model_version = Some(version);
        self.set_scroll(row);
        self.set_scroll_x(x);
        if let Some(model) = &mut self.model {
            model.add_last_line();
        }
        let widest = self.max_columns;
        if let Some(editor) = &mut self.editor {
            editor.max_columns = editor.max_columns.max(widest);
        }
    }

    /// Whether a diff of the version `version` of the text (`None`: of the
    /// file on disk) still applies.
    pub(super) fn fits(&self, new_text: &str, version: Option<u64>) -> bool {
        self.buffer().is_none_or(|buffer| match version {
            Some(version) => version == buffer.version,
            None => buffer.equals_normalized(new_text),
        })
    }

    /// A diff that fits is about to show: who draws its new side.
    pub(super) fn settle_editor(&mut self) {
        self.live = false;
        self.model_version = None;
        match self.buffer().map(|b| b.version) {
            Some(version) if self.model.is_some() => self.go_live(version),
            _ => self.editing = false,
        }
    }

    /// Which line of the file each row shows, for the editor.
    pub(super) fn sync_row_map(&mut self) {
        let (live, shown) = (self.live, self.shown);
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.rows = live.then(|| {
            let count = editor.line_count();
            match shown {
                DiffLayout::Inline => RowMap::new(self.rows.iter().map(Some), count),
                DiffLayout::SideBySide => {
                    RowMap::new(self.split.iter().map(|(_, right)| right.as_ref()), count)
                }
            }
        });
    }

    /// What to keep in place: the line of the cursor if it shows, else the
    /// first one on screen.
    pub fn anchor(&self) -> Option<Anchor> {
        let scroll = self.scroll();
        if let Some((editor, buffer)) = self.edited().and_then(|e| Some((e, e.buffer.as_ref()?))) {
            let offset = editor.row_of(buffer.cursor.line) as f32 - scroll;
            if offset > -1.0 && offset < self.layout.visible_lines() {
                return Some(Anchor {
                    line: AnchorLine::Cursor,
                    offset,
                });
            }
        }
        let top = scroll.floor().max(0.0) as usize;
        let row = match self.shown {
            DiffLayout::Inline => self.rows.get(top),
            DiffLayout::SideBySide => {
                let row = self.split.get(top);
                row.and_then(|(left, right)| right.as_ref().or(left.as_ref()))
            }
        }?;
        let line = row.new_line.map(AnchorLine::New);
        Some(Anchor {
            line: line.or(row.old_line.map(AnchorLine::Old))?,
            offset: top as f32 - scroll,
        })
    }

    /// Scrolls so that `anchor` is where it was.
    pub fn restore(&mut self, anchor: Option<Anchor>) {
        if let Some(anchor) = anchor {
            let row = match anchor.line {
                AnchorLine::Cursor => self
                    .live_editor()
                    .and_then(|e| Some(e.row_of(e.buffer.as_ref()?.cursor.line))),
                AnchorLine::New(line) => self.row_showing(true, line),
                AnchorLine::Old(line) => self.row_showing(false, line),
            };
            if let Some(row) = row {
                self.set_scroll(row as f32 - anchor.offset);
            }
        }
        let row = self.scroll().clamp(0.0, self.max_scroll());
        self.set_scroll(row);
    }

    /// Changes the layout; the same lines stay on screen.
    pub fn set_layout(&mut self, shown: DiffLayout) {
        let anchor = self.anchor();
        self.shown = shown;
        self.sync_row_map();
        self.restore(anchor);
    }

    /// Opens the folded stretch that hides `line` of the file (from 0).
    pub fn reveal_line(&mut self, line: usize) {
        if !self.live {
            return;
        }
        let row = self.row_showing(true, line as u32 + 1);
        if let Some(row) = row {
            self.expand(row);
        }
    }

    pub fn reveal_cursor(&mut self) {
        let cursor = self.edited().and_then(|e| Some(e.buffer.as_ref()?.cursor));
        if let Some(cursor) = cursor {
            self.reveal_line(cursor.line);
        }
    }

    /// Gives the keyboard to the new side. `at`: on this line of the file
    /// (from 0); else on the first change on screen.
    pub fn start_editing(&mut self, at: Option<usize>) -> bool {
        if !self.live || self.hidden_values || self.showing_image() || self.preview.is_some() {
            return false;
        }
        let line = at.unwrap_or_else(|| self.first_change());
        self.editing = true;
        self.was_edited = true;
        if let Some(buffer) = self.editor.as_mut().and_then(|e| e.buffer.as_mut()) {
            let line = line.min(buffer.line_count().saturating_sub(1));
            let cursor = crate::files::code_buffer::CursorPos::new(line, 0);
            buffer.set_cursor(cursor, false);
        }
        self.reveal_cursor();
        true
    }

    /// The line of the first change on screen, else of the first line on it.
    fn first_change(&self) -> usize {
        let Some(map) = self.live_editor().and_then(|e| e.rows.as_ref()) else {
            return 0;
        };
        let top = self.scroll().ceil().max(0.0) as usize;
        let end = (top + self.layout.visible_lines().floor().max(1.0) as usize).min(map.len());
        let changed = |row: &DiffRow| {
            let kind = row.kind;
            matches!(kind, DiffRowKind::Added | DiffRowKind::Deleted)
        };
        let row = (top..end).find(|&i| match self.shown {
            DiffLayout::Inline => self.rows.get(i).is_some_and(changed),
            DiffLayout::SideBySide => self
                .split
                .get(i)
                .is_some_and(|(l, r)| l.iter().chain(r).any(changed)),
        });
        // Of a change with deleted and added lines, the first added one.
        map.line_at(row.unwrap_or(top))
    }

    /// The text of the editor changed: moves the rows and asks for the diff
    /// again after a pause.
    pub fn spliced(&mut self, splices: &[LineSplice], now: Instant) {
        if !self.shows_file() {
            return;
        }
        let wait = DIFF_DEBOUNCE.max(self.took * 2);
        self.diff_due = Some(now + wait);
        if !self.live {
            return;
        }
        // While editing, the cursor is what is looked for.
        let anchor = if self.editing { None } else { self.anchor() };
        let mut moved = false;
        for splice in splices {
            let (start, count) = (splice.start, splice.added.len());
            let in_place = splice.removed == count
                && !moved
                && (start..start + count).all(|line| self.touch(line as u32 + 1));
            if !in_place {
                if let Some(model) = &mut self.model {
                    model.splice_new(start, splice.removed, count);
                }
                moved = true;
            }
        }
        if moved {
            self.rebuild();
            if anchor.is_some() {
                self.restore(moved_anchor(anchor, splices));
            }
        }
    }

    /// The text of `line` (from 1) changed: what was marked in it no longer
    /// is there. `false` if it does not show.
    fn touch(&mut self, line: u32) -> bool {
        let Some(row) = self.inline_row(true, line) else {
            return false;
        };
        let split = self.display_row(row, DiffLayout::SideBySide);
        let right = self.split.get_mut(split).and_then(|(_, r)| r.as_mut());
        for row in self.rows.get_mut(row).into_iter().chain(right) {
            if matches!(row.kind, DiffRowKind::Folded { .. }) {
                return false;
            }
            row.words.clear();
        }
        true
    }

    /// Takes what another view of the file changed; what is on screen stays
    /// where it is.
    pub fn follow(&mut self, edit: &SharedEdit, now: Instant, on_change: OnChange, tab: usize) {
        let anchor = self.anchor();
        let (row, x) = (self.scroll(), self.scroll_x());
        if let Some(editor) = &mut self.editor {
            editor.follow(edit, now, on_change, tab);
        }
        self.set_scroll(row);
        self.set_scroll_x(x);
        self.spliced(&edit.splices, now);
        self.restore(moved_anchor(anchor, &edit.splices));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::code_buffer::CursorPos;
    use crate::files::diff::compute;
    use crate::files::document::from_text;
    use crate::ui::layout::Rect;

    fn numbered(n: usize) -> String {
        (1..=n).map(|i| format!("line {i}\n")).collect()
    }

    /// A diff in `All` with its file open: lines 5 and 30 of 40 changed.
    fn view() -> (DiffView, String) {
        let old = numbered(40);
        let new = old
            .replace("line 5\n", "line five\n")
            .replace("line 30\n", "line thirty\nmore\n");
        let path = std::path::PathBuf::from("f.txt");
        let mut v = DiffView::new(
            path.clone(),
            ".".into(),
            "f.txt".into(),
            None,
            DiffMode::All,
            1,
        );
        v.layout.body = Rect::new(0.0, 0.0, 400.0, 100.0);
        v.layout.line_h = 10.0;
        v.set_editor(FileView::new(path, "f.txt".into(), 2));
        assert!(v.apply(Ok(compute("f.txt", None, DiffMode::All, &old, &new)), None));
        assert!(!v.live, "the file is still being read");
        let mut doc = from_text(2, std::path::Path::new("f.txt"), new);
        doc.plain = false;
        let editor = v.editor.as_mut().unwrap();
        editor.apply_loaded(Ok(doc));
        assert!(!v.file_loaded());
        assert!(v.live);
        (v, old)
    }

    fn buffer(v: &mut DiffView) -> &mut CodeBuffer {
        v.editor.as_mut().unwrap().buffer.as_mut().unwrap()
    }

    /// Types `text` at the cursor, as the app does.
    fn type_text(v: &mut DiffView, text: &str) {
        buffer(v).insert_text(text);
        let edit = buffer(v).take_shared_edit().expect("it was noted");
        v.spliced(&edit.splices, Instant::now());
        check(v);
    }

    /// Every row of the new side shows its line of the editor.
    fn check(v: &DiffView) {
        let editor = v.live_editor().unwrap();
        let map = editor.rows.as_ref().unwrap();
        assert_eq!(map.len(), v.row_count(v.shown));
        for line in 0..editor.line_count() {
            let row = map.row_of(line);
            assert!(!map.shows(row) || map.line_at(row) == line, "line {line}");
        }
        for (i, row) in v.rows.iter().enumerate() {
            if let (DiffRowKind::Added | DiffRowKind::Context, Some(n)) = (row.kind, row.new_line) {
                assert_eq!(v.row_text(i), editor.line_str(n as usize - 1));
            }
        }
    }

    /// The answer of `diff-worker` for the text on screen.
    fn recompute(v: &mut DiffView, old: &str) {
        let version = buffer(v).version;
        let (text, _) = buffer(v).to_arc_text_and_line_starts();
        let model = compute("f.txt", None, DiffMode::All, old, &text);
        assert!(v.apply(Ok(model), Some(version)));
        assert!(!v.is_stale());
        check(v);
    }

    #[test]
    fn typing_moves_the_rows_before_the_diff_is_back() {
        for layout in [DiffLayout::Inline, DiffLayout::SideBySide] {
            let (mut v, old) = view();
            v.set_layout(layout);
            check(&v);
            assert!(v.start_editing(Some(4)));
            type_text(&mut v, "x");
            assert!(v.is_stale() && v.diff_due.is_some());
            type_text(&mut v, "\n\n");
            assert_eq!(v.edited().unwrap().line_str(4), "x");
            assert_eq!(v.edited().unwrap().line_str(6), "line five");
            // An answer about the text of before is dropped.
            let model = compute("f.txt", None, DiffMode::All, &old, "other");
            assert!(!v.apply(Ok(model), Some(0)));
            recompute(&mut v, &old);
            assert_eq!(buffer(&mut v).cursor, CursorPos::new(6, 0));
            buffer(&mut v).undo();
            let edit = buffer(&mut v).take_shared_edit().unwrap();
            v.spliced(&edit.splices, Instant::now());
            check(&v);
        }
    }

    #[test]
    fn the_cursor_stays_where_it_is_on_screen() {
        let (mut v, old) = view();
        assert!(v.start_editing(Some(29)));
        // Not at the end of the file, where the scroll stops.
        v.expand(v.rows.len() - 1);
        let row = |v: &DiffView| {
            let editor = v.edited().unwrap();
            let cursor = editor.buffer.as_ref().unwrap().cursor;
            editor.row_of(cursor.line) as f32 - v.scroll()
        };
        let top = v.edited().unwrap().row_of(29) as f32 - 3.0;
        v.set_scroll(top);
        assert_eq!(row(&v), 3.0);
        // The line is again as it was: the rows above it change.
        let cursor = CursorPos::new(29, 0);
        let end = CursorPos::new(29, "line thirty".len());
        buffer(&mut v).replace_range_atomic(cursor, end, "line 30");
        let edit = buffer(&mut v).take_shared_edit().unwrap();
        v.spliced(&edit.splices, Instant::now());
        recompute(&mut v, &old);
        assert_eq!(row(&v), 3.0);
        v.set_layout(DiffLayout::SideBySide);
        assert_eq!(row(&v), 3.0);
    }

    #[test]
    fn a_change_from_elsewhere_keeps_the_first_line_in_place() {
        let (mut v, _) = view();
        // Not at the end of the file, where the scroll stops.
        v.expand(v.rows.len() - 1);
        let row = v.live_editor().unwrap().row_of(28) as f32;
        v.set_scroll(row);
        assert!(row < v.max_scroll());
        // Two lines more at the top of the file.
        buffer(&mut v).insert_text("a\nb\n");
        let edit = buffer(&mut v).take_shared_edit().unwrap();
        v.spliced(&edit.splices, Instant::now());
        check(&v);
        let top = v.scroll() as usize;
        let editor = v.live_editor().unwrap();
        assert_eq!(editor.line_str(editor.line_at(top).0), "line 29");
    }

    #[test]
    fn folds_open_for_the_cursor_and_stay_open() {
        let (mut v, old) = view();
        assert!(!v.live_editor().unwrap().rows.as_ref().unwrap().shows(0));
        assert!(v.start_editing(Some(15)));
        assert!(v.expanded_folds.len() == 1);
        type_text(&mut v, "new\n");
        recompute(&mut v, &old);
        // The new hunk splits the stretch, which is still open.
        let editor = v.edited().unwrap();
        let map = editor.rows.as_ref().unwrap();
        for line in 8..25 {
            assert!(map.shows(map.row_of(line)), "line {line}");
        }
    }

    #[test]
    fn a_file_like_the_other_side_can_still_be_edited() {
        let (mut v, old) = view();
        assert!(v.start_editing(None));
        assert_eq!(buffer(&mut v).cursor.line, 4, "the first change");
        let end = CursorPos::new(buffer(&mut v).line_count() - 1, 0);
        buffer(&mut v).replace_range_atomic(CursorPos::new(0, 0), end, &old);
        let edit = buffer(&mut v).take_shared_edit().unwrap();
        v.spliced(&edit.splices, Instant::now());
        recompute(&mut v, &old);
        assert!(v.model.as_ref().unwrap().unchanged());
        assert!(v.edited().is_some());
        type_text(&mut v, "y");
    }

    #[test]
    fn a_preview_takes_the_keyboard_and_gives_it_back() {
        let (mut v, _) = view();
        assert!(v.start_editing(Some(20)));
        let scroll = v.scroll();
        v.preview = Some(Box::new(super::super::diff_md::DiffPreview::new([1, 2])));
        assert!(v.edited().is_none() && v.edited_mut().is_none());
        assert!(!v.start_editing(None));
        v.preview = None;
        assert_eq!(buffer(&mut v).cursor.line, 20);
        assert_eq!(v.scroll(), scroll);
        assert!(v.edited().is_some());
    }

    #[test]
    fn what_cannot_be_edited_is_read_only() {
        let (mut v, _) = view();
        assert!(!v.is_read_only());
        v.mode = DiffMode::Staged;
        assert!(v.is_read_only());
        v.mode = DiffMode::All;
        v.hidden_values = true;
        assert!(!v.start_editing(None), "the values are hidden");
        v.hidden_values = false;
        v.drop_editor();
        assert!(v.is_read_only() && !v.start_editing(None));
    }

    /// The file was read again after `text` was written by another program.
    fn read_again(v: &mut DiffView, text: &str) -> bool {
        let mut doc = from_text(3, std::path::Path::new("f.txt"), text.to_owned());
        doc.plain = false;
        v.editor.as_mut().unwrap().apply_loaded(Ok(doc));
        v.file_loaded()
    }

    #[test]
    fn another_program_changes_the_file() {
        use crate::files::code_buffer::ExternalFileState;

        // Without changes of ours, the diff is of the new text.
        let (mut v, old) = view();
        let theirs = old.replace("line 9\n", "line nine\n");
        read_again(&mut v, &theirs);
        assert_eq!(buffer(&mut v).external_state, ExternalFileState::Synced);
        assert!(!v.editor.as_ref().unwrap().is_dirty());
        assert_eq!(buffer(&mut v).lines[8], "line nine");
        assert_eq!(buffer(&mut v).lines[4], "line 5");

        // With them, nothing is lost: the strip asks.
        let (mut v, _) = view();
        buffer(&mut v).cursor = CursorPos::new(4, 0);
        type_text(&mut v, "mine ");
        read_again(&mut v, &theirs);
        assert_eq!(
            buffer(&mut v).external_state,
            ExternalFileState::ChangedOnDisk
        );
        assert_eq!(buffer(&mut v).lines[4], "mine line five");
        assert!(v.live, "it is still edited in the diff");
    }

    #[test]
    fn each_kind_of_file_is_edited_or_not() {
        let open = |old: &str, new: &str, old_path: Option<&str>| {
            let path = std::path::PathBuf::from("f.txt");
            let mut v = DiffView::new(
                path.clone(),
                ".".into(),
                "f.txt".into(),
                old_path.map(str::to_owned),
                DiffMode::Unstaged,
                1,
            );
            v.set_editor(FileView::new(path, "f.txt".into(), 2));
            v.apply(
                Ok(compute("f.txt", old_path, DiffMode::Unstaged, old, new)),
                None,
            );
            v
        };
        let read = |v: &mut DiffView, text: &str, plain: bool| {
            let mut doc = from_text(2, std::path::Path::new("f.txt"), text.to_owned());
            doc.plain = plain;
            v.editor.as_mut().unwrap().apply_loaded(Ok(doc));
            v.file_loaded();
        };

        // Untracked: the old side is empty.
        let mut v = open("", "new\n", None);
        read(&mut v, "new\n", false);
        assert!(v.live && !v.is_read_only() && !v.has_no_text());

        // Renamed: under its new name.
        let mut v = open("a\n", "b\n", Some("old.txt"));
        read(&mut v, "b\n", false);
        assert!(v.live && !v.is_read_only());
        assert_eq!(v.editor.as_ref().unwrap().relative, "f.txt");

        // In conflict: its marks are text, and no hunk is staged alone.
        let marks = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
        let mut v = open("a\n", marks, None);
        assert!(v.has_hunk_buttons());
        v.conflicted = true;
        read(&mut v, marks, false);
        assert!(v.live && !v.is_read_only());
        assert!(!v.has_hunk_buttons());

        // Too large for the editor.
        let mut v = open("a\n", "b\n", None);
        read(&mut v, "b\n", true);
        assert!(v.has_no_text() && !v.live);

        // Deleted, or the folder of a submodule: there is no file to read.
        let mut v = open("a\n", "", None);
        let gone = crate::files::document::OpenError::Io("not found".to_owned());
        let editor = v.editor.as_mut().unwrap();
        editor.apply_loaded(Err(gone));
        assert!(!v.file_loaded() && v.has_no_text());
        v.drop_editor();
        assert!(v.is_read_only());
    }
}
