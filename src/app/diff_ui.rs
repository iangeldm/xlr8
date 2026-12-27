//! The app side of the diff view (SPEC 13): opening a change, its diffs
//! in `diff-worker`, the mode selector, the layout switch (`Alt+V`),
//! folds, switching between the file and its diff, and highlighting both
//! sides.

use std::path::{Path, PathBuf};

use std::time::Instant;

use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use super::App;
use crate::config::DiffDefaultView;
use crate::event::TabId;
use crate::files::diff::{
    DiffJob, DiffMode, DiffModel, DiffRowKind, DiffWorker, Hunk, MediaVersions,
};
use crate::files::document::OpenError;
use crate::files::highlight::{HighlightRequest, HighlightWorker};
use crate::input::Mods;
use crate::markdown::worker::MarkdownWorker;
use crate::media::MediaKind;
use crate::scm::patch::{HunkAction, HunkRange};
use crate::tabs::Tab;
use crate::ui::anim::AnimKey;
use crate::ui::toast::ToastKind;
use crate::ui::viewer::code::modeled_range;
use crate::ui::viewer::diff::{HunkState, PressedHunk};
use crate::ui::viewer::diff_md::DiffPreview;
use crate::ui::viewer::{DiffLayout, DiffView, FileView, TabView};

/// The lines of `view` that show in `rows` and are not highlighted yet.
pub(super) fn missing_highlights(
    view: &mut FileView,
    rows: std::ops::Range<usize>,
) -> Option<HighlightRequest> {
    let doc = view.doc_id?;
    let range = view.lines_of_rows(rows);
    let cache = &mut view.highlight;
    if cache.plain || cache.pending || cache.doc != Some(doc) {
        return None;
    }
    let (first, last) = cache.missing(range)?;
    cache.pending = true;
    Some(HighlightRequest::Range { doc, first, last })
}

/// A hunk is not what it was when its button was pressed.
pub(super) const HUNK_CHANGED: &str = "Hunk changed, refreshing";

/// A diff to open.
#[derive(Debug, Clone)]
pub(super) struct DiffTarget {
    repo_root: PathBuf,
    /// Relative to it (`/` separators).
    rel: String,
    old_path: Option<String>,
    mode: DiffMode,
    /// Line of the new side to show, from 1.
    line: Option<u32>,
}

/// A hunk of the diff in the window `tab`, by a line it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HunkAt {
    pub tab: TabId,
    new_side: bool,
    line: u32,
}

impl HunkAt {
    pub fn new(tab: TabId, model: &DiffModel, hunk: &Hunk) -> Option<Self> {
        let rows = model.rows_inline.get(hunk.first_row as usize..)?;
        let row = rows.iter().find(|r| r.kind != DiffRowKind::Context)?;
        let (new_side, line) = match row.new_line {
            Some(line) => (true, line),
            None => (false, row.old_line?),
        };
        Some(Self {
            tab,
            new_side,
            line,
        })
    }

    /// The hunk that has the line now.
    fn find(self, model: &DiffModel) -> Option<&Hunk> {
        model.hunks.iter().find(|h| {
            let (start, len) = if self.new_side {
                (h.new_start, h.new_len)
            } else {
                (h.old_start, h.old_len)
            };
            (start..start + len).contains(&self.line)
        })
    }
}

/// The old side of a diff that is computed again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OldSide {
    Read,
    /// It did not change.
    Same,
}

impl App {
    /// The layout asked for: `Alt+V` this run, else `diff.default_view`;
    /// `None`: by the view's width.
    pub(super) fn diff_layout_preference(&self) -> Option<DiffLayout> {
        self.diff_layout_choice
            .or(match self.settings.config.diff.default_view {
                DiffDefaultView::Auto => None,
                DiffDefaultView::Inline => Some(DiffLayout::Inline),
                DiffDefaultView::SideBySide => Some(DiffLayout::SideBySide),
            })
    }

    /// «Hunk i / N» of the active diff (SPEC 13 step 17).
    pub(super) fn diff_hunk_label(&self) -> Option<String> {
        let diff = self.active_tab()?.view.diff()?;
        diff.hunk_label()
            .filter(|_| !diff.showing_image() && diff.preview.is_none())
    }

    /// `F7`/`]` (next) and `Shift+F7`/`[` (previous): the hunk's first
    /// change with its context above.
    pub(super) fn jump_hunk(&mut self, forward: bool) {
        if self.markdown_preview_active() {
            let diff = self.active_tab().and_then(|t| t.view.diff());
            let target = diff.and_then(|d| d.preview_target(forward));
            if let (Some(y), Some(md)) = (target, self.active_markdown_mut()) {
                md.scroll_to(y);
                self.schedule_redraw();
            }
            return;
        }
        let target = self
            .active_tab()
            .and_then(|t| t.view.diff())
            .and_then(|v| v.hunk_target(forward));
        if let Some(target) = target {
            self.viewer_scroll_to(target, true);
            // The cursor goes along.
            if let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut())
                && diff.edited().is_some()
            {
                diff.start_editing(None);
            }
        }
    }

    /// Gives the keyboard to the new side of the active diff (SPEC 40), on
    /// `line` (from 0) or on the first change on screen.
    pub(super) fn edit_diff(&mut self, line: Option<usize>) -> bool {
        let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) else {
            return false;
        };
        if !diff.start_editing(line) {
            return false;
        }
        if let Some(search) = &mut diff.search {
            search.focused = false;
        }
        self.ensure_editor_cursor_visible();
        self.schedule_redraw();
        true
    }

    /// `Esc` with nothing else to close: back to reading.
    pub(super) fn stop_editing_diff(&mut self) -> bool {
        let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) else {
            return false;
        };
        let was_editing = std::mem::take(&mut diff.editing);
        self.schedule_redraw();
        was_editing
    }

    /// A press on the active diff: on the new side, it is where the editing
    /// starts. `false`: there is nothing to edit there.
    pub(super) fn diff_press(&mut self, pos: [f32; 2]) -> bool {
        let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) else {
            return true;
        };
        let new_side = diff.live_editor().map(|e| e.layout.body);
        if !new_side.is_some_and(|side| side.contains(pos[0], pos[1])) {
            return false;
        }
        if let Some(search) = &mut diff.search {
            search.focused = false;
            search.replace_focused = false;
        }
        diff.edited().is_some() || {
            let top = diff.scroll().max(0.0) as usize;
            let line = diff.live_editor().map(|e| e.line_at(top).0);
            diff.start_editing(line)
        }
    }

    /// Shows the versions of the changed Markdown file drawn, or its lines
    /// again, where they were (SPEC 40). `false`: it has none.
    pub(super) fn diff_toggle_preview(&mut self) -> bool {
        let Some(i) = self.tabs.active_index() else {
            return false;
        };
        let next = self.viewer_request;
        let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) else {
            return false;
        };
        if let Some(preview) = diff.preview.take() {
            self.forget_diff_preview(*preview);
            self.schedule_redraw();
            return true;
        }
        if !diff.is_markdown() {
            return false;
        }
        diff.search = None;
        if let Some(editor) = &mut diff.editor {
            editor.goto = None;
            editor.completion = None;
        }
        let top = diff.top_new_line();
        let mut preview = Box::new(DiffPreview::new([next + 1, next + 2]));
        if top > 1 {
            preview.active_mut().scroll_to_source_line(top - 1, 1.0);
        }
        diff.preview = Some(preview);
        self.viewer_request += 2;
        self.viewer_dragging = false;
        self.sync_diff_preview(i);
        self.schedule_redraw();
        true
    }

    /// Frees what the preview of a diff holds.
    pub(super) fn forget_diff_preview(&mut self, mut preview: DiffPreview) {
        if let Some(worker) = &self.markdown_worker {
            for doc in preview.docs {
                worker.cancel(doc);
            }
        }
        let images = preview.sides.iter_mut().flat_map(|s| s.release_caches());
        if let Some(renderer) = &mut self.renderer {
            for id in images {
                renderer.free_image(id);
            }
        }
    }

    /// Parses the sides of the diff in tab `i` that are not as its preview
    /// has them.
    fn sync_diff_preview(&mut self, i: usize) {
        let Some(diff) = self.tabs.tabs_mut()[i].view.diff_mut() else {
            return;
        };
        let (Some(preview), Some(model)) = (&mut diff.preview, &diff.model) else {
            return;
        };
        let texts = [&model.old_text, &model.new_text];
        let jobs = preview.update(texts, &model.rows_inline);
        let is_mdx = crate::markdown::is_mdx_path(&diff.path);
        let proxy = &self.proxy;
        let worker = self
            .markdown_worker
            .get_or_insert_with(|| MarkdownWorker::spawn(proxy.clone()));
        for (doc, version, text) in jobs {
            worker.parse(doc, version, text, is_mdx, true);
        }
    }

    /// `Alt+V`, the header's button and the palette: the other layout,
    /// remembered until the app quits.
    pub(super) fn toggle_diff_layout(&mut self) {
        let shown = self
            .active_tab()
            .and_then(|t| t.view.diff())
            .map(|v| v.shown)
            .or(self.diff_layout_preference())
            .unwrap_or(DiffLayout::Inline);
        self.diff_layout_choice = Some(shown.other());
        self.schedule_redraw();
    }

    /// Opens the diff of `rel` (relative to `repo_root`) in the active
    /// tab; `line` (new side, 1-based) is shown once it arrives.
    pub(super) fn open_diff(
        &mut self,
        repo_root: PathBuf,
        rel: String,
        old_path: Option<String>,
        mode: DiffMode,
        line: Option<u32>,
    ) {
        let target = DiffTarget {
            repo_root,
            rel,
            old_path,
            mode,
            line,
        };
        // In a window of its own, next to the terminal (v0.17.0).
        self.ensure_viewer_tab(true);
        let Some(tab) = self.active_tab() else {
            return;
        };
        let id = tab.id;
        let path = target.repo_root.join(&target.rel);
        let is_same = tab.view.diff().is_some_and(|d| !d.texts && d.path == path);
        if !is_same && self.confirm_replace_diff(id, &target) {
            return;
        }
        self.open_diff_now(target);
    }

    /// [`Self::open_diff`], without asking for what the window has unsaved.
    pub(super) fn open_diff_now(&mut self, target: DiffTarget) {
        self.ensure_viewer_tab(true);
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = tab.id.0;
        let DiffTarget {
            repo_root,
            rel,
            old_path,
            mode,
            line,
        } = target;
        let path = repo_root.join(&rel);
        let mut view = DiffView::new(path, repo_root, rel, old_path, mode, 0);
        view.pending_line = line;
        // Another diff of the same file keeps its text, saved or not.
        if let Some(old) = tab.view.diff_mut()
            && old.path == view.path
            && let Some(editor) = old.drop_editor()
        {
            view.hidden_values = editor.hidden_values;
            view.set_editor(*editor);
        }
        let old = std::mem::replace(&mut tab.view, TabView::Diff(Box::new(view)));
        self.forget_highlights(old);
        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
        self.viewer_dragging = false;
        if matches!(self.prompt, super::Prompt::FilesTree) {
            self.prompt = super::Prompt::None;
        }
        if let Some(i) = self.tabs.active_index() {
            self.request_diff_at(i, false);
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// A click on a Changes row (or «Open diff»): that file's diff.
    pub(super) fn open_change(&mut self, index: usize, _staged: bool) {
        let Some((root, file)) = self
            .changes
            .as_ref()
            .and_then(|c| Some((c.repo_root.clone(), c.files.get(index)?.clone())))
        else {
            return;
        };
        self.open_diff(root, file.path, file.old_path, DiffMode::All, None);
    }

    /// Reads the file the diff in tab `i` shows, to edit it there (SPEC 40).
    fn load_diff_editor(&mut self, i: usize) {
        let diff = self.tabs.tabs().get(i).and_then(|t| t.view.diff());
        let Some(diff) = diff.filter(|d| d.shows_file() && d.editor.is_none()) else {
            return;
        };
        if !has_lines(&diff.path) {
            return;
        }
        let (path, rel) = (diff.path.clone(), diff.rel.clone());
        let (request, open) = self.request_text(path.clone());
        let tab = self.tabs.tabs_mut().get_mut(i);
        if let Some(diff) = tab.and_then(|t| t.view.diff_mut()) {
            diff.set_editor(FileView::new(path, rel, request));
        }
        if let Some(text) = open {
            self.on_file_loaded(request, Ok(text));
        }
    }

    /// The button `action` of the hunk `range` of the active diff. With
    /// `edited`, git reads the disk, so the text goes there first, as it is;
    /// then the diff is computed again and the hunk sent. With nothing to
    /// save, at once.
    pub(super) fn press_hunk(&mut self, range: HunkRange, action: HunkAction, edited: bool) {
        let Some(tab) = self.tabs.active_id() else {
            return;
        };
        let view = self.tabs.get(tab).and_then(|t| t.view.diff());
        if view.is_none_or(|v| v.is_pressed(range)) {
            return;
        }
        let saving = edited && self.save_exactly(tab, 0);
        let state = if saving {
            HunkState::Saving
        } else {
            HunkState::Ready
        };
        let view = self.tabs.get_mut(tab).and_then(|t| t.view.diff_mut());
        if !view.is_some_and(|v| v.press_hunk(range, action, state)) {
            self.push_toast(ToastKind::Info, HUNK_CHANGED.to_owned());
            return;
        }
        self.send_ready_hunks(tab);
        self.schedule_redraw();
    }

    /// The files are on the disk: the hunks that waited for theirs go once
    /// their diff is of it.
    pub(super) fn hunks_saved(&mut self) {
        let mut waiting = Vec::new();
        for (i, tab) in self.tabs.tabs_mut().iter_mut().enumerate() {
            let pressed = tab.view.diff_mut().map(|v| &mut v.pressed);
            let saving = pressed.into_iter().flatten();
            let mut saving = saving.filter(|p| p.state == HunkState::Saving).peekable();
            if saving.peek().is_some() {
                waiting.push(i);
            }
            saving.for_each(|p| p.state = HunkState::Ready);
        }
        for i in waiting {
            self.request_diff_at(i, false);
        }
    }

    /// A file could not be saved: its hunks are not sent.
    pub(super) fn hunks_not_saved(&mut self) {
        for diff in self.diffs_mut() {
            diff.pressed.retain(|p| p.state != HunkState::Saving);
        }
    }

    fn diffs_mut(&mut self) -> impl Iterator<Item = &mut DiffView> {
        let tabs = self.tabs.tabs_mut().iter_mut();
        tabs.filter_map(|t| t.view.diff_mut())
    }

    /// Operation `id` ended: the hunk it was about looks like the rest again,
    /// or stays as it is until a diff without it.
    pub(super) fn hunk_done(&mut self, id: u64, ok: bool) {
        let last = self.viewer_request;
        for diff in self.diffs_mut() {
            diff.pressed.retain_mut(|p| {
                let mine = p.state == HunkState::Sent(id);
                if mine {
                    p.state = HunkState::Done(last);
                }
                !mine || ok
            });
        }
    }

    /// Sends the hunks of the window `tab` that wait for nothing else.
    fn send_ready_hunks(&mut self, tab: TabId) {
        let Some(diff) = self.tabs.get_mut(tab).and_then(|t| t.view.diff_mut()) else {
            return;
        };
        let ready = |p: &PressedHunk| p.state == HunkState::Ready;
        // Typed over while it was on its way: it is not what was asked for.
        let dirty = diff.is_dirty();
        let typed = |p: &PressedHunk| ready(p) && p.action == HunkAction::Stage && dirty;
        let before = diff.pressed.len();
        diff.pressed.retain(|p| !typed(p));
        let changed = diff.pressed.len() != before;
        let (repo, path) = (diff.repo_root.clone(), PathBuf::from(&diff.rel));
        let pressed = diff.pressed.iter().enumerate().filter(|(_, p)| ready(p));
        let hunks: Vec<_> = pressed
            .filter_map(|(i, p)| Some((i, diff.pressed_range(i)?, p.action)))
            .collect();
        if changed {
            self.push_toast(ToastKind::Info, HUNK_CHANGED.to_owned());
        }
        for (i, range, action) in hunks {
            let id = self.scm_submit_hunk(repo.clone(), path.clone(), range, action);
            if let Some(p) = self.scm_pending.last_mut() {
                // The hunk itself tells.
                p.optimistic = true;
            }
            let diff = self.tabs.get_mut(tab).and_then(|t| t.view.diff_mut());
            if let Some(pressed) = diff.and_then(|d| d.pressed.get_mut(i)) {
                pressed.state = HunkState::Sent(id);
            }
        }
    }

    /// **Discard** on a hunk of a file open for editing: an edit like any
    /// other, saved if there was nothing else to save.
    pub(super) fn discard_edited_hunk(&mut self, hunk: HunkAt) {
        let Some(diff) = self.tabs.get_mut(hunk.tab).and_then(|t| t.view.diff_mut()) else {
            return;
        };
        let undo = diff.model.as_ref().filter(|_| !diff.is_stale());
        let undo = undo.and_then(|m| Some(m.undo_of(hunk.find(m)?)));
        let Some((start, removed, added)) = undo else {
            self.push_toast(ToastKind::Info, HUNK_CHANGED.to_owned());
            return;
        };
        let was_dirty = diff.is_dirty();
        // The view being edited, for what follows an edit.
        let was_editing = std::mem::replace(&mut diff.editing, true);
        let buffer = diff.edited_mut().and_then(|e| e.buffer.as_mut());
        let edited = buffer.and_then(|b| b.replace_lines(start, removed, &added));
        let before = self.tabs.active_id();
        self.tabs.activate_id(hunk.tab);
        if let Some(line) = edited {
            self.buffer_edited(line, false);
        }
        if let Some(before) = before {
            self.tabs.activate_id(before);
        }
        if let Some(diff) = self.tabs.get_mut(hunk.tab).and_then(|t| t.view.diff_mut()) {
            diff.editing = was_editing;
            diff.diff_due = Some(Instant::now());
        }
        if !was_dirty {
            self.save_editor_tab(hunk.tab, 0);
        }
        self.schedule_redraw();
    }

    /// The file `request` read is in: the diff that shows it follows.
    pub(super) fn diff_file_loaded(&mut self, request: u64) {
        let asked = |t: &Tab| {
            let diff = t.view.diff().and_then(|d| d.editor.as_ref());
            diff.is_some_and(|e| e.request == request)
        };
        let Some(i) = self.tabs.tabs().iter().position(asked) else {
            return;
        };
        let Some(diff) = self.tabs.tabs_mut()[i].view.diff_mut() else {
            return;
        };
        if !diff.has_no_text() {
            if diff.file_loaded() {
                self.request_diff_at(i, true);
            }
            return;
        }
        let was_live = diff.live;
        if let Some(mut editor) = diff.drop_editor() {
            self.forget_file_highlight(&mut editor);
            if was_live {
                self.lsp_file_closed(&editor.path);
            }
        }
        if was_live {
            self.request_diff_at(i, false);
        }
    }

    /// Computes again the diffs whose text changed a moment ago. Returns when
    /// the next one is due.
    pub(super) fn diff_timers_tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut due = Vec::new();
        for (i, tab) in self.tabs.tabs_mut().iter_mut().enumerate() {
            let Some(diff) = tab.view.diff_mut() else {
                continue;
            };
            match diff.diff_due {
                Some(at) if now >= at => due.push(i),
                Some(at) => next = Some(next.map_or(at, |next| next.min(at))),
                None => {}
            }
        }
        for i in due {
            self.request_diff_at(i, true);
        }
        next
    }

    /// Asks `diff-worker` for the diff of the view in tab `i`. With
    /// `same_old`, only the new side changed since the last one.
    pub(super) fn request_diff_at(&mut self, i: usize, same_old: bool) {
        self.load_diff_editor(i);
        self.viewer_request += 1;
        let request = self.viewer_request;
        let Some(tab) = self.tabs.tabs_mut().get_mut(i) else {
            return;
        };
        let view_id = tab.id.0;
        let Some(view) = tab.view.diff_mut().filter(|v| !v.texts) else {
            return;
        };
        view.conflicted = self.changes.as_ref().is_some_and(|c| {
            let conflict = Some(crate::git::ChangeKind::Conflict);
            c.repo_root == view.repo_root
                && c.files
                    .iter()
                    .any(|f| f.path == view.rel && f.unstaged == conflict)
        });
        view.request = request;
        view.diff_due = None;
        view.asked = Some(Instant::now());
        let new_text = view
            .buffer()
            .map(|b| (b.to_arc_text_and_line_starts().0, b.version));
        let old = view.model.as_ref().filter(|m| m.mode == view.mode);
        let old_text = old.filter(|_| same_old).map(|m| m.old_text.clone());
        let job = DiffJob {
            request,
            view: view_id,
            repo_root: view.repo_root.clone(),
            path: view.rel.clone(),
            old_path: view.old_path.clone(),
            mode: view.mode,
            new_text,
            old_text,
        };
        let proxy = &self.proxy;
        self.diff_worker
            .get_or_insert_with(|| DiffWorker::spawn(proxy.clone()))
            .request(job);
    }

    /// The changes of `generation` arrived, after the ones of `before`: the
    /// open diffs of the files that actions of the panel touched are computed
    /// again, or all of them if anything else asked for that read too.
    pub(super) fn refresh_diffs_after(&mut self, before: u64, generation: u64) {
        let reads = &mut self.action_reads;
        let answered: Vec<_> = reads
            .extract_if(.., |r| r.generation <= generation)
            .collect();
        let outside = (before + 1..=generation).contains(&self.outside_read.get());
        if outside || answered.is_empty() || answered.iter().any(|r| r.touched.files.is_none()) {
            return self.refresh_diffs();
        }
        let keeps_index = answered.iter().all(|r| r.touched.keeps_index);
        self.refresh_diffs_where(|view| {
            let about = |path: &Path| {
                let old = view.old_path.as_ref().map(Path::new);
                Path::new(&view.rel).starts_with(path) || old.is_some_and(|o| o.starts_with(path))
            };
            let touched = answered.iter().any(|read| {
                let files = read.touched.files.iter().flatten();
                read.repo == view.repo_root && files.into_iter().any(|p| about(p))
            });
            // None of these actions moves `HEAD`.
            touched.then_some(match view.mode {
                DiffMode::Unstaged if !keeps_index => OldSide::Read,
                _ => OldSide::Same,
            })
        });
    }

    /// Every open diff is computed again.
    pub(super) fn refresh_diffs(&mut self) {
        self.refresh_diffs_where(|_| Some(OldSide::Read));
    }

    /// Computes again the open diffs for which `wanted` says how.
    fn refresh_diffs_where(&mut self, wanted: impl Fn(&DiffView) -> Option<OldSide>) {
        let tabs = self.tabs.tabs().iter().enumerate();
        let open: Vec<(usize, OldSide)> = tabs
            .filter_map(|(i, t)| {
                let view = t.view.diff().filter(|v| !v.texts)?;
                let old = wanted(view)?;
                // An empty side may be a file that is not text, and the diff
                // in flight may be reading a newer one.
                let known = view.model.as_ref().is_some_and(|m| !m.old_text.is_empty())
                    && view.media.is_none()
                    && view.asked.is_none();
                Some((i, if known { old } else { OldSide::Read }))
            })
            .collect();
        for (i, old) in open {
            self.request_diff_at(i, old == OldSide::Same);
        }
    }

    /// `UserEvent::DiffReady`.
    pub(super) fn on_diff_ready(
        &mut self,
        request: u64,
        version: Option<u64>,
        result: Result<DiffModel, OpenError>,
        media: Option<Box<MediaVersions>>,
    ) {
        self.bench_files_diff_ready();
        let started = Instant::now();
        self.take_diff(request, version, result, media);
        self.bench_code_diff_arrived(started.elapsed());
    }

    fn take_diff(
        &mut self,
        request: u64,
        version: Option<u64>,
        result: Result<DiffModel, OpenError>,
        media: Option<Box<MediaVersions>>,
    ) {
        let active = self.tabs.active_index();
        let Some((i, tab)) = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .enumerate()
            .find(|(_, t)| t.view.diff().is_some_and(|v| v.request == request))
        else {
            return;
        };
        let Some(view) = tab.view.diff_mut() else {
            return;
        };
        if let Some(asked) = view.asked.take() {
            view.took = asked.elapsed();
        }
        let texts = |v: &DiffView| match &v.model {
            Some(m) => (Some(m.old_text.clone()), Some(m.new_text.clone())),
            None => (None, None),
        };
        let before = texts(view);
        let scroll = view.scroll();
        if !view.apply(result, version) {
            // The text changed since. Already asked for, but for a file that
            // was read later than its diff.
            if version.is_none() {
                self.request_diff_at(i, true);
            }
            return;
        }
        let all_there = view.follow_pressed(request);
        let moved = view.scroll() != scroll;
        let previews = view.preview.is_some();
        let viewer_request = &mut self.viewer_request;
        let opens_media = view.apply_media(media.map(|m| *m), || {
            *viewer_request += 1;
            *viewer_request
        });
        let after = texts(view);
        let changed = before != after;
        // The editor has the new side highlighted already.
        let changed_sides = [
            before.0 != after.0,
            before.1 != after.1 && !view.live || view.live && view.hl_new.doc.is_some(),
        ];
        let live = view.live;
        let tab_id = tab.id;
        let id = tab_id.0;
        if moved {
            self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
        }
        let research = view.search.as_ref().is_some_and(|s| !s.query.is_empty());
        if changed_sides.contains(&true) {
            // A side that changed is highlighted from scratch.
            let sides = [&mut view.hl_old, &mut view.hl_new];
            let closes: Vec<u64> = sides
                .into_iter()
                .zip(changed_sides)
                .filter_map(|(side, changed)| changed.then(|| side.reset())?)
                .collect();
            let mut opens = Vec::new();
            if let Some(model) = &view.model {
                let old_path = view
                    .old_path
                    .as_ref()
                    .map_or_else(|| view.path.clone(), |o| view.repo_root.join(o));
                for (new_side, path, text, starts) in [
                    (
                        false,
                        old_path,
                        model.old_text.clone(),
                        model.old_starts.clone(),
                    ),
                    (
                        true,
                        view.path.clone(),
                        model.new_text.clone(),
                        model.new_starts.clone(),
                    ),
                ] {
                    if !changed_sides[usize::from(new_side)] || (new_side && live) {
                        continue;
                    }
                    self.viewer_request += 1;
                    let doc = self.viewer_request;
                    if new_side {
                        view.hl_new.doc = Some(doc);
                    } else {
                        view.hl_old.doc = Some(doc);
                    }
                    opens.push(HighlightRequest::Open {
                        doc,
                        path,
                        text,
                        line_starts: starts,
                    });
                }
            }
            let proxy = &self.proxy;
            let worker = self
                .highlight_worker
                .get_or_insert_with(|| HighlightWorker::spawn(proxy.clone()));
            for doc in closes {
                worker.request(HighlightRequest::Close { doc });
            }
            for open in opens {
                worker.request(open);
            }
        }
        if changed && research && active == Some(i) {
            self.run_viewer_search();
        }
        for (doc, source, kind) in opens_media {
            self.request_media(doc, source, kind);
        }
        if previews {
            self.sync_diff_preview(i);
        }
        if !all_there {
            self.push_toast(ToastKind::Info, HUNK_CHANGED.to_owned());
        }
        self.send_ready_hunks(tab_id);
        self.schedule_redraw();
    }

    /// Asks for the old and new lines the visible rows (and a margin)
    /// paint that are not highlighted yet.
    pub(super) fn request_diff_highlights(&mut self, top: f32) {
        let Some(view) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) else {
            return;
        };
        if view.model.is_none() {
            return;
        }
        let range = modeled_range(top, view.layout.visible_lines(), view.row_count(view.shown));
        let (old, new) = view.lines_in(range.clone());
        let mut jobs = Vec::new();
        if let Some(editor) = view.editor.as_deref_mut().filter(|_| view.live) {
            jobs.extend(missing_highlights(editor, range));
        }
        for (lines, cache) in [(old, &mut view.hl_old), (new, &mut view.hl_new)] {
            let (Some(doc), Some(&lo), Some(&hi)) =
                (cache.doc, lines.iter().min(), lines.iter().max())
            else {
                continue;
            };
            if cache.plain || cache.pending {
                continue;
            }
            let Some((first, last)) = cache.missing((lo as usize - 1)..(hi as usize)) else {
                continue;
            };
            cache.pending = true;
            jobs.push(HighlightRequest::Range { doc, first, last });
        }
        if let Some(worker) = &self.highlight_worker {
            for job in jobs {
                worker.request(job);
            }
        }
    }

    /// The mode selector.
    pub(super) fn set_diff_mode(&mut self, mode: DiffMode) {
        let Some(i) = self.tabs.active_index() else {
            return;
        };
        let Some(view) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) else {
            return;
        };
        if view.mode == mode {
            return;
        }
        view.mode = mode;
        view.editing &= view.shows_file();
        view.expanded_folds.clear();
        self.request_diff_at(i, false);
        self.schedule_redraw();
    }

    /// A click on «⋯ N unchanged lines».
    pub(super) fn expand_diff_fold(&mut self, row: u32) {
        if let Some(view) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) {
            view.expand(row as usize);
            if view.search.as_ref().is_some_and(|s| !s.query.is_empty()) {
                self.run_viewer_search();
            }
        }
        self.schedule_redraw();
    }

    /// «Show diff» / «Show file»: the other view of the same file, at the
    /// same line.
    pub(super) fn toggle_file_diff(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        match &tab.view {
            TabView::Diff(v) => {
                let line = match v.edited() {
                    Some(editor) => editor.editor_line(),
                    None => v.top_new_line(),
                };
                let path = v.path.clone();
                self.open_file(path.clone());
                // Once the file is read, if it was not open.
                let line = line.saturating_sub(1) as usize;
                self.lsp_pending_jump = Some((path.clone(), line, 0));
                self.apply_pending_jump(&path);
            }
            TabView::File(ed) => {
                let Some(v) = ed.active_view() else {
                    return;
                };
                let (path, line) = (v.path.clone(), v.editor_line());
                let Some(changes) = &self.changes else {
                    return;
                };
                let Some(rel) = crate::files::tree::relative_parts(&path, &changes.repo_root)
                    .map(|p| p.join("/"))
                else {
                    return;
                };
                let Some(file) = changes.files.iter().find(|f| f.path == rel).cloned() else {
                    return;
                };
                let root = changes.repo_root.clone();
                self.open_diff(root, file.path, file.old_path, DiffMode::All, Some(line));
            }
            TabView::Api(_) | TabView::Terminal => {}
            #[cfg(feature = "sql")]
            TabView::Sql(_) => {}
        }
    }

    /// Keys of the diff view: `Alt+V` switches the layout. `true` when it
    /// took the key.
    pub(super) fn diff_key(&mut self, event: &KeyEvent, mods: Mods) -> bool {
        if self.active_tab().is_none_or(|t| t.view.diff().is_none()) {
            return false;
        }
        let v = match &event.logical_key {
            Key::Character(c) => c.eq_ignore_ascii_case("v"),
            _ => false,
        };
        // `Alt+V` may produce `√` on macOS: the physical key decides.
        let physical_v = matches!(
            event.physical_key,
            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyV)
        );
        if mods.alt() && !mods.ctrl() && (v || physical_v) {
            self.toggle_diff_layout();
            return true;
        }
        let plain = !mods.ctrl() && !mods.alt() && !mods.super_key();
        if plain && event.logical_key == Key::Named(NamedKey::F7) {
            self.jump_hunk(!mods.shift());
            return true;
        }
        // The rest is typed while editing.
        if self.active_file_view().is_some() {
            return false;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) if plain && !mods.shift() => self.edit_diff(None),
            Key::Character(c) if plain && c.as_str() == "]" => {
                self.jump_hunk(true);
                true
            }
            Key::Character(c) if plain && c.as_str() == "[" => {
                self.jump_hunk(false);
                true
            }
            _ => false,
        }
    }
}

/// Whether a file of this name is edited as text: a picture or a PDF is not,
/// an SVG is.
fn has_lines(path: &std::path::Path) -> bool {
    MediaKind::detect(path, &[]).is_none_or(|kind| kind == MediaKind::Svg)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::*;
    use crate::files::code_buffer::CodeBuffer;
    use crate::files::diff::load;
    use crate::scm::patch::apply_hunk;
    use crate::scm::testutil::TempRepo;

    fn unstaged(repo: &TempRepo, text: Option<&str>) -> DiffModel {
        let mut job = DiffJob::of(repo.path(), "f.txt", None, DiffMode::Unstaged);
        job.new_text = text.map(|t| (Arc::from(t), 1));
        load(&job).diff.expect("diff")
    }

    /// 30 lines, committed; then lines 3 and 20 changed.
    fn repo(name: &str) -> Option<(TempRepo, String, String)> {
        let repo = TempRepo::new(name)?;
        let base: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        repo.write("f.txt", &base);
        repo.commit_all("base");
        let edited = base
            .replace("line 3\n", "line three\nmore\n")
            .replace("line 20\n", "line twenty\n");
        Some((repo, base, edited))
    }

    #[test]
    fn staging_a_hunk_typed_in_the_editor_stages_only_it() {
        let Some((repo, base, edited)) = repo("diff-stage-typed") else {
            return;
        };
        let typed = unstaged(&repo, Some(&edited));
        assert_eq!(typed.hunks.len(), 2);
        let tab = TabId(1);
        let hunk = HunkAt::new(tab, &typed, &typed.hunks[1]).expect("a line");
        // Saved, and computed again from the disk.
        repo.write("f.txt", &edited);
        let saved = unstaged(&repo, None);
        let found = hunk.find(&saved).expect("the same hunk");
        apply_hunk(
            repo.path(),
            Path::new("f.txt"),
            found.range(),
            HunkAction::Stage,
        )
        .expect("stage");
        let staged = repo.git(&["show", ":f.txt"]);
        assert_eq!(
            staged.trim_end(),
            base.replace("line 20\n", "line twenty\n").trim_end()
        );
        // What was typed is still on disk, and the other hunk unstaged.
        let left = unstaged(&repo, None);
        assert_eq!(left.hunks.len(), 1);
        assert_eq!(*left.new_text, *edited);
    }

    #[test]
    fn a_hunk_of_deleted_lines_is_found_by_the_old_side() {
        let Some((repo, base, _)) = repo("diff-stage-deleted") else {
            return;
        };
        let without = base.replace("line 10\n", "");
        let model = unstaged(&repo, Some(&without));
        let hunk = HunkAt::new(TabId(1), &model, &model.hunks[0]).expect("a line");
        assert!(!hunk.new_side);
        assert_eq!(hunk.find(&model), Some(&model.hunks[0]));
        // Without the change, there is nothing to stage.
        assert_eq!(hunk.find(&unstaged(&repo, Some(&base))), None);
    }

    #[test]
    fn a_discarded_hunk_comes_back_with_undo() {
        let Some((repo, base, edited)) = repo("diff-discard") else {
            return;
        };
        for typed_before in [false, true] {
            let mut buffer = CodeBuffer::from_str_with_meta(&edited, None);
            if typed_before {
                buffer.insert_text("typed ");
            }
            let before = buffer.lines.join("\n");
            let model = unstaged(&repo, Some(&before));
            let last = model.hunks.last().expect("a hunk");
            let (start, removed, added) = model.undo_of(last);
            assert!(buffer.replace_lines(start, removed, &added).is_some());
            let after = buffer.lines.join("\n");
            assert_eq!(after, before.replace("line twenty\n", "line 20\n"));
            assert_ne!(after, base);
            buffer.undo();
            assert_eq!(buffer.lines.join("\n"), before);
            assert_eq!(buffer.is_dirty(), typed_before);
        }
    }

    #[test]
    fn pictures_have_no_lines_to_edit_but_an_svg_does() {
        for name in ["a.rs", "a.svg", "Makefile", ".env"] {
            assert!(has_lines(Path::new(name)), "{name}");
        }
        for name in ["a.png", "a.jpg", "a.pdf"] {
            assert!(!has_lines(Path::new(name)), "{name}");
        }
    }
}
