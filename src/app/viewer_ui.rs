//! The app side of the file viewer (SPEC 13): opening a file in the active
//! tab's view, its reads in `fs-worker`, keys, pointer, scroll, the header
//! buttons and reloading when the watcher reports a change.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use winit::event::{ElementState, KeyEvent, MouseScrollDelta};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

use super::files_ui::{EditorRequest, FileMenu, FileMenuAction, MenuReturnFocus};
use super::{App, LARGE_TEXT, Prompt};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::event::{TabId, UserEvent};
use crate::extensions::{ExtensionId, memory};
use crate::files::code_buffer::{EditOptions, Encoding, ExternalFileState, comment_style_at};
use crate::files::document::{Document, OpenError};
use crate::files::highlight::{HighlightRequest, HighlightWorker, StyledSpan};
use crate::files::worker::{FsRequest, FsWorker};
use crate::input::Mods;
use crate::input::reach::Reach;
use crate::lint::worker::{LintRequest, LintWorker};
use crate::ui::anim::{self, AnimKey, Easing, MotionKind};
use crate::ui::confirm_dialog::{self, ConfirmDialog, DialogButton};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::surface::Surface;
use crate::ui::toast::ToastKind;
use crate::ui::viewer::code::modeled_range;
use crate::ui::viewer::markdown::MarkdownPreview;
use crate::ui::viewer::{
    DiffView, EditorTabDrag, EditorWindow, FileView, HIGHLIGHT_DEBOUNCE, LOCAL_LINT_DEBOUNCE,
    OnChange, TabView, TextRange, ViewerAction, ViewerSearch,
};
use crate::ui::widgets::ButtonKind;

/// Lines per wheel notch.
const WHEEL_LINES: f32 = 3.0;
/// Window after our own atomic save during which watcher reloads for that path
/// are suppressed so we do not show a false «Changed on disk» banner.
const SELF_SAVE_SUPPRESS: Duration = Duration::from_millis(1500);
/// Double/triple-click threshold inside the code editor.
const VIEWER_MULTI_CLICK_MS: u64 = 400;
/// Pace of a selection that scrolls by itself past an edge (v1.10.0).
const AUTOSCROLL_EVERY: Duration = Duration::from_millis(40);

/// What waits for the saves in flight to succeed.
#[derive(Debug, Clone)]
pub(super) enum AfterSave {
    EditorTab {
        pane_id: TabId,
        path: PathBuf,
    },
    Pane(TabId),
    /// Another diff takes the place of the one saved.
    Diff(super::diff_ui::DiffTarget),
    /// A git operation on the files saved.
    Scm(super::scm_ui::ScmRequest),
    Window,
}

/// Purpose payload for `Prompt::EditorConfirm`.
#[derive(Debug, Clone)]
pub(super) enum EditorConfirm {
    Tab {
        pane_id: TabId,
        index: usize,
    },
    Pane {
        pane_id: TabId,
    },
    /// Before opening another diff in the window `pane_id`.
    Diff {
        pane_id: TabId,
        next: super::diff_ui::DiffTarget,
    },
    Window,
}

impl App {
    /// Whether the active tab shows a view instead of its grid.
    pub(super) fn viewer_active(&self) -> bool {
        self.active_tab().is_some_and(|t| !t.view.is_terminal())
    }

    pub(super) fn active_file_view(&self) -> Option<&FileView> {
        self.active_tab().and_then(|t| t.view.file())
    }

    /// The text of the active view that can be edited, even while a diff only
    /// shows it.
    pub(super) fn active_text(&self) -> Option<&FileView> {
        self.active_tab().and_then(|t| t.view.text())
    }

    pub(super) fn active_file_view_mut(&mut self) -> Option<&mut FileView> {
        self.active_tab_mut().and_then(|t| t.view.file_mut())
    }

    /// Opens `path` as a tab inside the active group's editor window (or
    /// activates its existing tab if already open).
    /// Lazily spawns `highlight-worker` and warms `SyntaxSet` off the UI thread
    /// when the user opens Files/Changes or starts opening a file, so syntax
    /// grammars are already ready before the file finishes loading.
    pub(super) fn warm_highlight_worker(&mut self) {
        if self.highlight_worker.is_none() {
            let worker = HighlightWorker::spawn(self.proxy.clone());
            worker.request(HighlightRequest::Warm(std::sync::Arc::new(
                std::sync::atomic::AtomicBool::new(false),
            )));
            self.highlight_worker = Some(worker);
        }
    }

    pub(super) fn open_file(&mut self, path: PathBuf) {
        // A database opens in the SQL client (SPEC 37).
        #[cfg(feature = "sql")]
        if self.extension_on(ExtensionId::Sql) && super::sql_ui::is_sqlite_file(&path) {
            self.sql_open_file(path);
            return;
        }
        self.record_recent_file(&path);
        self.warm_highlight_worker();
        // In a window of its own, next to the terminal (v0.17.0).
        self.ensure_viewer_tab(false);
        // If `path` is already open in this editor window, activate that tab.
        if let Some(tab) = self.active_tab_mut()
            && let Some(editor) = tab.view.editor_mut()
            && let Some(idx) = editor.find_path(&path)
        {
            let id = tab.id.0;
            if editor.activate(idx) {
                self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
            }
            self.viewer_dragging = false;
            if matches!(self.prompt, Prompt::FilesTree) {
                self.prompt = Prompt::None;
            }
            self.apply_pending_jump(&path);
            self.schedule_redraw();
            return;
        }

        let relative = self.viewer_relative(&path);
        let (request, open) = self.request_text(path.clone());
        let new_view = FileView::new(path, relative, request);
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = tab.id.0;
        if let Some(editor) = tab.view.editor_mut() {
            editor.tabs.push(new_view);
            editor.active = editor.tabs.len() - 1;
            editor.evict_inactive_highlights();
            editor.ensure_active_tab_visible();
        } else {
            let old = std::mem::replace(
                &mut tab.view,
                TabView::File(Box::new(EditorWindow::single(new_view))),
            );
            self.forget_highlights(old);
        }
        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
        self.viewer_dragging = false;
        if matches!(self.prompt, Prompt::FilesTree) {
            self.prompt = Prompt::None;
        }
        if let Some(text) = open {
            self.on_file_loaded(request, Ok(text));
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// Asks for the text of `path` for a new view, unless another view has it
    /// open: that one is its text, not the one on disk.
    pub(super) fn request_text(&mut self, path: PathBuf) -> (u64, Option<Document>) {
        let open = self.text_of_open_file(&path);
        if open.is_none() {
            return (self.request_file(path, false), None);
        }
        self.viewer_request += 1;
        (self.viewer_request, open)
    }

    /// Goes where a jump to `path` was heading, once the file is there.
    pub(super) fn apply_pending_jump(&mut self, path: &std::path::Path) {
        let is_open = self
            .active_file_view()
            .is_some_and(|v| v.path == path && v.buffer.is_some());
        if let Some((_, line, col)) = self
            .lsp_pending_jump
            .take_if(|(target, _, _)| is_open && target == path)
        {
            self.lsp_jump_to_location(path.to_path_buf(), line, col, false);
        }
    }

    /// The text of `path` in a view that has it open for editing.
    fn text_of_open_file(&self, path: &std::path::Path) -> Option<Document> {
        let views = self.tabs.tabs().iter().flat_map(|t| t.view.file_views());
        let buf = views
            .filter(|v| v.path == path && v.git_output.is_none())
            .find_map(|v| v.buffer.as_ref())?;
        let mut doc = crate::files::document::from_text(0, path, buf.lines.join("\n"));
        doc.plain = false;
        doc.line_ending = buf.line_ending;
        doc.encoding = buf.encoding;
        doc.mtime = buf.disk_mtime;
        Some(doc)
    }

    /// The views of `path` other than the one of `request`.
    fn other_views<'a>(
        tabs: &'a mut crate::tabs::TabManager,
        path: &'a std::path::Path,
        request: u64,
    ) -> impl Iterator<Item = &'a mut FileView> {
        tabs.views_of(path).filter(move |v| v.request != request)
    }

    /// Whether another view than tab `index` of `pane` has its file open for
    /// editing: closing that tab loses nothing.
    pub(super) fn is_open_elsewhere(&self, pane: TabId, index: usize) -> bool {
        self.tabs.is_open_elsewhere(pane, index)
    }

    /// Gives what changed in one view of `path` to the others, in this very
    /// frame.
    pub(super) fn share_edits(&mut self, path: &std::path::Path) {
        let now = Instant::now();
        let on_change = self.on_change();
        let tab_size = self.editor_options().tab_width();
        let mut found = None;
        for view in Self::other_views(&mut self.tabs, path, 0) {
            if let Some(edit) = view.buffer.as_mut().and_then(|b| b.take_shared_edit()) {
                found = Some((edit, view.request));
                break;
            }
        }
        let Some((edit, request)) = found else {
            return;
        };
        for tab in self.tabs.tabs_mut() {
            if let TabView::Diff(diff) = &mut tab.view {
                let editor = diff.editor.as_ref().filter(|e| e.path == path);
                match editor.map(|e| e.request) {
                    Some(own) if own == request => diff.spliced(&edit.splices, now),
                    Some(_) => diff.follow(&edit, now, on_change, tab_size),
                    None => {}
                }
                continue;
            }
            for view in tab.view.file_views_mut() {
                if view.path == path && view.request != request {
                    view.follow(&edit, now, on_change, tab_size);
                }
            }
        }
        self.schedule_redraw();
    }

    fn on_change(&self) -> OnChange {
        OnChange {
            auto_save: self.editor_auto_save_delay(),
            local_validation: self.settings.config.code_editor.local_validation,
        }
    }

    /// The header's path: relative to the tree's root (or the cwd) when
    /// inside it, else absolute.
    pub(super) fn viewer_relative(&self, path: &std::path::Path) -> String {
        let bases = [
            self.sidebar.files.tree.as_ref().map(|t| t.root.clone()),
            self.active_tab().and_then(|t| t.cwd.clone()),
        ];
        bases
            .iter()
            .flatten()
            .find_map(|base| crate::files::tree::relative_parts(path, base))
            .filter(|parts| !parts.is_empty())
            .map_or_else(|| path.display().to_string(), |parts| parts.join("/"))
    }

    /// Asks `fs-worker` to read `path`; returns the request id.
    pub(super) fn request_file(&mut self, path: PathBuf, force_plain: bool) -> u64 {
        self.viewer_request += 1;
        let request = self.viewer_request;
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(FsRequest::ReadFile {
                request,
                path,
                force_plain,
            });
        request
    }

    /// `UserEvent::FileLoaded`: the view that asked for it (any tab) takes
    /// it; an older read is dropped.
    pub(super) fn on_file_loaded(&mut self, request: u64, mut result: Result<Document, OpenError>) {
        let views = self.tabs.tabs().iter().flat_map(|t| t.view.file_views());
        let new = views
            .filter(|v| v.request == request)
            .find(|v| v.buffer.is_none() && !v.force_plain && v.git_output.is_none())
            .map(|v| v.path.clone());
        // A second view of a file shares the text of the first one.
        let mut shared = None;
        if let Some(path) = &new
            && let Some(mut open) = self.text_of_open_file(path)
        {
            open.id = request;
            result = Ok(open);
            shared = Self::other_views(&mut self.tabs, path, request).find_map(|v| {
                let buf = v.buffer.as_ref()?;
                Some((buf.share(), v.lsp_diagnostics.clone()))
            });
        }
        let is_shared = shared.is_some();
        #[cfg(feature = "sql")]
        if !self.extension_on(ExtensionId::Sql)
            && new.is_some_and(|path| super::sql_ui::is_sqlite_file(&path))
            && !matches!(result, Err(OpenError::Io(_)))
        {
            result = Err(OpenError::Database);
        }
        let view = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .flat_map(|t| t.view.file_views_mut())
            .find(|v| v.request == request);
        let Some(view) = view else {
            return;
        };
        let path = view.path.clone();
        let before = view.doc_id;
        let loaded_hl = view.apply_loaded(result);
        let mut diagnostics = Vec::new();
        if let Some((buf, found)) = shared {
            view.buffer = Some(buf);
            diagnostics = found;
        }
        // Not for a file that did not change.
        let media = view
            .media()
            .filter(|m| m.doc == request)
            .map(|m| (view.path.clone(), m.kind));
        let changed = view.doc_id != before;
        let research = changed && view.search.as_ref().is_some_and(|s| !s.query.is_empty());
        let mut initial_local_lint: Option<(u64, u64, PathBuf, std::sync::Arc<str>)> = None;
        let mut initial_lsp_open: Option<(PathBuf, u64, String, usize)> = None;
        if changed {
            view.highlight_due = None;
            view.auto_save_due = None;
            view.local_lint_due = None;
            // Due now: the next timers tick asks for the folds.
            view.fold_due = Some(Instant::now());
            view.folds.clear();
            view.local_diagnostics.clear();
            view.cli_diagnostics.clear();
            view.lsp_diagnostics = diagnostics;
            view.cli_diagnostics_stale = false;
            view.cli_linting = false;
            view.formatting = false;
            view.format_then_save = false;
            // A new text: the worker highlights it from scratch.
            let close = view.highlight.reset();
            let version = view.buffer.as_ref().map_or(0, |b| b.version);
            view.highlight.version = version;
            view.prev_line_count = view.line_count();
            // Reuse a single `Arc<str>` snapshot across indent detection, local lint,
            // Markdown preview, and LSP didOpen instead of rebuilding it 3-4 times.
            let shared_text: std::sync::Arc<str> = if let Some(hl) = loaded_hl.as_ref() {
                hl.text.clone()
            } else if let Some(buf) = &view.buffer {
                buf.to_arc_text_and_line_starts().0
            } else if let Some(doc) = &view.doc {
                doc.text.clone()
            } else {
                std::sync::Arc::from("")
            };
            // Detect per-file indentation (.editorconfig -> content -> config fallback, SPEC 24).
            if view.git_output.is_none() {
                let fallback = crate::files::indent::FileIndent {
                    tab_size: self.settings.config.code_editor.tab_size.clamp(1, 8),
                    insert_spaces: self.settings.config.code_editor.insert_spaces,
                };
                view.indent = Some(crate::files::indent::detect(
                    &view.path,
                    &shared_text,
                    fallback,
                ));
                // The server knows a shared text already.
                if view.buffer.is_some() && !is_shared {
                    initial_lsp_open = Some((
                        view.path.clone(),
                        version,
                        shared_text.to_string(),
                        view.prev_line_count,
                    ));
                }
            }
            if self.settings.config.code_editor.local_validation
                && view.git_output.is_none()
                && let Some(doc_id) = view.doc_id
            {
                initial_local_lint =
                    Some((doc_id, version, view.path.clone(), shared_text.clone()));
            }
            let open = match loaded_hl {
                Some(hl) if !hl.plain => {
                    view.highlight.doc = Some(hl.doc);
                    view.highlight.pending = true;
                    Some(HighlightRequest::Open {
                        doc: hl.doc,
                        path: hl.path,
                        text: hl.text,
                        line_starts: hl.line_starts,
                    })
                }
                _ => {
                    view.highlight.plain = true;
                    None
                }
            };
            let proxy = &self.proxy;
            let worker = self
                .highlight_worker
                .get_or_insert_with(|| HighlightWorker::spawn(proxy.clone()));
            if let Some(doc) = close {
                worker.request(HighlightRequest::Close { doc });
                if let Some(lw) = &self.lint_worker {
                    lw.send(LintRequest::CancelDoc { doc });
                }
                if let Some(mw) = &self.markdown_worker {
                    mw.cancel(doc);
                }
            }
            // Reloaded Markdown file: reparse immediately only if preview is visible.
            if let Some(md) = view.markdown.as_mut() {
                md.doc = None;
                md.layout_cache.clear();
                if md.active
                    && let Some(doc_id) = view.doc_id
                {
                    let is_mdx = crate::markdown::is_mdx_path(&view.path);
                    md.doc_version = version;
                    let proxy = &self.proxy;
                    self.markdown_worker
                        .get_or_insert_with(|| {
                            crate::markdown::worker::MarkdownWorker::spawn(proxy.clone())
                        })
                        .parse(doc_id, version, shared_text, is_mdx, true);
                }
            }
            if let Some(open) = open {
                worker.request(open);
            }
        }
        if let Some((doc, version, path, text)) = initial_local_lint {
            let proxy = &self.proxy;
            self.lint_worker
                .get_or_insert_with(|| LintWorker::spawn(proxy.clone()))
                .send(LintRequest::ValidateLocal {
                    doc,
                    version,
                    path,
                    text,
                });
        }
        self.diff_file_loaded(request);
        self.share_edits(&path);
        let is_open = is_shared || initial_lsp_open.is_some();
        if let Some((path, version, text, line_count)) = initial_lsp_open {
            self.lsp_notify_did_open(path, version, text, line_count);
        } else if is_shared {
            self.lsp_label_view_of(&path);
        }
        self.lsp_offer_to_turn_on();
        if is_open {
            self.apply_pending_jump(&path);
        }
        // The matches of a changed text are found again (only the active
        // view searches).
        if research
            && self
                .active_file_view()
                .is_some_and(|v| v.request == request)
        {
            self.run_viewer_search();
        }
        if let Some((path, kind)) = media {
            self.request_media(request, path.into(), kind);
        }
        self.apply_pending_select(request);
        self.schedule_redraw();
    }

    /// A view left its tab: the worker drops its document(s).
    pub(super) fn forget_highlights(&mut self, mut view: TabView) {
        for file in view.file_views().iter().filter(|v| v.buffer.is_some()) {
            self.lsp_file_closed(&file.path);
        }
        let docs: Vec<u64> = match &mut view {
            TabView::File(ed) => ed
                .tabs
                .iter_mut()
                .filter_map(|v| v.highlight.reset())
                .collect(),
            TabView::Diff(v) => v
                .hl_old
                .reset()
                .into_iter()
                .chain(v.hl_new.reset())
                .chain(v.editor.as_mut().and_then(|e| e.highlight.reset()))
                .collect(),
            TabView::Api(w) => w
                .body
                .highlight
                .reset()
                .into_iter()
                .chain(w.response.highlight.reset())
                .collect(),
            #[cfg(feature = "sql")]
            TabView::Sql(w) => w.editor.highlight.reset().into_iter().collect(),
            TabView::Terminal => Vec::new(),
        };
        if let TabView::Diff(diff) = &mut view
            && let Some(preview) = diff.preview.take()
        {
            self.forget_diff_preview(*preview);
        }
        let md_images: Vec<crate::media::ImageId> = match &view {
            TabView::File(ed) => ed
                .tabs
                .iter()
                .filter_map(|v| v.markdown.as_ref())
                .flat_map(MarkdownPreview::image_ids)
                .collect(),
            _ => Vec::new(),
        };
        if let Some(renderer) = &mut self.renderer {
            for id in md_images {
                renderer.free_image(id);
            }
        }
        if let Some(worker) = &self.highlight_worker {
            for doc in &docs {
                worker.request(HighlightRequest::Close { doc: *doc });
            }
        }
        if let Some(mw) = &self.markdown_worker {
            for doc in &docs {
                mw.cancel(*doc);
            }
        }
        if let Some(worker) = &self.lint_worker {
            for doc in &docs {
                worker.send(LintRequest::CancelDoc { doc: *doc });
            }
        }
    }

    /// A view of `path` is gone: with the last one, its server forgets it.
    pub(super) fn lsp_file_closed(&mut self, path: &std::path::Path) {
        if Self::other_views(&mut self.tabs, path, 0).next().is_none() {
            self.lsp_notify_did_close(path.to_path_buf());
        }
    }

    pub(super) fn forget_file_highlight(&mut self, view: &mut FileView) {
        if let Some(doc) = view.highlight.reset()
            && let Some(worker) = &self.highlight_worker
        {
            worker.request(HighlightRequest::Close { doc });
        }
    }

    /// Asks for the lines about to be painted that are not highlighted
    /// yet (the visible ones and a margin), one range at a time.
    pub(super) fn request_highlights(&mut self, now: Instant) {
        let top = self.viewer_top(now);
        if self.active_tab().is_some_and(|t| t.view.diff().is_some()) {
            self.request_diff_highlights(top);
            return;
        }
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        let range = modeled_range(top, view.layout.visible_lines(), view.row_count());
        if let Some(job) = super::diff_ui::missing_highlights(view, range)
            && let Some(worker) = &self.highlight_worker
        {
            worker.request(job);
        }
    }

    /// `UserEvent::Highlighted`.
    pub(super) fn on_highlighted(
        &mut self,
        doc: u64,
        version: u64,
        lines: Vec<(u32, Vec<StyledSpan>)>,
        plain: bool,
    ) {
        let cache = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .flat_map(|t| match &mut t.view {
                TabView::File(ed) => ed.tabs.iter_mut().map(|v| &mut v.highlight).collect(),
                TabView::Diff(v) => {
                    let editor = v.editor.as_mut().map(|e| &mut e.highlight);
                    [&mut v.hl_old, &mut v.hl_new]
                        .into_iter()
                        .chain(editor)
                        .collect()
                }
                TabView::Api(w) => vec![&mut w.body.highlight, &mut w.response.highlight],
                #[cfg(feature = "sql")]
                TabView::Sql(w) => vec![&mut w.editor.highlight],
                TabView::Terminal => Vec::new(),
            })
            .find(|c| c.doc == Some(doc));
        let Some(cache) = cache else {
            return;
        };
        if version != cache.version {
            return;
        }
        cache.pending = false;
        if plain {
            cache.plain = true;
        }
        cache.insert(lines);
        self.schedule_redraw();
    }

    /// Back to the grid of the active tab (it gets the keyboard). Asks first
    /// if the active editor pane has unsaved edits.
    pub(super) fn close_viewer(&mut self) {
        if let Some(id) = self.active_tab().map(|t| t.id)
            && self.pane_has_dirty_editor_tabs(id)
        {
            self.confirm_close_editor_pane(id);
            return;
        }
        self.close_viewer_now();
    }

    /// Immediately closes the active viewer without asking about dirty buffers.
    pub(super) fn close_viewer_now(&mut self) {
        // A file or diff window closes with its view.
        if let Some(id) = self.active_tab().filter(|t| t.is_viewer()).map(|t| t.id) {
            self.pending_force_closes.push(id);
            self.schedule_redraw();
            return;
        }
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.view.is_terminal() {
            return;
        }
        let id = tab.id.0;
        let old = std::mem::take(&mut tab.view);
        if old.text_bytes() > LARGE_TEXT {
            memory::give_back_soon();
        }
        self.forget_highlights(old);
        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
        self.viewer_dragging = false;
        // The grid was not rebuilt while hidden.
        if let Some(renderer) = &mut self.renderer {
            renderer.damage_all();
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// Folders of the files open in any tab's viewer or editor tabs (the
    /// watcher reloads them).
    pub(super) fn viewer_watch_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut push_parent = |path: &std::path::Path| {
            if let Some(dir) = path.parent()
                && !dirs.iter().any(|d| d == dir)
            {
                dirs.push(dir.to_path_buf());
            }
        };
        for tab in self.tabs.tabs() {
            match &tab.view {
                TabView::File(ed) => {
                    for v in &ed.tabs {
                        if v.git_output.is_none() {
                            push_parent(&v.path);
                        }
                    }
                }
                TabView::Diff(v) if !v.texts => push_parent(&v.path),
                TabView::Diff(_) | TabView::Api(_) | TabView::Terminal => {}
                #[cfg(feature = "sql")]
                TabView::Sql(_) => {}
            }
        }
        dirs
    }

    /// `FsChanged`: reads again every open file in a changed folder,
    /// keeping its scroll. Suppresses files we just saved ourselves.
    pub(super) fn reload_open_files(&mut self, dirs: &[PathBuf]) {
        let now = Instant::now();
        self.editor_recent_saves
            .retain(|_, at| now.saturating_duration_since(*at) < SELF_SAVE_SUPPRESS);
        let mut wanted: Vec<(usize, usize, PathBuf, bool)> = Vec::new();
        for (i, t) in self.tabs.tabs().iter().enumerate() {
            for (j, view) in t.view.file_views().iter().enumerate() {
                if view.git_output.is_some() {
                    continue;
                }
                if self.editor_saves.values().any(|p| p == &view.path)
                    || self.editor_recent_saves.contains_key(&view.path)
                {
                    continue;
                }
                if let Some(parent) = view.path.parent()
                    && dirs.iter().any(|d| d == parent)
                {
                    wanted.push((i, j, view.path.clone(), view.force_plain));
                }
            }
        }
        // Diffs of files in those folders are computed again.
        let diffs: Vec<usize> = self
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.view
                    .diff()
                    // The editor reads the file again, and the diff follows.
                    .filter(|v| v.editor.is_none())
                    .and_then(|v| v.path.parent())
                    .is_some_and(|parent| dirs.iter().any(|d| d == parent))
            })
            .map(|(i, _)| i)
            .collect();
        for i in diffs {
            self.request_diff_at(i, false);
        }
        for (i, j, path, plain) in wanted {
            let request = self.request_file(path, plain);
            if let Some(view) = self
                .tabs
                .tabs_mut()
                .get_mut(i)
                .and_then(|t| t.view.file_views_mut().get_mut(j))
            {
                view.request = request;
            }
        }
    }

    /// The editor request of the open view: its file at the selection's
    /// line or the top visible one.
    pub(super) fn viewer_editor_request(&self) -> Option<EditorRequest> {
        if let Some(diff) = self.active_tab().and_then(|t| t.view.diff()) {
            let line = diff.model.as_ref().map(|_| match diff.edited() {
                Some(editor) => editor.editor_line(),
                None => diff.top_new_line(),
            });
            return Some(EditorRequest::File(diff.path.clone(), line));
        }
        let view = self.active_file_view().filter(|v| v.git_output.is_none())?;
        let line = view.is_loaded().then(|| view.editor_line());
        Some(EditorRequest::File(view.path.clone(), line))
    }

    /// First line drawn this frame (the smooth scroll's value).
    pub(super) fn viewer_top(&self, now: Instant) -> f32 {
        let Some(tab) = self.active_tab() else {
            return 0.0;
        };
        if tab.view.is_terminal() {
            return 0.0;
        }
        self.ui_state
            .anims
            .value(AnimKey::ViewerScroll(tab.id.0), tab.view.scroll(), now)
    }

    /// Moves the first visible line to `target` (clamped), sliding with
    /// `ui.smooth_scroll`.
    pub(super) fn viewer_scroll_to(&mut self, target: f32, smooth: bool) {
        let now = Instant::now();
        let from = self.viewer_top(now);
        let smooth = smooth && self.settings.config.ui.smooth_scroll;
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let key = AnimKey::ViewerScroll(tab.id.0);
        if tab.view.is_terminal() {
            return;
        }
        let target = tab.view.set_scroll(target);
        if smooth && (target - from).abs() >= 0.01 {
            self.ui_state.anims.start(
                key,
                from,
                target,
                anim::FAST,
                Easing::OutCubic,
                MotionKind::Move,
                now,
            );
        } else {
            self.ui_state.anims.remove(key);
        }
        self.schedule_redraw_of(Surface::Pane);
    }

    fn viewer_scroll_by(&mut self, lines: f32, smooth: bool) {
        let Some(tab) = self.active_tab().filter(|t| !t.view.is_terminal()) else {
            return;
        };
        let target = tab.view.scroll() + lines;
        self.viewer_scroll_to(target, smooth);
    }

    /// The scrollbar moved the view to `offset` pixels.
    pub(super) fn viewer_set_offset(&mut self, offset: f32) {
        if let Some(md) = self.active_markdown_mut() {
            md.scroll_to(offset);
            self.schedule_redraw();
            return;
        }
        let line_h = self
            .active_tab()
            .map_or(1.0, |t| t.view.layout().line_h.max(1.0));
        self.viewer_scroll_to(offset / line_h, false);
    }

    /// The wheel over the viewer; `false` when the pointer is elsewhere.
    pub(super) fn viewer_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        // Horizontal scroll over an editor window's internal tab bar (even if
        // another pane currently has focus).
        for tab in self.tabs.tabs_mut() {
            if let Some(ed) = tab.view.editor_mut() {
                if ed.problems_open && ed.problems_rect.contains(x, y) {
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(_, dy) => -dy * 36.0,
                        MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
                    };
                    ed.problems_scroll_y = (ed.problems_scroll_y + dy).max(0.0);
                    self.schedule_redraw();
                    return true;
                }
                if ed.tab_bar_rect.contains(x, y) {
                    let shift_px = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => {
                            let v = if dx.abs() > dy.abs() { -dx } else { -dy };
                            v * 40.0
                        }
                        MouseScrollDelta::PixelDelta(p) => {
                            let v = if p.x.abs() > p.y.abs() { -p.x } else { -p.y };
                            v as f32
                        }
                    };
                    if ed.scroll_tabs_by(shift_px) {
                        self.schedule_redraw();
                    }
                    return true;
                }
            }
        }
        if self.media_wheel(delta, x, y) {
            return true;
        }
        if self.markdown_wheel(delta, x, y) {
            return true;
        }
        let Some(tab) = self.active_tab().filter(|t| !t.view.is_terminal()) else {
            return false;
        };
        let layout = tab.view.layout();
        if !layout.area.contains(x, y) {
            return false;
        }
        let shift = Mods::from_winit(&self.modifiers).shift();
        let (line_h, char_w) = (layout.line_h.max(1.0), layout.char_w.max(1.0));
        let (dx, dy, smooth) = match delta {
            MouseScrollDelta::LineDelta(dx, dy) => {
                (-dx * WHEEL_LINES * char_w, -dy * WHEEL_LINES * line_h, true)
            }
            MouseScrollDelta::PixelDelta(p) => (-p.x as f32, -p.y as f32, false),
        };
        // Shift turns a vertical wheel into a horizontal one.
        let (dx, dy) = if shift && dx == 0.0 {
            (dy, 0.0)
        } else {
            (dx, dy)
        };
        if dx != 0.0
            && let Some(tab) = self.active_tab_mut()
        {
            tab.view.scroll_x_by(dx);
            self.schedule_redraw();
        }
        if dy != 0.0 {
            self.viewer_scroll_by(dy / line_h, smooth);
        }
        true
    }

    /// A left press on the text: places the caret (Shift extends), double-click
    /// selects word, triple-click selects line.
    pub(super) fn viewer_press(&mut self, pos: [f32; 2]) {
        if self.media_active() {
            self.media_press(pos);
            return;
        }
        if self.markdown_preview_active() {
            self.markdown_press(pos);
            return;
        }
        if !self.diff_press(pos) {
            return;
        }
        if let Some(view) = self.active_file_view_mut() {
            view.completion = None;
        }
        let now = Instant::now();
        let top = self.viewer_top(now);
        let mods = Mods::from_winit(&self.modifiers);
        let extend = mods.shift();
        let ctrl_or_cmd = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.ctrl()
        };
        let tab_size = self.editor_options().tab_width();
        let prev_click = self.viewer_last_click;
        let mut next_click = prev_click;
        let dragging;
        let mut go_to_def = false;
        {
            let Some(view) = self.active_file_view_mut() else {
                return;
            };
            view.lsp_hover = None;
            view.goto = None;
            if let Some(search) = &mut view.search {
                search.focused = false;
                search.replace_focused = false;
            }
            if view.buffer.is_some() {
                if let Some((line, color, true)) = view.color_at(pos, top, tab_size) {
                    view.open_color(line, color, false);
                    self.schedule_redraw();
                    return;
                }
                let Some(at) = view.cursor_pos_at(pos[0], pos[1], top, tab_size) else {
                    return;
                };
                let clicks = match prev_click {
                    Some((t, prev_pos, count))
                        if prev_pos == (at.line, at.byte_col)
                            && now.saturating_duration_since(t)
                                < Duration::from_millis(VIEWER_MULTI_CLICK_MS) =>
                    {
                        count % 3 + 1
                    }
                    _ => 1,
                };
                next_click = Some((now, (at.line, at.byte_col), clicks));
                if let Some(buf) = &mut view.buffer {
                    buf.break_undo_group();
                    match clicks {
                        2 => buf.select_word_at(at),
                        3 => buf.select_line(at.line),
                        _ => buf.set_cursor(at, extend),
                    }
                }
                if ctrl_or_cmd && clicks == 1 && !extend {
                    go_to_def = true;
                    dragging = false;
                } else {
                    dragging = clicks == 1;
                }
            } else {
                let Some(at) = view.pos_at(pos[0], pos[1], top) else {
                    return;
                };
                view.selection = match view.selection {
                    Some(sel) if extend => Some(TextRange {
                        anchor: sel.anchor,
                        head: at,
                    }),
                    _ => Some(TextRange::caret(at)),
                };
                dragging = true;
            }
        }
        self.viewer_last_click = next_click;
        self.viewer_dragging = dragging;
        if !matches!(self.prompt, Prompt::None) {
            self.prompt = Prompt::None;
        }
        if go_to_def {
            self.lsp_request_definition_at_cursor();
        }
        self.schedule_redraw();
    }

    /// Follows the pointer over the colors (SPEC 40): keeps or closes the
    /// palette, and opens it after a pause. Returns whether there is one, so
    /// that no other help shows.
    fn color_hover_move(&mut self, pos: [f32; 2], now: Instant) -> bool {
        let top = self.viewer_top(now);
        let tab_size = self.editor_options().tab_width();
        let scale = self.effective_ui_scale();
        let is_on_text = self.ui_state.hovered == Some(crate::ui::state::WidgetId::ViewerText);
        let Some(view) = self.active_file_view_mut() else {
            self.color_due = None;
            return false;
        };
        if view.color_stays(pos, scale) {
            return true;
        }
        let was_open = view.color_popup.take().is_some();
        let found = (is_on_text && view.completion.is_none() && view.lsp_code_actions.is_none())
            .then(|| view.color_at(pos, top, tab_size))
            .flatten()
            .map(|(line, color, _)| (line, color));
        if found.is_some() && view.lsp_hover.take().is_some() || was_open {
            self.schedule_redraw();
        }
        let is_same = matches!((&self.color_due, &found), (Some((_, line, color)), Some(new))
            if (*line, *color) == *new);
        if !is_same {
            self.color_due =
                found.map(|(line, color)| (now + Duration::from_millis(300), line, color));
        }
        found.is_some()
    }

    /// After the palette changed line `edited`, if it did.
    pub(super) fn after_color(&mut self, edited: Option<usize>) {
        if let Some(line) = edited {
            self.buffer_edited(line, false);
        }
        self.lsp_request_color_texts();
        self.schedule_redraw();
    }

    /// A press on the palette.
    pub(super) fn color_press(
        &mut self,
        part: crate::ui::viewer::color_popup::ColorPart,
        pos: [f32; 2],
    ) {
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        if part == crate::ui::viewer::color_popup::ColorPart::Definition {
            let target = view.color_definition();
            let path = view.path.clone();
            view.color_popup = None;
            if let Some((from, line)) = target {
                self.lsp_nav_stack.push(crate::lsp::nav::NavLocation {
                    tab: self.tabs.active_id(),
                    path: path.clone(),
                    line: from.line,
                    byte_col: from.byte_col,
                });
                self.lsp_jump_to_location(path, line, 0, true);
            }
            return;
        }
        let edited = view.color_press(part, pos);
        self.after_color(edited);
    }

    /// The pointer moved: whether it drags a control of the palette.
    pub(super) fn color_drag(&mut self, pos: [f32; 2]) -> bool {
        let Some(view) = self
            .active_file_view_mut()
            .filter(|v| v.color_popup.as_ref().is_some_and(|c| c.drag.is_some()))
        else {
            return false;
        };
        let edited = view.color_drag(pos);
        self.after_color(edited);
        true
    }

    /// The button was released: nothing is dragged any more.
    pub(super) fn color_pointer_up(&mut self) {
        if let Some(popup) = self
            .active_file_view_mut()
            .and_then(|v| v.color_popup.as_mut())
        {
            popup.drag = None;
        }
    }

    /// Closes the palette and keeps its color.
    pub(super) fn close_color(&mut self) {
        self.color_due = None;
        if self
            .active_file_view_mut()
            .is_some_and(|v| v.color_popup.take().is_some())
        {
            self.schedule_redraw();
        }
    }

    /// `editor_edit_color`: the palette of the color at the cursor.
    pub(super) fn editor_edit_color(&mut self) {
        let found = self
            .active_file_view()
            .filter(|v| v.is_editable())
            .and_then(|v| {
                let at = v.buffer.as_ref()?.cursor;
                let is_at = |c: &crate::files::colors::ColorSpan| {
                    (c.start as usize..=c.end as usize).contains(&at.byte_col)
                };
                Some((at.line, v.colors_on(at.line).into_iter().find(is_at)?))
            });
        let Some((line, color)) = found else {
            self.push_toast(
                crate::ui::toast::ToastKind::Info,
                "There is no color at the cursor.".to_string(),
            );
            return;
        };
        self.ensure_editor_cursor_visible();
        if let Some(view) = self.active_file_view_mut() {
            view.open_color(line, color, true);
        }
        self.schedule_redraw();
    }

    /// Updates the 300 ms debounced LSP hover timer as the mouse moves over the code editor.
    pub(super) fn on_viewer_hover_move(&mut self, pos: [f32; 2], now: Instant) {
        if self.color_hover_move(pos, now) {
            self.lsp_hover_due = None;
            if let Some(view) = self.active_file_view_mut() {
                view.lsp_asks
                    .forget(crate::lsp::actions::AskKind::MouseHover);
            }
            return;
        }
        if !self.settings.config.code_editor.lsp.hover || self.lsp_manager.is_none() {
            self.lsp_hover_due = None;
            return;
        }
        let top = self.viewer_top(now);
        let tab_size = self.editor_options().tab_width();
        let hit = self.active_file_view().and_then(|v| {
            if !v.is_editable() || v.git_output.is_some() || v.completion.is_some() {
                return None;
            }
            let at = v.cursor_pos_at(pos[0], pos[1], top, tab_size)?;
            Some((v.path.clone(), at.line, at.byte_col))
        });
        // A late answer must not show where the pointer no longer is.
        if let Some(view) = self.active_file_view_mut() {
            view.lsp_asks
                .forget(crate::lsp::actions::AskKind::MouseHover);
        }
        match hit {
            Some((path, line, byte_col)) => {
                let same_target = self
                    .active_file_view()
                    .and_then(|v| v.lsp_hover.as_ref())
                    .is_some_and(|h| h.line == line && h.byte_col.abs_diff(byte_col) <= 6);
                if !same_target {
                    if let Some(view) = self.active_file_view_mut()
                        && view.lsp_hover.take().is_some()
                    {
                        self.schedule_redraw();
                    }
                    self.lsp_hover_due =
                        Some((now + Duration::from_millis(300), path, line, byte_col));
                }
            }
            None => {
                self.lsp_hover_due = None;
                if let Some(view) = self.active_file_view_mut()
                    && view.lsp_hover.take().is_some()
                {
                    self.schedule_redraw();
                }
            }
        }
    }

    /// The pointer moved while selecting: extends the selection and
    /// scrolls when it leaves the text.
    pub(super) fn viewer_drag(&mut self, pos: [f32; 2]) {
        if self.media_drag(pos) {
            return;
        }
        if self.markdown_drag(pos) {
            return;
        }
        let top = self.viewer_top(Instant::now());
        let tab_size = self.editor_options().tab_width();
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        // Past an edge the view follows the pointer, faster the further it
        // is, while the button is held (v1.10.0).
        let (body, text) = (view.layout.body, view.layout.text);
        let past = |at: f32, from: f32, to: f32, unit: f32| {
            let over = if at < from {
                at - from
            } else if at > to {
                at - to
            } else {
                return 0.0;
            };
            (over / unit.max(1.0)).clamp(-6.0, 6.0) + over.signum()
        };
        // At the window's edge the pointer cannot go further out.
        let rows = past(
            pos[1],
            body.y + 1.0,
            body.bottom() - 2.0,
            view.layout.line_h,
        );
        let cols = past(pos[0], text.x, text.right() - 2.0, view.layout.char_w * 4.0);
        let side = cols * 2.0 * view.layout.char_w;
        let moves = rows != 0.0 || (cols != 0.0 && view.max_scroll_x() > 0.0);
        if view.buffer.is_some() {
            if let Some(at) = view.cursor_pos_at(pos[0], pos[1], top, tab_size)
                && let Some(buf) = &mut view.buffer
            {
                buf.set_cursor(at, true);
            }
        } else if let Some(at) = view.pos_at(pos[0], pos[1], top)
            && let Some(sel) = &mut view.selection
        {
            sel.head = at;
        }
        if rows != 0.0 {
            self.viewer_scroll_by(rows.round(), false);
        }
        if side != 0.0
            && let Some(tab) = self.active_tab_mut()
        {
            tab.view.scroll_x_by(side);
        }
        self.viewer_autoscroll = moves.then(|| (Instant::now() + AUTOSCROLL_EVERY, pos));
        self.schedule_redraw();
    }

    /// Keeps scrolling a selection whose pointer rests past an edge.
    pub(super) fn viewer_autoscroll_tick(&mut self, now: Instant) -> Option<Instant> {
        let (at, pos) = self.viewer_autoscroll?;
        if !self.viewer_dragging {
            self.viewer_autoscroll = None;
            return None;
        }
        if now >= at {
            self.viewer_drag(pos);
        }
        self.viewer_autoscroll.map(|(at, _)| at)
    }

    /// Copies the selection (Linux: also to PRIMARY).
    fn viewer_copy(&mut self) {
        if let Some(text) = self.active_file_view().and_then(FileView::selected_text) {
            self.clipboard.store(ClipboardKind::Clipboard, text);
        }
    }

    /// Shows or hides the values of the focused `.env` (v1.10.0).
    pub(super) fn env_toggle_values(&mut self) -> bool {
        let done = match self.active_tab_mut().map(|t| &mut t.view) {
            Some(TabView::Diff(diff)) => diff.toggle_hidden(),
            Some(view) => view.file_mut().is_some_and(FileView::toggle_hidden),
            None => false,
        };
        if done {
            self.schedule_redraw();
        }
        done
    }

    /// The menu's «Copy»: the selection, else the line clicked (in Markdown
    /// preview, only copies an active selection).
    pub(super) fn viewer_copy_or_line(&mut self, line: Option<u32>) {
        if self.media_active() {
            self.pdf_copy();
            return;
        }
        if let Some(md) = self.active_markdown() {
            if let Some(text) = md.selected_text() {
                self.clipboard.store(ClipboardKind::Clipboard, text);
            }
            return;
        }
        let Some(view) = self.active_file_view() else {
            return;
        };
        if view.hidden_values {
            return;
        }
        let text = view.selected_text().or_else(|| {
            let i = line?.checked_sub(1)? as usize;
            (i < view.line_count()).then(|| view.line_str(i).to_owned())
        });
        if let Some(text) = text {
            self.clipboard.store(ClipboardKind::Clipboard, text);
        }
    }

    /// Right click on the text: dedicated read-only menu in Markdown preview,
    /// or Copy, Copy path:line, Open in <editor> at line in code view.
    pub(super) fn open_viewer_menu(&mut self, pos: [f32; 2]) {
        if self.media_active() {
            self.open_media_menu(pos);
            return;
        }
        if let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut())
            && let Some(preview) = &mut diff.preview
        {
            preview.aim(pos);
        }
        if let Some(md) = self.active_markdown() {
            if !md.body.contains(pos[0], pos[1]) {
                return;
            }
            let has_sel = md.has_selection();
            let link = md.link_at(pos);
            let view = self.active_tab().map(|t| &t.view);
            let (path, relative) = match view {
                Some(TabView::Diff(diff)) => (diff.path.clone(), diff.rel.clone()),
                Some(view) => match view.file() {
                    Some(file) => (file.path.clone(), file.relative.clone()),
                    None => return,
                },
                None => return,
            };
            let name = self.editor_name();
            let copy_hint = if cfg!(target_os = "macos") {
                "Cmd+C"
            } else {
                "Ctrl+C"
            };
            let all_hint = if cfg!(target_os = "macos") {
                "Cmd+A"
            } else {
                "Ctrl+A"
            };
            let mut items = vec![
                MenuItem::new("Copy", Some(Icon::Copy), FileMenuAction::MarkdownCopy)
                    .shortcut(copy_hint)
                    .enabled(has_sel),
                MenuItem::new("Select All", None, FileMenuAction::MarkdownSelectAll)
                    .shortcut(all_hint),
            ];
            if link.is_some() {
                items.push(MenuItem::new(
                    "Copy Link Address",
                    Some(Icon::ExternalLink),
                    FileMenuAction::MarkdownCopyLink,
                ));
            }
            items.push(
                MenuItem::new(
                    "Show Code",
                    Some(Icon::FileCode),
                    FileMenuAction::MarkdownShowCode,
                )
                .group(),
            );
            items.push(MenuItem::new("Copy Path", None, FileMenuAction::CopyPath).group());
            items.push(MenuItem::new(
                "Reveal in File Manager",
                None,
                FileMenuAction::Reveal,
            ));
            items.push(MenuItem::new(
                format!("Open in {name}"),
                Some(Icon::ExternalLink),
                FileMenuAction::OpenInEditor,
            ));
            self.show_context_menu(FileMenu {
                menu: ContextMenu::new(items, Rect::new(pos[0], pos[1], 0.0, 0.0)),
                path,
                relative,
                is_dir: false,
                change: None,
                return_focus: MenuReturnFocus::None,
                line: None,
                editors: Vec::new(),
                tab: None,
                link,
            });
            return;
        }
        let top = self.viewer_top(Instant::now());
        let Some(view) = self.active_file_view() else {
            return;
        };
        let Some(at) = view.pos_at(pos[0], pos[1], top) else {
            return;
        };
        let line = at.line + 1;
        let (path, relative) = (view.path.clone(), view.relative.clone());
        let name = self.editor_name();
        let mut items = vec![
            MenuItem::new("Copy", Some(Icon::Copy), FileMenuAction::CopyText),
            MenuItem::new("Copy path:line", None, FileMenuAction::CopyPathLine),
            MenuItem::new(
                format!("Open in {name} at line"),
                Some(Icon::ExternalLink),
                FileMenuAction::OpenInEditorAtLine,
            )
            .group(),
        ];
        let editors = self.open_with_items(false, &mut items);
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, Rect::new(pos[0], pos[1], 0.0, 0.0)),
            path,
            relative,
            is_dir: false,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: Some(line),
            editors,
            tab: None,
            link: None,
        });
    }

    /// A button of the header or of an empty state.
    pub(super) fn viewer_action(&mut self, action: ViewerAction) {
        if action == ViewerAction::Maximize {
            if let Some(id) = self.tabs.active_id() {
                self.toggle_maximize(id);
            }
            return;
        }
        if action == ViewerAction::Detach {
            if let Some(id) = self.tabs.active_id() {
                self.request_detach(super::detach_ui::DetachKind::Tab(id));
            }
            return;
        }
        // Before the path guard: an API window has no file.
        if action == ViewerAction::Close {
            self.close_viewer();
            return;
        }
        let Some(path) = self
            .active_tab()
            .and_then(|t| t.view.path())
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
        match action {
            ViewerAction::Maximize | ViewerAction::Detach | ViewerAction::Close => {}
            ViewerAction::PlayPause => self.media_play_pause(),
            ViewerAction::PageField => self.media_page_field(),
            ViewerAction::Thumbnails => self.media_thumbnails(),
            ViewerAction::ToggleDetails => {
                self.media_toggle_details();
            }
            ViewerAction::ToggleSource => {
                if !self.env_toggle_values()
                    && !self.media_toggle_source()
                    && !self.markdown_toggle_preview()
                {
                    self.html_toggle_preview();
                }
            }
            ViewerAction::CycleIndent => {
                let fb_tab = self.settings.config.code_editor.tab_size;
                let fb_spaces = self.settings.config.code_editor.insert_spaces;
                if let Some(view) = self.active_file_view_mut() {
                    let next = view.effective_indent(fb_tab, fb_spaces).cycle();
                    view.indent = Some(next);
                    self.schedule_redraw();
                }
            }
            ViewerAction::OpenExternal => self.open_with_system(&path),
            ViewerAction::CopyPath | ViewerAction::Reveal
                if self
                    .active_file_view()
                    .is_some_and(|v| v.git_output.is_some()) => {}
            ViewerAction::CopyPath => self
                .clipboard
                .store(ClipboardKind::Clipboard, path.display().to_string()),
            ViewerAction::OpenInEditor => {
                if let Some(request) = self.viewer_editor_request() {
                    self.open_in_editor(request);
                }
            }
            ViewerAction::Reveal => {
                let proxy = self.proxy.clone();
                crate::files::reveal::reveal(path, move |message| {
                    let _ = proxy.send_event(UserEvent::Toast {
                        kind: ToastKind::Warning,
                        message,
                    });
                });
            }
            #[cfg(feature = "sql")]
            ViewerAction::TurnOnSql => {
                self.set_extension(ExtensionId::Sql, true);
                let card = self.active_tab();
                let card = card.and_then(|t| Some((t.id, t.view.active_file()?)));
                // First: the last window would close xlr8.
                self.open_file(path);
                if let Some((pane, index)) = card {
                    let window = self.tabs.active_id();
                    self.editor_tab_close_now(pane, index);
                    if let Some(window) = window {
                        self.focus_pane(window);
                    }
                }
            }
            ViewerAction::OpenPlain => {
                let request = self.request_file(path, true);
                if let Some(view) = self.active_file_view_mut() {
                    view.request = request;
                    view.force_plain = true;
                    view.error = None;
                }
            }
            ViewerAction::Search => self.open_viewer_search(),
            ViewerAction::SearchCase => {
                if let Some(search) = self.active_search_mut() {
                    search.case_sensitive = !search.case_sensitive;
                }
                self.run_viewer_search();
            }
            ViewerAction::GoToLine => {
                if let Some(view) = self.active_file_view_mut()
                    && view.goto.is_none()
                {
                    view.goto = Some(String::new());
                }
            }
            ViewerAction::ToggleDiff => self.toggle_file_diff(),
            ViewerAction::ToggleLayout => self.toggle_diff_layout(),
            ViewerAction::BannerKeep => {
                if let Some(path) = self.active_text().map(|v| v.path.clone()) {
                    for view in Self::other_views(&mut self.tabs, &path, 0) {
                        if let Some(buf) = &mut view.buffer {
                            buf.external_state = ExternalFileState::Synced;
                        }
                    }
                }
            }
            ViewerAction::LspStrip => self.lsp_press_strip(),
            ViewerAction::LspStripDismiss => self.lsp_dismiss_strip(),
            ViewerAction::BannerReload => {
                let target = self
                    .active_text()
                    .map(|v| (v.path.clone(), v.force_plain, v.request));
                if let Some((path, force_plain, asked)) = target {
                    let req = self.request_file(path.clone(), force_plain);
                    // Nothing to keep: the text on disk replaces it, in every
                    // view of the file.
                    for view in Self::other_views(&mut self.tabs, &path, 0) {
                        view.auto_save_due = None;
                        if let Some(buf) = &mut view.buffer {
                            buf.mark_saved(buf.version, None);
                        }
                    }
                    let views = Self::other_views(&mut self.tabs, &path, 0);
                    for view in views.filter(|v| v.request == asked) {
                        view.request = req;
                    }
                }
            }
            ViewerAction::ToggleReplace => {
                if self.active_file_view().is_some_and(FileView::is_editable)
                    && let Some(search) = self.active_search_mut()
                {
                    search.replace_open = !search.replace_open;
                    search.focused = true;
                    search.replace_focused = search.replace_open && !search.query.is_empty();
                }
            }
            ViewerAction::ReplaceField => {
                if self.active_file_view().is_some_and(FileView::is_editable)
                    && let Some(search) = self.active_search_mut()
                {
                    search.replace_open = true;
                    search.focused = true;
                    search.replace_focused = true;
                }
            }
            ViewerAction::ReplaceOne => self.editor_replace_one(),
            ViewerAction::ReplaceAll => self.editor_replace_all(),
            ViewerAction::ToggleProblems => self.editor_toggle_problems(),
            ViewerAction::RunLinter => self.editor_run_linter(),
        }
        self.schedule_redraw();
    }

    /// Keys while a view shows (before the keymap). `true` when it took
    /// the key.
    pub(super) fn viewer_key(&mut self, event: &KeyEvent) -> bool {
        if event.state != ElementState::Pressed {
            // Releases of the view's own keys go nowhere either.
            return self.viewer_active();
        }
        self.editor_finish_accept();
        let mods = Mods::from_winit(&self.modifiers);
        let primary = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.ctrl()
        };
        // A query window too (SPEC 37).
        #[cfg(feature = "sql")]
        if let Some(handled) = self.sql_window_key(event) {
            return handled;
        }
        // An endpoint window takes its own keys first (SPEC 28).
        if let Some(handled) = self.api_window_key(event) {
            return handled;
        }
        // The values of a `.env`: the preview's key, and while they hide
        // Ctrl+V too (there is nothing to paste into).
        let diff = self.active_tab().is_some_and(|t| t.view.diff().is_some());
        let hidden = self.active_tab().is_some_and(|t| t.view.hides_values());
        let paste = primary
            && !mods.alt()
            && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v"));
        if (self.is_preview_key(event, mods) || (hidden && paste)) && self.env_toggle_values() {
            return true;
        }
        if hidden && !diff && event.logical_key == Key::Named(NamedKey::Escape) {
            return true;
        }
        // Image/code of an SVG or preview/code of a Markdown file; only a
        // file view takes it, so the terminal keeps pasting with these keys.
        if (self.drawing_active() || self.markdown_file_active())
            && self.is_preview_key(event, mods)
        {
            if !self.media_toggle_source() {
                self.markdown_toggle_preview();
            }
            return true;
        }
        if self.markdown_preview_active() {
            if diff && self.diff_key(event, mods) {
                return true;
            }
            return self.markdown_key(event, primary);
        }
        if self.media_active() {
            // A PDF has the editor's search bar.
            if self.pdf_active() && self.viewer_search_key(event, mods, primary) {
                self.schedule_redraw();
                return true;
            }
            // The pictures of a diff: the layout, then their keys.
            if diff && self.diff_key(event, mods) {
                self.schedule_redraw();
                return true;
            }
            let took = self.media_key(event);
            if took || !diff {
                return took;
            }
        }
        if self.goto_key(event, primary) {
            self.schedule_redraw();
            return true;
        }
        if self.viewer_search_key(event, mods, primary) {
            self.schedule_redraw();
            return true;
        }
        if self.diff_key(event, mods) {
            self.schedule_redraw();
            return true;
        }
        let Some(tab) = self.active_tab().filter(|t| !t.view.is_terminal()) else {
            return false;
        };
        let layout = tab.view.layout();
        let page = (layout.visible_lines() - 1.0).max(1.0);
        let char_w = layout.char_w.max(1.0);
        let goto_key = if cfg!(target_os = "macos") { "l" } else { "g" };

        // Honor any user-configured global keybinding override for editor actions.
        if let Some(action) = self
            .settings
            .keymap
            .lookup(
                &winit::platform::modifier_supplement::KeyEventExtModifierSupplement::key_without_modifiers(event),
                mods,
            )
        {
            match action {
                crate::bindings::Action::EditorSave => {
                    self.editor_save_active();
                    return true;
                }
                crate::bindings::Action::EditorSaveAll => {
                    self.editor_save_all();
                    return true;
                }
                crate::bindings::Action::EditorCloseTab => {
                    self.editor_close_active_tab();
                    return true;
                }
                crate::bindings::Action::EditorFindReplace => {
                    self.open_viewer_replace();
                    return true;
                }
                crate::bindings::Action::EditorToggleComment => {
                    self.editor_toggle_comment();
                    return true;
                }
                crate::bindings::Action::EditorFold => {
                    self.editor_fold();
                    return true;
                }
                crate::bindings::Action::EditorUnfold => {
                    self.editor_unfold();
                    return true;
                }
                crate::bindings::Action::EditorFoldAll => {
                    self.editor_fold_all();
                    return true;
                }
                crate::bindings::Action::EditorUnfoldAll => {
                    self.editor_unfold_all();
                    return true;
                }
                crate::bindings::Action::EditorNextProblem => {
                    self.editor_jump_problem(true);
                    return true;
                }
                crate::bindings::Action::EditorPrevProblem => {
                    self.editor_jump_problem(false);
                    return true;
                }
                crate::bindings::Action::EditorToggleProblems => {
                    self.editor_toggle_problems();
                    return true;
                }
                crate::bindings::Action::EditorRunLinter => {
                    self.editor_run_linter();
                    return true;
                }
                crate::bindings::Action::EditorFormat => {
                    self.editor_format_active();
                    return true;
                }
                crate::bindings::Action::EditorEditColor => {
                    self.editor_edit_color();
                    return true;
                }
                crate::bindings::Action::EditorTriggerCompletion => {
                    self.editor_refresh_completion(false);
                    return true;
                }
                _ => {}
            }
        }

        // Shared editor-window tab & save shortcuts.
        match &event.logical_key {
            Key::Named(NamedKey::Tab) if mods.ctrl() && !mods.alt() && !mods.super_key() => {
                let delta = if mods.shift() { -1 } else { 1 };
                if let Some(tab) = self.active_tab_mut() {
                    let id = tab.id.0;
                    if let Some(ed) = tab.view.editor_mut()
                        && ed.cycle(delta)
                    {
                        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
                        self.schedule_redraw();
                    }
                }
                return true;
            }
            Key::Character(c)
                if primary && !mods.shift() && !mods.alt() && c.eq_ignore_ascii_case("w") =>
            {
                self.editor_close_active_tab();
                return true;
            }
            Key::Character(c) if primary && !mods.alt() && c.eq_ignore_ascii_case("s") => {
                if mods.shift() {
                    self.editor_save_all();
                } else {
                    self.editor_save_active();
                }
                return true;
            }
            Key::Character(c)
                if mods.alt()
                    && !mods.ctrl()
                    && !mods.shift()
                    && !mods.super_key()
                    && c.eq_ignore_ascii_case("z") =>
            {
                self.editor_toggle_word_wrap();
                return true;
            }
            Key::Named(NamedKey::F8) if !mods.ctrl() && !mods.alt() && !mods.super_key() => {
                self.editor_jump_problem(!mods.shift());
                return true;
            }
            Key::Character(c)
                if primary && mods.shift() && !mods.alt() && c.eq_ignore_ascii_case("m") =>
            {
                self.editor_toggle_problems();
                return true;
            }
            Key::Character(c)
                if mods.shift()
                    && mods.alt()
                    && !mods.ctrl()
                    && !mods.super_key()
                    && c.eq_ignore_ascii_case("f") =>
            {
                self.editor_format_active();
                return true;
            }
            Key::Named(NamedKey::Space) if mods.ctrl() && !mods.alt() && !mods.super_key() => {
                self.editor_refresh_completion(false);
                return true;
            }
            Key::Character(c) if mods.ctrl() && !mods.alt() && !mods.super_key() && c == " " => {
                self.editor_refresh_completion(false);
                return true;
            }
            Key::Character(c)
                if primary && !mods.shift() && !mods.alt() && c.eq_ignore_ascii_case(goto_key) =>
            {
                if let Some(view) = self.active_file_view_mut() {
                    view.goto = Some(String::new());
                }
                self.schedule_redraw();
                return true;
            }
            _ => {}
        }

        // Editable code buffer takes full keyboard editing & navigation.
        if self.active_file_view().is_some_and(FileView::is_editable) {
            return self.editor_code_key(event, mods, primary, page as isize);
        }

        // Read-only file view / diff fallback navigation.
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => self.close_viewer(),
            Key::Character(c) if primary && !mods.shift() && c.eq_ignore_ascii_case("c") => {
                self.viewer_copy();
            }
            Key::Character(c) if primary && !mods.shift() && c.eq_ignore_ascii_case("a") => {
                if let Some(view) = self.active_file_view_mut() {
                    view.select_all();
                }
                self.schedule_redraw();
            }
            Key::Named(NamedKey::ArrowUp) => self.viewer_scroll_by(-1.0, true),
            Key::Named(NamedKey::ArrowDown) => self.viewer_scroll_by(1.0, true),
            Key::Named(NamedKey::PageUp) => self.viewer_scroll_by(-page, true),
            Key::Named(NamedKey::PageDown) => self.viewer_scroll_by(page, true),
            Key::Named(NamedKey::Home) if primary => self.viewer_scroll_to(0.0, true),
            Key::Named(NamedKey::End) if primary => self.viewer_scroll_to(f32::MAX, true),
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                let dir = if matches!(event.logical_key, Key::Named(NamedKey::ArrowLeft)) {
                    -1.0
                } else {
                    1.0
                };
                if let Some(tab) = self.active_tab_mut() {
                    tab.view.scroll_x_by(dir * 4.0 * char_w);
                }
                self.schedule_redraw();
            }
            _ => return false,
        }
        true
    }

    /// The go-to-line field of the file view takes every key while open.
    fn goto_key(&mut self, event: &KeyEvent, primary: bool) -> bool {
        let Some(view) = self.active_file_view_mut() else {
            return false;
        };
        let Some(text) = &mut view.goto else {
            return false;
        };
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => view.goto = None,
            Key::Named(NamedKey::Backspace) => {
                text.pop();
            }
            Key::Named(NamedKey::Enter) => {
                let line = text.parse::<usize>().ok();
                view.goto = None;
                if let Some(line) = line
                    && let Some(tab) = self.active_tab_mut()
                {
                    tab.view.reveal_line(line.saturating_sub(1));
                    if let Some(view) = tab.view.file_mut() {
                        view.go_to_line(line);
                    }
                    let target = tab.view.scroll();
                    if let Some(tab) = self.tabs.active_id() {
                        self.ui_state.anims.remove(AnimKey::ViewerScroll(tab.0));
                    }
                    self.viewer_scroll_to(target, true);
                }
            }
            _ => {
                if let Some(digits) = event.text.as_deref()
                    && !primary
                {
                    text.extend(digits.chars().filter(char::is_ascii_digit).take(9));
                }
            }
        }
        true
    }
}

impl App {
    /// The git badge of the open file (its most severe side).
    pub(super) fn viewer_badge(&self) -> Option<crate::files::tree::GitBadge> {
        let path = self.active_tab()?.view.path()?;
        let changes = self.changes.as_ref()?;
        let parts = crate::files::tree::relative_parts(path, &changes.repo_root)?;
        let rel = parts.join("/");
        let change = changes.files.iter().find(|f| f.path == rel)?;
        [change.staged, change.unstaged]
            .into_iter()
            .flatten()
            .map(crate::files::tree::GitBadge::of)
            .max()
    }
}

impl App {
    pub(super) fn active_search_mut(&mut self) -> Option<&mut ViewerSearch> {
        self.active_tab_mut()?.view.search_slot()?.as_mut()
    }

    /// `Ctrl+F` (`Cmd+F`) or the header's button: opens the search field
    /// (or gives it the keyboard back). Prefills from a single-line selection.
    pub(super) fn open_viewer_search(&mut self) {
        // The pictures of a diff have nothing to search.
        let pictures = self
            .active_tab()
            .and_then(|t| t.view.diff())
            .is_some_and(DiffView::showing_image);
        if self.active_tab().is_some_and(|t| t.view.hides_values()) || pictures {
            return;
        }
        let seed = self
            .active_file_view()
            .and_then(FileView::selected_text)
            .filter(|s| !s.is_empty() && !s.contains('\n'));
        if let Some(view) = self.active_file_view_mut() {
            view.goto = None;
        }
        let Some(slot) = self.active_tab_mut().and_then(|t| t.view.search_slot()) else {
            return;
        };
        let search = slot.get_or_insert_with(ViewerSearch::default);
        search.focused = true;
        search.replace_focused = false;
        let seeded = if let Some(text) = seed {
            search.query = text;
            true
        } else {
            false
        };
        if seeded {
            self.run_viewer_search();
        }
        self.schedule_redraw();
    }

    /// `Ctrl+H` (`Cmd+Option+F`): opens Find & Replace on editable files.
    pub(super) fn open_viewer_replace(&mut self) {
        if !self.active_file_view().is_some_and(FileView::is_editable) {
            self.open_viewer_search();
            return;
        }
        let seed = self
            .active_file_view()
            .and_then(FileView::selected_text)
            .filter(|s| !s.is_empty() && !s.contains('\n'));
        if let Some(view) = self.active_file_view_mut() {
            view.goto = None;
        }
        let Some(slot) = self.active_tab_mut().and_then(|t| t.view.search_slot()) else {
            return;
        };
        let search = slot.get_or_insert_with(ViewerSearch::default);
        let seeded = if let Some(text) = seed {
            search.query = text;
            true
        } else {
            false
        };
        search.replace_open = true;
        search.focused = true;
        search.replace_focused = !search.query.is_empty();
        if seeded {
            self.run_viewer_search();
        }
        self.schedule_redraw();
    }

    /// Searches the active view (the file, or the diff's rows) for its
    /// query again.
    pub(super) fn run_viewer_search(&mut self) {
        if self.pdf_search(true) {
            self.schedule_redraw();
            return;
        }
        self.viewer_request += 1;
        let request = self.viewer_request;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let source = tab.view.search_source();
        let Some(search) = tab.view.search_slot().and_then(|s| s.as_mut()) else {
            return;
        };
        search.request = request;
        search.done = false;
        let Some((text, line_starts)) = source else {
            return;
        };
        if search.query.is_empty() {
            search.matches.clear();
            search.current = None;
            search.done = true;
            self.schedule_redraw();
            return;
        }
        let job = FsRequest::Search {
            request,
            text,
            line_starts,
            needle: search.query.clone(),
            case_sensitive: search.case_sensitive,
        };
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(job);
        self.schedule_redraw();
    }

    /// `UserEvent::SearchDone`: the matches of the active view's query;
    /// the current one is the first at or below the top line.
    pub(super) fn on_search_done(&mut self, request: u64, matches: Vec<(u32, u32, u32)>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        // In the diff the search lines are inline rows.
        let top = match &tab.view {
            TabView::Diff(v) => match v.shown {
                crate::ui::viewer::DiffLayout::Inline => v.scroll(),
                crate::ui::viewer::DiffLayout::SideBySide => {
                    v.inline_of_display(v.scroll().floor().max(0.0) as usize) as f32
                }
            },
            view => view.scroll(),
        };
        let top = top.floor().max(0.0) as u32;
        let Some(search) = tab
            .view
            .search_slot()
            .and_then(|s| s.as_mut())
            .filter(|s| s.request == request)
        else {
            return;
        };
        search.set_matches(matches, top);
        let current = search.current.and_then(|c| search.matches.get(c).copied());
        if let Some(m) = current {
            self.reveal_match(m);
        }
        self.schedule_redraw();
    }

    /// Scrolls so match `(line, start, end)` shows (a line of the file, or
    /// an inline row of the diff).
    fn reveal_match(&mut self, (line, start, end): (u32, u32, u32)) {
        if self.pdf_reveal((line, start, end)) {
            return;
        }
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let layout = tab.view.layout();
        // In a diff it is a row, and always there.
        if tab.view.diff().is_none() {
            tab.view.reveal_line(line as usize);
        }
        let (row, text) = match &tab.view {
            TabView::File(ed) => {
                let Some(v) = ed.active_view() else {
                    return;
                };
                (
                    v.row_of(line as usize) as f32,
                    ((line as usize) < v.line_count())
                        .then(|| v.line_str(line as usize).to_owned()),
                )
            }
            TabView::Diff(v) => (
                v.display_row(line as usize, v.shown) as f32,
                Some(v.row_text(line as usize).to_owned()),
            ),
            TabView::Api(w) => {
                let Some(v) = w.editor() else {
                    return;
                };
                (
                    v.row_of(line as usize) as f32,
                    ((line as usize) < v.line_count())
                        .then(|| v.line_str(line as usize).to_owned()),
                )
            }
            #[cfg(feature = "sql")]
            TabView::Sql(w) => {
                let Some(v) = w.editor() else {
                    return;
                };
                (
                    v.row_of(line as usize) as f32,
                    ((line as usize) < v.line_count())
                        .then(|| v.line_str(line as usize).to_owned()),
                )
            }
            TabView::Terminal => return,
        };
        let visible = layout.visible_lines().max(1.0);
        let scroll = tab.view.scroll();
        let target =
            (row < scroll || row > scroll + visible - 1.0).then(|| row - (visible / 3.0).floor());
        if let Some(text) = text {
            let char_w = layout.char_w.max(1.0);
            let a = crate::files::document::column_of_byte(&text, start as usize) as f32 * char_w;
            let b = crate::files::document::column_of_byte(&text, end as usize) as f32 * char_w;
            let w = layout.text.w;
            let current = match &tab.view {
                TabView::File(ed) => ed.active_view().map_or(0.0, |v| v.scroll_x),
                TabView::Diff(v) => v.scroll_x(),
                TabView::Api(w) => w.editor().map_or(0.0, |v| v.scroll_x),
                #[cfg(feature = "sql")]
                TabView::Sql(w) => w.editor().map_or(0.0, |v| v.scroll_x),
                TabView::Terminal => 0.0,
            };
            if a < current || b > current + w {
                tab.view.scroll_x_by((a - w / 3.0).max(0.0) - current);
            }
        }
        if let Some(target) = target {
            self.viewer_scroll_to(target, true);
        }
        self.schedule_redraw();
    }

    /// Keys of the search & replace bar: `Ctrl+F` opens Find, `Ctrl+H` (or
    /// `Cmd+Option+F`) opens Find & Replace; `Tab` switches between Find and
    /// Replace; `Enter`/`F3` steps matches (or replaces current match when
    /// Replace is focused); `Ctrl+Alt+Enter` runs Replace All; `Esc` closes.
    fn viewer_search_key(&mut self, event: &KeyEvent, mods: Mods, primary: bool) -> bool {
        if let Key::Character(c) = &event.logical_key {
            let open_replace = if cfg!(target_os = "macos") {
                primary && mods.alt() && !mods.shift() && c.eq_ignore_ascii_case("f")
            } else {
                primary && !mods.alt() && !mods.shift() && c.eq_ignore_ascii_case("h")
            };
            if open_replace {
                self.open_viewer_replace();
                return true;
            }
            if primary && !mods.shift() && !mods.alt() && c.eq_ignore_ascii_case("f") {
                self.open_viewer_search();
                return true;
            }
        }
        let Some(search) = self.active_search_mut() else {
            return false;
        };
        let focused = search.focused;
        let replace_open = search.replace_open;
        let replace_focused = search.replace_focused;
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                if let Some(slot) = self.active_tab_mut().and_then(|t| t.view.search_slot()) {
                    *slot = None;
                }
                true
            }
            Key::Named(NamedKey::F3) => {
                self.step_viewer_search(!mods.shift());
                true
            }
            Key::Named(NamedKey::Enter)
                if replace_open && primary && mods.alt() && !mods.shift() =>
            {
                self.editor_replace_all();
                true
            }
            Key::Named(NamedKey::Enter) if focused => {
                if replace_open && replace_focused {
                    self.editor_replace_one();
                } else {
                    self.step_viewer_search(!mods.shift());
                }
                true
            }
            Key::Named(NamedKey::Tab) if focused && replace_open && !mods.ctrl() && !mods.alt() => {
                if let Some(search) = self.active_search_mut() {
                    search.replace_focused = !search.replace_focused;
                }
                true
            }
            Key::Character(c)
                if focused
                    && primary
                    && !mods.shift()
                    && !mods.alt()
                    && c.eq_ignore_ascii_case("v") =>
            {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::ViewerSearch);
                true
            }
            Key::Named(NamedKey::Backspace) if focused => {
                if replace_open && replace_focused {
                    Reach::of(mods).pop(&mut search.replace);
                } else {
                    Reach::of(mods).pop(&mut search.query);
                    self.run_viewer_search();
                }
                true
            }
            _ if focused && !primary && !mods.ctrl() && !mods.alt() => {
                let Some(typed) = event.text.as_deref() else {
                    return false;
                };
                let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
                if typed.is_empty() {
                    return false;
                }
                if replace_open && replace_focused {
                    search.replace.push_str(&typed);
                } else {
                    search.query.push_str(&typed);
                    self.run_viewer_search();
                }
                true
            }
            _ => false,
        }
    }

    /// Pastes clipboard text into the focused Find or Replace field.
    pub(super) fn viewer_search_paste(&mut self, text: &str) {
        let first_line = text.lines().next().unwrap_or_default();
        if first_line.is_empty() {
            return;
        }
        let mut rerun = false;
        if let Some(search) = self.active_search_mut()
            && search.focused
        {
            if search.replace_open && search.replace_focused {
                search.replace.push_str(first_line);
            } else {
                search.query.push_str(first_line);
                rerun = true;
            }
        }
        if rerun {
            self.run_viewer_search();
        }
        self.schedule_redraw();
    }

    fn step_viewer_search(&mut self, forward: bool) {
        let next = self.active_search_mut().and_then(|s| s.step(forward));
        if let Some(m) = next {
            self.reveal_match(m);
        }
    }

    /// Updates the path and relative label of any open editor tab whose file
    /// (or ancestor folder) was renamed or moved from `from` to `to` (SPEC 18).
    pub(super) fn remap_open_file_paths(&mut self, from: &std::path::Path, to: &std::path::Path) {
        let mut updates: Vec<(usize, usize, PathBuf, String)> = Vec::new();
        for (i, t) in self.tabs.tabs().iter().enumerate() {
            for (j, view) in t.view.file_views().iter().enumerate() {
                if view.git_output.is_some() {
                    continue;
                }
                let new_path = if view.path == from {
                    to.to_path_buf()
                } else if let Ok(rel) = view.path.strip_prefix(from) {
                    to.join(rel)
                } else {
                    continue;
                };
                let relative = self.viewer_relative(&new_path);
                updates.push((i, j, new_path, relative));
            }
        }
        if updates.is_empty() {
            return;
        }
        for (i, j, new_path, relative) in updates {
            if let Some(view) = self
                .tabs
                .tabs_mut()
                .get_mut(i)
                .and_then(|t| t.view.file_views_mut().get_mut(j))
            {
                view.path = new_path;
                view.relative = relative;
            }
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    // -----------------------------------------------------------------------
    // Editor internal tab interactions (SPEC 18)
    // -----------------------------------------------------------------------

    /// Activates tab `index` inside editor pane `pane_id` and begins a
    /// potential horizontal drag-to-reorder.
    pub(super) fn editor_tab_press(&mut self, pane_id: crate::event::TabId, index: usize, x: f32) {
        self.focus_pane(pane_id);
        if let Some(tab) = self.tabs.tabs_mut().iter_mut().find(|t| t.id == pane_id)
            && let Some(ed) = tab.view.editor_mut()
        {
            if ed.activate(index) {
                self.ui_state.anims.remove(AnimKey::ViewerScroll(pane_id.0));
            }
            if index < ed.tabs.len() {
                ed.drag_tab = Some(EditorTabDrag {
                    index,
                    start_x: x,
                    x,
                    active: false,
                });
            }
        }
        self.schedule_redraw();
    }

    /// Updates horizontal drag-to-reorder of an internal editor tab. Returns
    /// `true` while an active tab drag consumes cursor motion.
    pub(super) fn editor_tab_drag_move(&mut self, x: f32, threshold: f32) -> bool {
        for tab in self.tabs.tabs_mut() {
            let Some(ed) = tab.view.editor_mut() else {
                continue;
            };
            let Some(drag) = ed.drag_tab.as_mut() else {
                continue;
            };
            drag.x = x;
            if !drag.active && (x - drag.start_x).abs() >= threshold {
                drag.active = true;
            }
            if drag.active {
                let from = drag.index;
                if let Some(to) = ed.nearest_tab_index(x)
                    && to != from
                {
                    ed.reorder(from, to);
                    if let Some(drag) = ed.drag_tab.as_mut() {
                        drag.index = to;
                    }
                }
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// Finishes any in-progress internal editor tab drag on mouse release.
    /// Returns `true` if a drag was active.
    pub(super) fn editor_tab_drag_finish(&mut self) -> bool {
        let mut was_active = false;
        for tab in self.tabs.tabs_mut() {
            if let Some(ed) = tab.view.editor_mut()
                && let Some(drag) = ed.drag_tab.take()
                && drag.active
            {
                was_active = true;
            }
        }
        if was_active {
            self.schedule_redraw();
        }
        was_active
    }

    /// Closes internal tab `index` of editor pane `pane_id`; asks first if
    /// that tab has unsaved edits.
    pub(super) fn editor_tab_close(&mut self, pane_id: TabId, index: usize) {
        let dirty_name = self
            .tabs
            .tabs()
            .iter()
            .find(|t| t.id == pane_id)
            .and_then(|t| t.view.editor())
            .and_then(|ed| ed.tabs.get(index))
            .filter(|v| v.is_dirty() && !self.is_open_elsewhere(pane_id, index))
            .map(FileView::file_name);
        if let Some(name) = dirty_name {
            self.prompt = Prompt::EditorConfirm(Box::new(ConfirmDialog {
                title: format!("Save changes to {name}?"),
                message: Some("Your changes will be lost if you don't save them.".to_owned()),
                warning: None,
                buttons: vec![
                    DialogButton::new("Save", ButtonKind::Primary),
                    DialogButton::new("Don't Save", ButtonKind::Secondary),
                    DialogButton::new("Cancel", ButtonKind::Ghost),
                ],
                cancel: 2,
                dont_ask: None,
                purpose: EditorConfirm::Tab { pane_id, index },
            }));
            self.schedule_redraw();
            return;
        }
        self.editor_tab_close_now(pane_id, index);
    }

    /// Immediately closes internal tab `index` of editor pane `pane_id`.
    fn editor_tab_close_now(&mut self, pane_id: TabId, index: usize) {
        let mut removed = None;
        let mut became_empty = false;
        if let Some(tab) = self.tabs.tabs_mut().iter_mut().find(|t| t.id == pane_id)
            && let Some(ed) = tab.view.editor_mut()
        {
            removed = ed.close_tab(index);
            became_empty = ed.tabs.is_empty();
        }
        if let Some(mut view) = removed {
            if view.text_bytes() > LARGE_TEXT {
                memory::give_back_soon();
            }
            if Self::other_views(&mut self.tabs, &view.path, 0)
                .next()
                .is_none()
            {
                self.lsp_notify_did_close(view.path.clone());
            }
            if let Some(md) = view.markdown.as_mut() {
                let ids = md.release_caches();
                if let Some(renderer) = &mut self.renderer {
                    for id in ids {
                        renderer.free_image(id);
                    }
                }
            }
            if let Some(doc_id) = view.doc_id {
                if let Some(mw) = &self.markdown_worker {
                    mw.cancel(doc_id);
                }
                if let Some(lw) = &self.lint_worker {
                    lw.send(LintRequest::CancelDoc { doc: doc_id });
                }
            }
            self.forget_file_highlight(&mut view);
        }
        self.ui_state.anims.remove(AnimKey::ViewerScroll(pane_id.0));
        if became_empty {
            self.focus_pane(pane_id);
            self.close_viewer_now();
        } else {
            self.sync_watch();
            self.schedule_redraw();
        }
    }

    /// Closes the active internal editor tab (or the viewer if not an editor).
    pub(super) fn editor_close_active_tab(&mut self) {
        if let Some((pane_id, active_idx)) = self
            .active_tab()
            .and_then(|t| t.view.editor().map(|ed| (t.id, ed.active)))
        {
            self.editor_tab_close(pane_id, active_idx);
        } else {
            self.close_viewer();
        }
    }

    // -----------------------------------------------------------------------
    // Code editor keyboard, clipboard, replace, save, timers & confirm (SPEC 18)
    // -----------------------------------------------------------------------

    pub(super) fn editor_options(&self) -> EditOptions {
        let cfg = &self.settings.config.code_editor;
        let indent = self.active_text().map_or(
            crate::files::indent::FileIndent {
                tab_size: cfg.tab_size.clamp(1, 8),
                insert_spaces: cfg.insert_spaces,
            },
            |v| v.effective_indent(cfg.tab_size, cfg.insert_spaces),
        );
        EditOptions {
            tab_size: indent.tab_size.clamp(1, 8),
            insert_spaces: indent.insert_spaces,
            auto_close_brackets: cfg.auto_close_brackets,
        }
    }

    fn editor_auto_save_delay(&self) -> Option<Duration> {
        let cfg = &self.settings.config.code_editor;
        cfg.auto_save
            .then(|| Duration::from_millis(u64::from(cfg.auto_save_delay_ms.clamp(300, 10_000))))
    }

    fn editor_trim_trailing_whitespace(&self) -> bool {
        self.settings.config.code_editor.trim_trailing_whitespace
    }

    /// The keys of what floats over the code: completion, color palette and
    /// Quick Fix. `None` leaves the key to the code.
    fn editor_popup_key(&mut self, event: &KeyEvent, mods: Mods) -> Option<bool> {
        // Word-completion popup navigation / accept / dismiss (SPEC 19).
        if self
            .active_file_view()
            .is_some_and(|v| v.completion.is_some())
        {
            match &event.logical_key {
                Key::Named(NamedKey::ArrowDown)
                    if !mods.ctrl() && !mods.alt() && !mods.super_key() && !mods.shift() =>
                {
                    if let Some(popup) = self
                        .active_file_view_mut()
                        .and_then(|v| v.completion.as_mut())
                    {
                        popup.move_selection(1);
                    }
                    self.lsp_resolve_selected_completion();
                    self.schedule_redraw();
                    return Some(true);
                }
                Key::Named(NamedKey::ArrowUp)
                    if !mods.ctrl() && !mods.alt() && !mods.super_key() && !mods.shift() =>
                {
                    if let Some(popup) = self
                        .active_file_view_mut()
                        .and_then(|v| v.completion.as_mut())
                    {
                        popup.move_selection(-1);
                    }
                    self.lsp_resolve_selected_completion();
                    self.schedule_redraw();
                    return Some(true);
                }
                Key::Named(NamedKey::Tab | NamedKey::Enter)
                    if !mods.ctrl() && !mods.alt() && !mods.super_key() =>
                {
                    self.editor_accept_completion();
                    return Some(true);
                }
                Key::Named(NamedKey::Escape) => {
                    if let Some(view) = self.active_file_view_mut() {
                        view.completion = None;
                    }
                    self.schedule_redraw();
                    return Some(true);
                }
                Key::Named(
                    NamedKey::ArrowLeft
                    | NamedKey::ArrowRight
                    | NamedKey::Home
                    | NamedKey::End
                    | NamedKey::PageUp
                    | NamedKey::PageDown,
                ) => {
                    if let Some(view) = self.active_file_view_mut() {
                        view.completion = None;
                    }
                }
                _ => {}
            }
        }

        // The color palette (SPEC 40): any other key closes it, with its color.
        if let Some(view) = self
            .active_file_view_mut()
            .filter(|v| v.color_popup.is_some())
        {
            let is_plain = !mods.ctrl() && !mods.alt() && !mods.super_key();
            let step = if mods.shift() { 10.0 } else { 1.0 };
            let edited = match &event.logical_key {
                Key::Named(NamedKey::Escape) => Some(view.cancel_color()),
                Key::Named(NamedKey::Enter) => {
                    view.color_popup = None;
                    Some(None)
                }
                Key::Named(NamedKey::Tab) if is_plain => {
                    view.color_focus(mods.shift());
                    Some(None)
                }
                Key::Named(NamedKey::ArrowLeft) if is_plain => Some(view.color_arrow(-1, 0, step)),
                Key::Named(NamedKey::ArrowRight) if is_plain => Some(view.color_arrow(1, 0, step)),
                Key::Named(NamedKey::ArrowUp) if is_plain => Some(view.color_arrow(0, -1, step)),
                Key::Named(NamedKey::ArrowDown) if is_plain => Some(view.color_arrow(0, 1, step)),
                Key::Named(
                    NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super,
                ) => return Some(false),
                _ => None,
            };
            if let Some(edited) = edited {
                self.after_color(edited);
                return Some(true);
            }
            self.close_color();
        }

        // On-demand Quick Fix popup keyboard navigation (`Ctrl+.`, SPEC 26).
        if self
            .active_file_view()
            .is_some_and(|v| v.lsp_code_actions.is_some())
        {
            match &event.logical_key {
                Key::Named(NamedKey::ArrowDown) => {
                    if let Some(p) = self
                        .active_file_view_mut()
                        .and_then(|v| v.lsp_code_actions.as_mut())
                    {
                        p.move_selection(1);
                    }
                    self.schedule_redraw();
                    return Some(true);
                }
                Key::Named(NamedKey::ArrowUp) => {
                    if let Some(p) = self
                        .active_file_view_mut()
                        .and_then(|v| v.lsp_code_actions.as_mut())
                    {
                        p.move_selection(-1);
                    }
                    self.schedule_redraw();
                    return Some(true);
                }
                Key::Named(NamedKey::Enter | NamedKey::Tab) => {
                    self.lsp_apply_selected_code_action();
                    return Some(true);
                }
                Key::Named(NamedKey::Escape) => {
                    if let Some(v) = self.active_file_view_mut() {
                        v.lsp_code_actions = None;
                    }
                    self.schedule_redraw();
                    return Some(true);
                }
                _ => {
                    if let Some(v) = self.active_file_view_mut() {
                        v.lsp_code_actions = None;
                    }
                }
            }
        }
        None
    }

    /// The shortcuts of the code: LSP, comments, lines, clipboard and undo.
    fn editor_shortcut_key(&mut self, event: &KeyEvent, mods: Mods, primary: bool) -> bool {
        // Go to Definition (`F12`), Navigate Back (`Alt+←`), Hover (`Ctrl+Shift+I`), Quick Fix (`Ctrl+.`).
        if primary
            && !mods.alt()
            && !mods.shift()
            && (matches!(&event.logical_key, Key::Character(c) if c == ".")
                || matches!(event.physical_key, PhysicalKey::Code(KeyCode::Period)))
        {
            self.lsp_request_code_actions_at_cursor();
            return true;
        }
        if !mods.ctrl()
            && !mods.alt()
            && !mods.super_key()
            && !mods.shift()
            && matches!(&event.logical_key, Key::Named(NamedKey::F12))
        {
            self.lsp_request_definition_at_cursor();
            return true;
        }
        if mods.alt()
            && !mods.ctrl()
            && !mods.super_key()
            && !mods.shift()
            && matches!(&event.logical_key, Key::Named(NamedKey::ArrowLeft))
            && self.lsp_navigate_back()
        {
            return true;
        }
        if primary
            && mods.shift()
            && !mods.alt()
            && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("i"))
        {
            self.lsp_request_hover_at_cursor();
            return true;
        }

        // Comment toggle (`Ctrl+/` / `Cmd+/`, supporting both logical `/` and physical Slash).
        let is_slash = matches!(&event.logical_key, Key::Character(c) if c == "/")
            || matches!(event.physical_key, PhysicalKey::Code(KeyCode::Slash));
        if primary && !mods.alt() && is_slash {
            self.editor_toggle_comment();
            return true;
        }

        // Move / duplicate lines (`Alt+Up/Down`, `Shift+Alt+Down`).
        if mods.alt() && !mods.ctrl() && !mods.super_key() {
            match &event.logical_key {
                Key::Named(NamedKey::ArrowUp) if !mods.shift() => {
                    if let Some(edited) = self
                        .active_file_view_mut()
                        .and_then(|v| v.buffer.as_mut())
                        .and_then(|b| b.move_lines(false))
                    {
                        self.note_active_buffer_edited(edited);
                    }
                    return true;
                }
                Key::Named(NamedKey::ArrowDown) if !mods.shift() => {
                    if let Some(edited) = self
                        .active_file_view_mut()
                        .and_then(|v| v.buffer.as_mut())
                        .and_then(|b| b.move_lines(true))
                    {
                        self.note_active_buffer_edited(edited);
                    }
                    return true;
                }
                Key::Named(NamedKey::ArrowDown) if mods.shift() => {
                    if let Some(edited) = self
                        .active_file_view_mut()
                        .and_then(|v| v.buffer.as_mut())
                        .map(|b| b.duplicate_lines())
                    {
                        self.note_active_buffer_edited(edited);
                    }
                    return true;
                }
                _ => {}
            }
        }

        // Clipboard, select-all, undo, redo.
        if primary
            && !mods.alt()
            && let Key::Character(c) = &event.logical_key
        {
            if !mods.shift() && c.eq_ignore_ascii_case("c") {
                self.viewer_copy();
                return true;
            }
            if !mods.shift() && c.eq_ignore_ascii_case("x") {
                let cut = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| b.cut_selection());
                if let Some((text, edited)) = cut {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    self.note_active_buffer_edited(edited);
                }
                return true;
            }
            if !mods.shift() && c.eq_ignore_ascii_case("v") {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::CodeEditor);
                return true;
            }
            if !mods.shift() && c.eq_ignore_ascii_case("a") {
                if let Some(view) = self.active_file_view_mut() {
                    view.select_all();
                }
                self.schedule_redraw();
                return true;
            }
            if !mods.shift() && c.eq_ignore_ascii_case("z") {
                if let Some(edited) = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| b.undo())
                {
                    self.note_active_buffer_edited(edited);
                }
                return true;
            }
            if (mods.shift() && c.eq_ignore_ascii_case("z"))
                || (!mods.shift() && c.eq_ignore_ascii_case("y"))
            {
                if let Some(edited) = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| b.redo())
                {
                    self.note_active_buffer_edited(edited);
                }
                return true;
            }
        }
        false
    }

    /// Handles keyboard editing and navigation on the active editable buffer.
    fn editor_code_key(
        &mut self,
        event: &KeyEvent,
        mods: Mods,
        primary: bool,
        page: isize,
    ) -> bool {
        let opts = self.editor_options();
        let tab_size = opts.tab_width();
        let select = mods.shift();

        if let Some(taken) = self.editor_popup_key(event, mods) {
            return taken;
        }
        if self.editor_shortcut_key(event, mods, primary) {
            return true;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                // Out of a diff, once nothing is left to close.
                let nothing = |v: &FileView| {
                    v.buffer.as_ref().is_none_or(|b| b.snippet.is_none())
                        && v.lsp_hover.is_none()
                        && v.lsp_signature.is_none()
                };
                if self.active_file_view().is_some_and(nothing) && self.stop_editing_diff() {
                    return true;
                }
                if let Some(view) = self.active_file_view_mut() {
                    view.lsp_hover = None;
                    view.lsp_signature = None;
                    view.lsp_code_actions = None;
                    if let Some(buf) = view.buffer.as_mut() {
                        buf.snippet = None;
                        buf.anchor = None;
                    }
                }
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::Tab) if !mods.ctrl() && !mods.alt() && !mods.super_key() => {
                // If a snippet tabstop session is active, Tab / Shift+Tab jumps between stops.
                let jumped = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .is_some_and(|b| b.snippet_jump(mods.shift()));
                if jumped {
                    self.schedule_redraw();
                    return true;
                }
                let edited = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| {
                        if mods.shift() {
                            b.unindent(opts)
                        } else {
                            b.indent(opts)
                        }
                    });
                if let Some(line) = edited {
                    self.note_active_buffer_edited(line);
                }
                true
            }
            Key::Named(NamedKey::Enter) if !mods.ctrl() && !mods.alt() && !mods.super_key() => {
                if let Some(edited) = self.active_file_view_mut().and_then(|v| {
                    let buf = v.buffer.as_mut()?;
                    Some(crate::files::markup::insert_newline(buf, &v.path, opts))
                }) {
                    self.note_active_buffer_edited(edited);
                }
                true
            }
            Key::Named(NamedKey::Backspace) => {
                let edited = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| match Reach::of(mods) {
                        Reach::Char => b.backspace(opts),
                        Reach::Word => b.delete_word_backward(),
                        Reach::Line => b.delete_line_backward(),
                    });
                if let Some(line) = edited {
                    self.note_active_buffer_edited(line);
                    if self
                        .active_file_view()
                        .is_some_and(|v| v.completion.is_some())
                    {
                        self.editor_refresh_completion(true);
                    }
                }
                true
            }
            Key::Named(NamedKey::Delete) => {
                let edited = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| match Reach::of(mods) {
                        Reach::Char => b.delete(),
                        Reach::Word => b.delete_word_forward(),
                        Reach::Line => b.delete_line_forward(),
                    });
                if let Some(line) = edited {
                    self.note_active_buffer_edited(line);
                }
                true
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(buf) = self.active_file_view_mut().and_then(|v| v.buffer.as_mut()) {
                    match Reach::of_arrow(mods) {
                        Reach::Char => buf.move_left(select),
                        Reach::Word => buf.move_word_left(select),
                        Reach::Line => buf.move_line_start(select),
                    }
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(buf) = self.active_file_view_mut().and_then(|v| v.buffer.as_mut()) {
                    match Reach::of_arrow(mods) {
                        Reach::Char => buf.move_right(select),
                        Reach::Word => buf.move_word_right(select),
                        Reach::Line => buf.move_end(select),
                    }
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Some(view) = self.active_file_view_mut() {
                    view.move_rows(-1, select, tab_size);
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Some(view) = self.active_file_view_mut() {
                    view.move_rows(1, select, tab_size);
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::PageUp) => {
                let delta = -page.max(1);
                if let Some(view) = self.active_file_view_mut() {
                    view.move_rows(delta, select, tab_size);
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::PageDown) => {
                let delta = page.max(1);
                if let Some(view) = self.active_file_view_mut() {
                    view.move_rows(delta, select, tab_size);
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::Home) => {
                if let Some(buf) = self.active_file_view_mut().and_then(|v| v.buffer.as_mut()) {
                    if primary {
                        buf.move_doc_start(select);
                    } else {
                        buf.move_home(select);
                    }
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            Key::Named(NamedKey::End) => {
                if let Some(buf) = self.active_file_view_mut().and_then(|v| v.buffer.as_mut()) {
                    if primary {
                        buf.move_doc_end(select);
                    } else {
                        buf.move_end(select);
                    }
                }
                self.ensure_editor_cursor_visible();
                self.schedule_redraw();
                true
            }
            _ if !primary && !mods.ctrl() && !mods.alt() => {
                let Some(raw) = event.text.as_deref() else {
                    return false;
                };
                let typed: String = raw.chars().filter(|c| !c.is_control()).collect();
                if typed.is_empty() {
                    return false;
                }
                self.editor_type_text(&typed);
                true
            }
            _ => false,
        }
    }

    /// Whether anything can fill the popup without a key: an option, or the
    /// markup of the file.
    fn completes_while_typing(&self) -> bool {
        let ce = &self.settings.config.code_editor;
        ce.word_completions
            || ce.snippets.enabled
            || self.lsp_enabled()
            || self
                .active_file_view()
                .is_some_and(|v| crate::files::markup::Dialect::for_path(&v.path).is_some())
    }

    /// Types `typed` at the cursor of the active editor, as the keyboard does.
    pub(super) fn editor_type_text(&mut self, typed: &str) {
        let opts = self.editor_options();
        let close_tags = self.settings.config.code_editor.auto_close_tags;
        let mut chars = typed.chars();
        let edited = if let (Some(ch), None) = (chars.next(), chars.next()) {
            self.active_file_view_mut().and_then(|v| {
                let buf = v.buffer.as_mut()?;
                crate::files::markup::type_char(buf, ch, &v.path, opts, close_tags)
            })
        } else {
            self.active_file_view_mut()
                .and_then(|v| v.buffer.as_mut())
                .and_then(|b| b.insert_text(typed))
        };
        if let Some(line) = edited {
            self.note_active_buffer_edited(line);
            if self.completes_while_typing() {
                self.editor_refresh_completion(true);
            }
        }
    }

    /// Toggles line/block comments on the active editable buffer.
    /// Runs a fold command on the active editor (SPEC 22).
    fn with_folds(&mut self, run: impl FnOnce(&mut FileView)) {
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        run(view);
        view.scroll_line = view.scroll_line.min(view.max_scroll_line());
        self.schedule_redraw();
    }

    pub(super) fn editor_fold(&mut self) {
        self.with_folds(FileView::fold_at_cursor);
    }

    pub(super) fn editor_unfold(&mut self) {
        self.with_folds(FileView::unfold_at_cursor);
    }

    pub(super) fn editor_fold_all(&mut self) {
        self.with_folds(FileView::fold_all);
    }

    /// `Alt+Z`: word wrap on or off, kept in `config.json`.
    pub(super) fn editor_toggle_word_wrap(&mut self) {
        let on = !self.settings.config.code_editor.word_wrap;
        self.settings.config.code_editor.word_wrap = on;
        if let Some(view) = self.active_file_view_mut() {
            // The line at the top stays there.
            let line = view.line_at_scroll(view.scroll_line);
            if !on {
                view.set_wrap(None);
            }
            view.scroll_x = 0.0;
            view.scroll_line = view.row_of(line) as f32;
        }
        self.set_config_value("code_editor.word_wrap", on.into());
        self.schedule_redraw();
    }

    pub(super) fn editor_unfold_all(&mut self) {
        self.with_folds(|view| view.folds.unfold_all());
    }

    /// A click on a gutter chevron or on the `⋯` of a folded line.
    pub(super) fn editor_toggle_fold(&mut self, line: u32) {
        self.with_folds(|view| view.toggle_fold(line));
    }

    pub(super) fn editor_toggle_comment(&mut self) {
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        let Some(buf) = view.buffer.as_mut() else {
            return;
        };
        let line = buf.selection().map_or(buf.cursor.line, |(a, _)| a.line);
        let style = comment_style_at(&view.path, &buf.lines, line);
        if let Some(edited) = buf.toggle_comment(style) {
            self.note_active_buffer_edited(edited);
        }
    }

    /// Pastes clipboard text into the active editable buffer.
    pub(super) fn editor_paste(&mut self, text: &str) {
        // The code under an image is not being typed in.
        if text.is_empty() || self.media_active() {
            return;
        }
        let edited = self
            .active_file_view_mut()
            .filter(|v| v.is_editable())
            .and_then(|v| v.buffer.as_mut())
            .and_then(|b| b.insert_text(text));
        if let Some(line) = edited {
            self.note_active_buffer_edited(line);
        }
    }

    /// Replaces the currently selected search match in the active editable file.
    pub(super) fn editor_replace_one(&mut self) {
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        let Some((line, start, end, replacement)) = view.search.as_ref().and_then(|s| {
            let idx = s.current?;
            let &(l, a, b) = s.matches.get(idx)?;
            Some((l as usize, a as usize, b as usize, s.replace.clone()))
        }) else {
            return;
        };
        if let Some(edited) = view
            .buffer
            .as_mut()
            .and_then(|b| b.replace_match(line, start, end, &replacement))
        {
            self.note_active_buffer_edited(edited);
        }
    }

    /// Replaces every search match in the active editable file as one undo step.
    pub(super) fn editor_replace_all(&mut self) {
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        let Some((needle, replacement, case_sensitive)) = view
            .search
            .as_ref()
            .filter(|s| !s.query.is_empty())
            .map(|s| (s.query.clone(), s.replace.clone(), s.case_sensitive))
        else {
            return;
        };
        let (count, earliest) = view.buffer.as_mut().map_or((0, None), |b| {
            b.replace_all(&needle, &replacement, case_sensitive)
        });
        if count > 0
            && let Some(line) = earliest
        {
            self.note_active_buffer_edited(line);
        }
    }

    /// Marks the active buffer as edited from `edited_from_line`: invalidates
    /// cached highlight lines, schedules debounced incremental highlighting and
    /// optional auto-save, keeps the cursor visible, and refreshes active search.
    pub(super) fn note_active_buffer_edited(&mut self, edited_from_line: usize) {
        self.buffer_edited(edited_from_line, true);
    }

    /// [`Self::note_active_buffer_edited`]; without `at_cursor` the change was
    /// made elsewhere: the view and the signature help stay as they are.
    pub(super) fn buffer_edited(&mut self, edited_from_line: usize, at_cursor: bool) {
        let now = Instant::now();
        let on_change = self.on_change();
        let mut rerun_search = false;
        let mut lsp_delta: Option<(
            PathBuf,
            u64,
            Vec<crate::lsp::protocol::TextDocumentContentChangeEvent>,
            usize,
        )> = None;
        let mut sig_trigger: Option<Option<String>> = None;
        // An API body editor is not a file: no save, lint or language server.
        let scratch = self.active_file_view().is_some_and(|v| v.scratch);
        if scratch {
            if let Some(view) = self.active_file_view_mut()
                && let Some(buf) = &mut view.buffer
            {
                let version = buf.version;
                let new_count = buf.line_count();
                let _ = buf.take_lsp_deltas();
                let line_delta = new_count as isize - view.prev_line_count as isize;
                view.prev_line_count = new_count;
                view.folds
                    .shift(edited_from_line, new_count, |l| buf.line(l as usize));
                view.highlight
                    .invalidate_from(edited_from_line as u32, line_delta, version);
                view.highlight_due = Some((now + HIGHLIGHT_DEBOUNCE, edited_from_line));
                view.fold_due = Some(now + LOCAL_LINT_DEBOUNCE);
            }
            self.ensure_editor_cursor_visible();
            self.api_body_edited();
            #[cfg(feature = "sql")]
            self.sql_edited();
            self.schedule_redraw();
            return;
        }
        if let Some(view) = self.active_file_view_mut()
            && let Some(buf) = &mut view.buffer
        {
            let version = buf.version;
            let new_count = buf.line_count();
            let deltas = buf.take_lsp_deltas();
            if !deltas.is_empty() {
                lsp_delta = Some((view.path.clone(), version, deltas, new_count));
            }
            let cur_line = buf.line(buf.cursor.line);
            let prev_ch =
                if buf.cursor.byte_col > 0 && cur_line.is_char_boundary(buf.cursor.byte_col) {
                    cur_line[..buf.cursor.byte_col].chars().next_back()
                } else {
                    None
                };
            match prev_ch {
                _ if !at_cursor => {}
                Some('(' | ',') => sig_trigger = Some(prev_ch.map(|c| c.to_string())),
                Some(')') => view.lsp_signature = None,
                _ => {}
            }
            view.text_changed(edited_from_line, now, on_change);
            rerun_search = view.search.as_ref().is_some_and(|s| !s.query.is_empty());
        }
        // Before looking for the cursor: the rows of a diff move with it.
        if let Some(path) = self.active_file_view().map(|v| v.path.clone()) {
            self.share_edits(&path);
        }
        if at_cursor {
            self.ensure_editor_cursor_visible();
        }
        if let Some((path, version, deltas, line_count)) = lsp_delta {
            self.lsp_notify_did_change(path, version, deltas, line_count);
        }
        if let Some(ch) = sig_trigger {
            self.lsp_request_signature_help(ch);
        }
        if rerun_search {
            self.run_viewer_search();
        }
        self.schedule_redraw();
    }

    /// Scrolls the active editor tab vertically and horizontally so its cursor
    /// stays visible.
    pub(super) fn ensure_editor_cursor_visible(&mut self) {
        let tab_size = self.editor_options().tab_width();
        let mut stop_anim_for: Option<u64> = None;
        {
            let Some(tab) = self.active_tab_mut() else {
                return;
            };
            let tab_id = tab.id.0;
            if let TabView::Diff(diff) = &mut tab.view {
                diff.reveal_cursor();
            }
            let Some(view) = tab.view.file_mut() else {
                return;
            };
            let Some(buf) = &view.buffer else {
                return;
            };
            // The cursor moved into a fold: open it (SPEC 22).
            view.folds
                .reveal(u32::try_from(buf.cursor.line).unwrap_or(u32::MAX));
            let visible = view.layout.visible_lines().max(1.0);
            let cursor = buf.cursor;
            let col = buf.visual_col(cursor, tab_size);
            view.sync_wrap();
            let (row, drawn_col) = view.place_of(cursor.line, col);
            let line_f = row as f32;
            if line_f < view.scroll_line {
                view.scroll_line = line_f.clamp(0.0, view.max_scroll_line());
                stop_anim_for = Some(tab_id);
            } else if line_f + 1.0 > view.scroll_line + visible {
                view.scroll_line = (line_f + 1.0 - visible).clamp(0.0, view.max_scroll_line());
                stop_anim_for = Some(tab_id);
            }
            if drawn_col + 2 > view.max_columns {
                view.max_columns = drawn_col + 2;
            }
            let char_w = view.layout.char_w.max(1.0);
            let cx = drawn_col as f32 * char_w;
            let text_w = view.layout.text.w;
            if text_w > char_w * 2.0 && !view.wraps() {
                let margin = char_w * 4.0;
                if cx < view.scroll_x {
                    view.scroll_x = (cx - margin).max(0.0);
                } else if cx + char_w > view.scroll_x + text_w {
                    view.scroll_x = (cx + margin - text_w).clamp(0.0, view.max_scroll_x());
                }
            }
        }
        if let Some(tab_id) = stop_anim_for {
            self.ui_state.anims.remove(AnimKey::ViewerScroll(tab_id));
        }
    }

    /// Fires due incremental highlight and auto-save timers across all open
    /// editor tabs, returning the earliest remaining timer deadline (or `None`
    /// when idle).
    pub(super) fn editor_timers_tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = self.diff_timers_tick(now);
        let mut hl_updates: Vec<HighlightRequest> = Vec::new();
        let mut local_lints: Vec<LintRequest> = Vec::new();
        let mut to_save: Vec<(TabId, usize)> = Vec::new();
        let mut server_colors: Vec<(PathBuf, u64)> = Vec::new();
        let local_validation = self.settings.config.code_editor.local_validation;
        let folding = self.settings.config.code_editor.folding;
        let tab_size = self.settings.config.code_editor.tab_size;

        for tab in self.tabs.tabs_mut() {
            let pane_id = tab.id;
            for (idx, view) in tab.view.text_views_mut().into_iter().enumerate() {
                if let Some((deadline, from_line)) = view.highlight_due {
                    if now >= deadline {
                        view.highlight_due = None;
                        if let (Some(buf), Some(doc_id)) = (&view.buffer, view.highlight.doc)
                            && !view.highlight.plain
                        {
                            let (text, line_starts) = buf.to_arc_text_and_line_starts();
                            let range = view.lines_of_rows(modeled_range(
                                view.scroll_line,
                                view.layout.visible_lines().max(1.0),
                                view.row_count(),
                            ));
                            let visible = (!range.is_empty())
                                .then(|| (range.start as u32, (range.end - 1) as u32));
                            view.highlight.pending = true;
                            hl_updates.push(HighlightRequest::Update {
                                doc: doc_id,
                                version: buf.version,
                                text,
                                line_starts,
                                edited_from_line: from_line as u32,
                                visible,
                            });
                        }
                    } else {
                        next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
                    }
                }
                if let Some(deadline) = view.local_lint_due {
                    if !local_validation {
                        view.local_lint_due = None;
                    } else if now >= deadline {
                        view.local_lint_due = None;
                        if let (Some(buf), Some(doc_id)) = (&view.buffer, view.doc_id)
                            && view.git_output.is_none()
                        {
                            let (text, _) = buf.to_arc_text_and_line_starts();
                            local_lints.push(LintRequest::ValidateLocal {
                                doc: doc_id,
                                version: buf.version,
                                path: view.path.clone(),
                                text,
                            });
                        }
                    } else {
                        next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
                    }
                }
                if let Some(deadline) = view.fold_due {
                    if !folding || view.in_diff {
                        view.fold_due = None;
                    } else if now >= deadline {
                        view.fold_due = None;
                        if let (Some(buf), Some(doc_id)) = (&view.buffer, view.doc_id)
                            && view.git_output.is_none()
                        {
                            let (text, _) = buf.to_arc_text_and_line_starts();
                            local_lints.push(LintRequest::Folds {
                                doc: doc_id,
                                version: buf.version,
                                path: view.path.clone(),
                                text,
                                tab_size,
                            });
                        }
                    } else {
                        next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
                    }
                }
                let colors = view.colors_tick(now);
                if colors.variables
                    && let (Some(buf), Some(doc)) = (&view.buffer, view.doc_id)
                {
                    let (text, _) = buf.to_arc_text_and_line_starts();
                    local_lints.push(LintRequest::CssVariables {
                        doc,
                        version: buf.version,
                        text,
                    });
                }
                if colors.server
                    && let Some(buf) = &view.buffer
                    && !view.scratch
                {
                    server_colors.push((view.path.clone(), buf.version));
                }
                if let Some(deadline) = colors.next {
                    next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
                }
                if let Some(deadline) = view.auto_save_due {
                    if now >= deadline {
                        view.auto_save_due = None;
                        if view.is_editable() && view.is_dirty() {
                            to_save.push((pane_id, idx));
                        }
                    } else {
                        next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
                    }
                }
            }
        }

        if self
            .active_file_view_mut()
            .and_then(|v| v.search.as_mut())
            .is_some_and(|s| std::mem::take(&mut s.stale))
        {
            self.run_viewer_search();
        }

        for (path, version) in server_colors {
            self.lsp_request_colors(path, version);
        }

        if let Some(until) = self.active_file_view().and_then(FileView::accept_deadline) {
            if now >= until {
                self.editor_finish_accept();
            } else {
                next = Some(next.map_or(until, |cur| cur.min(until)));
            }
        }

        if let Some((deadline, line, color)) = self.color_due {
            if now >= deadline {
                self.color_due = None;
                if let Some(view) = self.active_file_view_mut()
                    && view.colors_on(line).contains(&color)
                {
                    view.open_color(line, color, false);
                    self.schedule_redraw();
                }
            } else {
                next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
            }
        }

        if let Some((deadline, ref path, line, byte_col)) = self.lsp_hover_due {
            if now >= deadline {
                let p = path.clone();
                self.lsp_hover_due = None;
                self.lsp_request_hover_at(
                    p,
                    line,
                    byte_col,
                    crate::lsp::actions::AskKind::MouseHover,
                );
            } else {
                next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
            }
        }

        if !hl_updates.is_empty() {
            let proxy = &self.proxy;
            let worker = self
                .highlight_worker
                .get_or_insert_with(|| HighlightWorker::spawn(proxy.clone()));
            for req in hl_updates {
                worker.request(req);
            }
        }
        if !local_lints.is_empty() {
            let proxy = &self.proxy;
            let worker = self
                .lint_worker
                .get_or_insert_with(|| LintWorker::spawn(proxy.clone()));
            for req in local_lints {
                worker.send(req);
            }
        }
        for (pane_id, idx) in to_save {
            self.save_editor_tab(pane_id, idx);
        }
        if !self.editor_recent_saves.is_empty() {
            self.editor_recent_saves
                .retain(|_, at| now.saturating_duration_since(*at) < SELF_SAVE_SUPPRESS);
        }
        next
    }

    /// Saves the active editor tab atomically via `fs-worker` (`Ctrl+S`).
    /// When `code_editor.format_on_save` is enabled, formats the buffer first
    /// and writes to disk once formatting finishes.
    pub(super) fn editor_save_active(&mut self) {
        let Some((pane_id, idx)) = self
            .active_tab()
            .and_then(|t| Some((t.id, t.view.active_file()?)))
        else {
            return;
        };
        if self.settings.config.code_editor.format_on_save
            && self.start_format_tab(pane_id, idx, true)
        {
            return;
        }
        self.save_editor_tab(pane_id, idx);
    }

    /// Saves every dirty editable tab across all open editor panes (`Ctrl+Shift+S`).
    pub(super) fn editor_save_all(&mut self) {
        let mut targets: Vec<(TabId, usize, PathBuf)> = self
            .tabs
            .tabs()
            .iter()
            .flat_map(|t| {
                let pane_id = t.id;
                t.view
                    .file_views()
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| {
                        v.is_editable()
                            && (v.is_dirty()
                                || v.buffer.as_ref().is_some_and(|b| {
                                    b.external_state == ExternalFileState::DeletedOnDisk
                                }))
                    })
                    .map(move |(i, v)| (pane_id, i, v.path.clone()))
            })
            .collect();
        // A file open twice is written once.
        let mut seen = std::collections::HashSet::new();
        targets.retain(|(_, _, path)| seen.insert(path.clone()));
        for (pane_id, idx, _) in targets {
            self.save_editor_tab(pane_id, idx);
        }
    }

    /// Dispatches an atomic `FsRequest::WriteFile` for `(pane_id, index)`.
    pub(super) fn save_editor_tab(&mut self, pane_id: TabId, index: usize) -> bool {
        let trim = self.editor_trim_trailing_whitespace();
        self.write_editor_tab(pane_id, index, trim, false)
    }

    /// Leaves on disk exactly the text of `(pane_id, index)`, for git to read
    /// it. `false`: it already is there.
    pub(super) fn save_exactly(&mut self, pane_id: TabId, index: usize) -> bool {
        let views = self.tabs.get(pane_id).map(|t| t.view.file_views());
        let buffer = views.and_then(|v| v.get(index)?.buffer.as_ref());
        // An earlier save left its trailing spaces out.
        let trimmed = self.editor_trim_trailing_whitespace()
            && buffer.is_some_and(|b| b.lines.iter().any(|l| l.ends_with([' ', '\t'])));
        self.write_editor_tab(pane_id, index, false, trimmed)
    }

    fn write_editor_tab(
        &mut self,
        pane_id: TabId,
        index: usize,
        trim: bool,
        even_clean: bool,
    ) -> bool {
        let payload = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .find(|t| t.id == pane_id)
            .and_then(|t| t.view.file_views_mut().get_mut(index))
            .and_then(|view| {
                if !view.is_editable() {
                    return None;
                }
                let buf = view.buffer.as_mut()?;
                if !buf.is_dirty()
                    && !even_clean
                    && buf.external_state != ExternalFileState::DeletedOnDisk
                {
                    return None;
                }
                buf.break_undo_group();
                view.auto_save_due = None;
                let widened = buf.widen_encoding();
                let bytes = buf.serialize_bytes(trim);
                Some((view.path.clone(), bytes, buf.version, widened))
            });
        let Some((path, bytes, version, widened)) = payload else {
            return false;
        };
        let mut texts = Vec::new();
        for view in Self::other_views(&mut self.tabs, &path, 0) {
            view.auto_save_due = None;
            if widened && let Some(buf) = &mut view.buffer {
                buf.encoding = Encoding::Utf8;
            }
            texts.extend(view.buffer.as_ref().map(|b| &b.lines));
        }
        debug_assert!(
            texts.windows(2).all(|pair| pair[0] == pair[1]),
            "the views of {} differ",
            path.display()
        );
        drop(texts);
        if widened {
            let name = path.file_name().unwrap_or(path.as_os_str());
            let text = format!(
                "{} is now saved in UTF-8: Windows-1252 does not have all its characters",
                name.to_string_lossy()
            );
            self.push_toast(crate::ui::toast::ToastKind::Info, text);
        }
        self.viewer_request += 1;
        let request = self.viewer_request;
        self.editor_saves.insert(request, path.clone());
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(FsRequest::WriteFile {
                request,
                path,
                bytes,
                version,
            });
        true
    }

    /// `UserEvent::FileSaved`: marks the matching buffer clean, records recent
    /// save suppression for the watcher, and completes any pending close.
    pub(super) fn on_file_saved(
        &mut self,
        request: u64,
        path: PathBuf,
        version: u64,
        mtime: Option<SystemTime>,
        error: Option<String>,
    ) {
        let _ = self.editor_saves.remove(&request);
        match error {
            None => {
                self.editor_recent_saves
                    .insert(path.clone(), Instant::now());
                for view in Self::other_views(&mut self.tabs, &path, 0) {
                    if let Some(buf) = &mut view.buffer {
                        buf.mark_saved(version, mtime);
                    }
                }
                self.lsp_notify_did_save(path.clone());
                if self.settings.config.code_editor.lint_on_save {
                    self.trigger_cli_lint_for_path(&path);
                }
                if self
                    .live_preview
                    .as_ref()
                    .is_some_and(|lp| lp.contains_path(&path))
                {
                    self.reload_live_preview();
                }
                if self.editor_saves.is_empty() {
                    self.hunks_saved();
                }
                if self.editor_saves.is_empty()
                    && let Some(action) = self.editor_after_save.take()
                {
                    match action {
                        AfterSave::EditorTab { pane_id, path } => {
                            let idx = self
                                .tabs
                                .tabs()
                                .iter()
                                .find(|t| t.id == pane_id)
                                .and_then(|t| t.view.editor())
                                .and_then(|ed| ed.find_path(&path));
                            if let Some(i) = idx {
                                self.editor_tab_close_now(pane_id, i);
                            }
                        }
                        AfterSave::Pane(pane_id) => {
                            if !self.pane_has_dirty_editor_tabs(pane_id) {
                                self.pending_force_closes.push(pane_id);
                            }
                        }
                        AfterSave::Diff(next) => self.open_diff_now(next),
                        AfterSave::Scm(request) => {
                            self.scm_send(request);
                        }
                        AfterSave::Window => {
                            if !self.has_dirty_editor_tabs() {
                                self.pending_window_close = true;
                            }
                        }
                    }
                }
                self.schedule_redraw();
            }
            Some(err) => {
                self.editor_after_save = None;
                self.hunks_not_saved();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.push_toast(ToastKind::Error, format!("Could not save {name}: {err}"));
                self.schedule_redraw();
            }
        }
    }

    /// The views of files with unsaved changes, one per file.
    pub(super) fn unsaved_views(&self) -> Vec<(TabId, usize, PathBuf)> {
        let mut seen = std::collections::HashSet::new();
        let views = self.tabs.tabs().iter().flat_map(|t| {
            let views = t.view.file_views().iter().enumerate();
            views.map(move |(i, v)| (t.id, i, v))
        });
        views
            .filter(|(_, _, v)| v.is_editable() && v.is_dirty() && seen.insert(&v.path))
            .map(|(pane, i, v)| (pane, i, v.path.clone()))
            .collect()
    }

    /// The files whose unsaved changes go with the pane `pane_id`: another
    /// window has none of them open.
    fn unsaved_in_pane(&self, pane_id: TabId) -> Vec<String> {
        self.tabs.unsaved_in_pane(pane_id)
    }

    /// Whether closing the pane `pane_id` would lose unsaved edits.
    pub(super) fn pane_has_dirty_editor_tabs(&self, pane_id: TabId) -> bool {
        !self.unsaved_in_pane(pane_id).is_empty()
    }

    /// Opening another diff in the window `pane_id` would lose the unsaved
    /// edits of the one there: asks first. `false`: nothing to ask.
    pub(super) fn confirm_replace_diff(
        &mut self,
        pane_id: TabId,
        next: &super::diff_ui::DiffTarget,
    ) -> bool {
        let next = next.clone();
        self.confirm_dirty_pane(pane_id, EditorConfirm::Diff { pane_id, next })
    }

    /// Whether any open editor pane across the whole app has unsaved edits.
    pub(super) fn has_dirty_editor_tabs(&self) -> bool {
        let mut views = self.tabs.tabs().iter().flat_map(|t| t.view.file_views());
        views.any(FileView::is_dirty)
    }

    /// Opens the confirmation dialog before closing an editor pane with dirty tabs.
    pub(super) fn confirm_close_editor_pane(&mut self, pane_id: TabId) {
        self.confirm_dirty_pane(pane_id, EditorConfirm::Pane { pane_id });
    }

    fn confirm_dirty_pane(&mut self, pane_id: TabId, purpose: EditorConfirm) -> bool {
        let dirty = self.unsaved_in_pane(pane_id);
        if dirty.is_empty() {
            return false;
        }
        let (title, message) = dirty_confirm_copy(&dirty);
        self.prompt = Prompt::EditorConfirm(Box::new(ConfirmDialog {
            title,
            message: Some(message),
            warning: None,
            buttons: vec![
                DialogButton::new("Save", ButtonKind::Primary),
                DialogButton::new("Don't Save", ButtonKind::Secondary),
                DialogButton::new("Cancel", ButtonKind::Ghost),
            ],
            cancel: 2,
            dont_ask: None,
            purpose,
        }));
        self.schedule_redraw();
        true
    }

    /// Opens the confirmation dialog before closing `xlr8` with dirty editor tabs.
    pub(super) fn confirm_close_window_dirty(&mut self) {
        // A file open twice is one name.
        let mut seen = std::collections::HashSet::new();
        let views = self.tabs.tabs().iter().flat_map(|t| t.view.file_views());
        let dirty: Vec<String> = views
            .filter(|v| v.is_dirty() && seen.insert(&v.path))
            .map(FileView::file_name)
            .collect();
        if dirty.is_empty() {
            return;
        }
        let (title, message) = dirty_confirm_copy(&dirty);
        self.prompt = Prompt::EditorConfirm(Box::new(ConfirmDialog {
            title,
            message: Some(message),
            warning: None,
            buttons: vec![
                DialogButton::new("Save", ButtonKind::Primary),
                DialogButton::new("Don't Save", ButtonKind::Secondary),
                DialogButton::new("Cancel", ButtonKind::Ghost),
            ],
            cancel: 2,
            dont_ask: None,
            purpose: EditorConfirm::Window,
        }));
        self.schedule_redraw();
    }

    /// Keyboard handler while `Prompt::EditorConfirm` is open.
    pub(super) fn editor_confirm_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.editor_confirm_button(0),
            Key::Named(NamedKey::Escape) => self.editor_confirm_button(2),
            _ => {}
        }
    }

    /// Handles a button press in `Prompt::EditorConfirm` (`0` = Save, `1` =
    /// Don't Save, `2` = Cancel).
    pub(super) fn editor_confirm_button(&mut self, button: u8) {
        if button == confirm_dialog::SURFACE || button == confirm_dialog::DONT_ASK {
            return;
        }
        let Prompt::EditorConfirm(dialog) = std::mem::replace(&mut self.prompt, Prompt::None)
        else {
            return;
        };
        if button == dialog.cancel {
            self.schedule_redraw();
            return;
        }
        match (dialog.purpose, button) {
            (EditorConfirm::Tab { pane_id, index }, 0) => {
                let path = self
                    .tabs
                    .get(pane_id)
                    .and_then(|t| t.view.editor())
                    .and_then(|ed| ed.tabs.get(index))
                    .map(|v| v.path.clone());
                if let Some(path) = path {
                    if self.save_editor_tab(pane_id, index) {
                        self.editor_after_save = Some(AfterSave::EditorTab { pane_id, path });
                    } else {
                        self.editor_tab_close_now(pane_id, index);
                    }
                }
            }
            (EditorConfirm::Tab { pane_id, index }, 1) => {
                self.editor_tab_close_now(pane_id, index);
            }
            (EditorConfirm::Pane { pane_id }, 0) => {
                let dirty_indices: Vec<usize> = self
                    .tabs
                    .get(pane_id)
                    .map(|t| {
                        t.view
                            .file_views()
                            .iter()
                            .enumerate()
                            .filter(|(_, v)| v.is_dirty())
                            .map(|(i, _)| i)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut dispatched = false;
                for idx in dirty_indices {
                    dispatched |= self.save_editor_tab(pane_id, idx);
                }
                if dispatched {
                    self.editor_after_save = Some(AfterSave::Pane(pane_id));
                } else {
                    self.pending_force_closes.push(pane_id);
                }
            }
            (EditorConfirm::Pane { pane_id }, 1) => {
                if self.tabs.get(pane_id).is_some_and(|t| t.is_viewer()) {
                    self.pending_force_closes.push(pane_id);
                } else {
                    self.focus_pane(pane_id);
                    self.close_viewer_now();
                }
            }
            (EditorConfirm::Diff { pane_id, next }, 0) => {
                if self.save_editor_tab(pane_id, 0) {
                    self.editor_after_save = Some(AfterSave::Diff(next));
                } else {
                    self.open_diff_now(next);
                }
            }
            (EditorConfirm::Diff { next, .. }, 1) => self.open_diff_now(next),
            (EditorConfirm::Window, 0) => {
                let before = self.editor_saves.len();
                self.editor_save_all();
                if self.editor_saves.len() > before {
                    self.editor_after_save = Some(AfterSave::Window);
                } else {
                    self.pending_window_close = true;
                }
            }
            (EditorConfirm::Window, 1) => {
                self.discard_dirty_on_close = true;
                self.pending_window_close = true;
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    // -----------------------------------------------------------------------
    // Problems tray & F8 diagnostic navigation (SPEC 19)
    // -----------------------------------------------------------------------

    /// Opens or closes the collapsible Problems tray on the active editor window.
    pub(super) fn editor_toggle_problems(&mut self) {
        if let Some(tab) = self.active_tab_mut()
            && let Some(ed) = tab.view.editor_mut()
            && !ed.is_git_output()
        {
            ed.problems_open = !ed.problems_open;
            ed.problems_scroll_y = 0.0;
            self.schedule_redraw();
        }
    }

    /// Updates the quick filter (`All` / `Errors` / `Warnings`) of the Problems tray.
    pub(super) fn editor_set_problems_filter(
        &mut self,
        filter: crate::ui::viewer::problems::ProblemsFilter,
    ) {
        if let Some(tab) = self.active_tab_mut()
            && let Some(ed) = tab.view.editor_mut()
        {
            ed.problems_filter = filter;
            ed.problems_scroll_y = 0.0;
            self.schedule_redraw();
        }
    }

    /// Starts dragging the top border of the Problems tray to resize it.
    pub(super) fn editor_problems_resize_start(&mut self, y: f32) {
        if let Some(tab) = self.active_tab_mut()
            && let Some(ed) = tab.view.editor_mut()
            && ed.problems_open
        {
            ed.problems_resizing = Some((y, ed.problems_height));
        }
    }

    /// Updates the Problems tray height while its top edge is being dragged.
    pub(super) fn editor_problems_resize_move(&mut self, y: f32) -> bool {
        let scale = self.effective_ui_scale().max(0.5);
        for tab in self.tabs.tabs_mut() {
            if let Some(ed) = tab.view.editor_mut()
                && let Some((start_y, start_h)) = ed.problems_resizing
            {
                let delta_logical = (start_y - y) / scale;
                let max_h = ed
                    .active_view()
                    .map_or(400.0, |v| (v.layout.area.h / scale) * 0.5)
                    .max(crate::ui::viewer::problems::PROBLEMS_MIN_HEIGHT);
                ed.problems_height = (start_h + delta_logical)
                    .clamp(crate::ui::viewer::problems::PROBLEMS_MIN_HEIGHT, max_h);
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// Ends any active Problems tray resize drag.
    pub(super) fn editor_problems_resize_finish(&mut self) -> bool {
        let mut ended = false;
        for tab in self.tabs.tabs_mut() {
            if let Some(ed) = tab.view.editor_mut()
                && ed.problems_resizing.take().is_some()
            {
                ended = true;
            }
        }
        if ended {
            self.schedule_redraw();
        }
        ended
    }

    /// Jumps to row `idx` in the active Problems tray list.
    pub(super) fn editor_problems_row_click(&mut self, idx: usize) {
        let target = self
            .active_tab()
            .and_then(|t| t.view.editor())
            .and_then(|ed| {
                let view = ed.active_view()?;
                let rows = crate::ui::viewer::problems::filtered_rows(view, ed.problems_filter);
                rows.into_iter().nth(idx)
            });
        if let Some(row) = target {
            self.editor_jump_to_diagnostic(&row.diag, row.stale, false);
        }
    }

    /// Navigates cyclically to the next (`forward == true`, `F8`) or previous
    /// (`forward == false`, `Shift+F8`) diagnostic in the active file.
    pub(super) fn editor_jump_problem(&mut self, forward: bool) {
        let (cursor_line, cursor_char_col, mut items) = {
            let Some(view) = self.active_tab().and_then(|t| t.view.file()) else {
                return;
            };
            let (cl, cc) = if let Some(buf) = &view.buffer {
                let line = buf.cursor.line as u32;
                let col = buf.line(buf.cursor.line)
                    [..buf.cursor.byte_col.min(buf.line(buf.cursor.line).len())]
                    .chars()
                    .count() as u32;
                (line, col)
            } else {
                (view.line_at_scroll(view.scroll_line) as u32, 0)
            };
            let items: Vec<(crate::lint::Diagnostic, bool)> = view
                .all_diagnostics()
                .map(|(d, s)| (d.clone(), s))
                .collect();
            (cl, cc, items)
        };

        if items.is_empty() {
            self.push_toast(
                crate::ui::toast::ToastKind::Info,
                "No problems in this file.".to_string(),
            );
            return;
        }

        // Order by document position for intuitive F8 / Shift+F8 stepping.
        items.sort_by_key(|(d, _)| (d.start_line, d.start_col, d.severity));

        let chosen = if forward {
            items
                .iter()
                .find(|(d, _)| (d.start_line, d.start_col) > (cursor_line, cursor_char_col))
                .or_else(|| items.first())
        } else {
            items
                .iter()
                .rev()
                .find(|(d, _)| (d.start_line, d.start_col) < (cursor_line, cursor_char_col))
                .or_else(|| items.last())
        };

        if let Some((diag, stale)) = chosen.cloned() {
            self.editor_jump_to_diagnostic(&diag, stale, true);
        }
    }

    fn editor_jump_to_diagnostic(
        &mut self,
        diag: &crate::lint::Diagnostic,
        stale: bool,
        show_toast: bool,
    ) {
        let mut jumped_tab = None;
        if let Some(tab) = self.active_tab_mut() {
            let tab_id = tab.id.0;
            tab.view.reveal_line(diag.start_line as usize);
            if let Some(view) = tab.view.file_mut() {
                let line_idx = (diag.start_line as usize).min(view.line_count().saturating_sub(1));
                if let Some(buf) = &mut view.buffer {
                    let line_str = buf.line(line_idx);
                    let byte_col = line_str
                        .char_indices()
                        .nth(diag.start_col as usize)
                        .map_or(line_str.len(), |(b, _)| b);
                    buf.set_cursor(
                        crate::files::code_buffer::CursorPos::new(line_idx, byte_col),
                        false,
                    );
                }
                let vis = (view.layout.body.h / view.layout.line_h.max(1.0)).max(1.0);
                let row = view.row_of(line_idx) as f32;
                let target = (row - vis * 0.35).clamp(0.0, view.max_scroll_line());
                view.scroll_line = target;
                jumped_tab = Some(tab_id);
            }
        }
        if let Some(tab_id) = jumped_tab {
            self.ui_state.anims.remove(AnimKey::ViewerScroll(tab_id));
            self.schedule_redraw();
        }
        if show_toast {
            let kind = match diag.severity {
                crate::lint::Severity::Error => crate::ui::toast::ToastKind::Error,
                crate::lint::Severity::Warning | crate::lint::Severity::Info => {
                    crate::ui::toast::ToastKind::Info
                }
            };
            self.push_toast(
                kind,
                crate::ui::viewer::code::format_diagnostic_tooltip(diag, stale),
            );
        }
    }

    /// Manually runs the external CLI linter for the active file (`Editor: Run Linter`
    /// or the Refresh button in the Problems tray).
    pub(super) fn editor_run_linter(&mut self) {
        let path = self
            .active_file_view()
            .filter(|v| v.git_output.is_none() && v.is_loaded())
            .map(|v| v.path.clone());
        if let Some(path) = path {
            self.trigger_cli_lint_for_path(&path);
        }
    }

    /// Launches a CLI linter job on `lint-worker` for all open editor views of `path`.
    fn trigger_cli_lint_for_path(&mut self, path: &std::path::Path) {
        if !self.extension_on(ExtensionId::Linters) {
            return;
        }
        let project_root = self.sidebar.files.tree.as_ref().map(|t| t.root.clone());
        let overrides = self.settings.config.code_editor.linters.clone();
        let suppress = self
            .settings
            .config
            .code_editor
            .lsp
            .suppress_redundant_cli_linters;
        let suppress_tsc =
            suppress && self.lsp_is_language_ready(crate::lsp::protocol::LspLanguage::TypeScript);
        let suppress_cargo =
            suppress && self.lsp_is_language_ready(crate::lsp::protocol::LspLanguage::Rust);
        let mut requests = Vec::new();
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                if view.path == path
                    && view.git_output.is_none()
                    && let Some(doc_id) = view.doc_id
                {
                    self.viewer_request += 1;
                    let request = self.viewer_request;
                    view.cli_lint_request = request;
                    view.cli_linting = true;
                    requests.push(LintRequest::RunCli {
                        request,
                        doc: doc_id,
                        path: view.path.clone(),
                        project_root: project_root.clone(),
                        overrides: overrides.clone(),
                        suppress_tsc,
                        suppress_cargo,
                    });
                }
            }
        }
        if !requests.is_empty() {
            let proxy = &self.proxy;
            let worker = self
                .lint_worker
                .get_or_insert_with(|| LintWorker::spawn(proxy.clone()));
            for req in requests {
                worker.send(req);
            }
            self.schedule_redraw();
        }
    }

    /// Formats the active editable document via stdin/stdout (`Shift+Alt+F`).
    pub(super) fn editor_format_active(&mut self) {
        let Some((pane_id, idx)) = self
            .active_tab()
            .and_then(|t| Some((t.id, t.view.active_file()?)))
        else {
            return;
        };
        let _ = self.start_format_tab(pane_id, idx, false);
    }

    /// Dispatches a `LintRequest::Format` for `(pane_id, index)`.
    /// Returns `true` if a format job was started.
    fn start_format_tab(&mut self, pane_id: TabId, index: usize, then_save: bool) -> bool {
        if !self.extension_on(ExtensionId::Linters) {
            return false;
        }
        let project_root = self.sidebar.files.tree.as_ref().map(|t| t.root.clone());
        let overrides = self.settings.config.code_editor.formatters.clone();
        self.viewer_request += 1;
        let request = self.viewer_request;

        let payload = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .find(|t| t.id == pane_id)
            .and_then(|t| t.view.file_views_mut().get_mut(index))
            .and_then(|view| {
                if !view.is_editable() || view.git_output.is_some() || view.formatting {
                    return None;
                }
                let doc_id = view.doc_id?;
                let buf = view.buffer.as_ref()?;
                if then_save
                    && !buf.is_dirty()
                    && buf.external_state != ExternalFileState::DeletedOnDisk
                {
                    return None;
                }
                let (text_arc, _) = buf.to_arc_text_and_line_starts();
                view.formatting = true;
                view.format_request = request;
                view.format_then_save = then_save;
                Some((doc_id, buf.version, view.path.clone(), text_arc.to_string()))
            });

        let Some((doc, version, path, text)) = payload else {
            return false;
        };
        let proxy = &self.proxy;
        self.lint_worker
            .get_or_insert_with(|| LintWorker::spawn(proxy.clone()))
            .send(LintRequest::Format {
                request,
                doc,
                version,
                path,
                project_root,
                text,
                overrides,
            });
        self.schedule_redraw();
        true
    }

    /// Linters & Formatters turned off: their processes end and what they
    /// found goes away. A file that waited for its format is saved as it is.
    pub(super) fn linters_release(&mut self) {
        if let Some(worker) = &self.lint_worker {
            worker.cancel_all();
        }
        let mut saves = Vec::new();
        for tab in self.tabs.tabs_mut() {
            let pane_id = tab.id;
            for (index, view) in tab.view.file_views_mut().iter_mut().enumerate() {
                view.cli_diagnostics.clear();
                view.cli_diagnostics_stale = false;
                view.cli_linting = false;
                view.formatting = false;
                // An answer on its way is nobody's.
                view.cli_lint_request = 0;
                view.format_request = 0;
                if std::mem::take(&mut view.format_then_save) {
                    saves.push((pane_id, index));
                }
            }
        }
        for (pane_id, index) in saves {
            self.save_editor_tab(pane_id, index);
        }
        self.project_refresh_rows();
    }

    /// `UserEvent::LocalDiagnosticsReady`: applies local syntax diagnostics if
    /// the buffer version still matches.
    /// `UserEvent::FoldRangesReady`: kept when the buffer has not changed
    /// since they were asked for.
    pub(super) fn on_fold_ranges_ready(
        &mut self,
        doc: crate::lint::DocId,
        version: u64,
        ranges: std::sync::Arc<[crate::files::fold::FoldRange]>,
    ) {
        if !self.settings.config.code_editor.folding {
            return;
        }
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.text_views_mut() {
                if view.doc_id == Some(doc)
                    && let Some(lines) = view
                        .buffer
                        .as_ref()
                        .filter(|b| b.version == version)
                        .map(|b| b.line_count())
                {
                    view.folds.set_ranges(std::sync::Arc::clone(&ranges), lines);
                }
            }
        }
        self.schedule_redraw();
    }

    /// `UserEvent::CssVariablesReady`: the colors of the `var()`s.
    pub(super) fn on_css_variables_ready(
        &mut self,
        doc: crate::lint::DocId,
        version: u64,
        variables: &std::sync::Arc<crate::files::colors::CssVariables>,
    ) {
        let mut changed = false;
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.text_views_mut() {
                if view.doc_id == Some(doc)
                    && view.buffer.as_ref().is_some_and(|b| b.version == version)
                {
                    changed |= view.set_css_variables(variables);
                }
            }
        }
        if changed {
            self.schedule_redraw();
        }
    }

    pub(super) fn on_local_diagnostics_ready(
        &mut self,
        doc: crate::lint::DocId,
        version: u64,
        diagnostics: Vec<crate::lint::Diagnostic>,
    ) {
        if !self.settings.config.code_editor.local_validation {
            return;
        }
        let mut updated = false;
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                if view.doc_id == Some(doc) {
                    let cur_ver = view.buffer.as_ref().map_or(0, |b| b.version);
                    if cur_ver == version {
                        view.local_diagnostics = diagnostics.clone();
                        updated = true;
                    }
                }
            }
        }
        if updated {
            self.schedule_redraw();
        }
        self.project_refresh_rows();
    }

    /// `UserEvent::CliDiagnosticsReady`: applies external CLI linter diagnostics
    /// for the latest request of `doc`.
    pub(super) fn on_cli_diagnostics_ready(
        &mut self,
        request: u64,
        doc: crate::lint::DocId,
        _tool: Option<String>,
        diagnostics: Vec<crate::lint::Diagnostic>,
        error: Option<String>,
    ) {
        let mut matched = false;
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                if view.doc_id == Some(doc) && view.cli_lint_request == request {
                    view.cli_linting = false;
                    if error.is_none() {
                        view.cli_diagnostics = crate::lsp::diagnostics::deduplicate_cli_against_lsp(
                            diagnostics.clone(),
                            &view.lsp_diagnostics,
                        );
                        view.cli_diagnostics_stale = false;
                    }
                    matched = true;
                }
            }
        }
        if matched {
            if let Some(err) = error {
                self.push_toast(ToastKind::Warning, format!("Linter: {err}"));
            }
            self.schedule_redraw();
        }
        self.project_refresh_rows();
    }

    /// `UserEvent::DocumentFormatted`: applies formatted text as a single undoable
    /// operation if the buffer version has not changed, and completes any pending
    /// `format_on_save`.
    pub(super) fn on_document_formatted(
        &mut self,
        request: u64,
        doc: crate::lint::DocId,
        version: u64,
        tool: String,
        result: Result<String, String>,
    ) {
        let mut save_target: Option<(TabId, usize)> = None;
        let mut toast: Option<(ToastKind, String)> = None;
        let mut edited_active = false;
        let mut edited_path = None;
        let active_tab_id = self.active_tab().map(|t| t.id);

        for tab in self.tabs.tabs_mut() {
            let pane_id = tab.id;
            let active_idx = tab.view.active_file();
            for (idx, view) in tab.view.file_views_mut().iter_mut().enumerate() {
                if view.doc_id == Some(doc) && view.format_request == request {
                    view.formatting = false;
                    let then_save = std::mem::take(&mut view.format_then_save);
                    if then_save {
                        save_target = Some((pane_id, idx));
                    }
                    let Some(buf) = view.buffer.as_mut() else {
                        break;
                    };
                    if buf.version != version {
                        toast = Some((
                            ToastKind::Info,
                            "Format discarded: document was edited while formatting".to_string(),
                        ));
                        break;
                    }
                    match &result {
                        Ok(formatted) => {
                            if buf.apply_formatted_text(formatted) {
                                edited_path = Some(view.path.clone());
                                view.prev_line_count = buf.line_count();
                                view.highlight.invalidate_from(0, 0, buf.version);
                                view.highlight_due = Some((Instant::now() + HIGHLIGHT_DEBOUNCE, 0));
                                if !view.cli_diagnostics.is_empty() {
                                    view.cli_diagnostics_stale = true;
                                }
                                view.fold_due = Some(Instant::now() + LOCAL_LINT_DEBOUNCE);
                                if self.settings.config.code_editor.local_validation {
                                    view.local_lint_due =
                                        Some(Instant::now() + LOCAL_LINT_DEBOUNCE);
                                }
                                if active_tab_id == Some(pane_id) && Some(idx) == active_idx {
                                    edited_active = true;
                                }
                            }
                            if !then_save && !tool.is_empty() {
                                toast = Some((ToastKind::Info, format!("Formatted with {tool}")));
                            }
                        }
                        Err(msg) => {
                            // On format_on_save, don't block saving when no formatter is installed.
                            if !then_save || !tool.is_empty() {
                                toast = Some((ToastKind::Warning, msg.clone()));
                            }
                        }
                    }
                }
            }
        }

        if edited_active {
            self.ensure_editor_cursor_visible();
        }
        if let Some(path) = edited_path {
            self.share_edits(&path);
        }
        if let Some((kind, msg)) = toast {
            self.push_toast(kind, msg);
        }
        if let Some((pane_id, idx)) = save_target {
            self.save_editor_tab(pane_id, idx);
        }
        self.schedule_redraw();
    }

    /// Immediately applies hot-reloaded `code_editor` lint/validation config changes
    /// without requiring a restart.
    pub(super) fn on_editor_lint_config_changed(&mut self) {
        let local_on = self.settings.config.code_editor.local_validation;
        let completions_on = self.settings.config.code_editor.word_completions;
        let snippets_on = self.settings.config.code_editor.snippets.enabled;
        let folding = self.settings.config.code_editor.folding;
        self.snippet_index = crate::files::snippets::SnippetIndex::build(
            snippets_on,
            &self.settings.config.code_editor.snippets.by_language,
        );
        if let Some(ref mgr) = self.lsp_manager {
            mgr.send(crate::lsp::manager::LspCommand::UpdateConfig(
                self.settings.config.code_editor.lsp.clone(),
            ));
            self.lsp_refresh_strips();
        }
        let mut to_validate = Vec::new();
        for tab in self.tabs.tabs_mut() {
            for view in tab.view.file_views_mut() {
                if !completions_on && !snippets_on {
                    view.completion = None;
                }
                if !folding {
                    view.fold_due = None;
                    view.folds.clear();
                } else if view.folds.ranges().is_empty() && view.doc_id.is_some() {
                    view.fold_due = Some(Instant::now());
                }
                if !local_on {
                    view.local_lint_due = None;
                    view.local_diagnostics.clear();
                } else if view.git_output.is_none()
                    && let Some(doc_id) = view.doc_id
                {
                    let (version, text) = if let Some(buf) = &view.buffer {
                        (buf.version, buf.to_arc_text_and_line_starts().0)
                    } else if let Some(doc) = &view.doc {
                        (0, doc.text.clone())
                    } else {
                        continue;
                    };
                    to_validate.push(LintRequest::ValidateLocal {
                        doc: doc_id,
                        version,
                        path: view.path.clone(),
                        text,
                    });
                }
            }
        }
        if !to_validate.is_empty() {
            let proxy = &self.proxy;
            let worker = self
                .lint_worker
                .get_or_insert_with(|| LintWorker::spawn(proxy.clone()));
            for req in to_validate {
                worker.send(req);
            }
        }
        self.schedule_redraw();
    }

    // -----------------------------------------------------------------------
    // Editor local word-completion popup (SPEC 19)
    // -----------------------------------------------------------------------

    /// Recomputes and updates (or closes) the floating completion popup
    /// (snippets + local words) for the active editable buffer.
    pub(super) fn editor_refresh_completion(&mut self, auto_trigger: bool) {
        let words_on = self.settings.config.code_editor.word_completions;
        if auto_trigger && !self.completes_while_typing() {
            if let Some(view) = self.active_file_view_mut() {
                view.completion = None;
            }
            return;
        }
        let snippet_index = self.snippet_index.clone();
        let mut need_lsp_request = None;
        if let Some(view) = self.active_file_view_mut() {
            if !view.is_editable() {
                view.completion = None;
                view.lsp_completion = None;
                return;
            }
            let Some(buf) = view.buffer.as_ref() else {
                view.completion = None;
                view.lsp_completion = None;
                return;
            };
            if buf.selection().is_some() {
                view.completion = None;
                return;
            }
            // A character the server completes after, just before the cursor.
            let trigger_char = buf
                .line(buf.cursor.line)
                .get(..buf.cursor.byte_col)
                .and_then(|before| before.chars().next_back())
                .filter(|&c| crate::lsp::completion::is_lsp_trigger_char(c))
                .map(|c| c.to_string());
            let opts = crate::ui::viewer::suggest::SuggestOptions {
                snippets: &snippet_index,
                words: words_on,
                asked: !auto_trigger,
            };
            // Typing narrows the server's last list; `Ctrl+Space` always asks
            // for a new one.
            if auto_trigger && trigger_char.is_none() && view.completion_is_cached() {
                view.suggest_with_server(&opts, false);
            } else {
                need_lsp_request = view
                    .suggest_local(&opts)
                    .filter(|(_, enough)| *enough || trigger_char.is_some())
                    .map(|(spot, _)| (trigger_char, spot));
            }
        }
        if let Some((trigger, spot)) = need_lsp_request {
            self.lsp_request_completion(trigger, spot, !auto_trigger);
            if !auto_trigger {
                self.lsp_request_import_fixes();
            }
        } else {
            self.lsp_resolve_selected_completion();
        }
        self.schedule_redraw();
    }

    /// Accepts the currently selected candidate in the editor completion popup.
    pub(super) fn editor_accept_completion(&mut self) {
        let selected = self
            .active_file_view()
            .and_then(|v| v.completion.as_ref())
            .map(|p| p.selected);
        if let Some(idx) = selected {
            self.editor_accept_completion_at(idx);
        }
    }

    /// Accepts candidate `index` from the editor completion popup, replacing the
    /// current prefix (or expanding a snippet with tabstops) in a single undo step.
    pub(super) fn editor_accept_completion_at(&mut self, index: usize) {
        let opts = self.editor_options();
        let request_id = self.lsp_alloc_request_id();
        let Some(view) = self.active_file_view_mut() else {
            return;
        };
        let path = view.path.clone();
        let (accepted, ask) = view.accept_completion(index, opts, request_id, Instant::now());
        if let Some(payload) = ask {
            self.lsp_resolve_completion(path, request_id, payload);
        }
        self.note_accepted(accepted);
    }

    /// Follows up on a row of the completion popup that was accepted.
    pub(super) fn note_accepted(&mut self, accepted: crate::ui::viewer::suggest::Accepted) {
        use crate::ui::viewer::suggest::Accepted;
        match accepted {
            Accepted::Edited(line) => self.note_active_buffer_edited(line),
            Accepted::Waits | Accepted::Nothing => self.schedule_redraw(),
        }
    }

    /// Does not hold an accepted symbol any longer for its `import`: something
    /// else happens, or it takes too long.
    pub(super) fn editor_finish_accept(&mut self) {
        if self
            .active_file_view()
            .is_none_or(|v| v.accept_deadline().is_none())
        {
            return;
        }
        let opts = self.editor_options();
        if let Some(view) = self.active_file_view_mut() {
            let accepted = view.accept_without_import(opts);
            self.note_accepted(accepted);
        }
    }

    /// Whether the focused file tab is a loaded Markdown file (`.md`, `.markdown`, `.mdx`).
    pub(super) fn markdown_file_active(&self) -> bool {
        self.active_tab().is_some_and(|tab| match &tab.view {
            TabView::Diff(diff) => diff.is_markdown() || diff.preview.is_some(),
            view => view
                .file()
                .is_some_and(|v| v.is_markdown() && v.is_loaded()),
        })
    }

    /// The Markdown preview on screen in the focused window.
    pub(super) fn active_markdown(&self) -> Option<&MarkdownPreview> {
        self.active_tab().and_then(|t| t.view.markdown())
    }

    pub(super) fn active_markdown_mut(&mut self) -> Option<&mut MarkdownPreview> {
        self.active_tab_mut().and_then(|t| t.view.markdown_mut())
    }

    /// The same one, on the side of the diff under `pos`.
    fn markdown_at(&mut self, pos: [f32; 2]) -> Option<&mut MarkdownPreview> {
        let view = &mut self.active_tab_mut()?.view;
        if let TabView::Diff(diff) = view {
            diff.preview.as_mut()?.aim(pos);
        }
        view.markdown_mut()
    }

    /// Whether the focused file tab is currently displaying the Markdown preview.
    pub(super) fn markdown_preview_active(&self) -> bool {
        self.active_markdown().is_some()
    }

    /// Opens Live Preview in the integrated browser (or system browser fallback)
    /// when the focused editor tab holds an `.html`/`.htm` file (SPEC 25).
    pub(super) fn html_toggle_preview(&mut self) -> bool {
        if !self.extension_on(ExtensionId::Browser) {
            return false;
        }
        let Some(path) = self
            .active_file_view()
            .filter(|v| v.is_html() && v.is_loaded())
            .map(|v| v.path.clone())
        else {
            return false;
        };
        self.open_html_live_preview(&path);
        true
    }

    /// Toggles the focused Markdown tab between its code editor and rendered
    /// preview (`Ctrl+Shift+V` / «Preview / Code» button, SPEC 24).
    pub(super) fn markdown_toggle_preview(&mut self) -> bool {
        if self.active_tab().is_some_and(|t| t.view.diff().is_some()) {
            return self.diff_toggle_preview();
        }
        let scale = self.effective_ui_scale();
        let mut parse_job: Option<(u64, u64, std::sync::Arc<str>, bool)> = None;
        let mut cancel_doc: Option<u64> = None;
        let mut freed_images = Vec::new();
        {
            let Some(view) = self.active_file_view_mut() else {
                return false;
            };
            if !view.is_markdown() || !view.is_loaded() {
                return false;
            }
            view.search = None;
            view.goto = None;
            view.completion = None;

            if view.showing_markdown() {
                // Preview -> Code: land cursor and scroll on the top visible block's line,
                // and release preview layout caches and GPU textures.
                let target_line = view
                    .markdown
                    .as_ref()
                    .map_or(0, |md| md.top_source_line() as usize);
                if let Some(md) = view.markdown.as_mut() {
                    md.active = false;
                    freed_images = md.release_caches();
                }
                let max_line = view.line_count().saturating_sub(1);
                let line = target_line.min(max_line);
                view.scroll_line = (view.row_of(line) as f32).clamp(0.0, view.max_scroll_line());
                if let Some(buf) = view.buffer.as_mut() {
                    let clamped = line.min(buf.line_count().saturating_sub(1));
                    buf.cursor = crate::files::code_buffer::CursorPos {
                        line: clamped,
                        byte_col: 0,
                    };
                    buf.anchor = None;
                }
                cancel_doc = view.doc_id;
            } else {
                // Code -> Preview: sync to the top visible line and parse live buffer.
                let top_line = view.line_at_scroll(view.scroll_line) as u32;
                let version = view.buffer.as_ref().map_or(0, |b| b.version);
                let is_mdx = crate::markdown::is_mdx_path(&view.path);
                let doc_id = view.doc_id;
                let needs_parse = view
                    .markdown
                    .as_ref()
                    .is_none_or(|md| md.doc.is_none() || md.doc_version != version);
                let text = if needs_parse {
                    if let Some(buf) = &view.buffer {
                        Some(buf.to_arc_text_and_line_starts().0)
                    } else {
                        view.doc.as_ref().map(|d| d.text.clone())
                    }
                } else {
                    None
                };

                let md = view.markdown.get_or_insert_with(Default::default);
                md.active = true;
                md.scroll_to_source_line(top_line, scale);
                if let (Some(doc_id), Some(text)) = (doc_id, text) {
                    md.doc_version = version;
                    parse_job = Some((doc_id, version, text, is_mdx));
                }
            }
        }

        if !freed_images.is_empty()
            && let Some(renderer) = &mut self.renderer
        {
            for id in freed_images {
                renderer.free_image(id);
            }
        }
        if let Some(doc_id) = cancel_doc
            && let Some(mw) = &self.markdown_worker
        {
            mw.cancel(doc_id);
        }
        if let Some((doc_id, version, text, is_mdx)) = parse_job {
            let proxy = &self.proxy;
            self.markdown_worker
                .get_or_insert_with(|| {
                    crate::markdown::worker::MarkdownWorker::spawn(proxy.clone())
                })
                .parse(doc_id, version, text, is_mdx, true);
        }
        self.viewer_dragging = false;
        self.schedule_redraw();
        true
    }

    /// Receives a highlighted fenced code snippet from `highlight-worker` (SPEC 24).
    pub(super) fn on_snippet_highlighted(&mut self, key: u64, lines: Vec<Vec<StyledSpan>>) {
        let mut updated = false;
        for tab in self.tabs.tabs_mut() {
            for md in tab.view.markdowns_mut() {
                updated |= md.set_snippet_highlight(key, lines.clone());
            }
        }
        if updated {
            self.schedule_redraw();
        }
    }

    /// Receives a decoded local or remote image for any Markdown preview (SPEC 24).
    pub(super) fn on_markdown_image_ready(
        &mut self,
        key: crate::markdown::ImageKey,
        result: Result<crate::markdown::MdImage, String>,
    ) {
        let mut updated = false;
        for tab in self.tabs.tabs_mut() {
            for md in tab.view.markdowns_mut() {
                updated |= md.set_image_ready(&key, result.clone());
            }
        }
        if updated {
            self.schedule_redraw();
        }
    }

    /// Receives a rendered Mermaid diagram for any Markdown preview (SPEC 24).
    pub(super) fn on_mermaid_rendered(
        &mut self,
        hash: u64,
        result: Result<crate::media::DecodedImage, String>,
    ) {
        let mut updated = false;
        for tab in self.tabs.tabs_mut() {
            for md in tab.view.markdowns_mut() {
                updated |= md.set_diagram_ready(hash, result.clone());
            }
        }
        if updated {
            self.schedule_redraw();
        }
    }

    /// Dispatches any background work queued by visible Markdown previews
    /// during the frame (fenced code highlights, local images, remote images,
    /// and Mermaid diagrams).
    pub(super) fn dispatch_markdown_requests(&mut self) {
        let mut snippets = Vec::new();
        let mut local_images = Vec::new();
        let mut remote_images = Vec::new();
        let mut diagrams = Vec::new();
        for tab in self.tabs.tabs_mut() {
            for md in tab.view.markdowns_mut() {
                if md.active {
                    snippets.extend(md.take_pending_snippets());
                    local_images.extend(md.take_pending_local_images());
                    remote_images.extend(md.take_pending_remote_images());
                    diagrams.extend(md.take_pending_diagrams());
                }
            }
        }
        if !snippets.is_empty() {
            let proxy = &self.proxy;
            let worker = self
                .highlight_worker
                .get_or_insert_with(|| HighlightWorker::spawn(proxy.clone()));
            for (key, lang, text) in snippets {
                worker.request(HighlightRequest::Snippet { key, lang, text });
            }
        }
        if !local_images.is_empty() {
            let max_side = self
                .renderer
                .as_ref()
                .map_or(4096, crate::renderer::Renderer::max_image_side);
            let proxy = &self.proxy;
            let worker = self.media_worker.get_or_insert_with(|| {
                crate::media::worker::MediaWorker::spawn(proxy.clone(), max_side)
            });
            for (key, path, req_max) in local_images {
                worker.request(crate::media::worker::MediaRequest::DecodeMarkdownImage {
                    key,
                    path,
                    max_side: req_max,
                });
            }
        }
        let allowed = self.settings.config.markdown.remote_images;
        remote_images.retain(|(key, ..)| key.may_load(allowed));
        if !remote_images.is_empty() {
            let proxy = &self.proxy;
            let fetcher = self.md_fetcher.get_or_insert_with(|| {
                crate::markdown::fetch::RemoteImageFetcher::spawn(proxy.clone())
            });
            let mut cached_hits = Vec::new();
            for (key, url, req_max) in remote_images {
                if let Some(hit) = fetcher.fetch_or_cached(url, req_max) {
                    cached_hits.push((key, hit));
                }
            }
            for (key, img) in cached_hits {
                self.on_markdown_image_ready(key, Ok(img));
            }
        }
        if !diagrams.is_empty() && self.settings.config.markdown.mermaid {
            let proxy = &self.proxy;
            let worker = self.mermaid_worker.get_or_insert_with(|| {
                crate::markdown::mermaid::MermaidWorker::spawn(proxy.clone())
            });
            let mut cached_hits = Vec::new();
            for (hash, source, colors, req_max) in diagrams {
                if let Some(hit) = worker.render_or_cached(hash, source, colors, req_max) {
                    cached_hits.push((hash, hit));
                }
            }
            for (hash, img) in cached_hits {
                self.on_mermaid_rendered(hash, Ok(img));
            }
        }
    }

    /// Receives a parsed Markdown document from `markdown-worker` (SPEC 24).
    pub(super) fn on_markdown_parsed(
        &mut self,
        doc: u64,
        document: std::sync::Arc<crate::markdown::MdDocument>,
    ) {
        let scale = self.effective_ui_scale();
        let mut updated = false;
        for tab in self.tabs.tabs_mut() {
            if let TabView::Diff(diff) = &mut tab.view
                && let Some(preview) = &mut diff.preview
                && let Some(side) = preview.side_of(doc, document.version)
            {
                let orphaned = side.set_doc(document.clone(), scale);
                if let Some(renderer) = &mut self.renderer {
                    for id in orphaned {
                        renderer.free_image(id);
                    }
                }
                updated = true;
                continue;
            }
            for view in tab.view.file_views_mut() {
                if view.doc_id != Some(doc) {
                    continue;
                }
                let current_version = view.buffer.as_ref().map_or(0, |b| b.version);
                if document.version < current_version {
                    continue;
                }
                let mut orphaned = Vec::new();
                if let Some(md) = view.markdown.as_mut() {
                    orphaned = md.set_doc(document.clone(), scale);
                    updated = true;
                }
                if !orphaned.is_empty()
                    && let Some(renderer) = &mut self.renderer
                {
                    for id in orphaned {
                        renderer.free_image(id);
                    }
                }
            }
        }
        if updated {
            self.schedule_redraw();
        }
    }

    /// Mouse wheel scrolling inside the Markdown preview (vertical document
    /// scroll, plus horizontal scroll over wide tables).
    fn markdown_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        let scale = self.effective_ui_scale();
        let shift = Mods::from_winit(&self.modifiers).shift();
        let Some(md) = self.markdown_at([x, y]) else {
            return false;
        };
        if !md.body.contains(x, y) {
            return false;
        }
        let (dx, dy) = match delta {
            MouseScrollDelta::LineDelta(dx, dy) => (-dx * 48.0 * scale, -dy * 48.0 * scale),
            MouseScrollDelta::PixelDelta(p) => (-p.x as f32, -p.y as f32),
        };
        let (dx, dy) = if shift && dx == 0.0 {
            (dy, 0.0)
        } else {
            (dx, dy)
        };
        let mut changed = false;
        if dx != 0.0 && md.scroll_table_at(x, y, dx) {
            changed = true;
        }
        if dy != 0.0 {
            md.scroll_by(dy);
            changed = true;
        }
        if changed {
            self.schedule_redraw();
        }
        true
    }

    /// Left mouse press inside the Markdown preview: copies a code block,
    /// toggles `<details>`, arms links for release, or starts/extends selection
    /// (including `Shift+click`, double-click word, triple-click line/paragraph).
    fn markdown_press(&mut self, pos: [f32; 2]) {
        let mut dragging = false;
        let mut copied_code: Option<String> = None;
        let shift = Mods::from_winit(&self.modifiers).shift();
        let now = Instant::now();
        if let Some(md) = self.markdown_at(pos) {
            md.pending_link = None;
            if let Some(code) = md.try_copy_code_at(pos) {
                copied_code = Some(code);
            } else if md.try_toggle_mermaid_at(pos) || md.try_toggle_details_at(pos) {
                self.viewer_dragging = false;
                self.schedule_redraw();
                return;
            } else {
                let clicks = match md.last_click {
                    Some((prev_at, prev_pos, count))
                        if now.saturating_duration_since(prev_at)
                            <= std::time::Duration::from_millis(400)
                            && (pos[0] - prev_pos[0]).hypot(pos[1] - prev_pos[1]) <= 6.0 =>
                    {
                        if count >= 3 { 1 } else { count + 1 }
                    }
                    _ => 1,
                };
                md.last_click = Some((now, pos, clicks));
                if clicks == 1
                    && !shift
                    && let Some(href) = md.link_at(pos)
                {
                    md.pending_link = Some((href, pos));
                }
                if let Some(at) = md.pos_at(pos) {
                    if shift {
                        let anchor = md.selection.map_or(at, |(a, _)| a);
                        md.selection = Some((anchor, at));
                        dragging = true;
                    } else if clicks == 2 {
                        md.selection = md.word_bounds_at(at);
                        dragging = false;
                    } else if clicks >= 3 {
                        md.selection = md.line_or_block_bounds_at(at);
                        dragging = false;
                    } else {
                        md.selection = Some((at, at));
                        dragging = true;
                    }
                } else {
                    md.selection = None;
                    dragging = md.pending_link.is_some();
                }
            }
        }
        if let Some(code) = copied_code {
            self.clipboard.store(ClipboardKind::Clipboard, code);
            self.viewer_dragging = false;
            self.schedule_redraw();
            return;
        }
        self.viewer_dragging = dragging;
        if !matches!(self.prompt, Prompt::None) {
            self.prompt = Prompt::None;
        }
        self.schedule_redraw();
    }

    /// Left mouse release after a press inside the Markdown preview: opens a
    /// pending link only if the pointer did not drag and no text was selected.
    pub(super) fn markdown_release(&mut self, pos: [f32; 2]) {
        let link = self.active_markdown_mut().and_then(|md| {
            let (href, down) = md.pending_link.take()?;
            let moved = (pos[0] - down[0]).hypot(pos[1] - down[1]);
            (moved <= 4.0 && !md.has_selection()).then_some(href)
        });
        if let Some(href) = link {
            self.open_markdown_link(&href);
        }
    }

    /// Follows a link clicked inside the Markdown preview (SPEC 24):
    /// - `http(s)://` opens via SPEC 03/14 (`open_url_in_panel` / system browser).
    /// - `#anchor` scrolls to the matching heading or footnote.
    /// - Relative paths open in a tab (in preview mode when Markdown).
    pub(super) fn open_markdown_link(&mut self, href: &str) {
        let trimmed = href.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            self.open_url_in_panel(trimmed.to_owned());
            return;
        }
        if trimmed.starts_with('#') {
            let scale = self.effective_ui_scale();
            if let Some(md) = self.active_markdown_mut() {
                md.scroll_to_anchor(trimmed, scale);
            }
            self.schedule_redraw();
            return;
        }
        let base_path = self.active_tab().and_then(|t| t.view.path());
        let Some(base_path) = base_path.map(std::path::Path::to_path_buf) else {
            return;
        };
        let Some((target, fragment)) =
            crate::ui::viewer::markdown::resolve_relative_link(&base_path, trimmed)
        else {
            return;
        };
        if !target.exists() {
            return;
        }
        self.open_file(target.clone());
        if crate::markdown::is_markdown_path(&target) {
            let scale = self.effective_ui_scale();
            let mut need_toggle = false;
            if let Some(view) = self.active_file_view_mut() {
                if view.is_loaded() {
                    if view.showing_markdown() {
                        if let (Some(frag), Some(md)) = (fragment, view.markdown.as_mut()) {
                            md.scroll_to_anchor(&frag, scale);
                        }
                    } else {
                        let md = view.markdown.get_or_insert_with(Default::default);
                        md.pending_anchor = fragment;
                        need_toggle = true;
                    }
                } else {
                    let md = view.markdown.get_or_insert_with(Default::default);
                    md.active = true;
                    md.pending_anchor = fragment;
                }
            }
            if need_toggle {
                self.markdown_toggle_preview();
            } else {
                self.schedule_redraw();
            }
        }
    }

    /// Pointer drag while selecting text in the Markdown preview.
    fn markdown_drag(&mut self, pos: [f32; 2]) -> bool {
        let scale = self.effective_ui_scale();
        {
            let Some(md) = self.active_markdown_mut() else {
                return false;
            };
            if let Some((_, down)) = &md.pending_link
                && (pos[0] - down[0]).hypot(pos[1] - down[1]) > 4.0
            {
                md.pending_link = None;
            }
            let body = md.body;
            let step = (24.0 * scale).round();
            if pos[1] < body.y {
                md.scroll_by(-step);
            } else if pos[1] > body.bottom() {
                md.scroll_by(step);
            }
            if let Some(at) = md.pos_at(pos)
                && let Some((_, head)) = &mut md.selection
            {
                *head = at;
            }
        }
        self.schedule_redraw();
        true
    }

    /// Keyboard navigation and selection copy (`Ctrl+C` / `Ctrl+A`) while the
    /// Markdown preview is active.
    fn markdown_key(&mut self, event: &KeyEvent, primary: bool) -> bool {
        if primary {
            match &event.logical_key {
                Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                    if let Some(text) = self.active_markdown().and_then(|md| md.selected_text()) {
                        self.clipboard.store(ClipboardKind::Clipboard, text);
                    }
                    return true;
                }
                Key::Character(c) if c.eq_ignore_ascii_case("a") => {
                    if let Some(md) = self.active_markdown_mut() {
                        md.select_all();
                        self.schedule_redraw();
                    }
                    return true;
                }
                _ => {}
            }
        }
        let scale = self.effective_ui_scale();
        let Some(md) = self.active_markdown_mut() else {
            return false;
        };
        let step = (48.0 * scale).round();
        let page = (md.body.h - step).max(step);
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => md.scroll_by(-step),
            Key::Named(NamedKey::ArrowDown) => md.scroll_by(step),
            Key::Named(NamedKey::PageUp) => md.scroll_by(-page),
            Key::Named(NamedKey::PageDown) => md.scroll_by(page),
            Key::Named(NamedKey::Home) => md.scroll_to(0.0),
            Key::Named(NamedKey::End) => md.scroll_to(f32::MAX),
            Key::Named(NamedKey::Escape) => md.selection = None,
            _ => return true,
        }
        self.schedule_redraw();
        true
    }
}

fn dirty_confirm_copy(names: &[String]) -> (String, String) {
    if names.len() == 1 {
        (
            format!("Save changes to {}?", names[0]),
            "Your changes will be lost if you don't save them.".to_owned(),
        )
    } else {
        let preview = if names.len() <= 4 {
            names.join(", ")
        } else {
            format!("{} and {} more", names[..3].join(", "), names.len() - 3)
        };
        (
            format!("Save changes to {} files?", names.len()),
            format!("Unsaved files: {preview}. Changes will be lost if you don't save them."),
        )
    }
}
