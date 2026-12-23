//! The drawn versions of a changed Markdown file (SPEC 40).

use std::ops::Range;
use std::sync::Arc;

use super::ViewerParams;
use super::diff::{DiffLayout, DiffView};
use super::markdown::{self, MarkdownPreview};
use crate::files::diff::{DiffRow, DiffRowKind};
use crate::files::document::DocId;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState};
use crate::ui::widgets::Painter;

/// Lines from 0 of the old side and the ones of the new side in their place.
type Change = (Range<u32>, Range<u32>);

/// Both versions, the old one first.
#[derive(Debug)]
pub struct DiffPreview {
    pub sides: [MarkdownPreview; 2],
    /// What `markdown-worker` knows them by.
    pub docs: [DocId; 2],
    texts: [Option<Arc<str>>; 2],
    /// Of the texts sent to be parsed.
    version: u64,
    changes: Vec<Change>,
    /// The side used last, which the other one follows.
    active: usize,
}

impl DiffPreview {
    pub fn new(docs: [DocId; 2]) -> Self {
        let side = |is_new_side| {
            let mut side = MarkdownPreview::default();
            side.active = true;
            side.is_new_side = is_new_side;
            side
        };
        Self {
            sides: [side(false), side(true)],
            docs,
            texts: [None, None],
            version: 0,
            changes: Vec::new(),
            active: 1,
        }
    }

    pub fn active(&self) -> &MarkdownPreview {
        &self.sides[self.active]
    }

    pub fn active_mut(&mut self) -> &mut MarkdownPreview {
        &mut self.sides[self.active]
    }

    /// The side under `pos` becomes the one in use.
    pub fn aim(&mut self, pos: [f32; 2]) {
        let side = |side: &MarkdownPreview| side.body.contains(pos[0], pos[1]);
        if let Some(side) = self.sides.iter().position(side) {
            self.active = side;
        }
    }

    /// The diff is another one. Returns what to parse: document, version and
    /// text.
    pub fn update(
        &mut self,
        texts: [&Arc<str>; 2],
        rows: &[DiffRow],
    ) -> Vec<(DocId, u64, Arc<str>)> {
        self.changes = changes(rows);
        self.sides[0].marks = self.changes.iter().map(|c| c.0.clone()).collect();
        self.sides[1].marks = self.changes.iter().map(|c| c.1.clone()).collect();
        self.version += 1;
        let mut jobs = Vec::new();
        for (i, text) in texts.into_iter().enumerate() {
            if self.texts[i].as_ref() != Some(text) {
                self.texts[i] = Some(Arc::clone(text));
                self.sides[i].doc_version = self.version;
                jobs.push((self.docs[i], self.version, Arc::clone(text)));
            }
        }
        jobs
    }

    /// The side `doc` is of, if it did not change since.
    pub fn side_of(&mut self, doc: DocId, version: u64) -> Option<&mut MarkdownPreview> {
        let i = self.docs.iter().position(|d| *d == doc)?;
        Some(&mut self.sides[i]).filter(|side| side.doc_version == version)
    }

    fn is_empty(&self, side: usize) -> bool {
        let text = self.texts[side].as_ref();
        text.is_none_or(|t| t.trim_ascii().is_empty())
    }

    /// The sides to show: only the new one inline, or the one there is.
    fn shown(&self, layout: DiffLayout) -> [bool; 2] {
        match (self.is_empty(0), self.is_empty(1)) {
            (false, true) => [true, false],
            (false, false) if layout == DiffLayout::SideBySide => [true, true],
            _ => [false, true],
        }
    }
}

/// What changes between the two sides of a diff.
fn changes(rows: &[DiffRow]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    // The lines that come next, and whether the last row was a change.
    let (mut old, mut new) = (0, 0);
    let mut open = false;
    for row in rows {
        let is_change = matches!(row.kind, DiffRowKind::Added | DiffRowKind::Deleted);
        if !is_change {
            let lines = match row.kind {
                DiffRowKind::Folded { lines } => lines,
                _ => 1,
            };
            old = row.old_line.map_or(old, |n| n - 1) + lines;
            new = row.new_line.map_or(new, |n| n - 1) + lines;
            open = false;
            continue;
        }
        if !open {
            out.push((old..old, new..new));
            open = true;
        }
        let Some(change) = out.last_mut() else {
            continue;
        };
        if row.kind == DiffRowKind::Added {
            new += 1;
            change.1.end = new;
        } else {
            old += 1;
            change.0.end = old;
        }
    }
    out
}

/// The line of the other side next to `line`.
fn across(changes: &[Change], line: f32, from_old: bool) -> f32 {
    let mut shift = 0.0;
    for (old, new) in changes {
        let (from, to) = if from_old { (old, new) } else { (new, old) };
        let start = from.start as f32;
        if line < start {
            break;
        }
        if line < from.end as f32 {
            let part = (line - start) / from.len() as f32;
            return to.start as f32 + part * to.len() as f32;
        }
        shift = to.end as f32 - from.end as f32;
    }
    line + shift
}

impl DiffView {
    /// Whether its text can be drawn.
    pub fn is_markdown(&self) -> bool {
        !self.texts
            && self.media.is_none()
            && self.model.is_some()
            && crate::markdown::is_markdown_path(&self.path)
    }

    /// The start of the change after or before the top of the preview.
    pub fn preview_target(&self, forward: bool) -> Option<f32> {
        let side = self.preview.as_ref()?.active();
        let mut tops = side.marked_tops();
        if forward {
            tops.retain(|y| *y > side.scroll_y + 1.0);
            tops.first().copied()
        } else {
            tops.retain(|y| *y < side.scroll_y - 1.0);
            tops.last().copied()
        }
    }
}

/// Draws the versions of `view`: the one that is not in use follows the
/// other.
pub(super) fn render(
    p: &mut Painter,
    view: &mut DiffView,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    let old = view.old_path.as_ref().map(|old| view.repo_root.join(old));
    let old = old.as_deref().unwrap_or(&view.path);
    let folders = [old.parent(), view.path.parent()];
    let Some(preview) = view.preview.as_deref_mut() else {
        return;
    };
    let shown = preview.shown(view.shown);
    let line = p.hairline();
    let half = (body.w * 0.5).floor();
    let x = body.x + half + line;
    let areas = match shown {
        [true, true] => [
            Rect::new(body.x, body.y, half, body.h),
            Rect::new(x, body.y, body.right() - x, body.h),
        ],
        _ => [body, body],
    };
    if !shown[preview.active] {
        preview.active = 1 - preview.active;
    }
    let first = preview.active;
    p.lines = true;
    for i in [first, 1 - first] {
        if !shown[i] {
            preview.sides[i].body = Rect::default();
            continue;
        }
        if i != first
            && let Some((line, above)) = preview.sides[first].top_position()
        {
            let line = across(&preview.changes, line, first == 0);
            preview.sides[i].put_at_top(line, above);
        }
        let side = &mut preview.sides[i];
        let (config, code) = (params.markdown, &params.code);
        markdown::render(p, side, folders[i], code, config, ui, hits, areas[i]);
    }
    if shown == [true, true] {
        let split = Rect::new(body.x + half, body.y, line, body.h);
        p.rect(split, rgba(p.tokens().border, 1.0), None, 0.0, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::diff::{DiffMode, compute};

    fn rows(old: &str, new: &str) -> Vec<DiffRow> {
        compute("a.md", None, DiffMode::All, old, new).rows_inline
    }

    #[test]
    fn the_lines_that_change_on_each_side() {
        let old = "a\nb\nc\nd\ne\n";
        let list = changes(&rows(old, "a\nB1\nB2\nc\ne\nf\n"));
        assert_eq!(list, [(1..2, 1..3), (3..4, 4..4), (5..5, 5..6)]);
        // Both ways, and past a change.
        assert_eq!(across(&list, 0.0, true), 0.0);
        assert_eq!(across(&list, 1.5, true), 2.0);
        assert_eq!(across(&list, 2.0, true), 3.0);
        assert_eq!(across(&list, 3.0, false), 2.0);
        assert_eq!(across(&list, 4.0, false), 4.0);
        assert!(changes(&rows(old, old)).is_empty());
    }

    #[test]
    fn folded_lines_count() {
        let text = |x: &str| {
            let mut lines: Vec<String> = (0..60).map(|i| format!("line {i}")).collect();
            lines[50] = x.to_owned();
            lines.join("\n")
        };
        let list = changes(&rows(&text("x"), &text("y")));
        assert_eq!(list, [(50..51, 50..51)]);
    }

    #[test]
    fn only_the_blocks_that_change_are_marked() {
        use crate::files::diff::{CommitId, DiffJob, load};
        let Some(repo) = crate::scm::testutil::TempRepo::new("diff-md") else {
            return;
        };
        let old = "# Title\n\nOne line\nand another\n\n- a\n- b\n- c\n\nLast\n";
        let new = old.replace("another", "more").replace("- b\n", "");
        repo.write("a.md", old);
        repo.commit_all("base");
        repo.write("a.md", &new);
        // The title, the paragraph, the list and the end.
        let check = |mode: DiffMode| {
            let job = DiffJob::of(repo.path(), "a.md", None, mode);
            let model = load(&job).diff.expect("diff");
            assert_eq!((&*model.old_text, &*model.new_text), (old, &*new));
            let mut preview = DiffPreview::new([1, 2]);
            let texts = [&model.old_text, &model.new_text];
            preview.update(texts, &model.rows_inline);
            for (side, text) in preview.sides.iter().zip(texts) {
                let doc = crate::markdown::parse::parse_markdown(text, 1, false);
                let marked: Vec<bool> = doc.blocks.iter().map(|b| side.is_marked(b)).collect();
                assert_eq!(marked, [false, true, true, false], "{mode:?}");
            }
        };
        check(DiffMode::All);
        check(DiffMode::Unstaged);
        repo.git(&["add", "-A"]);
        check(DiffMode::Staged);
        repo.commit_all("change");
        let hash = repo.git(&["rev-parse", "HEAD"]);
        let hash = CommitId::new(hash.trim()).expect("hash");
        check(DiffMode::Commit { hash });
    }

    #[test]
    fn only_the_side_that_changed_is_parsed() {
        let mut preview = DiffPreview::new([7, 8]);
        let (old, new): (Arc<str>, Arc<str>) = ("a\n".into(), "b\n".into());
        let docs = |jobs: Vec<(DocId, u64, Arc<str>)>| -> Vec<DocId> {
            jobs.into_iter().map(|j| j.0).collect()
        };
        let list = rows(&old, &new);
        assert_eq!(docs(preview.update([&old, &new], &list)), [7, 8]);
        let typed: Arc<str> = "bc\n".into();
        assert_eq!(docs(preview.update([&old, &typed], &list)), [8]);
        // What was parsed before that is not shown.
        assert!(preview.side_of(8, 1).is_none());
        assert!(preview.side_of(8, 2).is_some());
        assert!(preview.side_of(7, 1).is_some());

        assert_eq!(preview.shown(DiffLayout::SideBySide), [true, true]);
        assert_eq!(preview.shown(DiffLayout::Inline), [false, true]);
        let none: Arc<str> = "".into();
        preview.update([&old, &none], &list);
        assert_eq!(preview.shown(DiffLayout::Inline), [true, false]);
        preview.update([&none, &new], &list);
        assert_eq!(preview.shown(DiffLayout::SideBySide), [false, true]);
    }
}
