//! The diff view (SPEC 13): inline (one column, old and new line numbers,
//! `+`/`−` in the gutter) or side by side (two columns scrolling together,
//! blank cells where a side has no line). Added and deleted lines get
//! `diff_added_bg`/`diff_deleted_bg`, changed words `diff_*_word`, and the
//! syntax colors on top. Unchanged stretches show as «⋯ N unchanged lines»
//! rows that unfold with a click.

use crate::config::code_theme::ResolvedCodeTheme;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::window::CursorIcon;

use crate::files::diff::{
    DiffMode, DiffModel, DiffRow, DiffRowKind, MediaVersion, MediaVersions, SplitRow, line_text,
};
use crate::files::document::{self, DocId, OpenError};
use crate::media::{MediaKind, MediaSource};
use crate::scm::patch::{HunkAction, HunkRange};

use super::super::design::{LABEL_STRONG, SPACE, WEIGHT_REGULAR};
use super::super::layout::{Rect, rgba};
use super::super::state::{HitRegion, UiState, WidgetId};
use super::super::text::UiFont;
use super::super::widgets::{Interaction, Painter};
use super::code::{
    self, Run, column_of_byte_tab, display_columns_tab, painted_runs_into, resolve_color,
};
use super::diff_edit::unfold_opened;
use super::media::{self, MediaView};
use super::{FileView, HighlightCache, ViewerLayout, ViewerParams, ViewerSearch};

/// How the diff is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffLayout {
    Inline,
    SideBySide,
}

impl DiffLayout {
    pub fn other(self) -> Self {
        match self {
            DiffLayout::Inline => DiffLayout::SideBySide,
            DiffLayout::SideBySide => DiffLayout::Inline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DiffLayout::Inline => "Inline",
            DiffLayout::SideBySide => "Side by side",
        }
    }
}

/// Columns of the font from which «auto» lays the diff side by side.
pub const SIDE_BY_SIDE_COLUMNS: f32 = 160.0;

/// The two versions of an image, SVG or PDF (SPEC 39).
#[derive(Debug, Default)]
pub struct DiffMedia {
    pub old: Option<MediaView>,
    pub new: Option<MediaView>,
    /// Only the name changed.
    renamed: bool,
    /// The side the pointer used last is the old one.
    on_old: bool,
}

impl DiffMedia {
    pub fn sides(&self) -> impl Iterator<Item = &MediaView> {
        self.old.iter().chain(&self.new)
    }

    pub fn sides_mut(&mut self) -> impl Iterator<Item = &mut MediaView> {
        self.old.iter_mut().chain(&mut self.new)
    }

    /// Whether the old version is the one in use.
    pub fn old_active(&self) -> bool {
        self.old.is_some() && (self.on_old || self.new.is_none())
    }

    pub fn active(&self) -> Option<&MediaView> {
        if self.old_active() {
            self.old.as_ref()
        } else {
            self.new.as_ref()
        }
    }

    pub fn active_mut(&mut self) -> Option<&mut MediaView> {
        if self.old_active() {
            self.old.as_mut()
        } else {
            self.new.as_mut()
        }
    }

    /// The side painted under `pos` becomes the one in use.
    pub fn aim(&mut self, pos: [f32; 2], area: Rect) {
        if !area.contains(pos[0], pos[1]) {
            return;
        }
        if let (Some(old), Some(new)) = (&self.old, &self.new) {
            let [old, new] = [old.body, new.body];
            self.on_old = if new.x > old.x {
                pos[0] < new.x
            } else {
                pos[1] < new.y
            };
        }
    }

    fn showing_source(&self) -> bool {
        self.sides().any(|m| m.show_source)
    }
}

/// The diff of a changed file, open in a tab.
#[derive(Debug)]
pub struct DiffView {
    /// Absolute path of the file.
    pub path: PathBuf,
    pub repo_root: PathBuf,
    /// Relative to the repo root (`/` separators).
    pub rel: String,
    pub old_path: Option<String>,
    pub mode: DiffMode,
    pub model: Option<DiffModel>,
    pub error: Option<OpenError>,
    /// The diff in flight (its answer is the one kept).
    pub request: u64,
    /// First visible row (fractional with smooth scrolling: the target).
    /// While the editor draws the new side, it has both scrolls.
    pub(super) scroll_row: f32,
    pub(super) scroll_x: f32,
    /// Stretches opened by the user: lines `from..to` of the old side, which
    /// edits do not move.
    pub expanded_folds: Vec<(u32, u32)>,
    pub search: Option<ViewerSearch>,
    /// Rows with the opened folds unfolded.
    pub rows: Vec<DiffRow>,
    pub split: Vec<SplitRow>,
    /// The layout drawn last frame.
    pub shown: DiffLayout,
    pub layout: ViewerLayout,
    pub hl_old: HighlightCache,
    pub hl_new: HighlightCache,
    /// New-side line (1-based) to show once the diff arrives (from the
    /// file view's «Show diff»).
    pub pending_line: Option<u32>,
    /// Line of each side (from 0) → inline row.
    row_of_old: Vec<u32>,
    row_of_new: Vec<u32>,
    /// Inline row → split row.
    split_of_row: Vec<u32>,
    /// Widest line of either side, in display columns.
    pub(super) max_columns: usize,
    /// Each hunk: its first changed inline row and what it changes.
    pub hunks: Vec<(usize, HunkKind)>,
    /// The hunks on their way to git, in the order they were pressed.
    pub pressed: Vec<PressedHunk>,
    /// Two texts with no file or repository behind them (SPEC 28).
    pub texts: bool,
    /// Both versions of an image, SVG or PDF.
    pub media: Option<Box<DiffMedia>>,
    /// Both versions of a Markdown file, while they show drawn.
    pub preview: Option<Box<super::diff_md::DiffPreview>>,
    /// The values of a `.env` are drawn as dots, on both sides.
    pub hidden_values: bool,
    /// The lines of each side with their values hidden, while they are.
    hidden: Option<HiddenSides>,
    /// Tab width of both sides.
    tab: usize,
    /// In a merge conflict: its hunks are not staged one by one.
    pub conflicted: bool,
    /// The file on disk, in the modes that show it (SPEC 40).
    pub editor: Option<Box<FileView>>,
    /// The editor draws the new side: it has the text of the diff.
    pub live: bool,
    /// The new side has the keyboard.
    pub editing: bool,
    /// It had it: with nothing left to show, the text still does.
    pub was_edited: bool,
    /// When to compute the diff again.
    pub diff_due: Option<Instant>,
    /// The version of the editor's text the diff is of.
    pub(super) model_version: Option<u64>,
    /// When the diff in flight was asked for, and how long the last one took.
    pub asked: Option<Instant>,
    pub took: Duration,
}

/// Both sides of a `.env` with its values hidden.
#[derive(Debug)]
struct HiddenSides {
    old: Vec<String>,
    new: Vec<String>,
}

/// Line `n` (1-based) of a side, as it is drawn.
fn side_line<'a>(
    model: &'a DiffModel,
    hidden: Option<&'a HiddenSides>,
    new_side: bool,
    n: u32,
) -> &'a str {
    match hidden {
        Some(sides) => {
            let lines = if new_side { &sides.new } else { &sides.old };
            let line = (n as usize).checked_sub(1).and_then(|i| lines.get(i));
            line.map_or("", String::as_str)
        }
        None if new_side => model.new_line(n),
        None => model.old_line(n),
    }
}

/// How far a hunk whose button was pressed is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkState {
    /// The text of the file is on its way to the disk.
    Saving,
    Ready,
    /// Operation of this id.
    Sent(u64),
    /// Done: the diffs asked for after this request do not have it.
    Done(u64),
}

/// A hunk whose button was pressed and that the diff still has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressedHunk {
    /// In the diff on screen.
    pub range: HunkRange,
    pub action: HunkAction,
    pub state: HunkState,
    /// [`DiffModel::digest_of`] it.
    digest: u64,
}

/// What a hunk changes (the color of its scrollbar mark).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkKind {
    Added,
    Deleted,
    Mixed,
}

impl DiffView {
    pub fn new(
        path: PathBuf,
        repo_root: PathBuf,
        rel: String,
        old_path: Option<String>,
        mode: DiffMode,
        request: u64,
    ) -> Self {
        use crate::project::env::opens_hidden;
        let old = old_path.as_deref().map(std::path::Path::new);
        let hidden_values = opens_hidden(&path) || old.is_some_and(opens_hidden);
        Self {
            hidden_values,
            hidden: None,
            tab: document::TAB_WIDTH,
            conflicted: false,
            editor: None,
            live: false,
            editing: false,
            was_edited: false,
            diff_due: None,
            model_version: None,
            asked: None,
            took: Duration::ZERO,
            path,
            repo_root,
            rel,
            old_path,
            mode,
            model: None,
            error: None,
            request,
            scroll_row: 0.0,
            scroll_x: 0.0,
            expanded_folds: Vec::new(),
            search: None,
            rows: Vec::new(),
            split: Vec::new(),
            shown: DiffLayout::Inline,
            layout: ViewerLayout::default(),
            hl_old: HighlightCache::default(),
            hl_new: HighlightCache::default(),
            pending_line: None,
            row_of_old: Vec::new(),
            row_of_new: Vec::new(),
            split_of_row: Vec::new(),
            max_columns: 0,
            hunks: Vec::new(),
            pressed: Vec::new(),
            texts: false,
            media: None,
            preview: None,
        }
    }

    /// Whether pictures cover the lines, if it has any.
    pub fn showing_image(&self) -> bool {
        self.media.as_ref().is_some_and(|m| !m.showing_source())
    }

    /// An SVG with both pictures and lines: whether the lines show.
    pub fn drawing_source(&self) -> Option<bool> {
        self.model.as_ref().filter(|m| !m.unchanged())?;
        let media = self.media.as_ref()?;
        media
            .sides()
            .all(|m| m.kind == MediaKind::Svg)
            .then(|| media.showing_source())
    }

    /// The versions that came with the diff, after [`Self::apply`]. Returns
    /// what to decode: a version already shown is not decoded again.
    pub fn apply_media(
        &mut self,
        versions: Option<MediaVersions>,
        mut next: impl FnMut() -> DocId,
    ) -> Vec<(DocId, MediaSource, MediaKind)> {
        let Some(versions) = versions else {
            self.media = None;
            return Vec::new();
        };
        // An SVG with no line diff has only its pictures.
        let show_source = self.model.as_ref().is_some_and(|m| !m.unchanged())
            && self.media.as_ref().is_some_and(|m| m.showing_source());
        let mut media = self.media.take().unwrap_or_default();
        let mut opens = Vec::new();
        let mut side = |old: Option<MediaView>, version: Option<MediaVersion>| {
            let version = version?;
            let same = old
                .as_ref()
                .and_then(|v| v.version.as_ref())
                .is_some_and(|v| (v.digest, v.kind) == (version.digest, version.kind));
            let mut view = match old {
                Some(view) if same => view,
                old => {
                    let doc = next();
                    if !version.lfs {
                        opens.push((doc, version.source.clone(), version.kind));
                    }
                    MediaView::of_version(old, version, doc)
                }
            };
            view.show_source = show_source;
            Some(view)
        };
        media.renamed = versions.renamed;
        media.old = side(media.old.take(), versions.old);
        media.new = side(media.new.take(), versions.new);
        self.media = Some(media);
        opens
    }

    /// The diff of two texts, computed by the caller: no git, no file.
    pub fn from_texts(title: &str, old_label: &str, new_label: &str) -> Self {
        let title = format!("{title} ({old_label} → {new_label})");
        let mut view = Self::new(
            PathBuf::from("response.json"),
            PathBuf::new(),
            title,
            None,
            DiffMode::All,
            0,
        );
        view.texts = true;
        view
    }

    /// Whether the new side cannot be edited.
    pub fn is_read_only(&self) -> bool {
        !self.showing_image() && !(self.shows_file() && self.editor.is_some())
    }

    /// The file shown was deleted.
    pub fn is_deleted(&self) -> bool {
        self.shows_file() && self.model.as_ref().is_some_and(|m| !m.on_disk)
    }

    /// Whether its hunks are staged, unstaged and discarded one by one.
    pub fn has_hunk_buttons(&self) -> bool {
        matches!(self.mode, DiffMode::Unstaged | DiffMode::Staged) && !self.conflicted
    }

    /// The button `action` of the hunk `range` was pressed. `false`: it is
    /// not in the diff, or already was.
    pub fn press_hunk(&mut self, range: HunkRange, action: HunkAction, state: HunkState) -> bool {
        let model = self.model.as_ref();
        let digest = model.and_then(|m| {
            let hunk = m.hunks.iter().find(|h| h.range() == range)?;
            Some(m.digest_of(hunk))
        });
        let Some(digest) = digest.filter(|_| !self.is_pressed(range)) else {
            return false;
        };
        self.pressed.push(PressedHunk {
            range,
            action,
            state,
            digest,
        });
        true
    }

    pub fn is_pressed(&self, range: HunkRange) -> bool {
        self.pressed.iter().any(|p| p.range == range)
    }

    /// The header git has for the pressed hunk `i` when its turn comes.
    pub fn pressed_range(&self, i: usize) -> Option<HunkRange> {
        let before = self.pressed.get(..i)?.iter().map(|p| (p.range, p.action));
        Some(self.pressed.get(i)?.range.after(before))
    }

    /// The diff `request` is in: finds in it the pressed hunks that it still
    /// has. `false`: one that was not sent yet is not there.
    pub fn follow_pressed(&mut self, request: u64) -> bool {
        let (mode, model) = (self.mode, self.model.as_ref());
        let mut all = true;
        self.pressed.retain_mut(|pressed| {
            if matches!(pressed.state, HunkState::Done(at) if request > at) {
                return false;
            }
            let of_mode = match pressed.action {
                HunkAction::Stage | HunkAction::Discard => DiffMode::Unstaged,
                HunkAction::Unstage => DiffMode::Staged,
            };
            // The others before it only move one of its sides.
            let same = |r: HunkRange| {
                r.new_start == pressed.range.new_start || r.old_start == pressed.range.old_start
            };
            let model = model.filter(|_| mode == of_mode);
            let found = model.and_then(|m| {
                let mut hunks = m.hunks.iter();
                hunks.find(|h| same(h.range()) && m.digest_of(h) == pressed.digest)
            });
            match found {
                Some(hunk) => pressed.range = hunk.range(),
                None => all &= !matches!(pressed.state, HunkState::Saving | HunkState::Ready),
            }
            found.is_some()
        });
        all
    }

    /// The header's title: the path, or «old → new» for a rename.
    pub fn title(&self) -> String {
        let title = match &self.old_path {
            Some(old) => format!("{old} → {}", self.rel),
            None => self.rel.clone(),
        };
        match self.mode {
            DiffMode::Stash { index } => format!("{title} (stash@{{{index}}})"),
            DiffMode::Commit { hash } => format!("{title} ({})", hash.short()),
            _ => title,
        }
    }

    /// A diff arrived, of the version `version` of the editor's text
    /// (`None`: of the file on disk). What is on screen stays where it is,
    /// and the opened folds open. `false`: the text is another one by now,
    /// and nothing changed.
    pub fn apply(&mut self, result: Result<DiffModel, OpenError>, version: Option<u64>) -> bool {
        if let Ok(model) = &result
            && !self.fits(&model.new_text, version)
        {
            return false;
        }
        let anchor = self.anchor();
        match result {
            Ok(model) => {
                self.model = Some(model);
                self.error = None;
                self.sync_hidden();
                self.settle_editor();
                self.rebuild();
                self.reveal_cursor();
                if let Some(line) = self.pending_line.take() {
                    let row = self.row_of_new_line(line, self.shown);
                    self.set_scroll(row as f32);
                    self.restore(None);
                } else {
                    self.restore(anchor);
                }
            }
            Err(err) => {
                self.model = None;
                self.settle_editor();
                self.rows.clear();
                self.split.clear();
                self.error = Some(err);
            }
        }
        true
    }

    /// What the lines are drawn as, and how wide they are.
    fn sync_hidden(&mut self) {
        let Some(model) = &self.model else {
            return;
        };
        let hide = |text: &str, starts: &[u32]| {
            let lines = (1..=starts.len() as u32).map(|n| line_text(text, starts, n));
            crate::project::env::hidden_lines(lines)
        };
        self.hidden = self.hidden_values.then(|| HiddenSides {
            old: hide(&model.old_text, &model.old_starts),
            new: hide(&model.new_text, &model.new_starts),
        });
        let widest = |new_side: bool, count: usize| {
            (1..=count as u32)
                .map(|n| side_line(model, self.hidden.as_ref(), new_side, n))
                .map(|line| display_columns_tab(line, self.tab))
                .max()
                .unwrap_or(0)
        };
        self.max_columns =
            widest(false, model.old_starts.len()).max(widest(true, model.new_starts.len()));
    }

    /// Whether either name of the file is a `.env` with real values.
    pub fn holds_values(&self) -> bool {
        use crate::project::env::holds_values;
        let old = self.old_path.as_deref().map(std::path::Path::new);
        !self.texts && (holds_values(&self.path) || old.is_some_and(holds_values))
    }

    /// Shows or hides the values of a `.env`; `false` for any other file.
    pub fn toggle_hidden(&mut self) -> bool {
        if !self.holds_values() {
            return false;
        }
        self.hidden_values = !self.hidden_values;
        if let Some(editor) = &mut self.editor {
            editor.set_hidden(self.hidden_values);
        }
        self.editing &= !self.hidden_values;
        // What was found would tell the values.
        self.search = None;
        self.set_scroll_x(0.0);
        self.sync_hidden();
        self.rebuild();
        true
    }

    /// The text the inline row `i` shows.
    pub fn row_text(&self, i: usize) -> &str {
        let (Some(row), Some(model)) = (self.rows.get(i), &self.model) else {
            return "";
        };
        let hidden = self.hidden.as_ref();
        match (row.kind, row.old_line, row.new_line) {
            (DiffRowKind::Folded { .. }, _, _) => "",
            (DiffRowKind::Deleted, Some(o), _) => side_line(model, hidden, false, o),
            (_, _, Some(n)) => match self.live_editor() {
                Some(editor) => editor.shown_line(n as usize - 1),
                None => side_line(model, hidden, true, n),
            },
            _ => "",
        }
    }

    /// What the search runs on: the text of the inline rows, one per line.
    pub fn search_text(&self) -> (Arc<str>, Arc<[u32]>) {
        let mut text = String::new();
        let mut starts = Vec::with_capacity(self.rows.len());
        for i in 0..self.rows.len() {
            starts.push(text.len() as u32);
            text.push_str(self.row_text(i));
            text.push('\n');
        }
        (Arc::from(text), Arc::from(starts))
    }

    /// Rows of the model with the opened folds unfolded.
    pub fn rebuild(&mut self) {
        let Some(model) = &self.model else {
            self.sync_row_map();
            return;
        };
        let opened = &self.expanded_folds;
        let mut rows = Vec::with_capacity(model.rows_inline.len());
        // Model row → its first row here (folds may have opened).
        let mut moved = Vec::with_capacity(model.rows_inline.len());
        for row in &model.rows_inline {
            moved.push(rows.len());
            unfold_opened(row, opened, &mut rows);
        }
        // Each hunk: its first changed row and what it changes.
        let mut hunks = Vec::with_capacity(model.hunks.len());
        for (k, hunk) in model.hunks.iter().enumerate() {
            let start = moved.get(hunk.first_row as usize).copied().unwrap_or(0);
            let end = model
                .hunks
                .get(k + 1)
                .and_then(|h| moved.get(h.first_row as usize).copied())
                .unwrap_or(rows.len());
            let slice = rows.get(start..end).unwrap_or(&[]);
            let first = slice
                .iter()
                .position(|r| matches!(r.kind, DiffRowKind::Added | DiffRowKind::Deleted))
                .map_or(start, |p| start + p);
            let added = slice.iter().any(|r| r.kind == DiffRowKind::Added);
            let deleted = slice.iter().any(|r| r.kind == DiffRowKind::Deleted);
            let kind = match (added, deleted) {
                (true, false) => HunkKind::Added,
                (false, true) => HunkKind::Deleted,
                _ => HunkKind::Mixed,
            };
            hunks.push((first, kind));
        }
        let mut split = Vec::with_capacity(model.rows_split.len());
        let mut parts = Vec::new();
        for (l, r) in &model.rows_split {
            match l {
                Some(row) if matches!(row.kind, DiffRowKind::Folded { .. }) => {
                    unfold_opened(row, opened, &mut parts);
                    split.extend(parts.drain(..).map(|c| (Some(c.clone()), Some(c))));
                }
                _ => split.push((l.clone(), r.clone())),
            }
        }
        // The row maps; the lines of a fold are in its row.
        let (mut row_of_old, mut row_of_new) = (Vec::new(), Vec::new());
        for (i, row) in rows.iter().enumerate() {
            let lines = match row.kind {
                DiffRowKind::Folded { lines } => lines as usize,
                _ => 1,
            };
            for (line, map) in [
                (row.old_line, &mut row_of_old),
                (row.new_line, &mut row_of_new),
            ] {
                if let Some(line) = line {
                    map.resize((line as usize - 1).max(map.len()), i as u32);
                    map.resize(map.len() + lines, i as u32);
                }
            }
        }
        let mut split_of_row = vec![0u32; rows.len()];
        for (s, (l, r)) in split.iter().enumerate() {
            for (cell, new_side) in [(l, false), (r, true)] {
                let Some(row) = cell else {
                    continue;
                };
                let (line, map) = if new_side {
                    (row.new_line, &row_of_new)
                } else {
                    (row.old_line, &row_of_old)
                };
                if let Some(&i) = line.and_then(|l| map.get(l as usize - 1)) {
                    split_of_row[i as usize] = s as u32;
                }
            }
        }
        self.rows = rows;
        self.split = split;
        self.hunks = hunks;
        self.row_of_old = row_of_old;
        self.row_of_new = row_of_new;
        self.split_of_row = split_of_row;
        self.sync_row_map();
    }

    /// The inline row of `line` (from 1) of a side, or of the fold that
    /// hides it.
    pub(super) fn inline_row(&self, new_side: bool, line: u32) -> Option<usize> {
        let map = if new_side {
            &self.row_of_new
        } else {
            &self.row_of_old
        };
        map.get((line as usize).checked_sub(1)?)
            .map(|&row| row as usize)
    }

    /// The same row in the layout on screen.
    pub(super) fn row_showing(&self, new_side: bool, line: u32) -> Option<usize> {
        self.inline_row(new_side, line)
            .map(|row| self.display_row(row, self.shown))
    }

    /// Opens the fold at display row `row` of the shown layout.
    pub fn expand(&mut self, row: usize) {
        let fold = match self.shown {
            DiffLayout::Inline => self.rows.get(row),
            DiffLayout::SideBySide => self.split.get(row).and_then(|(l, _)| l.as_ref()),
        };
        if let Some(DiffRow {
            kind: DiffRowKind::Folded { lines },
            old_line: Some(line),
            ..
        }) = fold
        {
            self.expanded_folds.push((*line, line + lines));
            self.rebuild();
        }
    }

    pub fn row_count(&self, layout: DiffLayout) -> usize {
        match layout {
            DiffLayout::Inline => self.rows.len(),
            DiffLayout::SideBySide => self.split.len(),
        }
    }

    pub fn max_scroll(&self) -> f32 {
        (self.row_count(self.shown) as f32 - self.layout.visible_lines()).max(0.0)
    }

    pub fn max_scroll_x(&self) -> f32 {
        if self.model.is_none() {
            return 0.0;
        }
        let columns = self.live_editor().map_or(0, |e| e.max_columns);
        let w = (self.max_columns.max(columns) as f32 + 2.0) * self.layout.char_w;
        (w - self.layout.text.w).max(0.0)
    }

    /// Display row of each hunk's first change, in the shown layout.
    pub fn hunk_rows(&self) -> Vec<usize> {
        self.hunks
            .iter()
            .map(|&(row, _)| self.display_row(row, self.shown))
            .collect()
    }

    /// The first and last rows that hunk `k` changes, in the layout drawn.
    fn changed_rows(&self, k: usize) -> Option<(usize, usize)> {
        let from = self.hunks.get(k)?.0;
        let to = self.hunks.get(k + 1).map_or(self.rows.len(), |h| h.0);
        let changed = |r: &DiffRow| matches!(r.kind, DiffRowKind::Added | DiffRowKind::Deleted);
        let last = from + self.rows.get(from..to)?.iter().rposition(changed)?;
        Some(match self.shown {
            DiffLayout::Inline => (from, last),
            DiffLayout::SideBySide => {
                let split = |row: usize| self.split_of_row.get(row).map(|&r| r as usize);
                let rows = (from..=last).filter_map(split);
                (rows.clone().min()?, rows.max()?)
            }
        })
    }

    /// The hunk at the top of the view: the last one starting at most
    /// [`CONTEXT`](crate::files::diff::CONTEXT) rows below the top row.
    pub fn current_hunk(&self) -> Option<usize> {
        let top = self.scroll().floor().max(0.0) as usize + crate::files::diff::CONTEXT;
        let rows = self.hunk_rows();
        let before = rows.iter().take_while(|&&r| r <= top).count();
        (!rows.is_empty()).then(|| before.saturating_sub(1))
    }

    /// «Hunk i / N» (nothing without hunks).
    pub fn hunk_label(&self) -> Option<String> {
        let current = self.current_hunk()?;
        Some(format!("Hunk {} / {}", current + 1, self.hunks.len()))
    }

    /// Where the next (or previous) hunk puts the first row: its first
    /// change with the context above it. `None` past the last (first).
    pub fn hunk_target(&self, forward: bool) -> Option<f32> {
        let rows = self.hunk_rows();
        let top = self.scroll().floor().max(0.0) as usize + crate::files::diff::CONTEXT;
        let row = if forward {
            rows.iter().copied().find(|&r| r > top)?
        } else {
            rows.iter().rev().copied().find(|&r| r < top)?
        };
        Some(row.saturating_sub(crate::files::diff::CONTEXT) as f32)
    }

    /// The inline row shown at split row `s` (its first cell's).
    pub fn inline_of_display(&self, s: usize) -> usize {
        self.split_of_row
            .iter()
            .position(|&r| r as usize >= s)
            .unwrap_or(0)
    }

    /// The display row (of `layout`) of inline row `i`.
    pub fn display_row(&self, i: usize, layout: DiffLayout) -> usize {
        match layout {
            DiffLayout::Inline => i,
            DiffLayout::SideBySide => self.split_of_row.get(i).copied().unwrap_or(0) as usize,
        }
    }

    /// First display row showing new line `line` (or the nearest after
    /// it).
    pub fn row_of_new_line(&self, line: u32, layout: DiffLayout) -> usize {
        let i = self
            .rows
            .iter()
            .position(|r| match (r.kind, r.new_line) {
                (DiffRowKind::Folded { lines }, Some(n)) => n + lines > line,
                (_, Some(n)) => n >= line,
                _ => false,
            })
            .unwrap_or(0);
        self.display_row(i, layout)
    }

    /// New-side line (1-based) at the top of the view: the file view opens
    /// there.
    pub fn top_new_line(&self) -> u32 {
        let first = self.scroll().floor().max(0.0) as usize;
        let new_line = |r: &DiffRow| r.new_line;
        let found = match self.shown {
            DiffLayout::Inline => self.rows.iter().skip(first).find_map(new_line),
            DiffLayout::SideBySide => self
                .split
                .iter()
                .skip(first)
                .find_map(|(_, r)| r.as_ref().and_then(new_line)),
        };
        found.unwrap_or(1)
    }

    /// The old and new lines (1-based) the display rows `range` show, for
    /// highlighting.
    pub fn lines_in(&self, range: std::ops::Range<usize>) -> (Vec<u32>, Vec<u32>) {
        let (mut old, mut new) = (Vec::new(), Vec::new());
        // Each cell paints one side: deleted lines the old, the rest the
        // new (and in the split layout the left context cell the old).
        let mut cell = |row: &DiffRow, left: bool| match row.kind {
            DiffRowKind::Folded { .. } => {}
            DiffRowKind::Deleted => old.extend(row.old_line),
            DiffRowKind::Context if left => old.extend(row.old_line),
            _ => new.extend(row.new_line),
        };
        match self.shown {
            DiffLayout::Inline => {
                for row in self.rows.get(range).unwrap_or(&[]) {
                    cell(row, false);
                }
            }
            DiffLayout::SideBySide => {
                for (l, r) in self.split.get(range).unwrap_or(&[]) {
                    if let Some(l) = l {
                        cell(l, true);
                    }
                    if let Some(r) = r {
                        cell(r, false);
                    }
                }
            }
        }
        (old, new)
    }
}

/// Paints the rows of `view` in `body`.
pub(super) fn render_diff_body(
    p: &mut Painter,
    view: &mut DiffView,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    let Some(model) = view.model.take() else {
        return;
    };
    let search = view.search.take();
    let stale = view.is_stale();
    let hidden = view.hidden.take();
    let tab = usize::from(params.tab_size.clamp(1, 8));
    if std::mem::replace(&mut view.tab, tab) != tab {
        view.sync_hidden();
    }
    let mut editor = view.editor.take_if(|_| view.live);
    let code = params.code;
    p.base(body, rgba(code.colors.background, 1.0), body);
    super::push_text_hit(hits, body);
    let line_h = view.layout.line_h;
    let char_w = view.layout.char_w;
    // In a mosaic window: one line number (the new one, the old one on a
    // deleted line) and a tighter gutter, so the text keeps its room.
    let compact = params.window.is_some();
    let pad = if compact {
        p.s(SPACE[2])
    } else {
        p.s(SPACE[3])
    };
    let digits =
        super::code::gutter_digits(model.old_starts.len().max(model.new_starts.len())) as f32;
    let top = params.top.max(0.0);
    let first = top.floor() as usize;
    let dy = ((top - first as f32) * line_h).round();
    let count = (body.h / line_h).ceil() as usize + 1;
    let scroll_x = editor.as_ref().map_or(view.scroll_x, |e| e.scroll_x);
    let col0 = (scroll_x / char_w).floor() as usize;
    let geo = |cols: usize| Geo {
        line_h,
        char_w,
        scroll_x,
        size: params.font_px / p.scale,
        col0,
        cols,
        shift: scroll_x - col0 as f32 * char_w,
        tab,
    };
    // Where the new side is, and its text in there.
    let (new_side, new_text);
    let mut runs = Vec::new();

    match view.shown {
        DiffLayout::Inline => {
            // old number, new number, sign, text.
            let num_w = (digits * char_w + pad).ceil();
            let sign_w = (char_w * 2.0).ceil();
            let columns = if compact { 1.0 } else { 2.0 };
            let gutter = num_w * columns + sign_w;
            let text = Rect::new(body.x + gutter, body.y, (body.w - gutter).max(0.0), body.h);
            view.layout.text = text;
            (new_side, new_text) = (body, text);
            let geo = geo((text.w / char_w).ceil() as usize + 2);
            for k in 0..count {
                let i = first + k;
                let Some(row) = view.rows.get(i).cloned() else {
                    break;
                };
                let y = body.y + k as f32 * line_h - dy;
                let band = Rect::new(body.x, y, body.w, line_h);
                if let DiffRowKind::Folded { lines } = row.kind {
                    fold_row(p, &code, ui, hits, band, lines, i, body);
                    continue;
                }
                let new_side = row.kind != DiffRowKind::Deleted;
                let cell = Cell {
                    row: &row,
                    new_side,
                    text_x: text.x,
                    numbers: if compact {
                        [
                            (body.x, num_w, row.new_line.or(row.old_line)),
                            (body.x, 0.0, None),
                        ]
                    } else {
                        [
                            (body.x, num_w, row.old_line),
                            (body.x + num_w, num_w, row.new_line),
                        ]
                    },
                    sign_x: body.x + num_w * columns,
                    clip: body,
                    text_clip: text,
                };
                let matches = search.as_ref().map(|s| (s, i as u32));
                let hl = if new_side {
                    &mut view.hl_new
                } else {
                    &mut view.hl_old
                };
                let texts = Texts::of(&model, hidden.as_ref(), editor.as_deref());
                paint_cell(p, &code, hl, &geo, texts, &mut runs, &cell, matches, y);
            }
        }
        DiffLayout::SideBySide => {
            let half = (body.w / 2.0).floor();
            let num_w = (digits * char_w + pad).ceil();
            let sign_w = (char_w * 2.0).ceil();
            let gutter = num_w + sign_w;
            let left = Rect::new(body.x, body.y, half, body.h);
            let right = Rect::new(body.x + half, body.y, body.w - half, body.h);
            let text_l = Rect::new(left.x + gutter, body.y, (left.w - gutter).max(0.0), body.h);
            let text_r = Rect::new(
                right.x + gutter,
                body.y,
                (right.w - gutter).max(0.0),
                body.h,
            );
            view.layout.text = text_l;
            (new_side, new_text) = (right, text_r);
            let geo = geo((text_l.w / char_w).ceil() as usize + 2);
            let line = p.hairline();
            p.rect(
                Rect::new(right.x - line, body.y, line, body.h),
                rgba(code.divider, 1.0),
                None,
                0.0,
                body,
            );
            for k in 0..count {
                let i = first + k;
                let Some((l, r)) = view.split.get(i).cloned() else {
                    break;
                };
                let y = body.y + k as f32 * line_h - dy;
                if let Some(row) = &l
                    && let DiffRowKind::Folded { lines } = row.kind
                {
                    fold_row(
                        p,
                        &code,
                        ui,
                        hits,
                        Rect::new(body.x, y, body.w, line_h),
                        lines,
                        i,
                        body,
                    );
                    continue;
                }
                for (cell_row, side, text_rect, new_side) in
                    [(&l, left, text_l, false), (&r, right, text_r, true)]
                {
                    let Some(row) = cell_row else {
                        // No line on this side: a quiet filler.
                        p.rect(
                            Rect::new(side.x, y, side.w, line_h),
                            rgba(code.colors.foreground, 0.03),
                            None,
                            0.0,
                            side,
                        );
                        continue;
                    };
                    let line_no = if new_side { row.new_line } else { row.old_line };
                    let cell = Cell {
                        row,
                        new_side,
                        text_x: text_rect.x,
                        numbers: [(side.x, num_w, line_no), (side.x, 0.0, None)],
                        sign_x: side.x + num_w,
                        clip: side,
                        text_clip: text_rect,
                    };
                    let matches = search.as_ref().and_then(|s| {
                        let inline = view.inline_row(new_side, line_no?)?;
                        Some((s, inline as u32))
                    });
                    let hl = if new_side {
                        &mut view.hl_new
                    } else {
                        &mut view.hl_old
                    };
                    let texts = Texts::of(&model, hidden.as_ref(), editor.as_deref());
                    paint_cell(p, &code, hl, &geo, texts, &mut runs, &cell, matches, y);
                }
            }
        }
    }
    if let Some(editor) = &mut editor {
        let text = Rect::new(new_text.x, body.y, new_text.w, body.h);
        editor.layout = ViewerLayout {
            body: new_side,
            text,
            ..view.layout
        };
        let searching = search.as_ref().is_some_and(|s| s.focused);
        let frame = code::DiffFrame {
            text,
            editing: view.editing,
            caret: view.editing && !searching,
        };
        code::render_lines(p, editor, params, ui, hits, new_side, Some(frame));
    }
    // Hunk buttons on top of the text (SPEC 17): Unstaged and Staged only.
    if view.has_hunk_buttons() {
        let rows = view.hunk_rows();
        for (k, hunk) in model.hunks.iter().enumerate() {
            if !view.is_pressed(hunk.range()) {
                continue;
            }
            let Some((from, to)) = view.changed_rows(k) else {
                continue;
            };
            let y = |row: usize| body.y + (row as f32 - first as f32) * line_h - dy;
            let rect = Rect::new(body.x, y(from), body.w, y(to + 1) - y(from));
            if !rect.intersect(body).is_empty() {
                p.rect(rect, rgba(p.theme.background, 0.6), None, 0.0, body);
            }
        }
        for (k, row) in rows.into_iter().enumerate() {
            if row < first || row >= first + count {
                continue;
            }
            let y = body.y + (row - first) as f32 * line_h - dy;
            if !model
                .hunks
                .get(k)
                .is_some_and(|h| view.is_pressed(h.range()))
            {
                hunk_buttons(p, ui, hits, view.mode, k, y, line_h, body, stale);
            }
        }
    }
    view.model = Some(model);
    view.search = search;
    view.hidden = hidden;
    if editor.is_some() {
        view.editor = editor;
    }
}

/// Where one line of the diff is painted.
struct Cell<'a> {
    row: &'a DiffRow,
    /// The line comes from the new side.
    new_side: bool,
    text_x: f32,
    /// `(x, width, number)` of the number columns.
    numbers: [(f32, f32, Option<u32>); 2],
    sign_x: f32,
    clip: Rect,
    text_clip: Rect,
}

/// Metrics shared by the cells of a frame.
struct Geo {
    line_h: f32,
    char_w: f32,
    scroll_x: f32,
    size: f32,
    col0: usize,
    cols: usize,
    shift: f32,
    tab: usize,
}

/// Where the lines of both sides come from.
struct Texts<'a> {
    model: &'a DiffModel,
    hidden: Option<&'a HiddenSides>,
    /// Draws the new side itself, over what this file does.
    editor: Option<&'a FileView>,
}

impl<'a> Texts<'a> {
    fn of(
        model: &'a DiffModel,
        hidden: Option<&'a HiddenSides>,
        editor: Option<&'a FileView>,
    ) -> Self {
        Self {
            model,
            hidden,
            editor,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_cell(
    p: &mut Painter,
    code: &ResolvedCodeTheme,
    hl: &mut HighlightCache,
    geo: &Geo,
    texts: Texts,
    runs: &mut Vec<Run>,
    cell: &Cell,
    search: Option<(&ViewerSearch, u32)>,
    y: f32,
) {
    let t = *p.tokens();
    let (line_h, char_w, size) = (geo.line_h, geo.char_w, geo.size);
    let (col0, cols, shift) = (geo.col0, geo.cols, geo.shift);
    let row = cell.row;
    let (bg, word_bg, sign) = match row.kind {
        DiffRowKind::Added => (Some(code.diff_added_bg), code.diff_added_word, "+"),
        DiffRowKind::Deleted => (Some(code.diff_deleted_bg), code.diff_deleted_word, "−"),
        _ => (None, code.diff_added_word, ""),
    };
    let band = Rect::new(cell.clip.x, y, cell.clip.w, line_h);
    if let Some(bg) = bg {
        p.rect(band, rgba(bg, 1.0), None, 0.0, cell.clip);
    }
    let muted = rgba(code.colors.gutter_foreground, 1.0);
    for (x, w, number) in cell.numbers {
        if let Some(n) = number
            && w > 0.0
        {
            let shaped = p.text(
                super::code::format_usize_stack(n as usize, &mut [0; 20]),
                UiFont::Mono,
                size,
                WEIGHT_REGULAR,
                None,
            );
            let nx = x + w - p.s(SPACE[2]) - shaped.width;
            p.emit_centered_y(&shaped, nx, y, line_h, muted, cell.clip);
        }
    }
    if !sign.is_empty() {
        let shaped = p.text(sign, UiFont::Mono, size, WEIGHT_REGULAR, None);
        let color = match row.kind {
            DiffRowKind::Added => rgba(t.git_added, 1.0),
            _ => rgba(t.git_deleted, 1.0),
        };
        p.emit_centered_y(
            &shaped,
            cell.sign_x + char_w * 0.5,
            y,
            line_h,
            color,
            cell.clip,
        );
    }
    let number = if cell.new_side {
        row.new_line
    } else {
        row.old_line
    };
    let Some(n) = number else {
        return;
    };
    let hidden = texts.hidden;
    let editor = texts.editor.filter(|_| cell.new_side);
    let index = n as usize - 1;
    let line = match editor {
        Some(editor) => editor.line_str(index),
        None => side_line(texts.model, hidden, cell.new_side, n),
    };
    // The editor leaves room for the swatches of the colors.
    let column = |byte: u32| {
        let column = column_of_byte_tab(line, byte as usize, geo.tab);
        editor.map_or(column, |e| e.place_of(index, column).1)
    };
    let origin = cell.text_x - geo.scroll_x;
    // The part of a hidden value that changed, and its colors, tell of it.
    let words = if hidden.is_some() { &[] } else { &*row.words };
    for &(a, b) in words {
        let (from, to) = (column(a), column(b));
        let x0 = origin + from as f32 * char_w;
        let w = to.saturating_sub(from).max(1) as f32 * char_w;
        p.rect(
            Rect::new(x0, y, w, line_h),
            rgba(word_bg, 1.0),
            None,
            0.0,
            cell.text_clip,
        );
    }
    if let Some((search, inline)) = search {
        let (base, found) = search.on_line(inline);
        for (k, &(_, a, b)) in found.iter().enumerate() {
            let (from, to) = (column(a), column(b));
            let color = if search.current == Some(base + k) {
                rgba(t.accent, 0.55)
            } else {
                rgba(t.accent_soft, 1.0)
            };
            let x0 = origin + from as f32 * char_w;
            let w = to.saturating_sub(from).max(1) as f32 * char_w;
            p.rect(
                Rect::new(x0, y, w, line_h),
                color,
                None,
                0.0,
                cell.text_clip,
            );
        }
    }
    if editor.is_some() {
        return;
    }
    let spans = match hidden {
        Some(_) => &[],
        None => hl.get(n - 1).unwrap_or(&[]),
    };
    painted_runs_into(line, spans, col0, cols, geo.tab, &[], runs);
    for run in &*runs {
        if run.text.trim_end().is_empty() {
            continue;
        }
        let shaped = p.text(&run.text, UiFont::Mono, size, WEIGHT_REGULAR, None);
        let color = rgba(
            resolve_color(&code.colors.syntax, run.color, code.colors.foreground),
            1.0,
        );
        let x = cell.text_x - shift + (run.col as f32 - col0 as f32) * char_w;
        p.emit_centered_y(&shaped, x, y, line_h, color, cell.text_clip);
    }
}

/// The buttons of hunk `k` on its first changed row (at `y`), right
/// aligned: `Stage` and `Discard` in the Unstaged view, `Unstage` in the
/// Staged one.
#[allow(clippy::too_many_arguments)]
fn hunk_buttons(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    mode: DiffMode,
    k: usize,
    y: f32,
    line_h: f32,
    body: Rect,
    stale: bool,
) {
    let t = *p.tokens();
    let actions: &[(HunkAction, &str)] = match mode {
        DiffMode::Unstaged => &[
            (HunkAction::Stage, "Stage"),
            (HunkAction::Discard, "Discard"),
        ],
        DiffMode::Staged => &[(HunkAction::Unstage, "Unstage")],
        DiffMode::All | DiffMode::Stash { .. } | DiffMode::Commit { .. } => return,
    };
    let style = super::super::design::CAPTION;
    let pad = p.s(SPACE[2]);
    let gap = p.s(SPACE[1]);
    let mut right = body.right() - p.s(super::super::design::SCROLLBAR_W) - p.s(SPACE[3]);
    let h = (line_h - 2.0).max(1.0);
    let radius = p.s(super::super::design::radius_sm());
    for &(action, label) in actions.iter().rev() {
        let shaped = p.styled(label, style, None);
        let w = (shaped.width + pad * 2.0).ceil();
        right -= w;
        let rect = Rect::new(right, y + 1.0, w, h);
        right -= gap;
        let id = WidgetId::DiffHunk(u16::try_from(k).unwrap_or(u16::MAX), action);
        let hovered = !stale && ui.hovered == Some(id);
        let fill = if hovered {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.surface_elevated, 1.0)
        };
        p.rect(rect, fill, Some(rgba(t.border, 1.0)), radius, body);
        let color = if hovered {
            rgba(t.on_accent, 1.0)
        } else {
            p.fg(if stale { 0.4 } else { 0.9 })
        };
        p.emit_centered_y(
            &shaped,
            rect.x + ((rect.w - shaped.width) * 0.5).floor(),
            rect.y,
            rect.h,
            color,
            body,
        );
        hits.push(HitRegion {
            id,
            rect: rect.intersect(body),
            cursor: CursorIcon::Pointer,
            tooltip: Some(match action {
                HunkAction::Stage => "Stage this hunk".to_owned(),
                HunkAction::Unstage => "Unstage this hunk".to_owned(),
                HunkAction::Discard => "Discard this hunk".to_owned(),
            }),
            // Until the diff is of the text on screen.
            enabled: !stale,
        });
    }
}

/// The versions of an image, SVG or PDF, each under its name: next to each
/// other, or one above the other in the inline layout.
pub(super) fn render_media(
    p: &mut Painter,
    view: &mut DiffView,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    let shown = view.shown;
    let Some(media) = view.media.as_deref_mut() else {
        return;
    };
    let t = *p.tokens();
    let line = p.hairline();
    let both = media.old.is_some() && media.new.is_some();
    let (first, second) = match shown {
        _ if !both => (body, body),
        DiffLayout::SideBySide => {
            let half = (body.w * 0.5).floor();
            let x = body.x + half + line;
            (
                Rect::new(body.x, body.y, half, body.h),
                Rect::new(x, body.y, body.right() - x, body.h),
            )
        }
        DiffLayout::Inline => {
            let half = (body.h * 0.5).floor();
            let y = body.y + half + line;
            (
                Rect::new(body.x, body.y, body.w, half),
                Rect::new(body.x, y, body.w, body.bottom() - y),
            )
        }
    };
    p.base(body, rgba(t.surface, 1.0), body);
    let (before, after) = if both {
        ("Before", "After")
    } else if media.renamed {
        ("", "Renamed, same content")
    } else {
        ("Deleted", "Added")
    };
    let after_color = if media.renamed {
        p.theme.foreground
    } else {
        t.git_added
    };
    for (side, area, name, color) in [
        (media.old.as_mut(), first, before, t.git_deleted),
        (media.new.as_mut(), second, after, after_color),
    ] {
        let Some(side) = side else {
            continue;
        };
        let label_h = p.s(24.0).min(area.h);
        let strip = Rect::new(area.x, area.y, area.w, label_h);
        let label = p.styled(name, LABEL_STRONG, None);
        let x = strip.x + p.s(SPACE[4]);
        p.emit_centered_y(&label, x, strip.y, strip.h, rgba(color, 1.0), strip);
        let picture = Rect::new(area.x, strip.bottom(), area.w, area.h - label_h);
        p.base(picture, rgba(p.theme.background, 1.0), picture);
        media::render(p, side, None, ui, hits, picture);
    }
    if both {
        let split = match shown {
            DiffLayout::SideBySide => Rect::new(first.right(), body.y, line, body.h),
            DiffLayout::Inline => Rect::new(body.x, first.bottom(), body.w, line),
        };
        p.with_lines(|p| p.rect(split, rgba(t.border, 1.0), None, 0.0, body));
    }
}

/// Marks of the hunks on the scrollbar's track, at the right of `body`.
pub fn render_hunk_marks(p: &mut Painter, view: &DiffView, body: Rect) {
    let total = view.row_count(view.shown);
    if total == 0 || view.hunks.is_empty() {
        return;
    }
    let t = *p.tokens();
    let w = p.s(super::super::design::SCROLLBAR_W);
    let h = p.s(2.0).max(2.0);
    let x = body.right() - w - p.s(SPACE[1]);
    for (row, (_, kind)) in view.hunk_rows().into_iter().zip(&view.hunks) {
        let y = body.y + (row as f32 / total as f32 * body.h).floor();
        let color = match kind {
            HunkKind::Added => t.git_added,
            HunkKind::Deleted => t.git_deleted,
            HunkKind::Mixed => t.warning,
        };
        p.rect(
            Rect::new(x, y.min(body.bottom() - h), w, h),
            rgba(color, 0.9),
            None,
            0.0,
            body,
        );
    }
}

/// «⋯ N unchanged lines», clickable.
#[allow(clippy::too_many_arguments)]
fn fold_row(
    p: &mut Painter,
    code: &ResolvedCodeTheme,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    band: Rect,
    lines: u32,
    row: usize,
    clip: Rect,
) {
    let id = WidgetId::DiffFold(row as u32);
    p.rect(band, rgba(code.fold_band, 1.0), None, 0.0, clip);
    let overlay = Interaction::of(ui, id).overlay();
    if overlay > 0.0 {
        let tint = rgba(code.colors.foreground, overlay);
        p.rect(band, tint, None, 0.0, clip);
    }
    let label = if lines == 1 {
        "⋯ 1 unchanged line".to_owned()
    } else {
        format!(
            "⋯ {} unchanged lines",
            crate::ui::files::panel::group_thousands(lines as usize)
        )
    };
    let shaped = p.styled(&label, super::super::design::CAPTION, None);
    let muted = rgba(code.fold_text, 1.0);
    p.emit_centered_y(&shaped, band.x + p.s(SPACE[5]), band.y, band.h, muted, clip);
    hits.push(HitRegion {
        id,
        rect: band.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip: None,
        enabled: true,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::diff::compute;
    use crate::media::RasterFormat;

    #[test]
    fn the_values_of_an_env_stay_hidden() {
        let (old, new) = ("A=hunter2\nB=1\n", "A=hunter3 and more\nB=1\nC=hunter2\n");
        let open = |path: &str, old_path: Option<&str>, mode| {
            let mut v = DiffView::new(
                PathBuf::from("/r").join(path),
                PathBuf::from("/r"),
                path.into(),
                old_path.map(str::to_owned),
                mode,
                0,
            );
            v.apply(Ok(compute(mode, old, new)), None);
            v
        };
        let drawn = |v: &DiffView| {
            let model = v.model.as_ref().expect("a model");
            let side = |new_side, count: u32| {
                (1..=count)
                    .map(|n| side_line(model, v.hidden.as_ref(), new_side, n))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let (found, _) = v.search_text();
            format!("{}\n{}\n{found}", side(false, 2), side(true, 3))
        };
        let hash = crate::files::diff::CommitId::new("abcd1234").expect("a hash");
        for mode in [
            DiffMode::All,
            DiffMode::Unstaged,
            DiffMode::Staged,
            DiffMode::Stash { index: 0 },
            DiffMode::Commit { hash },
        ] {
            let mut v = open(".env", None, mode);
            assert!(v.hidden_values && !drawn(&v).contains("hunter"), "{mode:?}");
            assert!(drawn(&v).contains("A=") && v.rows.len() == 4);
            let narrow = v.max_columns;
            v.search = Some(ViewerSearch::default());
            assert!(v.toggle_hidden() && drawn(&v).contains("hunter3"));
            assert!(v.search.is_none() && v.max_columns > narrow);
            assert!(v.toggle_hidden() && !drawn(&v).contains("hunter"));
        }
        // Its old name was a `.env`: so are its old values.
        assert!(open("env.txt", Some(".env"), DiffMode::All).hidden_values);
        let mut plain = open(".env.example", None, DiffMode::All);
        assert!(!plain.toggle_hidden() && drawn(&plain).contains("hunter3"));
    }

    #[test]
    fn a_picture_that_did_not_change_is_not_read_again() {
        let version = |digest| MediaVersion {
            kind: MediaKind::Raster(RasterFormat::Png),
            source: MediaSource::Memory {
                path: "a.png".into(),
                bytes: Arc::from([]),
            },
            digest,
            text: None,
            lfs: false,
        };
        let versions = |old, new| MediaVersions {
            old: Some(version(old)),
            new: Some(version(new)),
            renamed: false,
        };
        let mut docs = 0;
        let mut next = || {
            docs += 1;
            docs
        };
        let mut v = DiffView::new(
            PathBuf::from("/r/a.png"),
            PathBuf::from("/r"),
            "a.png".into(),
            None,
            DiffMode::All,
            0,
        );
        assert_eq!(v.apply_media(Some(versions(1, 2)), &mut next).len(), 2);
        assert!(v.showing_image());
        if let Some(new) = v.media.as_mut().and_then(|m| m.new.as_mut()) {
            new.set_zoom(crate::ui::viewer::media::Zoom::Factor(3.0));
        }
        assert!(v.apply_media(Some(versions(1, 2)), &mut next).is_empty());
        // Saved again: only that side is read, and its zoom stays.
        let opens = v.apply_media(Some(versions(1, 3)), &mut next);
        assert_eq!(opens.iter().map(|o| o.0).collect::<Vec<_>>(), [3]);
        let media = v.media.as_ref().expect("both sides");
        let shown = media.new.as_ref().map(|m| (m.doc, m.scale()));
        assert_eq!(shown, Some((3, 3.0)));
        // A picture has no lines to switch to.
        assert_eq!(v.drawing_source(), None);
        // The keys act on the side under the pointer.
        let media = v.media.as_mut().expect("both sides");
        let area = Rect::new(0.0, 0.0, 200.0, 100.0);
        for (side, x) in media.sides_mut().zip([0.0, 100.0]) {
            side.body = Rect::new(x, 20.0, 100.0, 80.0);
        }
        media.aim([50.0, 50.0], area);
        assert!(media.old_active());
        media.aim([150.0, 50.0], area);
        assert!(!media.old_active());
        assert!(v.apply_media(None, &mut next).is_empty());
        assert!(!v.showing_image());
    }

    fn numbered(n: usize) -> String {
        (1..=n).map(|i| format!("line {i}\n")).collect()
    }

    fn view() -> DiffView {
        let old = numbered(40);
        let new = old
            .replace("line 5\n", "line five\n")
            .replace("line 30\n", "");
        let mut v = DiffView::new(
            PathBuf::from("/r/f.txt"),
            PathBuf::from("/r"),
            "f.txt".into(),
            None,
            DiffMode::All,
            1,
        );
        v.apply(Ok(compute(DiffMode::All, &old, &new)), None);
        v
    }

    #[test]
    fn folds_unfold_and_rows_map_between_layouts() {
        let mut v = view();
        let folded = v.rows.len();
        // fold, 3 ctx, -, +, 3 ctx, fold, 3 ctx, -, 3 ctx, fold
        assert_eq!(folded, 18);
        assert_eq!(v.rows[0].kind, DiffRowKind::Folded { lines: 1 });
        v.expand(0);
        assert_eq!(v.rows.len(), folded);
        assert_eq!(v.rows[0].kind, DiffRowKind::Context);
        assert_eq!(v.expanded_folds, vec![(1, 2)]);
        // The middle fold.
        let mid = v
            .rows
            .iter()
            .position(|r| matches!(r.kind, DiffRowKind::Folded { .. }))
            .unwrap();
        v.expand(mid);
        assert!(v.rows.len() > folded + 10);
        // Side by side: the pair `line 5` / `line five` is one row.
        v.shown = DiffLayout::SideBySide;
        let deleted = v
            .rows
            .iter()
            .position(|r| r.kind == DiffRowKind::Deleted)
            .unwrap();
        let added = deleted + 1;
        assert_eq!(
            v.display_row(deleted, DiffLayout::SideBySide),
            v.display_row(added, DiffLayout::SideBySide)
        );
        // A new diff keeps the opened folds.
        let old = numbered(40);
        v.apply(Ok(compute(DiffMode::All, &old, &old)), None);
        assert_eq!(v.expanded_folds.len(), 2);
    }

    #[test]
    fn lines_and_search_text_follow_the_rows() {
        let mut v = view();
        let (text, starts) = v.search_text();
        assert_eq!(starts.len(), v.rows.len());
        assert!(text.contains("line five\n"));
        // From the file view: line 30 of the new side.
        v.pending_line = Some(7);
        let old = numbered(40);
        v.apply(
            Ok(compute(
                DiffMode::All,
                &old,
                &old.replace("line 5\n", "line five\n"),
            )),
            None,
        );
        let row = v.scroll_row as usize;
        assert_eq!(v.rows[row].new_line, Some(7));
        assert_eq!(v.top_new_line(), 7);
        let (old_lines, new_lines) = v.lines_in(0..v.rows.len());
        assert_eq!(old_lines, vec![5]);
        assert!(new_lines.contains(&5));
    }

    #[test]
    fn hunks_navigate_and_count() {
        let mut v = view();
        v.layout.body = Rect::new(0.0, 0.0, 100.0, 100.0);
        v.layout.line_h = 10.0;
        assert_eq!(v.hunks.len(), 2);
        assert_eq!(v.hunks[0].1, HunkKind::Mixed);
        assert_eq!(v.hunks[1].1, HunkKind::Deleted);
        let rows = v.hunk_rows();
        assert_eq!(rows, vec![4, 13]);
        assert_eq!(v.hunk_label().as_deref(), Some("Hunk 1 / 2"));
        // First to the first hunk, then to the second.
        assert_eq!(v.hunk_target(true), Some(1.0));
        v.scroll_row = 1.0;
        assert_eq!(v.hunk_label().as_deref(), Some("Hunk 1 / 2"));
        let next = v.hunk_target(true).unwrap();
        assert_eq!(next, 10.0);
        v.scroll_row = next;
        assert_eq!(v.hunk_label().as_deref(), Some("Hunk 2 / 2"));
        assert_eq!(v.hunk_target(true), None);
        assert_eq!(v.hunk_target(false), Some(1.0));
        // Opening a fold moves the rows; the hunks follow.
        v.expand(0);
        v.expand(9);
        let rows = v.hunk_rows();
        assert!(rows[1] > 13, "{rows:?}");
        assert_eq!(v.rows[rows[1]].kind, DiffRowKind::Deleted);
    }

    #[test]
    fn titles() {
        let mut v = view();
        assert_eq!(v.title(), "f.txt");
        v.old_path = Some("old.txt".into());
        assert_eq!(v.title(), "old.txt → f.txt");
    }
}
