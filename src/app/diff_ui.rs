//! The app side of the diff view (SPEC 13): opening a change, its diffs
//! in `diff-worker`, the mode selector, the layout switch (`Alt+V`),
//! folds, switching between the file and its diff, and highlighting both
//! sides.

use std::path::PathBuf;

use std::time::Instant;

use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use super::App;
use crate::config::DiffDefaultView;
use crate::files::diff::{DiffJob, DiffMode, DiffModel, DiffWorker, MediaVersions};
use crate::files::document::OpenError;
use crate::files::highlight::{HighlightRequest, HighlightWorker};
use crate::input::Mods;
use crate::media::MediaKind;
use crate::tabs::Tab;
use crate::ui::anim::AnimKey;
use crate::ui::viewer::code::modeled_range;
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
        diff.hunk_label().filter(|_| !diff.showing_image())
    }

    /// `F7`/`]` (next) and `Shift+F7`/`[` (previous): the hunk's first
    /// change with its context above.
    pub(super) fn jump_hunk(&mut self, forward: bool) {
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
        // A picture has nothing to edit.
        let kind = MediaKind::detect(&diff.path, &[]);
        if kind.is_some_and(|kind| kind != MediaKind::Svg) {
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

    /// git reported new changes: every open diff is computed again.
    pub(super) fn refresh_diffs(&mut self) {
        let open: Vec<usize> = self
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.view.diff().is_some_and(|v| !v.texts))
            .map(|(i, _)| i)
            .collect();
        for i in open {
            self.request_diff_at(i, false);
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
        let moved = view.scroll() != scroll;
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
        let id = tab.id.0;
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
