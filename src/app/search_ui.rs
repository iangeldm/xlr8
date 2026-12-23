//! The project search (SPEC 35): opening it, running it on `search-io`, its
//! keys and clicks. The state lives in the Files section and only while the
//! search is open.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::{App, Prompt};
use crate::bindings::Action;
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::event::UserEvent;
use crate::input::Mods;
use crate::project_search::{self, ProjectSearch, Row, SearchEvent, SearchField, SearchStatus};
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::files::search::SearchWidget;
use crate::ui::sidebar::ToolsTab;
use crate::ui::toast::ToastKind;
use crate::ui::viewer::{TabView, paths_equal};
use crate::ui::widgets::ButtonKind;

impl App {
    /// `find_in_project`: the tools panel on Files › Search with its field
    /// focused, filled with the selection when it is one line.
    pub(super) fn find_in_project(&mut self) {
        let selection = self
            .focused_selection()
            .filter(|text| !text.contains(['\n', '\r']));
        self.open_tools(ToolsTab::Files);
        self.show_project_search(true);
        if let Some(search) = &mut self.sidebar.files.search {
            if let Some(text) = selection {
                search.text.text = text;
                search.text.cursor = search.text.text.len();
            }
            search.field = Some(SearchField::Query);
            search.text.all_selected = true;
        }
    }

    /// Files shows the project search, or its tree again.
    pub(super) fn show_project_search(&mut self, searching: bool) {
        self.sidebar.files.searching = searching;
        if searching {
            if self.sidebar.files.search.is_none() {
                let root = self.search_root().unwrap_or_default();
                self.sidebar.files.search = Some(Box::new(ProjectSearch::new(root)));
            }
            self.sidebar.files.inline_edit = None;
            self.prompt = Prompt::ProjectSearch;
        } else if matches!(self.prompt, Prompt::ProjectSearch) {
            self.prompt = Prompt::FilesTree;
        }
        self.schedule_redraw();
    }

    /// The text selected in the focused window, or in its input editor.
    pub(super) fn focused_selection(&self) -> Option<String> {
        let tab = self.tabs.active()?;
        if matches!(tab.view, TabView::File(_) | TabView::Diff(_)) {
            let buffer = tab.view.file().and_then(|view| view.buffer.as_ref());
            return buffer.and_then(|buffer| buffer.selected_text());
        }
        if !tab.view.is_terminal() {
            return None;
        }
        if let Some(text) = tab.editor.selected_text() {
            return Some(text.to_owned());
        }
        self.selection_text()
    }

    /// Runs the search of the fields, cancelling the one before.
    pub(super) fn run_project_search(&mut self) {
        let root = self.search_root();
        let opts = self.walk_opts();
        self.search_generation += 1;
        let generation = self.search_generation;
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        if let Some(root) = root {
            search.root = root;
        }
        if search.root.as_os_str().is_empty() {
            self.push_toast(ToastKind::Warning, "No folder to search".to_owned());
            return;
        }
        let Some((pattern, cancel)) = search.start(generation) else {
            self.schedule_redraw();
            return;
        };
        let root = search.root.clone();
        let overrides = self.unsaved_texts(&root);
        let Some(search) = &self.sidebar.files.search else {
            return;
        };
        let job = project_search::Run {
            generation,
            pattern,
            root: search.root.clone(),
            opts,
            overrides,
            cancel,
        };
        // The walker threads share it.
        let proxy = Arc::new(Mutex::new(self.proxy.clone()));
        self.search_io.submit(move || {
            project_search::run(&job, &|event| {
                let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = proxy.send_event(UserEvent::ProjectSearch(Box::new(event)));
            });
        });
        self.schedule_redraw();
    }

    pub(super) fn on_search_event(&mut self, event: SearchEvent) {
        let visible = self.project_search_visible();
        let mut reload: Vec<PathBuf> = Vec::new();
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        let changed = match event {
            SearchEvent::Batch { generation, files } => search.on_batch(generation, files),
            SearchEvent::Done {
                generation,
                summary,
            } => {
                search.on_done(generation, summary);
                generation == search.generation
            }
            SearchEvent::Replaced { generation, report } => {
                if generation == search.generation {
                    // The open files that were written are read again.
                    reload = report
                        .written
                        .iter()
                        .filter(|w| !w.unsaved)
                        .filter_map(|w| search.root.join(&w.rel).parent().map(PathBuf::from))
                        .collect();
                    search.on_replaced(*report);
                } else {
                    // A newer search replaced the list: only the undo is kept.
                    search.busy = false;
                    search.undo = (!report.undo.files.is_empty()).then_some(report.undo);
                }
                true
            }
            SearchEvent::Restored { restored } => {
                search.on_restored(&restored);
                true
            }
        };
        if !reload.is_empty() {
            reload.sort();
            reload.dedup();
            self.reload_open_files(&reload);
        }
        if changed && visible {
            self.schedule_redraw();
        }
    }

    /// Whether the search view is on screen.
    pub(super) fn project_search_visible(&self) -> bool {
        self.sidebar.files.searching && self.files_visible()
    }

    pub(super) fn project_search_running(&self) -> bool {
        self.project_search_visible()
            && self
                .sidebar
                .files
                .search
                .as_ref()
                .is_some_and(|s| s.status == SearchStatus::Running)
    }

    /// Frees the search once its panel is closed: the walk stops and the
    /// results are dropped. Switching to the tree or another tab keeps them.
    pub(super) fn release_project_search(&mut self) {
        if self.sidebar.files.search.is_none() || self.tools_visible() || self.explorer_float_open {
            return;
        }
        self.sidebar.files.search = None;
        self.sidebar.files.searching = false;
        if matches!(self.prompt, Prompt::ProjectSearch) {
            self.prompt = Prompt::None;
        }
    }

    pub(super) fn project_search_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        let action = self.bound_action(event);
        let paste = matches!(action, Some(Action::Paste | Action::PasteOrLiteral));
        // The app's own shortcuts still work from here.
        if let Some(action) = action
            && !paste
            && !matches!(action, Action::Copy | Action::CopyOrInterrupt)
            && (mods.ctrl() || mods.super_key())
        {
            self.perform(action, event_loop);
            return;
        }
        let Some(search) = &mut self.sidebar.files.search else {
            self.prompt = Prompt::None;
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => return self.show_project_search(false),
            Key::Named(NamedKey::Tab) => search.cycle_field(mods.shift()),
            _ if paste => {
                if search.field.is_some() {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
                }
            }
            key if search.field.is_none() => match key {
                Key::Named(NamedKey::ArrowUp) if search.selected.unwrap_or(0) == 0 => {
                    search.field = Some(SearchField::Query);
                }
                Key::Named(NamedKey::ArrowUp) => search.move_cursor(-1),
                Key::Named(NamedKey::ArrowDown) => search.move_cursor(1),
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                    let left = matches!(key, Key::Named(NamedKey::ArrowLeft));
                    let row = search.selected.and_then(|i| search.rows.get(i).copied());
                    if let Some(Row::File(f) | Row::Match(f, _)) = row {
                        search.set_folded(f, left);
                    }
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(i) = search.selected {
                        self.project_search_activate(i);
                    }
                }
                _ => {}
            },
            Key::Named(NamedKey::Enter) => self.run_project_search(),
            Key::Named(NamedKey::ArrowDown) if !search.rows.is_empty() => {
                search.field = None;
                search.selected = None;
                search.move_cursor(1);
            }
            Key::Character(c)
                if (mods.ctrl() || mods.super_key())
                    && c.eq_ignore_ascii_case("c")
                    && action.is_some() =>
            {
                if let Some(field) = search.field_mut()
                    && field.all_selected
                {
                    let text = field.text.clone();
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            _ => {
                if let Some(field) = search.field_mut() {
                    // With Ctrl or Cmd the unmodified key: `Ctrl+A`.
                    let key = if mods.ctrl() || mods.super_key() {
                        &base
                    } else {
                        &event.logical_key
                    };
                    field.handle_key(key, event.text.as_deref(), mods);
                }
            }
        }
        self.schedule_redraw();
    }

    /// Pastes the first line into the focused field.
    pub(super) fn project_search_paste(&mut self, line: &str) {
        if let Some(search) = &mut self.sidebar.files.search
            && let Some(field) = search.field_mut()
        {
            field.insert_str(line);
            self.schedule_redraw();
        }
    }

    /// Opens the file of the match and selects it there; an open one is
    /// brought forward.
    pub(super) fn open_match(
        &mut self,
        path: std::path::PathBuf,
        found: &project_search::LineMatch,
    ) {
        let (line, col, len) = (
            found.line as usize,
            found.col as usize,
            (found.range.end - found.range.start) as usize,
        );
        self.open_file(path.clone());
        let loaded = self
            .active_file_view_mut()
            .filter(|view| view.path == path && view.is_loaded());
        if let Some(view) = loaded {
            view.select_match(line, col, len);
            self.schedule_redraw();
        } else {
            self.search_pending_select = Some((path, line, col, len));
        }
    }

    /// The match waiting for the file read by `request`.
    pub(super) fn apply_pending_select(&mut self, request: u64) {
        let Some((path, line, col, len)) = self.search_pending_select.take() else {
            return;
        };
        let view = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .flat_map(|t| t.view.file_views_mut())
            .find(|v| v.request == request);
        match view {
            Some(view) if view.path == path && view.is_loaded() => {
                view.select_match(line, col, len);
            }
            // Another file, or this one failed to load: not for it.
            Some(view) if view.path != path => {
                self.search_pending_select = Some((path, line, col, len))
            }
            _ => {}
        }
    }

    /// The text of the files with unsaved changes under `root`, as it would
    /// be saved, by [`project_search::engine::path_key`].
    fn unsaved_texts(
        &self,
        root: &std::path::Path,
    ) -> std::collections::HashMap<String, Arc<[u8]>> {
        let mut texts = std::collections::HashMap::new();
        for tab in self.tabs.tabs() {
            for view in tab.view.file_views() {
                let Some(buffer) = view.buffer.as_ref().filter(|b| b.is_dirty()) else {
                    continue;
                };
                if view.scratch || view.git_output.is_some() {
                    continue;
                }
                if let Some(rel) = project_search::engine::relative(root, &view.path) {
                    let bytes = buffer.serialize_bytes(false);
                    texts.insert(project_search::engine::path_key(&rel), Arc::from(bytes));
                }
            }
        }
        texts
    }

    /// Writes the replacement of `scope` on `search-io`.
    pub(super) fn replace_in_project(&mut self, scope: project_search::Scope) {
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        if search.busy || search.status == SearchStatus::Running {
            return;
        }
        let mut plan = search.plan(scope);
        if plan.is_empty() {
            return;
        }
        search.busy = true;
        let generation = search.generation;
        // What is open with unsaved changes is replaced in its tab.
        let in_tabs = self.replace_in_buffers(&mut plan);
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        search.carry = Some(in_tabs);
        if plan.is_empty() {
            search.on_replaced(project_search::replace::Report::default());
            self.schedule_redraw();
            return;
        }
        let proxy = self.proxy.clone();
        self.search_io.submit(move || {
            let report = Box::new(project_search::replace::write(plan));
            let event = SearchEvent::Replaced { generation, report };
            let _ = proxy.send_event(UserEvent::ProjectSearch(Box::new(event)));
        });
        self.schedule_redraw();
    }

    /// Replaces the files of `plan` that are open in the editor with unsaved
    /// changes, in their tabs and as one `Ctrl+Z` step; they are not saved.
    /// What is left in `plan` is for the disk.
    fn replace_in_buffers(
        &mut self,
        plan: &mut Vec<project_search::replace::FileEdit>,
    ) -> project_search::replace::Report {
        let mut report = project_search::replace::Report::default();
        let mut disk = Vec::new();
        for file in plan.drain(..) {
            let open = self.tabs.tabs().iter().find_map(|tab| {
                let views = tab.view.file_views();
                let at = views
                    .iter()
                    .position(|v| paths_equal(&v.path, &file.path) && v.git_output.is_none())?;
                let dirty = views[at].buffer.as_ref().is_some_and(|b| b.is_dirty());
                dirty.then_some((tab.id, at))
            });
            let Some((tab, at)) = open else {
                disk.push(file);
                continue;
            };
            match self.replace_in_buffer(tab, at, &file) {
                Ok(written) => report.written.push(written),
                Err(reason) => report.skipped.push((file.rel, reason)),
            }
        }
        *plan = disk;
        report
    }

    fn editor_view_mut(
        &mut self,
        tab: crate::event::TabId,
        at: usize,
    ) -> Option<&mut crate::ui::viewer::FileView> {
        self.tabs
            .get_mut(tab)
            .and_then(|t| t.view.file_views_mut().get_mut(at))
    }

    fn replace_in_buffer(
        &mut self,
        tab: crate::event::TabId,
        at: usize,
        file: &project_search::replace::FileEdit,
    ) -> Result<project_search::replace::Written, String> {
        use project_search::replace;
        let content = self
            .editor_view_mut(tab, at)
            .and_then(|view| view.buffer.as_ref())
            .map(|buffer| buffer.serialize_bytes(false))
            .ok_or_else(|| replace::CHANGED.to_owned())?;
        // Text that changed since the search is left alone.
        if project_search::engine::content_hash(&content) != file.hash {
            return Err(replace::CHANGED.to_owned());
        }
        let edits = replace::build_edits(file, &content);
        let positions = replace::buffer_edits(&content, &edits);
        let before = self.tabs.active_id();
        self.tabs.activate_id(tab);
        // The view being edited, for what follows an edit.
        let mut was_editing = None;
        match self.tabs.get_mut(tab).map(|t| &mut t.view) {
            Some(TabView::File(editor)) => editor.active = at,
            Some(TabView::Diff(diff)) => {
                was_editing = Some(std::mem::replace(&mut diff.editing, true));
            }
            _ => {}
        }
        let edited = self
            .editor_view_mut(tab, at)
            .and_then(|view| view.buffer.as_mut()?.apply_edits_atomic(positions));
        let line = edited.ok_or_else(|| replace::CHANGED.to_owned());
        if let Ok(line) = line {
            self.note_active_buffer_edited(line);
        }
        if let Some(editing) = was_editing
            && let Some(diff) = self.tabs.get_mut(tab).and_then(|t| t.view.diff_mut())
        {
            diff.editing = editing;
        }
        if let Some(before) = before {
            self.tabs.activate_id(before);
        }
        line?;
        let new = self
            .editor_view_mut(tab, at)
            .and_then(|view| view.buffer.as_ref())
            .map(|buffer| buffer.serialize_bytes(false))
            .unwrap_or_default();
        let mut kept = file.kept.clone();
        replace::shift(&mut kept, &edits, &new);
        Ok(replace::Written {
            rel: file.rel.clone(),
            hash: project_search::engine::content_hash(&new),
            replaced: edits.len(),
            kept,
            unsaved: true,
        })
    }

    /// **Replace All** asks first, with the number of changes and files.
    pub(super) fn ask_replace_all(&mut self) {
        let Some(search) = &self.sidebar.files.search else {
            return;
        };
        if !search.can_replace_all() {
            return;
        }
        let (changes, files) = (search.total, search.files.len());
        let results = if changes == 1 { "result" } else { "results" };
        let noun = if files == 1 { "file" } else { "files" };
        self.prompt = Prompt::FilesConfirm(Box::new(ConfirmDialog {
            title: "Replace All?".to_owned(),
            message: Some(format!("Replace {changes} {results} in {files} {noun}?")),
            warning: Some(
                "Undo Replace puts the files back while this search stays open.".to_owned(),
            ),
            buttons: vec![
                DialogButton::new("Replace All", ButtonKind::Primary),
                DialogButton::new("Cancel", ButtonKind::Secondary),
            ],
            cancel: 1,
            dont_ask: None,
            purpose: super::files_ui::FilesConfirm::ReplaceAll,
        }));
        self.schedule_redraw();
    }

    /// **Undo Replace**: the files the last replacement wrote, as they were.
    pub(super) fn undo_project_replace(&mut self) {
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        let Some(undo) = search.undo.take().filter(|_| !search.busy) else {
            return;
        };
        search.busy = true;
        let proxy = self.proxy.clone();
        self.search_io.submit(move || {
            let restored = project_search::replace::restore(undo);
            let event = SearchEvent::Restored { restored };
            let _ = proxy.send_event(UserEvent::ProjectSearch(Box::new(event)));
        });
        self.schedule_redraw();
    }

    /// A click or `Enter` on row `i`: a file folds, a match opens.
    pub(super) fn project_search_activate(&mut self, i: usize) {
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        search.selected = Some(i);
        match search.rows.get(i).copied() {
            Some(Row::File(f)) => {
                let folded = search.files[f as usize].folded;
                search.set_folded(f, !folded);
            }
            Some(Row::Match(f, m)) => {
                let file = &search.files[f as usize];
                let found = file.matches[m as usize].clone();
                let path = search.root.join(&file.path);
                self.open_match(path, &found);
            }
            None => {}
        }
        self.schedule_redraw();
    }

    pub(super) fn project_search_click(&mut self, widget: SearchWidget) {
        match widget {
            SearchWidget::Tree => return self.show_project_search(false),
            SearchWidget::Search => {
                self.show_project_search(true);
                if let Some(search) = &mut self.sidebar.files.search {
                    search.field = Some(SearchField::Query);
                }
                return;
            }
            _ => {}
        }
        self.prompt = Prompt::ProjectSearch;
        let Some(search) = &mut self.sidebar.files.search else {
            return;
        };
        // A changed option searches again, if there were results.
        let mut again = false;
        match widget {
            SearchWidget::Field(field) => {
                search.field = Some(field);
                if let Some(edit) = search.field_mut() {
                    edit.all_selected = false;
                }
            }
            SearchWidget::MatchCase => {
                search.match_case = !search.match_case;
                again = true;
            }
            SearchWidget::WholeWord => {
                search.whole_word = !search.whole_word;
                again = true;
            }
            SearchWidget::Regex => {
                search.regex = !search.regex;
                again = true;
            }
            SearchWidget::ToggleReplace => {
                search.replace = match search.replace {
                    Some(_) => None,
                    None => Some(crate::ui::settings::controls::LineEdit::new("")),
                };
                search.field = Some(match search.replace {
                    Some(_) => SearchField::Replace,
                    None => SearchField::Query,
                });
            }
            SearchWidget::ToggleFilters => {
                search.filters_open = !search.filters_open;
                search.field = Some(if search.filters_open {
                    SearchField::Include
                } else {
                    SearchField::Query
                });
            }
            SearchWidget::Refresh => return self.run_project_search(),
            SearchWidget::Stop => search.stop(),
            SearchWidget::RowReplace(i) => {
                let scope = match search.rows.get(i as usize).copied() {
                    Some(Row::File(f)) => project_search::Scope::File(f),
                    Some(Row::Match(f, m)) => project_search::Scope::Match(f, m),
                    None => return,
                };
                return self.replace_in_project(scope);
            }
            SearchWidget::ReplaceAll => return self.ask_replace_all(),
            SearchWidget::UndoReplace => return self.undo_project_replace(),
            SearchWidget::RowDismiss(i) => match search.rows.get(i as usize).copied() {
                Some(Row::File(f)) => search.dismiss_file(f),
                Some(Row::Match(f, m)) => search.dismiss_match(f, m),
                None => {}
            },
            SearchWidget::Row(i) => {
                search.field = None;
                return self.project_search_activate(i as usize);
            }
            SearchWidget::Tree | SearchWidget::Search => {}
        }
        if again && search.status != SearchStatus::Idle {
            return self.run_project_search();
        }
        self.schedule_redraw();
    }
}
