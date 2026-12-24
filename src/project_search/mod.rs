//! Search and replace across the project (SPEC 35). Nothing here exists until
//! the search is opened.
//!
//! [`ProjectSearch`] is the state of an open search: its fields, its results
//! and the rows they show as. The walk runs on `search-io` ([`run`]).

pub mod engine;
pub mod replace;
pub mod template;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use engine::{FileMatches, LineMatch, MAX_MATCHES, Pattern, QueryError, SearchQuery, Summary};

use crate::api::io::IoHandle;
use crate::files::worker::WalkOpts;
use crate::ui::layout::Rect;
use crate::ui::settings::controls::LineEdit;
use replace::{FileEdit, ReplaceUndo, Report};
use template::Template;

/// The `search-io` thread: it starts with the first search and ends after 5 s
/// without one.
pub fn io() -> IoHandle {
    IoHandle::named("search-io", Duration::from_secs(5))
}

/// What the `search-io` thread answers, tagged with the search it belongs to.
pub enum SearchEvent {
    Batch {
        generation: u64,
        files: Vec<FileMatches>,
    },
    Done {
        generation: u64,
        summary: Summary,
    },
    /// A replacement was written, or refused file by file.
    Replaced {
        generation: u64,
        report: Box<Report>,
    },
    /// **Undo Replace** finished.
    Restored {
        restored: replace::Restored,
    },
}

/// What a replacement covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Everything in the list.
    All,
    File(u32),
    Match(u32, u32),
}

/// Walks finished, cancelled ones too; `--bench workspace` times a cancel
/// with it.
pub static WALKS_ENDED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A search to run.
pub struct Run {
    pub generation: u64,
    pub pattern: Pattern,
    pub root: PathBuf,
    pub opts: WalkOpts,
    /// The text of the files with unsaved changes, by [`engine::path_key`].
    pub overrides: HashMap<String, Arc<[u8]>>,
    pub cancel: Arc<AtomicBool>,
}

/// Runs a search and sends its batches and end to `emit`. A cancelled one
/// sends no end.
pub fn run(job: &Run, emit: &(dyn Fn(SearchEvent) + Sync)) {
    let generation = job.generation;
    if job.cancel.load(Ordering::Relaxed) {
        WALKS_ENDED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let summary = engine::run(
        &job.pattern,
        &job.root,
        job.opts,
        &job.overrides,
        &job.cancel,
        &|files| emit(SearchEvent::Batch { generation, files }),
    );
    WALKS_ENDED.fetch_add(1, Ordering::Relaxed);
    if !job.cancel.load(Ordering::Relaxed) {
        emit(SearchEvent::Done {
            generation,
            summary,
        });
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchStatus {
    /// Nothing searched yet.
    #[default]
    Idle,
    Running,
    Done,
    Stopped,
    /// It ended at [`MAX_MATCHES`].
    Limited,
}

/// A text field of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchField {
    Query,
    Replace,
    Include,
    Exclude,
}

/// A row of the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    File(u32),
    Match(u32, u32),
}

/// An open search.
#[derive(Debug)]
pub struct ProjectSearch {
    pub text: LineEdit,
    /// `None`: the field is folded.
    pub replace: Option<LineEdit>,
    pub include: LineEdit,
    pub exclude: LineEdit,
    /// Whether Include and Exclude show.
    pub filters_open: bool,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// The field with the keyboard; `None`: the results.
    pub field: Option<SearchField>,
    /// The project being searched.
    pub root: PathBuf,
    /// Answers of an older search are dropped.
    pub generation: u64,
    /// What the results were searched with.
    pub searched: Option<SearchQuery>,
    /// The names of the expression's groups, from 0.
    names: Vec<Option<String>>,
    /// What the last replacement wrote, to put it back.
    pub undo: Option<ReplaceUndo>,
    /// A replacement or an undo is running.
    pub busy: bool,
    /// What a replacement already did in the editor's tabs, while the files
    /// are being written.
    pub carry: Option<Report>,
    /// What the last replacement did, line by line.
    pub notices: Vec<String>,
    /// Sorted by path.
    pub files: Vec<FileMatches>,
    pub total: usize,
    pub status: SearchStatus,
    pub skipped_large: usize,
    pub error: Option<QueryError>,
    /// The rows of `files`, folded ones left out.
    pub rows: Vec<Row>,
    /// The row of the keyboard cursor.
    pub selected: Option<usize>,
    pub scroll_y: f32,
    pub max_scroll: f32,
    /// The results of the last frame.
    pub list_rect: Rect,
    /// Row height of the last frame, in physical pixels.
    pub row_h: f32,
    cancel: Arc<AtomicBool>,
}

impl Drop for ProjectSearch {
    fn drop(&mut self) {
        self.stop_walk();
    }
}

fn line_edit(text: &str) -> LineEdit {
    let mut edit = LineEdit::new(text);
    edit.all_selected = false;
    edit
}

impl ProjectSearch {
    pub fn new(root: PathBuf) -> Self {
        Self {
            text: line_edit(""),
            replace: None,
            include: line_edit(""),
            exclude: line_edit(""),
            filters_open: false,
            match_case: false,
            whole_word: false,
            regex: false,
            field: Some(SearchField::Query),
            root,
            generation: 0,
            searched: None,
            names: Vec::new(),
            undo: None,
            busy: false,
            carry: None,
            notices: Vec::new(),
            files: Vec::new(),
            total: 0,
            status: SearchStatus::Idle,
            skipped_large: 0,
            error: None,
            rows: Vec::new(),
            selected: None,
            scroll_y: 0.0,
            max_scroll: 0.0,
            list_rect: Rect::default(),
            row_h: 0.0,
            cancel: Arc::default(),
        }
    }

    pub fn query(&self) -> SearchQuery {
        SearchQuery {
            text: self.text.text.clone(),
            match_case: self.match_case,
            whole_word: self.whole_word,
            regex: self.regex,
            include: self.include.text.clone(),
            exclude: self.exclude.text.clone(),
        }
    }

    pub fn field_mut(&mut self) -> Option<&mut LineEdit> {
        match self.field? {
            SearchField::Query => Some(&mut self.text),
            SearchField::Replace => self.replace.as_mut(),
            SearchField::Include => Some(&mut self.include),
            SearchField::Exclude => Some(&mut self.exclude),
        }
    }

    /// The fields that show, in `Tab` order.
    pub fn visible_fields(&self) -> Vec<SearchField> {
        let mut fields = vec![SearchField::Query];
        if self.replace.is_some() {
            fields.push(SearchField::Replace);
        }
        if self.filters_open {
            fields.extend([SearchField::Include, SearchField::Exclude]);
        }
        fields
    }

    /// Moves the keyboard to the next field (`back`: the previous one).
    pub fn cycle_field(&mut self, back: bool) {
        let fields = self.visible_fields();
        let at = self.field.and_then(|f| fields.iter().position(|&x| x == f));
        let next = match at {
            Some(i) if back => (i + fields.len() - 1) % fields.len(),
            Some(i) => (i + 1) % fields.len(),
            None => 0,
        };
        self.field = Some(fields[next]);
    }

    fn stop_walk(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Drops the results and cancels the walk that finds them; the new
    /// search's generation and cancel flag. `None`: the field is empty or a
    /// field is not valid, and nothing runs.
    pub fn start(&mut self, generation: u64) -> Option<(Pattern, Arc<AtomicBool>)> {
        let query = self.query();
        self.error = None;
        if query.text.is_empty() {
            return None;
        }
        let pattern = match engine::compile(&query) {
            Ok(pattern) => pattern,
            Err(err) => {
                if !matches!(err, QueryError::Pattern(_)) {
                    self.filters_open = true;
                }
                self.error = Some(err);
                return None;
            }
        };
        self.stop_walk();
        self.cancel = Arc::default();
        self.generation = generation;
        self.searched = Some(query);
        self.notices.clear();
        self.names = pattern
            .regex
            .capture_names()
            .map(|name| name.map(str::to_owned))
            .collect();
        self.files = Vec::new();
        self.rows = Vec::new();
        self.total = 0;
        self.skipped_large = 0;
        self.selected = None;
        self.scroll_y = 0.0;
        self.status = SearchStatus::Running;
        Some((pattern, Arc::clone(&self.cancel)))
    }

    /// How a match becomes its new text, with the field's text and the
    /// options the results were searched with. `None`: Replace is folded.
    pub fn template(&self) -> Option<Template> {
        let replace = self.replace.as_ref()?;
        Some(Template {
            text: replace.text.clone(),
            regex: self.searched.as_ref().is_some_and(|q| q.regex),
            names: self.names.clone(),
        })
    }

    /// Whether **Replace All** is available: not while searching, and not
    /// after the cap, where the list is only part of what matches.
    pub fn can_replace_all(&self) -> bool {
        self.replace.is_some()
            && !self.busy
            && self.total > 0
            && matches!(self.status, SearchStatus::Done | SearchStatus::Stopped)
    }

    /// The files to write for `scope`, with the matches that stay.
    pub fn plan(&self, scope: Scope) -> Vec<FileEdit> {
        let Some(template) = self.template() else {
            return Vec::new();
        };
        let mut plan = Vec::new();
        for (f, file) in self.files.iter().enumerate() {
            let chosen = |m: usize| match scope {
                Scope::All => true,
                Scope::File(file) => file as usize == f,
                Scope::Match(file, found) => file as usize == f && found as usize == m,
            };
            let (replace, kept): (Vec<_>, Vec<_>) = file
                .matches
                .iter()
                .enumerate()
                .partition(|(m, _)| chosen(*m));
            if replace.is_empty() {
                continue;
            }
            plan.push(FileEdit {
                path: self.root.join(&file.path),
                rel: file.path.clone(),
                hash: file.hash,
                replace: replace
                    .into_iter()
                    .map(|(_, m)| (m.range.clone(), m.groups.clone()))
                    .collect(),
                template: template.clone(),
                kept: kept.into_iter().map(|(_, m)| m.clone()).collect(),
            });
        }
        plan
    }

    /// What a replacement wrote: the files leave the list or keep the
    /// matches that were left, moved, and the rest is told.
    pub fn on_replaced(&mut self, mut report: Report) {
        self.busy = false;
        if let Some(mut tabs) = self.carry.take() {
            tabs.written.append(&mut report.written);
            tabs.skipped.append(&mut report.skipped);
            tabs.undo.files.append(&mut report.undo.files);
            report = tabs;
        }
        let replaced: usize = report.written.iter().map(|w| w.replaced).sum();
        let files = report.written.len();
        self.keeping_view(|search| {
            for written in &report.written {
                let Ok(at) = search.files.binary_search_by(|f| f.path.cmp(&written.rel)) else {
                    continue;
                };
                if written.kept.is_empty() {
                    search.files.remove(at);
                } else {
                    search.files[at].matches = written.kept.clone();
                    search.files[at].hash = written.hash;
                }
            }
            search.total = search.files.iter().map(|f| f.matches.len()).sum();
        });
        self.notices.clear();
        if files > 0 {
            let results = if replaced == 1 { "result" } else { "results" };
            let noun = if files == 1 { "file" } else { "files" };
            self.notices
                .push(format!("Replaced {replaced} {results} in {files} {noun}"));
            let unsaved = report.written.iter().filter(|w| w.unsaved).count();
            if unsaved > 0 {
                let noun = if unsaved == 1 { "file is" } else { "files are" };
                self.notices.push(format!(
                    "{unsaved} {noun} open with unsaved changes: Ctrl+Z undoes it"
                ));
            }
            if !report.undo.files.is_empty() {
                self.undo = Some(report.undo);
            }
        }
        self.skipped_notice(&report.skipped);
    }

    /// What **Undo Replace** did.
    pub fn on_restored(&mut self, restored: &replace::Restored) {
        self.busy = false;
        self.undo = None;
        self.notices.clear();
        let noun = if restored.files == 1 { "file" } else { "files" };
        self.notices
            .push(format!("Put back {} {noun}", restored.files));
        self.skipped_notice(&restored.skipped);
    }

    /// «N skipped» and the first reasons.
    fn skipped_notice(&mut self, skipped: &[(String, String)]) {
        if skipped.is_empty() {
            return;
        }
        self.notices.push(format!("{} skipped", skipped.len()));
        for (name, reason) in skipped.iter().take(4) {
            self.notices.push(format!("{name}: {reason}"));
        }
        if skipped.len() > 4 {
            self.notices
                .push(format!("…and {} more", skipped.len() - 4));
        }
    }

    /// The `×` of a match: it leaves the list and is not replaced.
    pub fn dismiss_match(&mut self, file: u32, found: u32) {
        self.keeping_view(|search| {
            let Some(entry) = search.files.get_mut(file as usize) else {
                return;
            };
            if (found as usize) < entry.matches.len() {
                entry.matches.remove(found as usize);
                search.total = search.total.saturating_sub(1);
            }
            if entry.matches.is_empty() {
                search.files.remove(file as usize);
            }
        });
    }

    /// The `×` of a file.
    pub fn dismiss_file(&mut self, file: u32) {
        self.keeping_view(|search| {
            if (file as usize) < search.files.len() {
                let gone = search.files.remove(file as usize);
                search.total = search.total.saturating_sub(gone.matches.len());
            }
        });
    }

    /// The **Stop** button.
    pub fn stop(&mut self) {
        if self.status == SearchStatus::Running {
            self.stop_walk();
            self.status = SearchStatus::Stopped;
        }
    }

    pub fn on_done(&mut self, generation: u64, summary: Summary) {
        if generation != self.generation || self.status != SearchStatus::Running {
            return;
        }
        self.skipped_large = summary.skipped_large;
        self.status = if summary.limited {
            SearchStatus::Limited
        } else {
            SearchStatus::Done
        };
    }

    /// Merges a batch in path order; the first row in view does not move.
    /// Whether it changed anything.
    pub fn on_batch(&mut self, generation: u64, files: Vec<FileMatches>) -> bool {
        if generation != self.generation
            || !matches!(
                self.status,
                SearchStatus::Running | SearchStatus::Limited | SearchStatus::Done
            )
        {
            return false;
        }
        self.keeping_view(|search| {
            for file in files {
                search.total += file.matches.len();
                match search.files.binary_search_by(|f| f.path.cmp(&file.path)) {
                    Ok(i) => search.files[i] = file,
                    Err(i) => search.files.insert(i, file),
                }
            }
        });
        true
    }

    /// What `row` shows, to find it again after the list changes.
    fn row_key(&self, row: Row) -> (String, Option<u32>) {
        match row {
            Row::File(f) => (self.files[f as usize].path.clone(), None),
            Row::Match(f, m) => {
                let file = &self.files[f as usize];
                (
                    file.path.clone(),
                    Some(file.matches[m as usize].range.start),
                )
            }
        }
    }

    fn row_of(&self, key: &(String, Option<u32>)) -> Option<usize> {
        self.rows.iter().position(|&row| self.row_key(row) == *key)
    }

    /// Runs `change` on the results and rebuilds the rows, keeping the first
    /// row in view and the cursor on what they were on.
    pub fn keeping_view(&mut self, change: impl FnOnce(&mut Self)) {
        let h = self.row_h.max(1.0);
        // At the top of the list it stays at the top.
        let top = (self.scroll_y > 0.0)
            .then_some((self.scroll_y / h) as usize)
            .and_then(|i| self.rows.get(i).map(|&row| (i, self.row_key(row))));
        let cursor = self
            .selected
            .and_then(|i| self.rows.get(i).map(|&row| self.row_key(row)));
        change(self);
        self.rebuild_rows();
        if let Some((old, key)) = top
            && let Some(new) = self.row_of(&key)
        {
            self.scroll_y += (new as f32 - old as f32) * h;
        }
        if let Some(key) = cursor {
            self.selected = self.row_of(&key).or_else(|| {
                let last = self.rows.len().checked_sub(1)?;
                Some(self.selected.unwrap_or(0).min(last))
            });
        }
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (f, file) in self.files.iter().enumerate() {
            let f = u32::try_from(f).unwrap_or(u32::MAX);
            self.rows.push(Row::File(f));
            if !file.folded {
                let n = u32::try_from(file.matches.len()).unwrap_or(u32::MAX);
                self.rows.extend((0..n).map(|m| Row::Match(f, m)));
            }
        }
    }

    /// Folds or unfolds the file of `row`.
    pub fn set_folded(&mut self, file: u32, folded: bool) {
        self.keeping_view(|search| {
            if let Some(f) = search.files.get_mut(file as usize) {
                f.folded = folded;
            }
        });
        // The cursor goes to the header of a file it folded away.
        if folded && let Some(i) = self.rows.iter().position(|&r| r == Row::File(file)) {
            self.selected = Some(i);
        }
    }

    /// Moves the cursor by `delta` rows and scrolls it into view.
    pub fn move_cursor(&mut self, delta: isize) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let next = match self.selected {
            Some(i) => i.saturating_add_signed(delta).min(last),
            None => 0,
        };
        self.selected = Some(next);
        self.ensure_visible(next);
    }

    fn ensure_visible(&mut self, row: usize) {
        let top = row as f32 * self.row_h;
        let view = self.list_rect.h;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if top + self.row_h > self.scroll_y + view {
            self.scroll_y = (top + self.row_h - view).max(0.0);
        }
    }

    pub fn scroll_by(&mut self, delta_px: f32) -> bool {
        let next = (self.scroll_y + delta_px).clamp(0.0, self.max_scroll);
        let changed = next != self.scroll_y;
        self.scroll_y = next;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, matches: u32) -> FileMatches {
        FileMatches {
            path: path.to_owned(),
            hash: 0,
            matches: (0..matches)
                .map(|i| LineMatch {
                    line: i + 1,
                    col: 0,
                    range: i..i + 1,
                    text: "x".into(),
                    highlight: 0..1,
                    groups: Box::default(),
                })
                .collect(),
            folded: false,
        }
    }

    fn running() -> ProjectSearch {
        let mut search = ProjectSearch::new(PathBuf::from("."));
        search.text = line_edit("x");
        assert!(search.start(1).is_some());
        search.row_h = 10.0;
        search.list_rect = Rect::new(0.0, 0.0, 100.0, 30.0);
        search
    }

    #[test]
    fn batches_sort_by_path_and_keep_the_first_row_in_view() {
        let mut search = running();
        search.on_batch(1, vec![file("m.rs", 3)]);
        search.scroll_y = 20.0;
        search.selected = Some(3);
        search.on_batch(1, vec![file("z.rs", 1), file("a.rs", 2)]);
        assert_eq!(
            search
                .files
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            ["a.rs", "m.rs", "z.rs"]
        );
        assert_eq!(search.total, 6);
        assert_eq!(search.scroll_y, 50.0);
        assert_eq!(search.selected, Some(6));
    }

    #[test]
    fn old_and_stopped_searches_are_ignored() {
        let mut search = running();
        assert!(!search.on_batch(0, vec![file("a", 1)]));
        search.stop();
        assert!(!search.on_batch(1, vec![file("a", 1)]));
        search.on_done(1, Summary::default());
        assert_eq!(search.status, SearchStatus::Stopped);
    }

    #[test]
    fn folding_hides_matches_and_dropping_cancels() {
        let mut search = running();
        search.on_batch(1, vec![file("a", 3)]);
        search.selected = Some(2);
        search.set_folded(0, true);
        assert_eq!(search.rows, [Row::File(0)]);
        assert_eq!(search.selected, Some(0));
        let cancel = Arc::clone(&search.cancel);
        drop(search);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn dismissing_takes_matches_and_files_out_of_the_list() {
        let mut search = running();
        search.on_batch(1, vec![file("a", 2), file("b", 1)]);
        search.dismiss_match(0, 0);
        assert_eq!((search.total, search.files[0].matches.len()), (2, 1));
        search.dismiss_match(1, 0);
        assert_eq!(search.files.len(), 1, "a file without matches goes");
        search.dismiss_file(0);
        assert_eq!((search.total, search.rows.len()), (0, 0));
    }

    #[test]
    fn the_template_follows_the_searched_options() {
        let mut search = running();
        assert!(search.template().is_none());
        search.replace = Some(line_edit("$1"));
        assert!(!search.template().expect("template").regex);
        search.regex = true;
        search.text = line_edit("(x)");
        assert!(search.start(2).is_some());
        let template = search.template().expect("template");
        assert!(template.regex);
        assert_eq!(template.names.len(), 2);
    }

    #[test]
    fn an_empty_or_bad_query_does_not_run() {
        let mut search = ProjectSearch::new(PathBuf::from("."));
        assert!(search.start(1).is_none());
        search.text = line_edit("(");
        search.regex = true;
        assert!(search.start(2).is_none());
        assert!(matches!(search.error, Some(QueryError::Pattern(_))));
        assert_eq!(search.status, SearchStatus::Idle);
    }
}

#[cfg(test)]
mod closed_tests {
    #[test]
    fn a_closed_search_holds_nothing() {
        let files = crate::ui::files::panel::FilesPanel::default();
        assert!(files.search.is_none() && !files.searching);
    }
}
