//! The app side of the diff view (SPEC 13): opening a change, its diffs
//! in `diff-worker`, the mode selector, the layout switch (`Alt+V`),
//! folds, switching between the file and its diff, and highlighting both
//! sides.

use std::path::PathBuf;

use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use super::App;
use crate::config::DiffDefaultView;
use crate::files::diff::{DiffJob, DiffMode, DiffModel, DiffWorker, MediaVersions};
use crate::files::document::OpenError;
use crate::files::highlight::{HighlightRequest, HighlightWorker};
use crate::input::Mods;
use crate::ui::anim::AnimKey;
use crate::ui::viewer::code::modeled_range;
use crate::ui::viewer::{DiffLayout, DiffView, TabView};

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
        let path = repo_root.join(&rel);
        // In a window of its own, next to the terminal (v0.17.0).
        self.ensure_viewer_tab(true);
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = tab.id.0;
        let mut view = DiffView::new(path, repo_root, rel, old_path, mode, 0);
        view.pending_line = line;
        let old = std::mem::replace(&mut tab.view, TabView::Diff(Box::new(view)));
        self.forget_highlights(old);
        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
        self.viewer_dragging = false;
        if matches!(self.prompt, super::Prompt::FilesTree) {
            self.prompt = super::Prompt::None;
        }
        if let Some(i) = self.tabs.active_index() {
            self.request_diff_at(i);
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

    /// Asks `diff-worker` for the diff of the view in tab `i`.
    pub(super) fn request_diff_at(&mut self, i: usize) {
        self.viewer_request += 1;
        let request = self.viewer_request;
        let Some(tab) = self.tabs.tabs_mut().get_mut(i) else {
            return;
        };
        let view_id = tab.id.0;
        let Some(view) = tab.view.diff_mut().filter(|v| !v.texts) else {
            return;
        };
        view.request = request;
        let job = DiffJob {
            request,
            view: view_id,
            repo_root: view.repo_root.clone(),
            path: view.rel.clone(),
            old_path: view.old_path.clone(),
            mode: view.mode,
            new_text: None,
            old_text: None,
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
            self.request_diff_at(i);
        }
    }

    /// `UserEvent::DiffReady`.
    pub(super) fn on_diff_ready(
        &mut self,
        request: u64,
        _version: Option<u64>,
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
        let texts = |v: &DiffView| {
            v.model
                .as_ref()
                .map(|m| (m.old_text.clone(), m.new_text.clone()))
        };
        let before = texts(view);
        view.apply(result);
        let viewer_request = &mut self.viewer_request;
        let opens_media = view.apply_media(media.map(|m| *m), || {
            *viewer_request += 1;
            *viewer_request
        });
        let after = texts(view);
        let changed = match (&before, &after) {
            (Some((a, b)), Some((c, d))) => a != c || b != d,
            (None, None) => false,
            _ => true,
        };
        let research = view.search.as_ref().is_some_and(|s| !s.query.is_empty());
        if changed {
            // Both sides are highlighted from scratch.
            let closes: Vec<u64> = view
                .hl_old
                .reset()
                .into_iter()
                .chain(view.hl_new.reset())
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
        let (old, new) = view.lines_in(range);
        let mut jobs = Vec::new();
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
        view.expanded_folds.clear();
        self.request_diff_at(i);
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
                let (path, line) = (v.path.clone(), v.top_new_line());
                self.open_file(path);
                if let Some(view) = self.active_tab_mut().and_then(|t| t.view.file_mut()) {
                    view.scroll_line = line.saturating_sub(1) as f32;
                }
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
        match &event.logical_key {
            Key::Named(NamedKey::F7) if plain => {
                self.jump_hunk(!mods.shift());
                true
            }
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
