//! The per-tab view that replaces the terminal grid (SPEC 13): the read-only
//! code viewer and the diff view, with their shared header.
//!
//! A [`Tab`](crate::tabs::Tab) keeps its own [`TabView`]. While it is not
//! [`TabView::Terminal`] the view covers the terminal area (the input
//! editor hides), the session keeps running behind it and the PTY keeps its
//! size: closing the view shows the grid with whatever arrived meanwhile.

pub mod code;
pub mod color_popup;
pub(crate) use code::render_code;
pub mod complete;
pub mod details;
pub mod diff;
pub mod diff_edit;
pub mod diff_md;
pub mod markdown;
mod md_layout;
pub mod media;
pub mod pdf;
pub mod pdf_text;
pub mod problems;
pub mod suggest;
pub mod swatches;

use crate::extensions::{ExtensionId, ExtensionSet};
use crate::ui::api::window::ApiWindow;
#[cfg(feature = "sql")]
use crate::ui::sql::window::SqlWindow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use winit::window::CursorIcon;

use crate::config::code_theme::ResolvedCodeTheme;
use crate::config::theme::Theme;
use crate::event::TabId;
use crate::files::code_buffer::{CodeBuffer, CursorPos, ExternalFileState, LineEnding, SharedEdit};
use crate::files::document::{self, DocId, Document, OpenError};
use crate::files::highlight::SyntaxColor;
use crate::files::highlight::{LINE_CACHE, StyledSpan};
use crate::files::tree::GitBadge;
use crate::renderer::Renderer;

use super::design::{
    self, CAPTION, ICON_MD, ICON_SM, LABEL, LABEL_STRONG, MONO, SPACE, TypeStyle, metric_control_h,
    metric_row_compact_h, metric_titlebar_h, radius_md, radius_sm,
};
use super::files::file_icons::file_icon;
use super::files::panel::badge_color;
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::{ShapedText, TextCache};
use super::widgets::{self, ButtonKind, EditView, Painter};
use crate::files::diff::DiffMode;
use crate::media::{MediaKind, SNIFF_BYTES};
pub use diff::{DiffLayout, DiffView};
use media::MediaView;

/// What a tab of the file window holds.
#[derive(Debug, Default)]
pub enum ViewContent {
    /// Text: the viewer and the editor.
    #[default]
    Code,
    /// An image (SPEC 23).
    Media(Box<MediaView>),
}

/// What a tab shows in its terminal area.
#[derive(Debug, Default)]
pub enum TabView {
    #[default]
    Terminal,
    File(Box<EditorWindow>),
    Diff(Box<DiffView>),
    /// An API endpoint window (SPEC 28).
    Api(Box<ApiWindow>),
    /// A query window (SPEC 37).
    #[cfg(feature = "sql")]
    Sql(Box<SqlWindow>),
}

impl TabView {
    pub fn is_terminal(&self) -> bool {
        matches!(self, TabView::Terminal)
    }

    pub fn editor(&self) -> Option<&EditorWindow> {
        match self {
            TabView::File(editor) => Some(editor),
            _ => None,
        }
    }

    pub fn editor_mut(&mut self) -> Option<&mut EditorWindow> {
        match self {
            TabView::File(editor) => Some(editor),
            _ => None,
        }
    }

    /// Whether this view is the in-memory Git Output window (SPEC 17).
    pub fn is_git_output(&self) -> bool {
        self.editor().is_some_and(EditorWindow::is_git_output)
    }

    pub fn file(&self) -> Option<&FileView> {
        match self {
            TabView::File(editor) => editor.active_view(),
            TabView::Api(window) => window.editor(),
            #[cfg(feature = "sql")]
            TabView::Sql(window) => (!window.grid_focus).then_some(&window.editor),
            TabView::Diff(diff) => diff.edited(),
            TabView::Terminal => None,
        }
    }

    pub fn file_mut(&mut self) -> Option<&mut FileView> {
        match self {
            TabView::File(editor) => editor.active_view_mut(),
            TabView::Api(window) => window.editor_mut(),
            #[cfg(feature = "sql")]
            TabView::Sql(window) => (!window.grid_focus).then_some(&mut window.editor),
            TabView::Diff(diff) => diff.edited_mut(),
            TabView::Terminal => None,
        }
    }

    /// The text on screen that can be edited, even if a diff only shows it.
    pub fn text(&self) -> Option<&FileView> {
        match self {
            TabView::Diff(diff) => diff.live_editor(),
            view => view.file(),
        }
    }

    /// Unfolds whatever hides `line` (from 0) of the active file.
    pub fn reveal_line(&mut self, line: usize) {
        match self {
            TabView::Diff(diff) => diff.reveal_line(line),
            view => {
                if let Some(file) = view.file_mut() {
                    file.reveal_line(line);
                }
            }
        }
    }

    /// Whether an image covers its text, in a file or in a diff.
    pub fn showing_image(&self) -> bool {
        match self {
            TabView::Diff(view) => view.showing_image(),
            view => view.file().is_some_and(FileView::showing_image),
        }
    }

    /// The Markdown preview that has the keyboard, if it shows one.
    pub fn markdown(&self) -> Option<&markdown::MarkdownPreview> {
        match self {
            TabView::Diff(diff) => Some(diff.preview.as_ref()?.active()),
            view => view.file()?.markdown.as_ref().filter(|md| md.active),
        }
    }

    pub fn markdown_mut(&mut self) -> Option<&mut markdown::MarkdownPreview> {
        match self {
            TabView::Diff(diff) => Some(diff.preview.as_mut()?.active_mut()),
            view => view.file_mut()?.markdown.as_mut().filter(|md| md.active),
        }
    }

    /// Every preview it has, on screen or not.
    pub fn markdowns_mut(&mut self) -> Vec<&mut markdown::MarkdownPreview> {
        match self {
            TabView::Diff(diff) => {
                let sides = diff.preview.as_mut().map(|p| p.sides.iter_mut());
                sides.into_iter().flatten().collect()
            }
            view => {
                let files = view.file_views_mut().iter_mut();
                files.filter_map(|v| v.markdown.as_mut()).collect()
            }
        }
    }

    /// Whether it shows a `.env` with its values hidden.
    pub fn hides_values(&self) -> bool {
        match self {
            TabView::Diff(view) => view.hidden_values,
            view => view.file().is_some_and(|v| v.hidden_values),
        }
    }

    pub fn diff(&self) -> Option<&DiffView> {
        match self {
            TabView::Diff(view) => Some(view),
            _ => None,
        }
    }

    pub fn diff_mut(&mut self) -> Option<&mut DiffView> {
        match self {
            TabView::Diff(view) => Some(view),
            _ => None,
        }
    }

    /// The views of files on disk: they share the text of a file open twice
    /// (SPEC 40).
    pub fn file_views_mut(&mut self) -> &mut [FileView] {
        match self {
            TabView::File(editor) => &mut editor.tabs,
            TabView::Diff(diff) => {
                let editor = diff.editor.as_deref_mut();
                editor.map_or(&mut [], std::slice::from_mut)
            }
            _ => &mut [],
        }
    }

    /// Which of [`Self::file_views`] has the keyboard.
    pub fn active_file(&self) -> Option<usize> {
        match self {
            TabView::File(editor) => Some(editor.active),
            TabView::Diff(diff) => diff.editor.as_ref().map(|_| 0),
            _ => None,
        }
    }

    pub fn file_views(&self) -> &[FileView] {
        match self {
            TabView::File(editor) => &editor.tabs,
            TabView::Diff(diff) => diff.editor.as_deref().map_or(&[], std::slice::from_ref),
            _ => &[],
        }
    }

    /// Every text view of the tab: an editor's files, or an endpoint
    /// window's body and response.
    pub fn text_views_mut(&mut self) -> Vec<&mut FileView> {
        match self {
            TabView::File(editor) => editor.tabs.iter_mut().collect(),
            TabView::Api(window) => vec![&mut window.body, &mut window.response],
            #[cfg(feature = "sql")]
            TabView::Sql(window) => vec![&mut window.editor],
            TabView::Diff(diff) => diff.editor.as_deref_mut().into_iter().collect(),
            TabView::Terminal => Vec::new(),
        }
    }

    /// The file shown (by either view).
    pub fn path(&self) -> Option<&std::path::Path> {
        match self {
            TabView::File(ed) => ed.active_view().map(|v| v.path.as_path()),
            TabView::Diff(v) => Some(&v.path),
            TabView::Terminal | TabView::Api(_) => None,
            #[cfg(feature = "sql")]
            TabView::Sql(_) => None,
        }
    }

    /// First visible line or row (the scroll's target).
    pub fn scroll(&self) -> f32 {
        match self {
            TabView::File(ed) => ed.active_view().map_or(0.0, |v| v.scroll_line),
            TabView::Diff(v) => v.scroll(),
            TabView::Api(w) => w.editor().map_or(0.0, |v| v.scroll_line),
            #[cfg(feature = "sql")]
            TabView::Sql(w) => w.editor().map_or(0.0, |v| v.scroll_line),
            TabView::Terminal => 0.0,
        }
    }

    pub fn max_scroll(&self) -> f32 {
        match self {
            TabView::File(ed) => ed.active_view().map_or(0.0, FileView::max_scroll_line),
            TabView::Diff(v) => v.max_scroll(),
            TabView::Api(w) => w.editor().map_or(0.0, FileView::max_scroll_line),
            #[cfg(feature = "sql")]
            TabView::Sql(w) => w.editor().map_or(0.0, FileView::max_scroll_line),
            TabView::Terminal => 0.0,
        }
    }

    /// Sets the first visible line or row (clamped); returns it.
    pub fn set_scroll(&mut self, target: f32) -> f32 {
        let target = target.clamp(0.0, self.max_scroll());
        match self {
            TabView::File(ed) => {
                if let Some(v) = ed.active_view_mut() {
                    v.scroll_line = target;
                }
            }
            TabView::Diff(v) => v.set_scroll(target),
            TabView::Api(w) => {
                if let Some(view) = w.editor_mut() {
                    view.scroll_line = target;
                }
            }
            #[cfg(feature = "sql")]
            TabView::Sql(w) => {
                if let Some(view) = w.editor_mut() {
                    view.scroll_line = target;
                }
            }
            TabView::Terminal => {}
        }
        target
    }

    pub fn layout(&self) -> ViewerLayout {
        match self {
            TabView::File(ed) => ed
                .active_view()
                .map_or_else(ViewerLayout::default, |v| v.layout),
            TabView::Diff(v) => v.layout,
            TabView::Api(w) => w.editor().map(|v| v.layout).unwrap_or_default(),
            #[cfg(feature = "sql")]
            TabView::Sql(w) => w.editor().map(|v| v.layout).unwrap_or_default(),
            TabView::Terminal => ViewerLayout::default(),
        }
    }

    /// Moves the horizontal scroll by `dx` pixels (clamped).
    pub fn scroll_x_by(&mut self, dx: f32) {
        match self {
            TabView::File(ed) => {
                if let Some(v) = ed.active_view_mut() {
                    v.scroll_x = (v.scroll_x + dx).clamp(0.0, v.max_scroll_x());
                }
            }
            TabView::Diff(v) => {
                let x = (v.scroll_x() + dx).clamp(0.0, v.max_scroll_x());
                v.set_scroll_x(x);
            }
            TabView::Api(w) => {
                if let Some(view) = w.editor_mut() {
                    view.scroll_x = (view.scroll_x + dx).clamp(0.0, view.max_scroll_x());
                }
            }
            #[cfg(feature = "sql")]
            TabView::Sql(w) => {
                if let Some(view) = w.editor_mut() {
                    view.scroll_x = (view.scroll_x + dx).clamp(0.0, view.max_scroll_x());
                }
            }
            TabView::Terminal => {}
        }
    }

    /// The search slot of the view (`None` for the terminal).
    pub fn search_slot(&mut self) -> Option<&mut Option<ViewerSearch>> {
        match self {
            TabView::File(ed) => ed.active_view_mut().map(|v| &mut v.search),
            TabView::Diff(v) => Some(&mut v.search),
            TabView::Api(w) => w.editor_mut().map(|v| &mut v.search),
            #[cfg(feature = "sql")]
            TabView::Sql(w) => w.editor_mut().map(|v| &mut v.search),
            TabView::Terminal => None,
        }
    }

    /// What the search runs on: the live buffer (when edited), the document, or
    /// the diff's rows.
    pub fn search_source(&self) -> Option<(std::sync::Arc<str>, std::sync::Arc<[u32]>)> {
        match self {
            TabView::File(ed) => ed.active_view().and_then(|v| {
                if let Some(buf) = &v.buffer
                    && (buf.is_dirty() || v.doc.is_none())
                {
                    return Some(buf.to_arc_text_and_line_starts());
                }
                v.doc
                    .as_ref()
                    .map(|d| (d.text.clone(), d.line_starts.clone()))
            }),
            TabView::Diff(v) => v.model.is_some().then(|| v.search_text()),
            TabView::Api(w) => w.editor().and_then(|v| {
                if let Some(buf) = &v.buffer {
                    Some(buf.to_arc_text_and_line_starts())
                } else {
                    v.doc
                        .as_ref()
                        .map(|d| (d.text.clone(), d.line_starts.clone()))
                }
            }),
            #[cfg(feature = "sql")]
            TabView::Sql(w) => w.editor().and_then(|v| {
                if let Some(buf) = &v.buffer {
                    Some(buf.to_arc_text_and_line_starts())
                } else {
                    v.doc
                        .as_ref()
                        .map(|d| (d.text.clone(), d.line_starts.clone()))
                }
            }),
            TabView::Terminal => None,
        }
    }
}

/// The buttons of the viewer header and empty states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewerAction {
    OpenInEditor,
    CopyPath,
    Close,
    Reveal,
    /// «Open without highlighting» of a large file.
    OpenPlain,
    /// The go-to-line field.
    GoToLine,
    /// Opens the search field (or gives it the keyboard back).
    Search,
    /// The `Aa` toggle of the search field.
    SearchCase,
    /// Switches between the file and its diff.
    ToggleDiff,
    /// Switches the diff between inline and side by side.
    ToggleLayout,
    /// Shows the window alone in the mosaic (or all of them again).
    Maximize,
    /// Into a window of its own, or back into the main one (v0.19.0).
    Detach,
    /// «Reload» button in the external-change banner (SPEC 18).
    BannerReload,
    /// «Keep Mine» button in the external-change banner (SPEC 18).
    BannerKeep,
    /// Turns the SQL client on and opens the file there (SPEC 42).
    #[cfg(feature = "sql")]
    TurnOnSql,
    /// Turn on, Install, Repair or Open Extensions of the language server strip (SPEC 40).
    LspStrip,
    /// «Dismiss» of the language server strip (SPEC 40).
    LspStripDismiss,
    /// Expands or collapses the Replace row under Find (SPEC 18).
    ToggleReplace,
    /// The Replace input field (SPEC 18).
    ReplaceField,
    /// Replaces the current search match (SPEC 18).
    ReplaceOne,
    /// Replaces all search matches in one undo step (SPEC 18).
    ReplaceAll,
    /// Opens or closes the Problems tray from the editor status bar (SPEC 19).
    ToggleProblems,
    /// Manually runs the detected CLI linter from the Problems tray (SPEC 19).
    RunLinter,
    /// «Open with system viewer» of a media file that cannot be shown
    /// (SPEC 23).
    OpenExternal,
    /// Pauses or resumes an animation (SPEC 23).
    PlayPause,
    /// Switches an SVG between its image and its code (SPEC 23).
    ToggleSource,
    /// Click the footer indentation indicator to cycle per-tab indent (SPEC 24).
    CycleIndent,
    /// Folds the details panel of the media viewer (SPEC 23).
    ToggleDetails,
    /// The page number field of a PDF (SPEC 23).
    PageField,
    /// Opens or closes the thumbnail column of a PDF (SPEC 23).
    Thumbnails,
}

/// Pause in the typing before the highlighting is asked for.
pub const HIGHLIGHT_DEBOUNCE: Duration = Duration::from_millis(30);
/// Pause in the typing before folds and local diagnostics are asked for.
pub const LOCAL_LINT_DEBOUNCE: Duration = Duration::from_millis(200);

/// The options that say what a change of the text starts.
#[derive(Debug, Clone, Copy)]
pub struct OnChange {
    pub auto_save: Option<Duration>,
    pub local_validation: bool,
}

/// The viewer's search: a literal query over the whole document, run in
/// `fs-worker` (at most [`document::MAX_MATCHES`] matches).
#[derive(Debug, Default)]
pub struct ViewerSearch {
    pub query: String,
    pub replace: String,
    pub case_sensitive: bool,
    /// Whether the Replace row is expanded below the Find field (SPEC 18).
    pub replace_open: bool,
    /// Whether keyboard focus is inside the Replace field instead of Find.
    pub replace_focused: bool,
    /// `(line, start byte, end byte)`, in document order.
    pub matches: Vec<(u32, u32, u32)>,
    pub current: Option<usize>,
    /// The search in flight (its answer is the one kept).
    pub request: u64,
    /// The matches belong to the current query.
    pub done: bool,
    /// The text changed in another view: look again when this one is active.
    pub stale: bool,
    /// Either the Find or Replace field has keyboard focus.
    pub focused: bool,
    /// Pages of a PDF are still being read: more matches may come.
    pub partial: bool,
    /// Why nothing can be found.
    pub note: Option<&'static str>,
}

impl ViewerSearch {
    /// «i / N», «No results», or nothing while there is no query.
    pub fn counter(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if let Some(note) = self.note {
            return note.to_owned();
        }
        if !self.done || (self.partial && self.matches.is_empty()) {
            return "…".to_owned();
        }
        if self.matches.is_empty() {
            return "No results".to_owned();
        }
        let more = if self.partial || self.matches.len() >= document::MAX_MATCHES {
            "+"
        } else {
            ""
        };
        let i = self.current.map_or(0, |c| c + 1);
        format!("{i} / {}{more}", self.matches.len())
    }

    /// New results: the current match is the first at or below `line`.
    pub fn set_matches(&mut self, matches: Vec<(u32, u32, u32)>, line: u32) {
        let first = matches.partition_point(|m| m.0 < line);
        self.current = (!matches.is_empty()).then(|| first % matches.len());
        self.matches = matches;
        self.done = true;
    }

    /// The next (or previous) match, wrapping around.
    pub fn step(&mut self, forward: bool) -> Option<(u32, u32, u32)> {
        let n = self.matches.len();
        if n == 0 {
            return None;
        }
        let next = match self.current {
            None => 0,
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
        };
        self.current = Some(next);
        self.matches.get(next).copied()
    }

    /// The matches on `line`, with their index in `matches`.
    pub fn on_line(&self, line: u32) -> (usize, &[(u32, u32, u32)]) {
        let a = self.matches.partition_point(|m| m.0 < line);
        let b = self.matches.partition_point(|m| m.0 <= line);
        (a, &self.matches[a..b])
    }
}

/// A place in a document: line and byte offset in that line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct TextPos {
    pub line: u32,
    pub byte: u32,
}

/// A selection: from where it started to where it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextRange {
    pub anchor: TextPos,
    pub head: TextPos,
}

impl TextRange {
    pub fn caret(at: TextPos) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    /// `(start, end)` in document order.
    pub fn ordered(self) -> (TextPos, TextPos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

/// Where the last frame drew the view (for the pointer and the scroll).
#[derive(Debug, Clone, Copy, Default)]
pub struct ViewerLayout {
    pub area: Rect,
    /// Below the header: lines and gutter.
    pub body: Rect,
    /// The text column (right of the gutter).
    pub text: Rect,
    pub line_h: f32,
    pub char_w: f32,
}

impl ViewerLayout {
    /// Whole lines that fit in the body.
    pub fn visible_lines(&self) -> f32 {
        if self.line_h <= 0.0 {
            0.0
        } else {
            (self.body.h / self.line_h).floor()
        }
    }
}

/// Highlighted lines of the open document, least recently painted out
/// first past [`LINE_CACHE`] lines.
#[derive(Debug, Default)]
pub struct HighlightCache {
    /// `line -> (spans, lru_clock, buffer_version)`.
    /// Lines whose `buffer_version < self.version` remain painted as stale
    /// fallback until `highlight-worker` answers, preventing flicker (SPEC 24).
    lines: HashMap<u32, (Vec<StyledSpan>, u64, u64)>,
    clock: u64,
    /// The document `highlight-worker` holds for this view.
    pub doc: Option<DocId>,
    /// Buffer version currently tracked by this cache (SPEC 18).
    pub version: u64,
    /// A range is in flight (one at a time).
    pub pending: bool,
    /// No highlighting for this document (no syntax, too slow, or plain).
    pub plain: bool,
    /// Moves every time the cached spans change.
    revision: u64,
}

impl HighlightCache {
    /// Forgets everything; returns the document to close in the worker.
    pub fn reset(&mut self) -> Option<DocId> {
        let doc = self.doc.take();
        *self = Self::default();
        doc
    }

    /// Evicts cached styled lines to reclaim RAM on inactive editor tabs while
    /// keeping `doc`/`version`/`plain` intact so lines re-highlight on demand
    /// when the tab is activated again.
    pub fn clear_lines(&mut self) {
        if !self.lines.is_empty() {
            self.lines.clear();
            self.lines.shrink_to_fit();
        }
        self.pending = false;
    }

    /// Marks lines at or after `from_line` stale for `version` while keeping
    /// previously highlighted spans (shifted by `line_delta` when lines are
    /// inserted or deleted) so the code never flashes uncolored (SPEC 24).
    pub fn invalidate_from(&mut self, from_line: u32, line_delta: isize, version: u64) {
        self.version = version;
        self.pending = false;
        self.revision += 1;
        if line_delta == 0 {
            for (&line, (_, _, ver)) in &mut self.lines {
                if line < from_line {
                    *ver = version;
                }
            }
            return;
        }
        let old = std::mem::take(&mut self.lines);
        self.lines.reserve(old.len());
        for (line, (spans, clock, _ver)) in old {
            if line < from_line {
                self.lines.insert(line, (spans, clock, version));
            } else if line == from_line {
                self.lines
                    .insert(line, (spans, clock, version.saturating_sub(1)));
            } else {
                let shifted = line as isize + line_delta;
                if shifted > from_line as isize && shifted >= 0 {
                    self.lines
                        .insert(shifted as u32, (spans, clock, version.saturating_sub(1)));
                }
            }
        }
    }

    pub fn insert(&mut self, lines: Vec<(u32, Vec<StyledSpan>)>) {
        self.revision += 1;
        let ver = self.version;
        for (line, spans) in lines {
            self.clock += 1;
            self.lines.insert(line, (spans, self.clock, ver));
        }
        if self.lines.len() > LINE_CACHE {
            // Down to 7/8 of the cap, oldest first.
            let keep = LINE_CACHE * 7 / 8;
            let mut stamps: Vec<u64> = self.lines.values().map(|(_, t, _)| *t).collect();
            let cut = stamps.len() - keep;
            let (_, &mut threshold, _) = stamps.select_nth_unstable(cut);
            self.lines.retain(|_, (_, t, _)| *t >= threshold);
        }
    }

    /// Whether byte `byte` of `line` is in a string or a comment, as far as
    /// the cached spans know.
    pub fn quoted(&self, line: usize, byte: usize) -> bool {
        self.lines.get(&(line as u32)).is_some_and(|(spans, _, _)| {
            spans.iter().any(|s| {
                matches!(s.color, SyntaxColor::String | SyntaxColor::Comment)
                    && (s.byte_start as usize..s.byte_end as usize).contains(&byte)
            })
        })
    }

    /// The spans of `line`, without marking it as used.
    pub fn peek(&self, line: usize) -> Option<&[StyledSpan]> {
        let (spans, _, _) = self.lines.get(&u32::try_from(line).ok()?)?;
        Some(spans)
    }

    /// The spans of `line` (marked as just used).
    pub fn get(&mut self, line: u32) -> Option<&[StyledSpan]> {
        self.clock += 1;
        let clock = self.clock;
        self.lines.get_mut(&line).map(|(spans, t, _)| {
            *t = clock;
            spans.as_slice()
        })
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// First and last line of `range` not highlighted at the current version yet.
    pub fn missing(&self, range: std::ops::Range<usize>) -> Option<(u32, u32)> {
        let ver = self.version;
        let stale = |i: &usize| {
            !self
                .lines
                .get(&(*i as u32))
                .is_some_and(|(_, _, v)| *v == ver)
        };
        let first = range.clone().find(stale)?;
        let last = range.rev().find(stale).unwrap_or(first);
        Some((first as u32, last as u32))
    }
}

/// Drag-to-reorder state for internal editor tabs (SPEC 18).
#[derive(Debug, Clone)]
pub struct EditorTabDrag {
    pub index: usize,
    pub start_x: f32,
    pub x: f32,
    pub active: bool,
}

/// Multi-tab file editor window (one per mosaic group, SPEC 18).
#[derive(Debug)]
pub struct EditorWindow {
    pub tabs: Vec<FileView>,
    pub active: usize,
    pub tab_scroll_x: f32,
    pub max_tab_scroll_x: f32,
    pub tab_bar_rect: Rect,
    pub tab_rects: Vec<Rect>,
    pub drag_tab: Option<EditorTabDrag>,
    /// Whether the collapsible Problems tray is expanded (in-memory only, SPEC 19).
    pub problems_open: bool,
    /// Details of the media files of this window (SPEC 23).
    pub details: details::Panel,
    /// Active filter in the Problems tray (SPEC 19).
    pub problems_filter: problems::ProblemsFilter,
    /// Logical height of the Problems tray in px (clamped on render, SPEC 19).
    pub problems_height: f32,
    /// Vertical scroll offset inside the Problems tray list (SPEC 19).
    pub problems_scroll_y: f32,
    /// Active vertical resize drag `(start_pointer_y, start_logical_height)` (SPEC 19).
    pub problems_resizing: Option<(f32, f32)>,
    /// Last rendered physical rect of the Problems tray (for wheel hit-testing).
    pub problems_rect: Rect,
}

impl EditorWindow {
    pub fn single(view: FileView) -> Self {
        Self {
            tabs: vec![view],
            active: 0,
            tab_scroll_x: 0.0,
            max_tab_scroll_x: 0.0,
            tab_bar_rect: Rect::default(),
            tab_rects: Vec::new(),
            drag_tab: None,
            problems_open: false,
            details: details::Panel::default(),
            problems_filter: problems::ProblemsFilter::All,
            problems_height: problems::PROBLEMS_DEFAULT_HEIGHT,
            problems_scroll_y: 0.0,
            problems_resizing: None,
            problems_rect: Rect::default(),
        }
    }

    pub fn active_view(&self) -> Option<&FileView> {
        self.tabs.get(self.active)
    }

    pub fn active_view_mut(&mut self) -> Option<&mut FileView> {
        self.tabs.get_mut(self.active)
    }

    pub fn is_git_output(&self) -> bool {
        self.tabs.len() == 1 && self.tabs[0].git_output.is_some()
    }

    /// Index of an open tab matching `path`, if any.
    pub fn find_path(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| paths_equal(&t.path, path))
    }

    /// Activates tab `index` if in bounds; returns whether the active tab changed.
    pub fn activate(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() || index == self.active {
            return false;
        }
        self.active = index;
        self.evict_inactive_highlights();
        self.ensure_active_tab_visible();
        true
    }

    /// Evicts cached highlighted lines on inactive editor tabs when more than 2
    /// tabs are open; tabs re-highlight on demand when activated again.
    pub fn evict_inactive_highlights(&mut self) {
        if self.tabs.len() <= 2 {
            return;
        }
        let active = self.active;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i != active {
                tab.highlight.clear_lines();
            }
        }
    }

    /// Moves to the next (`delta > 0`) or previous (`delta < 0`) tab, wrapping.
    pub fn cycle(&mut self, delta: isize) -> bool {
        let len = self.tabs.len();
        if len <= 1 {
            return false;
        }
        let next = (self.active as isize + delta).rem_euclid(len as isize) as usize;
        self.activate(next)
    }

    /// Removes and returns tab `index`, adjusting `active`.
    pub fn close_tab(&mut self, index: usize) -> Option<FileView> {
        if index >= self.tabs.len() {
            return None;
        }
        let removed = self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
        } else if index < self.active {
            self.active -= 1;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.drag_tab = None;
        Some(removed)
    }

    /// Moves tab `from` to slot `to`, keeping the active tab selected.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let item = self.tabs.remove(from);
        self.tabs.insert(to, item);
        self.active = if self.active == from {
            to
        } else if from < self.active && to >= self.active {
            self.active - 1
        } else if from > self.active && to <= self.active {
            self.active + 1
        } else {
            self.active
        };
    }

    /// Horizontal scroll over the internal tab bar.
    pub fn scroll_tabs_by(&mut self, dx: f32) -> bool {
        let next = (self.tab_scroll_x + dx).clamp(0.0, self.max_tab_scroll_x);
        if (next - self.tab_scroll_x).abs() < 0.5 {
            return false;
        }
        self.tab_scroll_x = next;
        true
    }

    /// Scrolls the tab strip so the active tab is visible.
    pub fn ensure_active_tab_visible(&mut self) {
        let Some(rect) = self.tab_rects.get(self.active).copied() else {
            return;
        };
        if self.tab_bar_rect.w <= 0.0 {
            return;
        }
        if rect.x < self.tab_bar_rect.x {
            self.tab_scroll_x = (self.tab_scroll_x - (self.tab_bar_rect.x - rect.x))
                .clamp(0.0, self.max_tab_scroll_x);
        } else if rect.right() > self.tab_bar_rect.right() {
            self.tab_scroll_x = (self.tab_scroll_x + (rect.right() - self.tab_bar_rect.right()))
                .clamp(0.0, self.max_tab_scroll_x);
        }
    }

    /// Nearest tab index for horizontal drag-to-reorder at screen coordinate `x`.
    pub fn nearest_tab_index(&self, x: f32) -> Option<usize> {
        if self.tab_rects.is_empty() {
            return None;
        }
        for (i, r) in self.tab_rects.iter().enumerate() {
            if x < r.x + r.w * 0.5 {
                return Some(i);
            }
        }
        Some(self.tab_rects.len() - 1)
    }
}

pub(crate) fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a == b
            || a.to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// The text of `view` without a header, filling `area` of another window.
pub fn render_embedded(
    p: &mut crate::ui::widgets::Painter,
    view: &mut FileView,
    params: &ViewerParams,
    focused: bool,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    view.layout = ViewerLayout {
        area,
        body: area,
        text: area,
        line_h: params.editor_line_h.max(1.0),
        char_w: view.layout.char_w,
    };
    let probe = p.text(
        &"0".repeat(64),
        crate::ui::text::UiFont::Mono,
        params.editor_font_px / p.scale,
        crate::ui::design::WEIGHT_REGULAR,
        None,
    );
    view.layout.char_w = (probe.width / 64.0).max(1.0);
    let mut local = ViewerParams {
        focused,
        top: view.scroll_line,
        ..params.clone()
    };
    local.area = area;
    render_code(p, view, &local, ui, hits, area);
}

/// A file open in the editor/viewer.
/// Metadata handed to `highlight-worker` when [`FileView::apply_loaded`]
/// accepts a new document (even after freeing [`FileView::doc`] for editable
/// buffers).
#[derive(Debug)]
pub struct LoadedHighlight {
    pub doc: DocId,
    pub path: PathBuf,
    pub text: std::sync::Arc<str>,
    pub line_starts: std::sync::Arc<[u32]>,
    pub plain: bool,
}

/// The bracket pair by the cursor, searched again only when the cursor, the
/// buffer or the highlighting changes.
#[derive(Debug, Default)]
struct BracketCache {
    key: Option<(usize, usize, u64, u64)>,
    pair: Option<(CursorPos, CursorPos)>,
}

#[derive(Debug)]
pub struct FileView {
    pub path: PathBuf,
    /// Shown in the header: relative to the tree's root, else absolute.
    pub relative: String,
    /// `None` while it loads, when it failed, or when backed by `buffer`
    /// (editable files free `doc` to avoid holding two copies in RAM).
    pub doc: Option<Document>,
    /// Identifier of the currently loaded document (retained even when `doc` is
    /// freed for an editable `CodeBuffer`).
    pub doc_id: Option<DocId>,
    /// Editable buffer for files within size/line limits (SPEC 18).
    pub buffer: Option<CodeBuffer>,
    /// Whether edits are disallowed (large files, Git Output).
    pub read_only: bool,
    /// Widest observed line width in display columns (for horizontal scroll).
    pub max_columns: usize,
    /// Pending auto-save deadline when `code_editor.auto_save` is enabled.
    pub auto_save_due: Option<Instant>,
    /// Pending debounced incremental highlight `(deadline, earliest_edited_line)`.
    pub highlight_due: Option<(Instant, usize)>,
    pub error: Option<OpenError>,
    /// The read in flight (its answer is the one kept).
    pub request: u64,
    /// First visible line (fractional with smooth scrolling: the target).
    pub scroll_line: f32,
    /// Horizontal scroll in physical pixels.
    pub scroll_x: f32,
    pub selection: Option<TextRange>,
    /// The go-to-line field while open.
    pub goto: Option<String>,
    /// The search field while open.
    pub search: Option<ViewerSearch>,
    /// Opened with «Open without highlighting».
    pub force_plain: bool,
    pub layout: ViewerLayout,
    /// The brackets to mark and what they were computed from (SPEC 22).
    bracket_pair: BracketCache,
    pub highlight: HighlightCache,
    /// The Git Output window (SPEC 17): an in-memory text, no file behind
    /// it. Holds the newest log entry shown.
    pub git_output: Option<u64>,
    /// An editor with no file behind it (SPEC 28): never saved, linted or
    /// sent to a language server.
    pub scratch: bool,
    /// Text, or an image (SPEC 23).
    pub content: ViewContent,
    /// In-process syntax diagnostics (`json`, `toml`, `yaml`, `brackets`) (SPEC 19).
    pub local_diagnostics: Vec<crate::lint::Diagnostic>,
    /// External CLI linter diagnostics (`biome`, `eslint`, `tsc`, `ruff`, `cargo`, custom) (SPEC 19).
    pub cli_diagnostics: Vec<crate::lint::Diagnostic>,
    /// Live LSP server diagnostics (`publishDiagnostics`, capped at 200, SPEC 26).
    pub lsp_diagnostics: Vec<crate::lint::Diagnostic>,
    /// True once the buffer is edited after the last CLI linter run (renders CLI diagnostics muted).
    pub cli_diagnostics_stale: bool,
    /// Latest CLI linter request id for this tab.
    pub cli_lint_request: u64,
    /// True while a CLI linter is running for this tab.
    pub cli_linting: bool,
    /// Latest document format request id for this tab.
    pub format_request: u64,
    /// True while a document formatter is running for this tab.
    pub formatting: bool,
    /// When true, completing the in-flight format writes the buffer to disk (`format_on_save`).
    pub format_then_save: bool,
    /// Pending debounced local validation deadline (~200 ms after last edit).
    pub local_lint_due: Option<Instant>,
    /// When to compute the foldable ranges again (SPEC 22).
    pub fold_due: Option<Instant>,
    /// Foldable and folded ranges, kept in memory only.
    pub folds: crate::files::fold::Folds,
    /// A `.env` with its values hidden (v1.10.0): nothing of the file can be
    /// edited, copied or searched until they show.
    pub hidden_values: bool,
    /// The lines drawn then, and the text version they come from.
    hidden_lines: (u64, Vec<String>),
    /// The new side of a diff (SPEC 40): no folds, word wrap nor image.
    pub in_diff: bool,
    /// Which line each row shows there.
    pub rows: Option<diff_edit::RowMap>,
    /// The rows of the long lines while word wrap is on (v1.10.0).
    wrap: crate::files::wrap::WrapMap,
    /// Word wrap: the columns that fit and the tab width; `None` while off.
    wrap_at: Option<(usize, usize)>,
    /// The colors of the lines on screen (SPEC 40).
    swatches: swatches::Swatches,
    /// Active in-memory word/snippet/LSP completion popup anchored to the cursor (SPEC 19/26).
    pub completion: Option<crate::files::complete::EditorCompletionPopup>,
    /// Compact LSP status badge shown in the editor footer (e.g. `"LSP: ts"`, SPEC 26).
    pub lsp_status: Option<String>,
    /// The language server of this file is starting (SPEC 40).
    pub lsp_starting: bool,
    /// Offers the language server this file lacks (SPEC 40).
    pub lsp_strip: Option<crate::lsp::strip::LspStrip>,
    /// What this view asked the language server for (SPEC 40).
    pub lsp_asks: crate::lsp::actions::Asks,
    /// Cached LSP completion list for local filtering while popup stays open (SPEC 26).
    pub lsp_completion: Option<crate::lsp::completion::LspCompletionSession>,
    pub completion_waits: suggest::CompletionWaits,
    /// Active LSP hover tooltip card (SPEC 26).
    pub lsp_hover: Option<crate::lsp::nav::HoverState>,
    /// Active LSP signature help strip above the cursor (SPEC 26).
    pub lsp_signature: Option<crate::lsp::actions::SignatureState>,
    /// Active on-demand LSP Quick Fix menu (`Ctrl+.`, SPEC 26).
    pub lsp_code_actions: Option<crate::lsp::actions::CodeActionPopup>,
    /// The palette of a color (SPEC 40).
    pub color_popup: Option<color_popup::ColorPopup>,
    /// Per-tab Markdown preview state (SPEC 24); `None` until preview is toggled.
    pub markdown: Option<markdown::MarkdownPreview>,
    /// Per-tab detected or user-overridden indentation (SPEC 24).
    pub indent: Option<crate::files::indent::FileIndent>,
    /// Last known buffer line count, used to shift highlight spans on edit (SPEC 24).
    pub prev_line_count: usize,
}

impl FileView {
    /// Starts the highlighting of the document it just loaded: the request
    /// for `highlight-worker`.
    pub fn open_highlight(
        &mut self,
        hl: LoadedHighlight,
    ) -> crate::files::highlight::HighlightRequest {
        self.highlight.reset();
        self.highlight.version = self.buffer.as_ref().map_or(0, |b| b.version);
        self.highlight.doc = Some(hl.doc);
        self.highlight.pending = true;
        self.prev_line_count = self.line_count();
        crate::files::highlight::HighlightRequest::Open {
            doc: hl.doc,
            path: hl.path,
            text: hl.text,
            line_starts: hl.line_starts,
        }
    }

    /// The brackets to mark around the cursor, if any.
    pub fn bracket_pair(&mut self) -> Option<(CursorPos, CursorPos)> {
        let buffer = self.buffer.as_ref()?;
        let key = (
            buffer.cursor.line,
            buffer.cursor.byte_col,
            buffer.version,
            self.highlight.revision,
        );
        if self.bracket_pair.key != Some(key) {
            let highlight = &self.highlight;
            self.bracket_pair = BracketCache {
                key: Some(key),
                pair: buffer.matching_bracket(|line, byte| highlight.quoted(line, byte)),
            };
        }
        self.bracket_pair.pair
    }

    pub fn new(path: PathBuf, relative: String, request: u64) -> Self {
        let hidden_values = crate::project::env::opens_hidden(&path);
        Self {
            path,
            relative,
            doc: None,
            doc_id: None,
            buffer: None,
            read_only: false,
            max_columns: 0,
            auto_save_due: None,
            highlight_due: None,
            error: None,
            request,
            scroll_line: 0.0,
            scroll_x: 0.0,
            selection: None,
            goto: None,
            search: None,
            force_plain: false,
            layout: ViewerLayout::default(),
            highlight: HighlightCache::default(),
            bracket_pair: BracketCache::default(),
            git_output: None,
            scratch: false,
            content: ViewContent::Code,
            local_diagnostics: Vec::new(),
            cli_diagnostics: Vec::new(),
            lsp_diagnostics: Vec::new(),
            cli_diagnostics_stale: false,
            cli_lint_request: 0,
            cli_linting: false,
            format_request: 0,
            formatting: false,
            format_then_save: false,
            local_lint_due: None,
            fold_due: None,
            folds: crate::files::fold::Folds::default(),
            hidden_values,
            hidden_lines: (u64::MAX, Vec::new()),
            in_diff: false,
            rows: None,
            wrap: crate::files::wrap::WrapMap::default(),
            swatches: swatches::Swatches::default(),
            wrap_at: None,
            completion: None,
            lsp_status: None,
            lsp_starting: false,
            lsp_strip: None,
            lsp_asks: Default::default(),
            lsp_completion: None,
            completion_waits: suggest::CompletionWaits::default(),
            lsp_hover: None,
            lsp_signature: None,
            lsp_code_actions: None,
            color_popup: None,
            markdown: None,
            indent: None,
            prev_line_count: 0,
        }
    }

    /// Iterates over all diagnostics (local + LSP + CLI) paired with their `is_stale` flag.
    pub fn all_diagnostics(&self) -> impl Iterator<Item = (&crate::lint::Diagnostic, bool)> {
        self.local_diagnostics
            .iter()
            .map(|d| (d, false))
            .chain(self.lsp_diagnostics.iter().map(|d| (d, false)))
            .chain(
                self.cli_diagnostics
                    .iter()
                    .map(|d| (d, self.cli_diagnostics_stale)),
            )
    }

    /// Counts `(errors, warnings)` across local and CLI diagnostics.
    pub fn diagnostic_counts(&self) -> (usize, usize) {
        let mut errors = 0usize;
        let mut warnings = 0usize;
        for (diag, _) in self.all_diagnostics() {
            match diag.severity {
                crate::lint::Severity::Error => errors += 1,
                crate::lint::Severity::Warning => warnings += 1,
                crate::lint::Severity::Info => {}
            }
        }
        (errors, warnings)
    }

    /// Returns all diagnostics sorted by `(severity, start_line, start_col)`.
    pub fn sorted_diagnostics(&self) -> Vec<(crate::lint::Diagnostic, bool)> {
        let mut out: Vec<_> = self
            .all_diagnostics()
            .map(|(d, s)| (d.clone(), s))
            .collect();
        out.sort_by_key(|(d, _)| (d.severity, d.start_line, d.start_col));
        out
    }

    /// Whether this tab has unsaved edits.
    pub fn is_dirty(&self) -> bool {
        self.buffer.as_ref().is_some_and(CodeBuffer::is_dirty)
    }

    /// Nothing of a language server stays: it is not there any more.
    pub fn forget_server(&mut self) {
        self.lsp_status = None;
        self.lsp_starting = false;
        self.lsp_strip = None;
        self.lsp_diagnostics.clear();
        self.lsp_asks = Default::default();
        if self.lsp_completion.take().is_some() {
            self.completion = None;
        }
        self.lsp_hover = None;
        self.lsp_signature = None;
        self.lsp_code_actions = None;
        self.set_server_colors(&[]);
    }

    /// Whether this tab has loaded content (either in `buffer` or `doc`).
    pub fn is_loaded(&self) -> bool {
        self.buffer.is_some() || self.doc.is_some()
    }

    /// Notes a request to the language server, made at the cursor.
    pub fn lsp_asked(&mut self, kind: crate::lsp::actions::AskKind, request_id: u64) {
        if let Some(buf) = &self.buffer {
            self.lsp_asks.add(kind, request_id, buf.version, buf.cursor);
        }
    }

    /// Whether the answer to `request_id` still applies to this view.
    pub fn lsp_answered(&mut self, request_id: u64) -> bool {
        self.buffer
            .as_ref()
            .is_some_and(|b| self.lsp_asks.answered(request_id, b.version, b.cursor))
    }

    /// Whether to say at the cursor that the language server is starting.
    pub fn lsp_loading(&self) -> bool {
        self.lsp_starting
            && self
                .buffer
                .as_ref()
                .is_some_and(|b| self.lsp_asks.waiting_at(b.version, b.cursor))
    }

    /// Whether this tab accepts direct text edits.
    pub fn is_editable(&self) -> bool {
        !self.hidden_values && (self.buffer.is_some() && !self.read_only)
    }

    /// Short file name shown on an internal editor tab.
    pub fn media(&self) -> Option<&MediaView> {
        match &self.content {
            ViewContent::Media(media) => Some(media),
            ViewContent::Code => None,
        }
    }

    pub fn media_mut(&mut self) -> Option<&mut MediaView> {
        match &mut self.content {
            ViewContent::Media(media) => Some(media),
            ViewContent::Code => None,
        }
    }

    /// Whether an image covers the text of the file, if it has one.
    pub fn showing_image(&self) -> bool {
        self.media().is_some_and(|m| !m.show_source)
    }

    /// Whether this tab holds a Markdown file (`.md`, `.markdown`, `.mdx`).
    pub fn is_markdown(&self) -> bool {
        crate::markdown::is_markdown_path(&self.path)
    }

    /// Whether this tab holds an HTML file (`.html`, `.htm`).
    pub fn is_html(&self) -> bool {
        crate::browser::live_preview::is_html_path(&self.path)
    }

    /// Whether this tab is currently showing the rendered Markdown preview.
    pub fn showing_markdown(&self) -> bool {
        self.markdown.as_ref().is_some_and(|m| m.active)
    }

    /// Effective per-file indentation, falling back to `code_editor` config.
    pub fn effective_indent(
        &self,
        fallback_tab_size: u8,
        fallback_insert_spaces: bool,
    ) -> crate::files::indent::FileIndent {
        self.indent.unwrap_or(crate::files::indent::FileIndent {
            tab_size: fallback_tab_size.clamp(1, 8),
            insert_spaces: fallback_insert_spaces,
        })
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.relative.clone())
    }

    pub fn line_count(&self) -> usize {
        if let Some(buf) = &self.buffer {
            buf.line_count()
        } else {
            self.doc.as_ref().map_or(0, Document::line_count)
        }
    }

    /// Returns line `i` without its line ending (empty past the end).
    pub fn line_str(&self, i: usize) -> &str {
        if let Some(buf) = &self.buffer {
            buf.line(i)
        } else {
            self.doc.as_ref().map_or("", |d| d.line(i))
        }
    }

    /// Line `i` as it is drawn: a `.env` may hide its values.
    pub fn shown_line(&self, i: usize) -> &str {
        if self.hidden_values {
            return self.hidden_lines.1.get(i).map_or("", String::as_str);
        }
        self.line_str(i)
    }

    /// Highest first line: the last line at the bottom of the body.
    pub fn max_scroll_line(&self) -> f32 {
        (self.row_count() as f32 - self.layout.visible_lines()).max(0.0)
    }

    /// Rows on screen terms: the lines not hidden by a fold (SPEC 22).
    pub fn row_count(&self) -> usize {
        if let Some(rows) = &self.rows {
            return rows.len();
        }
        self.folds.visible_count(self.line_count()) + self.wrap.extra()
    }

    /// Word wrap at `at` (columns and tab width), or off.
    pub fn set_wrap(&mut self, at: Option<(usize, usize)>) {
        if self.wrap_at.is_some() && at.is_none() {
            self.wrap.clear();
        }
        self.wrap_at = at;
        self.sync_wrap();
    }

    /// Brings the wrapped rows up to date with the text and the folds.
    pub fn sync_wrap(&mut self) {
        let Some((cols, tab)) = self.wrap_at else {
            return;
        };
        let key = crate::files::wrap::WrapKey {
            cols,
            tab,
            text: self.text_version() * 2 + u64::from(self.hidden_values),
            folds: self.folds.revision,
            lines: self.line_count(),
            swatches: self.shows_swatches(),
        };
        if self.wrap.is_current(key) {
            return;
        }
        self.sync_hidden();
        let styled = self.styled_lines();
        let mut wrap = std::mem::take(&mut self.wrap);
        wrap.rebuild(
            key,
            &self.folds,
            |i| match self.hidden_values {
                true => self.hidden_lines.1.get(i).map_or("", String::as_str),
                false => self.line_str(i),
            },
            |i| self.wrap_starts(i, styled.get(i).copied().unwrap_or(false)),
        );
        self.wrap = wrap;
    }

    /// Changes with the text.
    pub(super) fn text_version(&self) -> u64 {
        self.buffer.as_ref().map_or(self.request, |buf| buf.version)
    }

    /// Brings the hidden lines up to date with the text.
    fn sync_hidden(&mut self) {
        let version = self.text_version();
        let current =
            self.hidden_lines.0 == version && self.hidden_lines.1.len() == self.line_count();
        if !self.hidden_values || current {
            return;
        }
        let lines = (0..self.line_count()).map(|i| self.line_str(i));
        self.hidden_lines = (version, crate::project::env::hidden_lines(lines));
    }

    /// Shows or hides the values of a `.env`; `false` for any other file.
    pub fn toggle_hidden(&mut self) -> bool {
        if !crate::project::env::holds_values(&self.path) || !self.is_loaded() {
            return false;
        }
        self.set_hidden(!self.hidden_values);
        true
    }

    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden_values = hidden;
        self.hidden_lines = (u64::MAX, Vec::new());
        self.search = None;
        self.completion = None;
        self.sync_hidden();
        self.sync_wrap();
    }

    pub fn wraps(&self) -> bool {
        self.wrap_at.is_some()
    }

    /// The first row of `line` on screen terms.
    pub fn row_of(&self, line: usize) -> usize {
        if let Some(rows) = &self.rows {
            return rows.row_of(line);
        }
        self.wrap.row_of(line, self.folds.row_of(line))
    }

    /// The line row `row` shows and which row of that line it is.
    pub fn line_at(&self, row: usize) -> (usize, usize) {
        if let Some(rows) = &self.rows {
            return (rows.line_at(row), 0);
        }
        let (row, sub) = self.wrap.unwrap_row(row);
        (self.folds.line_of(row), sub)
    }

    /// The columns row `sub` of `line` shows.
    pub fn segment(&self, line: usize, sub: usize) -> crate::files::wrap::Segment {
        self.wrap.segment(line, sub)
    }

    /// Where display column `col` of `line` is on screen: its row and the
    /// column it is drawn at.
    pub fn place_of(&self, line: usize, col: usize) -> (usize, usize) {
        let sub = self.wrap.sub_of(line, col);
        let segment = self.wrap.segment(line, sub);
        let starts = self.swatch_starts(line);
        let col = swatches::drawn(&starts, col) - swatches::edge(&starts, segment.start);
        (self.row_of(line) + sub, col + segment.hang)
    }

    /// The line and display column drawn at `col` of row `row`.
    fn place_at(&self, row: usize, col: usize) -> (usize, usize) {
        let (line, sub) = self.line_at(row);
        let segment = self.wrap.segment(line, sub);
        let starts = self.swatch_starts(line);
        let at = swatches::edge(&starts, segment.start) + col.saturating_sub(segment.hang);
        let col = swatches::undrawn(&starts, at);
        // The end of a wrapped row is the start of the next one.
        (line, col.min(segment.end.saturating_sub(1)))
    }

    /// Moves the cursor `delta` rows, keeping the column it is drawn at.
    pub fn move_rows(&mut self, delta: isize, select: bool, tab_size: usize) {
        if !self.wraps() {
            self.move_lines(delta, select, tab_size);
            return;
        }
        self.sync_wrap();
        let Some(buf) = &self.buffer else {
            return;
        };
        let from = match buf.selection() {
            Some((start, _)) if !select && delta < 0 => start,
            Some((_, end)) if !select => end,
            _ => buf.cursor,
        };
        let (row, col) = self.place_of(from.line, buf.visual_col(from, tab_size));
        let col = buf.preferred_col.unwrap_or(col);
        let last = self.row_count().saturating_sub(1);
        let (line, at) = self.place_at(row.saturating_add_signed(delta).min(last), col);
        let pos = CursorPos::new(line, buf.byte_col_at_visual(line, at, tab_size));
        if let Some(buf) = &mut self.buffer {
            buf.set_cursor(pos, select);
            buf.preferred_col = Some(col);
        }
    }

    /// [`Self::move_rows`] without word wrap.
    fn move_lines(&mut self, delta: isize, select: bool, tab_size: usize) {
        let from = self.buffer.as_ref().map_or(0, |buf| buf.cursor.line);
        let before = self.swatch_starts(from);
        let Some(buf) = &mut self.buffer else {
            return;
        };
        let start = buf.visual_col(buf.cursor, tab_size);
        // A selection moves from its edge, not from the cursor.
        let plain = select || buf.selection().is_none();
        let wanted = buf
            .preferred_col
            .unwrap_or_else(|| swatches::drawn(&before, start));
        buf.move_vertical(delta, select, tab_size);
        let line = buf.cursor.line;
        if !plain || line == from {
            return;
        }
        let after = self.swatch_starts(line);
        if before.is_empty() && after.is_empty() {
            return;
        }
        if let Some(buf) = &mut self.buffer {
            let col = swatches::undrawn(&after, wanted);
            let byte = buf.byte_col_at_visual(line, col, tab_size);
            buf.set_cursor(CursorPos::new(line, byte), select);
            buf.preferred_col = Some(wanted);
        }
    }

    /// The line at the top of the view for scroll position `scroll`.
    pub fn line_at_scroll(&self, scroll: f32) -> usize {
        self.line_at(scroll.floor().max(0.0) as usize).0
    }

    /// The buffer lines the rows `rows` show, folded ones between included.
    pub fn lines_of_rows(&self, rows: std::ops::Range<usize>) -> std::ops::Range<usize> {
        if rows.is_empty() {
            return 0..0;
        }
        let (last, _) = self.line_at(rows.end - 1);
        self.line_at(rows.start).0..(last + 1).min(self.line_count())
    }

    /// Unfolds whatever hides `line`: the cursor or a jump went there.
    pub fn reveal_line(&mut self, line: usize) {
        self.folds.reveal(u32::try_from(line).unwrap_or(u32::MAX));
    }

    /// The text of `line` as an owned fold header.
    fn header(&self, line: u32) -> String {
        self.line_str(line as usize).to_owned()
    }

    /// Folds or unfolds the range starting at `line`. A cursor inside goes
    /// to the header so the fold stays closed.
    pub fn toggle_fold(&mut self, line: u32) {
        if self.folds.unfold(line) {
            return;
        }
        let header = self.header(line);
        if !self.folds.fold(line, &header) {
            return;
        }
        self.leave_hidden_lines();
    }

    /// Moves a cursor left inside a fold to the end of its header.
    fn leave_hidden_lines(&mut self) {
        let Some(buf) = &mut self.buffer else {
            return;
        };
        let hidden = |line: usize| {
            self.folds
                .is_hidden(u32::try_from(line).unwrap_or(u32::MAX))
        };
        if hidden(buf.cursor.line) {
            let row = self.folds.row_of(buf.cursor.line);
            let line = self.folds.line_of(row);
            let end = buf.line(line).len();
            buf.set_cursor(CursorPos::new(line, end), false);
        }
    }

    /// Folds the innermost open range around the cursor.
    pub fn fold_at_cursor(&mut self) {
        let line = u32::try_from(self.cursor_line()).unwrap_or(u32::MAX);
        if let Some(range) = self.folds.innermost_open(line) {
            self.toggle_fold(range.start_line);
        }
    }

    /// Unfolds the innermost folded range around the cursor.
    pub fn unfold_at_cursor(&mut self) {
        let line = u32::try_from(self.cursor_line()).unwrap_or(u32::MAX);
        if let Some(start) = self.folds.innermost_folded(line) {
            self.folds.unfold(start);
        }
    }

    pub fn fold_all(&mut self) {
        let starts: Vec<u32> = self.folds.ranges().iter().map(|r| r.start_line).collect();
        for start in starts {
            let header = self.header(start);
            self.folds.fold(start, &header);
        }
        self.leave_hidden_lines();
    }

    fn cursor_line(&self) -> usize {
        self.buffer.as_ref().map_or_else(
            || self.selection.map_or(0, |s| s.head.line as usize),
            |b| b.cursor.line,
        )
    }

    pub fn max_scroll_x(&self) -> f32 {
        if self.wraps() {
            return 0.0;
        }
        let cols = self
            .max_columns
            .max(self.doc.as_ref().map_or(0, |d| d.max_columns as usize));
        if cols == 0 && self.buffer.is_none() && self.doc.is_none() {
            return 0.0;
        }
        let w = (cols as f32 + 2.0) * self.layout.char_w;
        (w - self.layout.text.w).max(0.0)
    }

    /// Schedules what depends on the text after line `from` of it changed:
    /// folds, highlighting, diagnostics, auto-save.
    pub fn text_changed(&mut self, from: usize, now: Instant, on_change: OnChange) {
        let Some(buf) = &self.buffer else {
            return;
        };
        let (version, new_count) = (buf.version, buf.line_count());
        let line_delta = new_count as isize - self.prev_line_count as isize;
        self.prev_line_count = new_count;
        // Folds below the edit move with the added or removed lines.
        self.folds.shift(from, new_count, |l| buf.line(l as usize));
        self.highlight
            .invalidate_from(from as u32, line_delta, version);
        self.shift_server_colors(from, line_delta);
        let hl_deadline = now + HIGHLIGHT_DEBOUNCE;
        self.highlight_due = Some(match self.highlight_due {
            Some((_, prev_line)) => (hl_deadline, prev_line.min(from)),
            None => (hl_deadline, from),
        });
        if !self.cli_diagnostics.is_empty() {
            self.cli_diagnostics_stale = true;
        }
        self.fold_due = Some(now + LOCAL_LINT_DEBOUNCE);
        if on_change.local_validation {
            self.local_lint_due = Some(now + LOCAL_LINT_DEBOUNCE);
        } else {
            self.local_lint_due = None;
            self.local_diagnostics.clear();
        }
        if let Some(delay) = on_change.auto_save {
            self.auto_save_due = Some(now + delay);
        }
    }

    /// Takes what another view of the file changed. The first line on screen,
    /// the cursor and the folds stay where they were.
    pub fn follow(&mut self, edit: &SharedEdit, now: Instant, on_change: OnChange, tab: usize) {
        let top_row = self.scroll_line.floor().max(0.0) as usize;
        let (mut top, _) = self.line_at(top_row);
        let within = self.scroll_line - self.row_of(top) as f32;
        let Some(buf) = &mut self.buffer else {
            return;
        };
        buf.follow(edit);
        let mut from = usize::MAX;
        for splice in &edit.splices {
            from = from.min(splice.start);
            if top >= splice.start + splice.removed {
                top = top + splice.added.len() - splice.removed;
            }
            for line in &splice.added {
                let columns = code::column_of_byte_tab(line, line.len(), tab);
                self.max_columns = self.max_columns.max(columns + 2);
            }
        }
        self.text_changed(
            from.min(self.line_count().saturating_sub(1)),
            now,
            on_change,
        );
        self.sync_wrap();
        let row = self.row_of(top.min(self.line_count().saturating_sub(1))) as f32;
        self.scroll_line = (row + within).clamp(0.0, self.max_scroll_line());
        self.completion = None;
        self.lsp_hover = None;
        self.lsp_signature = None;
        self.lsp_code_actions = None;
        if let Some(search) = self.search.as_mut().filter(|s| !s.query.is_empty()) {
            search.matches.clear();
            search.current = None;
            search.stale = true;
        }
    }

    /// The answer of a read: a reload (same path) keeps the scroll and,
    /// when the text did not change, the document and buffer. If the buffer
    /// has unsaved edits and disk changed, preserves the buffer and flags
    /// [`ExternalFileState::ChangedOnDisk`].
    ///
    /// For editable files, frees `self.doc` after loading into `self.buffer`
    /// so RAM is not doubled, and returns [`LoadedHighlight`] when the text
    /// changed so `highlight-worker` can open it without re-serializing.
    pub fn apply_loaded(&mut self, result: Result<Document, OpenError>) -> Option<LoadedHighlight> {
        if let Err(OpenError::Media(kind, stamp)) = result {
            self.doc = None;
            self.doc_id = None;
            self.buffer = None;
            self.selection = None;
            self.search = None;
            self.goto = None;
            self.error = None;
            // A reload keeps the zoom, and the old picture until the new one.
            let doc = self.request;
            if let Some(media) = self.media_mut() {
                // Something else changed in its folder: nothing to do.
                if media.stamp != Some(stamp) {
                    media.kind = kind;
                    media.doc = doc;
                    media.stamp = Some(stamp);
                }
            } else {
                let mut media = MediaView::new(kind, doc);
                media.stamp = Some(stamp);
                self.content = ViewContent::Media(Box::new(media));
            }
            return None;
        }
        let drawing = self.git_output.is_none()
            && !self.in_diff
            && result.as_ref().is_ok_and(|doc| {
                let head = &doc.text.as_bytes()[..doc.text.len().min(SNIFF_BYTES)];
                MediaKind::detect(&doc.path, head) == Some(MediaKind::Svg)
            });
        // An SVG is text with an image over it: its view survives a reload.
        if !drawing {
            self.content = ViewContent::Code;
        }
        match result {
            Ok(doc) => {
                let same = if let Some(buf) = &self.buffer {
                    buf.equals_normalized(&doc.text)
                } else {
                    self.doc.as_ref().is_some_and(|old| old.text == doc.text)
                };
                // Another program saved the same text in another encoding.
                if same
                    && !doc.text.is_ascii()
                    && let Some(buf) = &mut self.buffer
                {
                    buf.encoding = doc.encoding;
                }
                let editable = self.git_output.is_none() && !doc.plain;
                if editable && self.is_dirty() {
                    if let Some(buf) = &mut self.buffer {
                        if same {
                            if doc.mtime.is_some() {
                                buf.disk_mtime = doc.mtime;
                            }
                        } else {
                            buf.external_state = ExternalFileState::ChangedOnDisk;
                        }
                    }
                    self.error = None;
                    return None;
                }
                self.read_only = !editable;
                self.max_columns = doc.max_columns as usize;
                let mut loaded_hl = None;
                if !same {
                    let hl = LoadedHighlight {
                        doc: doc.id,
                        path: doc.path.clone(),
                        text: doc.text.clone(),
                        line_starts: doc.line_starts.clone(),
                        plain: doc.plain,
                    };
                    self.doc_id = Some(doc.id);
                    if editable {
                        self.hidden_lines = (u64::MAX, Vec::new());
                        let (ending, encoding) = (doc.line_ending, doc.encoding);
                        if let Some(buf) = &mut self.buffer {
                            // The other views of the file follow it.
                            buf.reload(&doc.text, ending, encoding, doc.mtime);
                        } else {
                            let buf =
                                CodeBuffer::from_normalized(&doc.text, ending, encoding, doc.mtime);
                            self.buffer = Some(buf);
                        }
                        // Drop `Document` so editable files do not retain two copies in RAM.
                        self.doc = None;
                    } else {
                        self.buffer = None;
                        self.doc = Some(doc);
                    }
                    loaded_hl = Some(hl);
                    let last =
                        u32::try_from(self.line_count().saturating_sub(1)).unwrap_or(u32::MAX);
                    if let Some(sel) = &mut self.selection {
                        sel.anchor.line = sel.anchor.line.min(last);
                        sel.head.line = sel.head.line.min(last);
                        sel.anchor.byte = 0;
                        sel.head.byte = 0;
                    }
                } else {
                    if editable {
                        if let Some(buf) = &mut self.buffer {
                            if doc.mtime.is_some() {
                                buf.disk_mtime = doc.mtime;
                            }
                            buf.external_state = ExternalFileState::Synced;
                        } else {
                            self.buffer = Some(CodeBuffer::from_normalized(
                                &doc.text,
                                doc.line_ending,
                                doc.encoding,
                                doc.mtime,
                            ));
                        }
                        self.doc = None;
                    } else {
                        self.buffer = None;
                    }
                }
                self.error = None;
                self.scroll_line = self.scroll_line.clamp(0.0, self.max_scroll_line());
                if drawing {
                    let request = self.request;
                    match self.media_mut() {
                        Some(media) => {
                            media.doc = request;
                            media.drawing.reset();
                        }
                        None => {
                            let media = MediaView::new(MediaKind::Svg, request);
                            self.content = ViewContent::Media(Box::new(media));
                        }
                    }
                }
                loaded_hl
            }
            Err(err) => {
                if self.is_dirty() {
                    if let Some(buf) = &mut self.buffer {
                        buf.external_state = ExternalFileState::DeletedOnDisk;
                    }
                    return None;
                }
                self.doc = None;
                self.doc_id = None;
                self.buffer = None;
                self.selection = None;
                self.error = Some(err);
                None
            }
        }
    }

    /// The document position under `(x, y)` (clamped to the text).
    pub fn pos_at(&self, x: f32, y: f32, top: f32) -> Option<TextPos> {
        let count = self.line_count();
        if count == 0 {
            return None;
        }
        let l = self.layout;
        if l.line_h <= 0.0 || l.char_w <= 0.0 {
            return None;
        }
        let row = ((y - l.body.y) / l.line_h + top).floor().max(0.0) as usize;
        let col = ((x - l.text.x + self.scroll_x) / l.char_w).round().max(0.0) as usize;
        let (line, col) = self.place_at(row, col);
        let line = line.min(count.saturating_sub(1));
        let byte = document::byte_of_column(self.line_str(line), col);
        Some(TextPos {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            byte: u32::try_from(byte).unwrap_or(u32::MAX),
        })
    }

    /// Cursor position under `(x, y)` using `tab_size` stops for editable buffers.
    pub fn cursor_pos_at(&self, x: f32, y: f32, top: f32, tab_size: usize) -> Option<CursorPos> {
        let buf = self.buffer.as_ref()?;
        let count = buf.line_count();
        if count == 0 {
            return None;
        }
        let l = self.layout;
        if l.line_h <= 0.0 || l.char_w <= 0.0 {
            return None;
        }
        let row = ((y - l.body.y) / l.line_h + top).floor().max(0.0) as usize;
        let col = ((x - l.text.x + self.scroll_x) / l.char_w).round().max(0.0) as usize;
        let (line, col) = self.place_at(row, col);
        let line = line.min(count.saturating_sub(1));
        let byte_col = buf.byte_col_at_visual(line, col, tab_size);
        Some(CursorPos::new(line, byte_col))
    }

    fn offset_of(doc: &Document, pos: TextPos) -> usize {
        let range = doc.line_range(pos.line as usize);
        (range.start + pos.byte as usize).min(range.end)
    }

    /// The selected text (the full lines, even past what is painted).
    pub fn selected_text(&self) -> Option<String> {
        if self.hidden_values {
            return None;
        }
        if let Some(buf) = &self.buffer {
            return buf.selected_text();
        }
        let doc = self.doc.as_ref()?;
        let sel = self.selection.filter(|s| !s.is_empty())?;
        let (start, end) = sel.ordered();
        let (a, b) = (Self::offset_of(doc, start), Self::offset_of(doc, end));
        doc.text.get(a..b).map(str::to_owned)
    }

    pub fn select_all(&mut self) {
        if let Some(buf) = &mut self.buffer {
            buf.select_all();
            return;
        }
        let Some(doc) = &self.doc else {
            return;
        };
        let last = doc.line_count().saturating_sub(1);
        self.selection = Some(TextRange {
            anchor: TextPos::default(),
            head: TextPos {
                line: u32::try_from(last).unwrap_or(u32::MAX),
                byte: u32::try_from(doc.line(last).len()).unwrap_or(u32::MAX),
            },
        });
    }

    /// Jumps to 1-based `line`: it becomes the current line, a third of
    /// the way down.
    pub fn go_to_line(&mut self, line: usize) {
        let count = self.line_count();
        if count == 0 {
            return;
        }
        let index = line.clamp(1, count) - 1;
        if let Some(buf) = &mut self.buffer {
            buf.set_cursor(CursorPos::new(index, 0), false);
        } else {
            let at = TextPos {
                line: u32::try_from(index).unwrap_or(u32::MAX),
                byte: 0,
            };
            self.selection = Some(TextRange::caret(at));
        }
        self.reveal_line(index);
        let third = (self.layout.visible_lines() / 3.0).floor();
        self.scroll_line = (self.row_of(index) as f32 - third).clamp(0.0, self.max_scroll_line());
    }

    /// Selects `len` bytes at byte `col` of 1-based `line` and scrolls to it
    /// (a match of the project search). A line that is gone is the last one.
    pub fn select_match(&mut self, line: usize, col: usize, len: usize) {
        self.go_to_line(line);
        let count = self.line_count();
        if count == 0 {
            return;
        }
        let index = line.clamp(1, count) - 1;
        let text = self.line_str(index).to_owned();
        let boundary = |at: usize| {
            let mut at = at.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let (start, end) = (boundary(col), boundary(col.saturating_add(len)));
        if let Some(buf) = &mut self.buffer {
            buf.set_cursor(CursorPos::new(index, start), false);
            buf.set_cursor(CursorPos::new(index, end), true);
        } else {
            let at = |byte: usize| TextPos {
                line: u32::try_from(index).unwrap_or(u32::MAX),
                byte: u32::try_from(byte).unwrap_or(u32::MAX),
            };
            self.selection = Some(TextRange {
                anchor: at(start),
                head: at(end),
            });
        }
    }

    /// 1-based line «Open in editor» uses: the cursor's/selection's, else the
    /// top visible one.
    pub fn editor_line(&self) -> u32 {
        if let Some(buf) = &self.buffer {
            return u32::try_from(buf.cursor.line + 1).unwrap_or(u32::MAX);
        }
        match self.selection {
            Some(sel) => sel.head.line + 1,
            None => self.line_at_scroll(self.scroll_line) as u32 + 1,
        }
    }
}

/// What [`render_viewer`] needs besides the view.
#[derive(Clone)]
pub struct ViewerParams<'a> {
    /// What depends on an extension shows only while it is on (SPEC 42).
    pub extensions: ExtensionSet,
    /// The details panel of images and PDF is shown (SPEC 23).
    pub details_open: bool,
    pub area: Rect,
    /// Terminal font size in physical pixels, and its line height.
    pub font_px: f32,
    pub line_h: f32,
    /// First visible line drawn this frame (animated with smooth scroll).
    pub top: f32,
    pub badge: Option<GitBadge>,
    /// Name of the external editor for the buttons' tooltips.
    pub editor_name: &'a str,
    /// The diff layout chosen (setting or `Alt+V`); `None`: by width.
    pub diff_layout: Option<DiffLayout>,
    /// «Hunk i / N» of the diff header (SPEC 13 step 17).
    pub hunk_label: Option<String>,
    /// In a window of the mosaic (v0.17.0): the header is the window's
    /// (drag to move it) and offers maximize.
    pub window: Option<ViewerWindow>,
    /// Whether this editor pane holds keyboard focus (shows the beam cursor).
    pub focused: bool,
    /// Tab stop width in columns (`code_editor.tab_size`, 1..=8).
    pub tab_size: u8,
    /// Whether `Tab` inserts spaces (`code_editor.insert_spaces`).
    pub insert_spaces: bool,
    /// The editor's own font size and line height in physical pixels
    /// (SPEC 22); diffs keep the terminal's.
    pub editor_font_px: f32,
    pub editor_line_h: f32,
    /// `code_editor.indent_guides`.
    pub indent_guides: bool,
    /// `code_editor.color_swatches`.
    pub color_swatches: bool,
    /// `code_editor.inline_diagnostics`.
    pub inline_diagnostics: bool,
    /// `code_editor.word_wrap`.
    pub word_wrap: bool,
    /// `code_editor.bracket_matching`.
    pub bracket_matching: bool,
    /// Colors of the code theme (SPEC 22).
    pub code: ResolvedCodeTheme,
    /// Markdown preview settings (SPEC 24).
    pub markdown: crate::config::MarkdownConfig,
}

/// The mosaic window a viewer fills.
#[derive(Debug, Clone, Copy)]
pub struct ViewerWindow {
    pub id: crate::event::TabId,
    pub maximized: bool,
    pub can_maximize: bool,
    /// See [`super::mosaic::PaneItem::detach`].
    pub detach: bool,
    /// It fills a window of its own, whose title bar moves and closes it.
    pub alone: bool,
}

/// What the shared header shows.
/// Preview toggle button shown in the viewer header (SPEC 23 SVG, SPEC 24 Markdown, SPEC 25 HTML).
#[derive(Debug, Clone, Copy)]
enum PreviewToggle {
    Svg {
        showing_source: bool,
    },
    /// The pictures and the lines of a changed SVG.
    SvgDiff {
        showing_lines: bool,
    },
    Markdown {
        showing_preview: bool,
    },
    Html,
    /// The eye of a `.env` (v1.10.0).
    Env {
        hidden: bool,
    },
}

struct HeaderInfo<'a> {
    path: &'a std::path::Path,
    title: String,
    search: Option<&'a ViewerSearch>,
    goto: Option<&'a str>,
    /// The file/diff switch: `Some(true)` in the diff («Show file»),
    /// `Some(false)` in the viewer of a changed file («Show diff»).
    toggle: Option<bool>,
    /// The diff's mode and layout.
    diff: Option<(DiffMode, DiffLayout)>,
    /// No file behind the text (Git Output): no path buttons.
    in_memory: bool,
    /// Shows a subtle `Read-only` pill badge next to the path (SPEC 18).
    read_only: bool,
    /// An image or PDF: nothing to open in an editor (SPEC 23).
    media: bool,
    /// There is text to search.
    searchable: bool,
    /// Preview toggle for SVG (SPEC 23) or Markdown (SPEC 24).
    preview: Option<PreviewToggle>,
    /// An image: whether its details panel is open.
    details: Option<bool>,
    /// A diff with unsaved changes.
    dirty: bool,
    /// The file of a read-only diff: whether it is there to open.
    open_file: Option<bool>,
}

/// Draws `view` in `params.area`: header, then the code, the diff or an
/// empty state.
#[allow(clippy::too_many_arguments)]
pub fn render_viewer(
    view: &mut TabView,
    params: &ViewerParams,
    ui: &UiState,
    theme: &Theme,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    let area = params.area;
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    p.base(area, rgba(theme.background, 1.0), area);
    // In a mosaic window the bar is as compact as a terminal window's header.
    let header_h = if params.window.is_some() {
        p.s(crate::ui::mosaic::HEADER_H)
    } else {
        p.s(metric_titlebar_h())
    };
    let header = Rect::new(area.x, area.y, area.w, header_h.min(area.h));
    let body = Rect::new(
        area.x,
        header.bottom(),
        area.w,
        (area.bottom() - header.bottom()).max(0.0),
    );
    // The editor has its own size and line height; diffs the terminal's.
    let (font_px, line_h) = if matches!(view, TabView::File(_)) {
        (params.editor_font_px, params.editor_line_h)
    } else {
        (params.font_px, params.line_h)
    };
    let char_w = {
        let probe = p.text(
            &"0".repeat(64),
            super::text::UiFont::Mono,
            font_px / scale,
            design::WEIGHT_REGULAR,
            None,
        );
        (probe.width / 64.0).max(1.0)
    };
    let layout = ViewerLayout {
        area,
        body,
        text: body,
        line_h: line_h.max(1.0),
        char_w,
    };
    match view {
        TabView::Terminal => {}
        #[cfg(feature = "sql")]
        TabView::Sql(window) => {
            let info = HeaderInfo {
                path: std::path::Path::new(""),
                title: window.title(),
                search: None,
                goto: None,
                toggle: None,
                diff: None,
                in_memory: true,
                read_only: false,
                media: false,
                searchable: false,
                preview: None,
                details: None,
                dirty: false,
                open_file: None,
            };
            render_header(&mut p, &info, params, ui, hits, header);
            drop(info);
            let data = crate::ui::sql::window::Draw {
                max_chars: window.max_cell_chars,
                now: Instant::now(),
            };
            crate::ui::sql::window::draw(&mut p, window, params, &data, ui, hits, body);
        }
        TabView::Api(window) => {
            let info = HeaderInfo {
                path: std::path::Path::new(""),
                title: window.title(),
                // The window searches above its response.
                search: None,
                goto: None,
                toggle: None,
                diff: None,
                in_memory: true,
                read_only: window.read_only,
                media: false,
                searchable: false,
                preview: None,
                details: None,
                dirty: false,
                open_file: None,
            };
            render_header(&mut p, &info, params, ui, hits, header);
            drop(info);
            window.content = body;
            crate::ui::api::window::draw(&mut p, window, params, ui, hits, body);
        }
        TabView::File(editor) => {
            let show_tabs = !editor.is_git_output();
            let pane_id = params.window.map_or(TabId(0), |w| w.id);
            let body = if show_tabs {
                let tab_h = p.s(metric_row_compact_h() + 2.0).min(body.h);
                let tab_bar = Rect::new(body.x, body.y, body.w, tab_h);
                render_editor_tab_bar(&mut p, editor, pane_id, ui, hits, tab_bar);
                Rect::new(
                    body.x,
                    tab_bar.bottom(),
                    body.w,
                    (body.bottom() - tab_bar.bottom()).max(0.0),
                )
            } else {
                editor.tab_bar_rect = Rect::default();
                editor.tab_rects.clear();
                body
            };
            let problems_open = editor.problems_open && !editor.is_git_output();
            let problems_filter = editor.problems_filter;
            let problems_height = editor.problems_height;
            let problems_scroll_y = editor.problems_scroll_y;
            let mut new_problems_scroll_y = problems_scroll_y;
            let mut new_problems_rect = Rect::default();
            editor.details.rect = Rect::default();
            let mut panel = std::mem::take(&mut editor.details);
            if let Some(view) = editor.active_view_mut() {
                let info = HeaderInfo {
                    path: &view.path,
                    title: view.relative.clone(),
                    search: view.search.as_ref(),
                    goto: view.goto.as_deref(),
                    toggle: params.badge.map(|_| false),
                    diff: None,
                    in_memory: view.git_output.is_some(),
                    read_only: view.read_only && view.git_output.is_none(),
                    media: view.showing_image(),
                    searchable: !view.showing_image()
                        || view.media().is_some_and(|m| m.pdf.is_some()),
                    details: view.showing_image().then_some(params.details_open),
                    dirty: false,
                    open_file: None,
                    preview: view
                        .media()
                        .filter(|m| m.kind == MediaKind::Svg)
                        .map(|m| PreviewToggle::Svg {
                            showing_source: m.show_source,
                        })
                        .or_else(|| {
                            (view.is_markdown() && view.is_loaded()).then(|| {
                                PreviewToggle::Markdown {
                                    showing_preview: view.showing_markdown(),
                                }
                            })
                        })
                        .or_else(|| {
                            let on = params.extensions.contains(ExtensionId::Browser);
                            (on && view.is_html() && view.is_loaded())
                                .then_some(PreviewToggle::Html)
                        })
                        .or_else(|| {
                            let env = crate::project::env::holds_values(&view.path);
                            (env && view.is_loaded()).then_some(PreviewToggle::Env {
                                hidden: view.hidden_values,
                            })
                        }),
                };
                render_header(&mut p, &info, params, ui, hits, header);
                let mut body = body;
                if view.is_editable()
                    && let Some(search) = view.search.as_ref().filter(|s| s.replace_open)
                {
                    let bar_h = p.s(metric_control_h() + SPACE[2] * 2.0).min(body.h);
                    let replace_bar = Rect::new(body.x, body.y, body.w, bar_h);
                    render_replace_bar(&mut p, search, ui, hits, replace_bar);
                    body = Rect::new(
                        body.x,
                        replace_bar.bottom(),
                        body.w,
                        (body.bottom() - replace_bar.bottom()).max(0.0),
                    );
                }
                if let Some(ext_state) = view
                    .buffer
                    .as_ref()
                    .map(|b| b.external_state)
                    .filter(|s| *s != ExternalFileState::Synced)
                {
                    let banner = take_banner(&p, &mut body);
                    render_external_banner(&mut p, ext_state, ui, hits, banner);
                }
                if let Some(strip) = view.lsp_strip.as_ref().filter(|_| view.is_editable()) {
                    let banner = take_banner(&p, &mut body);
                    render_lsp_strip(&mut p, strip, ui, hits, banner);
                }
                let show_footer = view.git_output.is_none()
                    && !view.showing_image()
                    && !view.showing_markdown()
                    && view.error.is_none()
                    && (view.buffer.is_some() || view.doc.is_some())
                    && body.h >= p.s(64.0);
                let footer = if show_footer {
                    let fh = p.s(22.0);
                    let frect = Rect::new(body.x, body.bottom() - fh, body.w, fh);
                    body = Rect::new(body.x, body.y, body.w, (body.h - fh).max(0.0));
                    Some(frect)
                } else {
                    None
                };
                let problems_tray = if problems_open
                    && !view.showing_image()
                    && !view.showing_markdown()
                    && view.error.is_none()
                    && (view.buffer.is_some() || view.doc.is_some())
                    && body.h >= p.s(problems::PROBLEMS_MIN_HEIGHT + 40.0)
                {
                    let min_h = p.s(problems::PROBLEMS_MIN_HEIGHT);
                    let max_h = (body.h * problems::PROBLEMS_MAX_RATIO).max(min_h);
                    let tray_h = p.s(problems_height).clamp(min_h, max_h);
                    let rect = Rect::new(body.x, body.bottom() - tray_h, body.w, tray_h);
                    body = Rect::new(body.x, body.y, body.w, (body.h - tray_h).max(0.0));
                    Some(rect)
                } else {
                    None
                };
                view.layout = ViewerLayout {
                    area,
                    body,
                    text: body,
                    line_h: line_h.max(1.0),
                    char_w,
                };
                if let Some(err) = view.error.clone() {
                    render_error(&mut p, ui, hits, body, &err, false);
                } else if view.showing_image() {
                    let mut image = body;
                    if params.details_open {
                        let width = p.s(details::WIDTH).min(body.w * 0.45).floor();
                        image.w -= width;
                        panel.rect = Rect::new(image.right(), body.y, width, body.h);
                        let name = view.file_name();
                        let relative = view.relative.clone();
                        let sent = view.media().and_then(|m| m.details.as_deref());
                        let page = view.media().and_then(MediaView::page_size);
                        let rows = details::rows(&name, &relative, sent, page);
                        details::render(&mut p, &mut panel, &rows, ui, hits);
                    }
                    if let ViewContent::Media(shown) = &mut view.content {
                        media::render(&mut p, shown, view.search.as_ref(), ui, hits, image);
                    }
                } else if view.showing_markdown() {
                    let base_dir = view.path.parent();
                    if let Some(md) = view.markdown.as_mut() {
                        // The tables and rules of the document.
                        p.lines = true;
                        markdown::render(
                            &mut p,
                            md,
                            base_dir,
                            &params.code,
                            params.markdown,
                            ui,
                            hits,
                            body,
                        );
                    }
                } else {
                    if view.buffer.is_some() || view.doc.is_some() {
                        code::render_code(&mut p, view, params, ui, hits, body);
                    }
                    render_popups(&mut p, view, params, ui, hits, body);
                    if let Some(tray) = problems_tray {
                        new_problems_rect = tray;
                        new_problems_scroll_y = problems::render_problems(
                            &mut p,
                            view,
                            problems_filter,
                            problems_scroll_y,
                            params.extensions.contains(ExtensionId::Linters),
                            ui,
                            hits,
                            tray,
                        );
                    }
                    if let Some(footer_rect) = footer {
                        render_editor_footer(&mut p, view, ui, hits, params, footer_rect);
                    }
                }
            }
            editor.details = panel;
            editor.problems_scroll_y = new_problems_scroll_y;
            editor.problems_rect = new_problems_rect;
        }
        TabView::Diff(view) => {
            let shown =
                params
                    .diff_layout
                    .unwrap_or(if body.w / char_w >= diff::SIDE_BY_SIDE_COLUMNS {
                        DiffLayout::SideBySide
                    } else {
                        DiffLayout::Inline
                    });
            let mut params = params.clone();
            if shown != view.shown {
                view.set_layout(shown);
                params.top = view.scroll();
            }
            let params = &params;
            let info = HeaderInfo {
                path: &view.path,
                title: view.title(),
                search: view.search.as_ref(),
                goto: view.edited().and_then(|v| v.goto.as_deref()),
                toggle: (!view.texts).then_some(true),
                diff: (!view.texts).then_some((view.mode, shown)),
                in_memory: view.texts,
                read_only: view.is_read_only(),
                dirty: view.is_dirty(),
                open_file: (view.is_read_only() && !view.texts)
                    .then(|| view.model.as_ref().is_some_and(|m| m.on_disk)),
                media: view.showing_image(),
                searchable: !view.showing_image() && !view.hidden_values && view.preview.is_none(),
                preview: view
                    .drawing_source()
                    .map(|showing_lines| PreviewToggle::SvgDiff { showing_lines })
                    .or_else(|| {
                        view.holds_values().then_some(PreviewToggle::Env {
                            hidden: view.hidden_values,
                        })
                    })
                    .or_else(|| {
                        view.is_markdown().then_some(PreviewToggle::Markdown {
                            showing_preview: view.preview.is_some(),
                        })
                    }),
                details: None,
            };
            render_header(&mut p, &info, params, ui, hits, header);
            let mut body = body;
            if !view.showing_image()
                && let Some(editor) = view.live_editor()
            {
                let disk = editor.buffer.as_ref().map(|b| b.external_state);
                if let Some(state) = disk.filter(|s| *s != ExternalFileState::Synced) {
                    let banner = take_banner(&p, &mut body);
                    render_external_banner(&mut p, state, ui, hits, banner);
                }
                let strip = editor.lsp_strip.as_ref();
                if let Some(strip) = strip.filter(|_| editor.is_editable()) {
                    let banner = take_banner(&p, &mut body);
                    render_lsp_strip(&mut p, strip, ui, hits, banner);
                }
            }
            view.layout = ViewerLayout {
                body,
                text: body,
                ..layout
            };
            if view.showing_image() {
                diff::render_media(&mut p, view, ui, hits, body);
                return;
            }
            if let Some(err) = view.error.clone() {
                render_error(&mut p, ui, hits, body, &err, true);
                return;
            }
            if view.is_deleted() {
                let banner = take_banner(&p, &mut body);
                let color = p.tokens().warning;
                let message = "This file was deleted.";
                render_banner(&mut p, color, message, &[], ui, hits, banner);
                view.layout.body = body;
                view.layout.text = body;
            }
            if view.preview.is_some() {
                view.layout.body = body;
                view.layout.text = body;
                diff_md::render(&mut p, view, params, ui, hits, body);
                return;
            }
            if view.model.as_ref().is_some_and(|m| m.unchanged())
                && view.rows.len() <= 1
                && !(view.live && view.was_edited)
            {
                widgets::empty_state(
                    &mut p,
                    body,
                    Icon::Check,
                    "No changes",
                    &format!("Nothing changed in {} mode", view.mode.label()),
                );
                return;
            }
            diff::render_diff_body(&mut p, view, params, ui, hits, body);
            if let Some(editor) = view.edited_mut() {
                render_popups(&mut p, editor, params, ui, hits, body);
            }
        }
    }
}

/// What the editor shows over the text of `view`: the signature, and one of
/// the popups at the cursor or the pointer.
fn render_popups(
    p: &mut Painter,
    view: &mut FileView,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    if view.is_editable()
        && let Some(sig) = view.lsp_signature.as_ref()
    {
        complete::render_signature_bar(p, view, sig, params, body);
    }
    if view.is_editable()
        && let Some(actions) = view.lsp_code_actions.as_ref()
    {
        complete::render_code_actions_popup(p, view, actions, params, body);
    } else if view.is_editable() && view.color_popup.is_some() {
        color_popup::render(p, view, params, ui, hits, body);
    } else if view.is_editable()
        && let Some(popup) = view.completion.as_ref()
    {
        complete::render_completion_popup(p, view, popup, params, ui, hits, body);
    } else if view.lsp_loading() {
        complete::render_loading_types(p, view, params, body);
    } else if let Some(hover) = view.lsp_hover.as_ref() {
        complete::render_hover_card(p, view, hover, params, body);
    }
}

/// Draws the horizontal internal tab strip of an [`EditorWindow`] (SPEC 18).
fn render_editor_tab_bar(
    p: &mut Painter,
    editor: &mut EditorWindow,
    pane_id: TabId,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    bar: Rect,
) {
    let t = *p.tokens();
    editor.tab_bar_rect = bar;
    editor.tab_rects.clear();
    if bar.h <= 1.0 || bar.w <= 1.0 {
        return;
    }
    p.base(bar, rgba(t.surface, 1.0), bar);
    let hl = p.hairline();
    p.rect(
        Rect::new(bar.x, bar.bottom() - hl, bar.w, hl),
        rgba(t.border, 1.0),
        None,
        0.0,
        bar,
    );
    hits.push(HitRegion {
        id: WidgetId::EditorTabBar(pane_id),
        rect: bar,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });

    // Disambiguate duplicate file names with their immediate parent directory.
    let names: Vec<String> = editor.tabs.iter().map(FileView::file_name).collect();
    let labels: Vec<String> = editor
        .tabs
        .iter()
        .enumerate()
        .map(|(i, tab)| {
            let dup = names
                .iter()
                .enumerate()
                .any(|(j, other)| j != i && other.eq_ignore_ascii_case(&names[i]));
            if dup
                && let Some(parent) = tab
                    .path
                    .parent()
                    .and_then(|d| d.file_name())
                    .map(|n| n.to_string_lossy())
            {
                format!("{parent}/{}", names[i])
            } else {
                names[i].clone()
            }
        })
        .collect();

    let pad_x = p.s(SPACE[3]);
    let gap = p.s(SPACE[2]);
    let icon_px = p.s(ICON_SM);
    let close_px = p.s(ICON_SM + 4.0);
    let min_w = p.s(84.0);
    let max_w = p.s(220.0);

    let widths: Vec<f32> = labels
        .iter()
        .map(|label| {
            let shaped = p.styled(label, LABEL, None);
            (pad_x + icon_px + gap + shaped.width + gap + close_px + pad_x * 0.6)
                .clamp(min_w, max_w)
                .ceil()
        })
        .collect();
    let total_w: f32 = widths.iter().sum();
    editor.max_tab_scroll_x = (total_w - bar.w).max(0.0);
    editor.tab_scroll_x = editor.tab_scroll_x.clamp(0.0, editor.max_tab_scroll_x);

    let mut x = bar.x - editor.tab_scroll_x;
    for (i, tab) in editor.tabs.iter().enumerate() {
        let w = widths[i];
        let rect = Rect::new(x, bar.y, w, bar.h - hl);
        editor.tab_rects.push(rect);
        x += w;

        let clip = rect.intersect(bar);
        if clip.is_empty() {
            continue;
        }
        let active = i == editor.active;
        let tab_id = WidgetId::EditorTab(pane_id, i as u16);
        let close_id = WidgetId::EditorTabClose(pane_id, i as u16);
        let hovered = ui.hovered == Some(tab_id) || ui.hovered == Some(close_id);
        let is_dragged = editor
            .drag_tab
            .as_ref()
            .is_some_and(|d| d.active && d.index == i);

        if active {
            p.rect(rect, rgba(p.theme.background, 1.0), None, 0.0, clip);
            let bar_h = p.s(2.0).max(2.0);
            p.rect(
                Rect::new(rect.x, rect.y, rect.w, bar_h),
                rgba(t.accent, 1.0),
                None,
                0.0,
                clip,
            );
        } else if hovered || is_dragged {
            p.rect(rect, p.hover_fill(1.0), None, 0.0, clip);
        }
        p.rect(
            Rect::new(
                rect.right() - hl,
                rect.y + p.s(4.0),
                hl,
                (rect.h - p.s(8.0)).max(0.0),
            ),
            rgba(t.border, 0.7),
            None,
            0.0,
            clip,
        );

        let icon = file_icon(&names[i]);
        let icon_slot = Rect::new(rect.x + pad_x, rect.y, icon_px, rect.h);
        p.file_icon(
            icon,
            icon_slot,
            icon_px,
            if active { 1.0 } else { 0.8 },
            clip,
        );

        let close_rect = Rect::new(
            rect.right() - pad_x * 0.6 - close_px,
            rect.y + ((rect.h - close_px) * 0.5).floor(),
            close_px,
            close_px,
        );
        let text_x = icon_slot.right() + gap;
        let text_w = (close_rect.x - gap * 0.5 - text_x).max(0.0);
        if text_w > 4.0 {
            let style = if active { LABEL_STRONG } else { LABEL };
            let shaped = p.styled(&labels[i], style, Some(text_w));
            let color = if active {
                p.fg(0.95)
            } else {
                rgba(t.text_muted, 1.0)
            };
            p.emit_centered_y(&shaped, text_x, rect.y, rect.h, color, clip);
        }

        let dirty = tab.is_dirty();
        let show_close = hovered || (active && !dirty);
        if dirty && !hovered {
            let dot = p.s(7.0).max(5.0);
            let dot_rect = Rect::new(
                close_rect.x + ((close_rect.w - dot) * 0.5).floor(),
                close_rect.y + ((close_rect.h - dot) * 0.5).floor(),
                dot,
                dot,
            );
            p.rect(dot_rect, rgba(t.accent, 1.0), None, dot * 0.5, clip);
        } else if show_close {
            if ui.hovered == Some(close_id) {
                p.rect(
                    close_rect,
                    p.pressed_fill(1.0),
                    None,
                    p.s(radius_sm()),
                    clip,
                );
            }
            let close_color = if ui.hovered == Some(close_id) {
                p.fg(1.0)
            } else {
                rgba(t.text_muted, 0.9)
            };
            p.icon(
                Icon::Close,
                close_rect,
                p.s(ICON_SM - 2.0),
                close_color,
                clip,
            );
        }

        hits.push(HitRegion {
            id: tab_id,
            rect: clip,
            cursor: CursorIcon::Pointer,
            tooltip: Some(tab.relative.clone()),
            enabled: true,
        });
        let close_clip = close_rect.intersect(clip);
        if !close_clip.is_empty() && (show_close || dirty) {
            hits.push(HitRegion {
                id: close_id,
                rect: close_clip,
                cursor: CursorIcon::Pointer,
                tooltip: Some("Close tab".to_owned()),
                enabled: true,
            });
        }
    }
}

/// Room the header keeps for the name of the file.
const MIN_NAME_W: f32 = 40.0;

fn render_header(
    p: &mut Painter,
    info: &HeaderInfo,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    header: Rect,
) {
    let t = *p.tokens();
    if let Some(window) = params.window {
        // The window's header: a press on its free space drags it.
        if !window.alone {
            hits.push(HitRegion {
                id: WidgetId::Pane(window.id, crate::ui::mosaic::PanePart::Header),
                rect: header,
                cursor: winit::window::CursorIcon::Grab,
                tooltip: None,
                enabled: true,
            });
        }
    } else {
        p.base(header, rgba(t.surface, 1.0), header);
    }
    let line = p.hairline();
    // As under the header of a terminal's window.
    p.with_lines(|p| {
        let rect = Rect::new(header.x, header.bottom() - line, header.w, line);
        p.rect(rect, rgba(t.border, 1.0), None, 0.0, header);
    });
    // Compact (a mosaic window): small icons and plain text, like the
    // terminal windows' headers.
    let compact = params.window.is_some();
    let pad = if compact {
        p.s(SPACE[3])
    } else {
        p.s(SPACE[4])
    };
    let gap = if compact {
        p.s(SPACE[1])
    } else {
        p.s(SPACE[2])
    };
    let button = if compact {
        (header.h - p.s(SPACE[3])).max(1.0)
    } else {
        p.s(metric_control_h())
    };
    let by = header.y + ((header.h - button) * 0.5).floor();

    // Right to left: close, copy path, open in editor, search, file/diff.
    let mut right = header.right() - pad;
    let find = if cfg!(target_os = "macos") {
        "Find (Cmd+F)"
    } else {
        "Find (Ctrl+F)"
    };
    let mut buttons = Vec::new();
    if !params.window.is_some_and(|w| w.alone) {
        buttons.push((ViewerAction::Close, Icon::Close, "Close (Esc)".to_owned()));
    }
    if params.window.is_some_and(|w| w.detach) {
        buttons.push((
            ViewerAction::Detach,
            Icon::PictureInPicture,
            "Open in a new window".to_owned(),
        ));
    }
    if let Some(window) = params.window.filter(|w| w.can_maximize || w.maximized) {
        let (icon, tip) = if window.maximized {
            (Icon::Restore, "Restore")
        } else {
            (Icon::Maximize, "Maximize")
        };
        buttons.push((ViewerAction::Maximize, icon, tip.to_owned()));
    }
    if !info.in_memory {
        buttons.push((ViewerAction::CopyPath, Icon::Copy, "Copy path".to_owned()));
    }
    if !info.in_memory && !info.media {
        buttons.push((
            ViewerAction::OpenInEditor,
            // Not the pop-out arrow: that read as «new window».
            Icon::Pencil,
            format!("Open in {}", params.editor_name),
        ));
    }
    if info.searchable {
        buttons.push((ViewerAction::Search, Icon::Search, find.to_owned()));
    }
    if let Some(open) = info.details {
        let keys = if cfg!(target_os = "macos") {
            "Cmd+Shift+I"
        } else {
            "Ctrl+Shift+I"
        };
        let what = if open { "Hide details" } else { "Show details" };
        buttons.push((
            ViewerAction::ToggleDetails,
            Icon::Info,
            format!("{what} ({keys})"),
        ));
    }
    if let Some(toggle) = info.preview {
        let keys = if cfg!(target_os = "macos") {
            "Cmd+Shift+V"
        } else {
            "Ctrl+Shift+V"
        };
        let (icon, what) = match toggle {
            PreviewToggle::Svg { showing_source } => (
                Icon::FileCode,
                if showing_source {
                    "Show image"
                } else {
                    "Show code"
                },
            ),
            PreviewToggle::SvgDiff {
                showing_lines: true,
            } => (Icon::Eye, "Show images"),
            PreviewToggle::SvgDiff {
                showing_lines: false,
            } => (Icon::GitCompare, "Show line diff"),
            PreviewToggle::Markdown {
                showing_preview: true,
            } if info.diff.is_some() => (Icon::GitCompare, "Show line diff"),
            PreviewToggle::Markdown { showing_preview } => (
                if showing_preview {
                    Icon::FileCode
                } else {
                    Icon::Eye
                },
                if showing_preview { "Code" } else { "Preview" },
            ),
            PreviewToggle::Html => (Icon::Eye, "Live Preview"),
            PreviewToggle::Env { hidden: true } => (Icon::Eye, "Show values"),
            PreviewToggle::Env { hidden: false } => (Icon::EyeOff, "Hide values"),
        };
        // Ctrl+V pastes once the values show.
        let keys = match (toggle, cfg!(target_os = "macos")) {
            (PreviewToggle::Env { hidden: true }, true) => "Cmd+V",
            (PreviewToggle::Env { hidden: true }, false) => "Ctrl+V",
            _ => keys,
        };
        buttons.push((ViewerAction::ToggleSource, icon, format!("{what} ({keys})")));
    }
    match info.toggle {
        Some(true) if info.open_file.is_some() => buttons.push((
            ViewerAction::ToggleDiff,
            Icon::FileCode,
            if info.open_file == Some(true) {
                "Open file".to_owned()
            } else {
                "The file is not there any more".to_owned()
            },
        )),
        Some(true) => buttons.push((
            ViewerAction::ToggleDiff,
            Icon::FileCode,
            "Show file".to_owned(),
        )),
        Some(false) => buttons.push((
            ViewerAction::ToggleDiff,
            Icon::GitCompare,
            "Show diff".to_owned(),
        )),
        None => {}
    }
    // In a narrow window the last ones go, so they never cover the name.
    let icon_px = p.s(if compact { ICON_SM } else { ICON_MD });
    let badge_w = params.badge.map_or(0.0, |_| p.s(SPACE[5]));
    let name = header.x + pad + icon_px + p.s(SPACE[2]) + badge_w;
    let room = right - gap - p.s(MIN_NAME_W) - name;
    buttons.truncate(widgets::buttons_that_fit(room, button, gap));
    for (action, icon, tip) in buttons {
        right -= button;
        let rect = Rect::new(right, by, button, button);
        if action == ViewerAction::ToggleDiff && info.open_file == Some(false) {
            let color = rgba(t.text_muted, 0.4);
            p.icon(icon, rect, icon_px, color, header);
            hits.push(HitRegion {
                id: WidgetId::ViewerAction(action),
                rect,
                cursor: CursorIcon::Default,
                tooltip: Some(tip),
                enabled: false,
            });
            right -= gap;
            continue;
        }
        if compact {
            let icon_px = p.s(ICON_SM);
            widgets::bar_button(
                p,
                ui,
                hits,
                rect,
                icon,
                icon_px,
                WidgetId::ViewerAction(action),
                false,
                Some(tip),
                header,
            );
            right -= gap;
            continue;
        }
        widgets::icon_button(
            p,
            ui,
            hits,
            rect,
            icon,
            WidgetId::ViewerAction(action),
            header,
        );
        if let Some(hit) = hits.last_mut() {
            hit.tooltip = Some(tip);
        }
        right -= gap;
    }
    if let Some((mode, layout)) = info.diff
        && compact
    {
        // Plain text: the layout switch, the modes (the current one in the
        // foreground), the hunk. A narrow window keeps room for the title:
        // first the hunk and the switch go, then the modes.
        let narrow = header.w < p.s(560.0);
        let tiny = header.w < p.s(400.0);
        right -= gap * 2.0;
        let label = layout.other().label();
        if !narrow {
            right = compact_text(
                p,
                ui,
                hits,
                right,
                header,
                label,
                false,
                WidgetId::ViewerAction(ViewerAction::ToggleLayout),
            );
            if let Some(hit) = hits.last_mut() {
                hit.tooltip = Some(format!("Show {}", label.to_lowercase()));
            }
            right -= gap * 3.0;
        }
        for m in DiffMode::ALL
            .iter()
            .rev()
            .filter(|_| !tiny && mode.selectable())
        {
            right = compact_text(
                p,
                ui,
                hits,
                right,
                header,
                m.label(),
                *m == mode,
                WidgetId::DiffModeSelect(*m),
            );
            right -= gap;
        }
        right -= gap * 2.0;
        if let Some(hunk) = params.hunk_label.as_ref().filter(|_| !narrow) {
            let shaped = p.styled(hunk, CAPTION, None);
            right -= shaped.width;
            let muted = rgba(t.text_muted, 1.0);
            p.emit_centered_y(&shaped, right, header.y, header.h, muted, header);
            right -= gap * 3.0;
        }
    } else if let Some((mode, layout)) = info.diff {
        // The layout switch, then the mode selector.
        let label = layout.other().label();
        let w = button_width(p, label, false);
        right -= w;
        let alt = if cfg!(target_os = "macos") {
            "Option+V"
        } else {
            "Alt+V"
        };
        widgets::button(
            p,
            ui,
            hits,
            right,
            by,
            label,
            None,
            ButtonKind::Ghost,
            WidgetId::ViewerAction(ViewerAction::ToggleLayout),
            header,
        );
        if let Some(hit) = hits.last_mut() {
            hit.tooltip = Some(format!("Show {} ({alt})", label.to_lowercase()));
        }
        right -= gap;
        for m in DiffMode::ALL.iter().rev().filter(|_| mode.selectable()) {
            let w = button_width(p, m.label(), false);
            right -= w;
            let kind = if *m == mode {
                ButtonKind::Secondary
            } else {
                ButtonKind::Ghost
            };
            widgets::button(
                p,
                ui,
                hits,
                right,
                by,
                m.label(),
                None,
                kind,
                WidgetId::DiffModeSelect(*m),
                header,
            );
        }
        right -= gap;
        if let Some(hunk) = &params.hunk_label {
            let shaped = p.styled(hunk, LABEL, None);
            right -= shaped.width;
            let muted = rgba(t.text_muted, 1.0);
            p.emit_centered_y(&shaped, right, header.y, header.h, muted, header);
            right -= gap * 2.0;
        }
    }
    if let Some(search) = info.search {
        // `Aa`, the counter, then the field.
        let aa = p.styled("Aa", LABEL_STRONG, None);
        right -= button;
        let rect = Rect::new(right, by, button, button);
        let id = WidgetId::ViewerAction(ViewerAction::SearchCase);
        let state = widgets::Interaction::of(ui, id);
        let radius = p.s(design::radius_md());
        if search.case_sensitive {
            p.rect(rect, rgba(t.accent_soft, 1.0), None, radius, header);
        } else if let Some(tint) = state.tint(&t) {
            p.rect(rect, tint, None, radius, header);
        }
        let color = if search.case_sensitive {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.emit_centered_y(
            &aa,
            rect.x + ((rect.w - aa.width) * 0.5).floor(),
            rect.y,
            rect.h,
            color,
            header,
        );
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: Some("Match case".to_owned()),
            enabled: true,
        });
        right -= gap;
        let counter = search.counter();
        if !counter.is_empty() {
            let shaped = p.styled(&counter, LABEL, None);
            right -= shaped.width;
            let muted = rgba(t.text_muted, 1.0);
            p.emit_centered_y(&shaped, right, header.y, header.h, muted, header);
            right -= gap;
        }
        let avail = (right - header.x - pad).max(p.s(110.0));
        let w = p.s(220.0).min(avail);
        let fx = (right - w).max(header.x + pad);
        let fw = (right - fx).max(p.s(110.0)).min(w);
        right = fx;
        let rect = Rect::new(fx, by, fw, button);
        let edit = (search.focused && !search.replace_focused).then_some(EditView {
            text: &search.query,
            cursor: search.query.len(),
            all_selected: false,
        });
        widgets::text_field(
            p,
            hits,
            rect,
            &search.query,
            edit,
            "Find",
            search.done && !search.query.is_empty() && search.matches.is_empty(),
            WidgetId::ViewerAction(ViewerAction::Search),
            header,
        );
        right -= gap;
        if !info.read_only && !info.in_memory && info.diff.is_none() {
            right -= button;
            let toggle_rect = Rect::new(right, by, button, button);
            let chevron = if search.replace_open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            let tip = if search.replace_open {
                "Hide Replace"
            } else if cfg!(target_os = "macos") {
                "Show Replace (Cmd+Option+F)"
            } else {
                "Show Replace (Ctrl+H)"
            };
            widgets::bar_button(
                p,
                ui,
                hits,
                toggle_rect,
                chevron,
                p.s(ICON_SM),
                WidgetId::ViewerAction(ViewerAction::ToggleReplace),
                search.replace_open,
                Some(tip.to_owned()),
                header,
            );
            right -= gap;
        }
    }
    if let Some(text) = info.goto {
        let w = p.s(140.0);
        right -= w;
        let rect = Rect::new(right, by, w, button);
        let edit = EditView {
            text,
            cursor: text.len(),
            all_selected: false,
        };
        widgets::text_field(
            p,
            hits,
            rect,
            text,
            Some(edit),
            "Go to line",
            false,
            WidgetId::ViewerAction(ViewerAction::GoToLine),
            header,
        );
        right -= gap;
    }

    let mut x = header.x + pad;
    let icon = file_icon(
        info.path
            .file_name()
            .map(|n| n.to_string_lossy())
            .as_deref()
            .unwrap_or(""),
    );
    p.file_icon(
        icon,
        Rect::new(x, header.y, icon_px, header.h),
        icon_px,
        1.0,
        header,
    );
    x += icon_px + p.s(SPACE[2]);
    let ro_pill = info.read_only.then(|| {
        let shaped = p.styled("Read-only", CAPTION, None);
        let pad_x = p.s(SPACE[2]);
        let w = (shaped.width + pad_x * 2.0).ceil();
        (shaped, pad_x, w)
    });
    let ro_w = ro_pill.as_ref().map_or(0.0, |(_, _, w)| *w + gap);
    let dot = if info.dirty { p.s(8.0) + gap } else { 0.0 };
    let max_w = (right - gap - badge_w - ro_w - dot - x).max(0.0);
    let style = if compact { LABEL_STRONG } else { MONO };
    let path = truncate_middle(p, &info.title, max_w, style);
    let fg = p.fg(1.0);
    p.emit_centered_y(&path, x, header.y, header.h, fg, header);
    x += path.width + gap;
    if info.dirty {
        let size = p.s(8.0).floor();
        let y = header.y + ((header.h - size) * 0.5).floor();
        let color = rgba(t.accent, 1.0);
        p.rect(Rect::new(x, y, size, size), color, None, size * 0.5, header);
        x += dot;
    }
    if let Some(badge) = params.badge {
        let letter = p.styled(badge.letter(), LABEL_STRONG, None);
        let color = rgba(badge_color(&t, badge), 1.0);
        p.emit_centered_y(&letter, x, header.y, header.h, color, header);
        x += letter.width + gap;
    }
    if let Some((shaped, pad_x, w)) = ro_pill
        && x + w <= right
    {
        let pill_h = p.s(18.0).min((header.h - p.s(SPACE[2])).max(1.0));
        let pill = Rect::new(x, header.y + ((header.h - pill_h) * 0.5).floor(), w, pill_h);
        p.rect(
            pill,
            p.fg(0.06),
            Some(rgba(t.border, 0.9)),
            p.s(radius_md()),
            header,
        );
        p.emit_centered_y(
            &shaped,
            pill.x + pad_x,
            pill.y,
            pill.h,
            rgba(t.text_muted, 1.0),
            header,
        );
    }
}

/// Draws the expandable Replace bar below the tab bar when `replace_open` is
/// active on an editable file (SPEC 18).
fn render_replace_bar(
    p: &mut Painter,
    search: &ViewerSearch,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    bar: Rect,
) {
    if bar.h <= 1.0 || bar.w <= 1.0 {
        return;
    }
    let t = *p.tokens();
    let hl = p.hairline();
    p.base(bar, rgba(t.surface, 1.0), bar);
    p.rect(
        Rect::new(bar.x, bar.bottom() - hl, bar.w, hl),
        rgba(t.border, 1.0),
        None,
        0.0,
        bar,
    );

    let pad = p.s(SPACE[3]);
    let gap = p.s(SPACE[2]);
    let ctrl_h = p
        .s(metric_control_h())
        .min((bar.h - p.s(SPACE[2])).max(1.0));
    let cy = bar.y + ((bar.h - ctrl_h) * 0.5).floor();
    let mut right = bar.right() - pad;

    let all_tip = if cfg!(target_os = "macos") {
        "Replace All (Cmd+Option+Enter)"
    } else {
        "Replace All (Ctrl+Alt+Enter)"
    };
    for (label, action, tip) in [
        ("Replace All", ViewerAction::ReplaceAll, all_tip),
        ("Replace", ViewerAction::ReplaceOne, "Replace (Enter)"),
    ] {
        let shaped = p.styled(label, CAPTION, None);
        let bw = (shaped.width + p.s(SPACE[3]) * 2.0).ceil();
        right -= bw;
        let rect = Rect::new(right, cy, bw, ctrl_h);
        let id = WidgetId::ViewerAction(action);
        let hovered = ui.hovered == Some(id);
        let bg = if hovered {
            p.hover_fill(1.0)
        } else {
            p.fg(0.05)
        };
        p.rect(rect, bg, Some(rgba(t.border, 1.0)), p.s(radius_md()), bar);
        p.emit_centered_y(
            &shaped,
            rect.x + ((rect.w - shaped.width) * 0.5).floor(),
            rect.y,
            rect.h,
            p.fg(0.95),
            bar,
        );
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: Some(tip.to_owned()),
            enabled: true,
        });
        right -= gap;
    }

    let field_w = p.s(260.0).min((right - (bar.x + pad)).max(80.0));
    let field_x = (right - field_w).max(bar.x + pad);
    let field_rect = Rect::new(field_x, cy, (right - field_x).max(0.0), ctrl_h);
    let edit = (search.focused && search.replace_focused).then_some(EditView {
        text: &search.replace,
        cursor: search.replace.len(),
        all_selected: false,
    });
    widgets::text_field(
        p,
        hits,
        field_rect,
        &search.replace,
        edit,
        "Replace",
        false,
        WidgetId::ViewerAction(ViewerAction::ReplaceField),
        bar,
    );
}

/// Takes the height of a banner off the top of `body`.
fn take_banner(p: &Painter, body: &mut Rect) -> Rect {
    let banner = Rect::new(body.x, body.y, body.w, p.s(30.0).min(body.h));
    *body = Rect::new(
        body.x,
        banner.bottom(),
        body.w,
        (body.bottom() - banner.bottom()).max(0.0),
    );
    banner
}

/// Draws the non-blocking external-change / deletion banner above the code body.
fn render_external_banner(
    p: &mut Painter,
    state: ExternalFileState,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    banner: Rect,
) {
    let buttons: &[(&str, ViewerAction, bool)] = match state {
        ExternalFileState::ChangedOnDisk => &[
            ("Keep Mine", ViewerAction::BannerKeep, false),
            ("Reload", ViewerAction::BannerReload, true),
        ],
        _ => &[],
    };
    let msg = match state {
        ExternalFileState::ChangedOnDisk => "Changed on disk",
        ExternalFileState::DeletedOnDisk => "Deleted on disk — Save to recreate",
        ExternalFileState::Synced => "",
    };
    let color = p.tokens().warning;
    render_banner(p, color, msg, buttons, ui, hits, banner);
}

/// Draws the strip that offers the language server of the file (SPEC 40).
fn render_lsp_strip(
    p: &mut Painter,
    strip: &crate::lsp::strip::LspStrip,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    banner: Rect,
) {
    let mut buttons = vec![("Dismiss", ViewerAction::LspStripDismiss, false)];
    if let Some(action) = strip.action {
        buttons.push((action.label(), ViewerAction::LspStrip, true));
    }
    let color = p.tokens().accent;
    render_banner(p, color, &strip.message, &buttons, ui, hits, banner);
}

/// A banner over the code: icon, message and buttons (label, action, main),
/// the last one leftmost.
fn render_banner(
    p: &mut Painter,
    color: crate::config::theme::Rgb,
    msg: &str,
    buttons: &[(&str, ViewerAction, bool)],
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    banner: Rect,
) {
    if banner.h <= 1.0 || banner.w <= 1.0 {
        return;
    }
    let t = *p.tokens();
    let hl = p.hairline();
    p.rect(banner, rgba(t.surface, 1.0), None, 0.0, banner);
    p.rect(banner, rgba(color, 0.14), None, 0.0, banner);
    p.rect(
        Rect::new(banner.x, banner.bottom() - hl, banner.w, hl),
        rgba(color, 0.45),
        None,
        0.0,
        banner,
    );

    let pad = p.s(SPACE[3]);
    let gap = p.s(SPACE[2]);
    let mut right = banner.right() - pad;

    if !buttons.is_empty() {
        let btn_h = p.s(22.0).min((banner.h - p.s(SPACE[2])).max(1.0));
        let by = banner.y + ((banner.h - btn_h) * 0.5).floor();
        for &(label, action, primary) in buttons {
            let shaped = p.styled(label, CAPTION, None);
            let bw = (shaped.width + p.s(SPACE[3]) * 2.0).ceil();
            right -= bw;
            let rect = Rect::new(right, by, bw, btn_h);
            let id = WidgetId::ViewerAction(action);
            let hovered = ui.hovered == Some(id);
            let bg = if primary {
                rgba(t.accent, if hovered { 0.95 } else { 0.85 })
            } else if hovered {
                p.hover_fill(1.0)
            } else {
                p.fg(0.06)
            };
            let border = if primary {
                None
            } else {
                Some(rgba(t.border, 1.0))
            };
            p.rect(rect, bg, border, p.s(radius_md()), banner);
            let fg_color = if primary {
                rgba(widgets::text_on(t.accent), 1.0)
            } else {
                p.fg(0.95)
            };
            p.emit_centered_y(
                &shaped,
                rect.x + ((rect.w - shaped.width) * 0.5).floor(),
                rect.y,
                rect.h,
                fg_color,
                banner,
            );
            hits.push(HitRegion {
                id,
                rect,
                cursor: CursorIcon::Pointer,
                tooltip: None,
                enabled: true,
            });
            right -= gap;
        }
    }

    let icon_px = p.s(ICON_SM);
    let mut x = banner.x + pad;
    p.icon(
        Icon::AlertCircle,
        Rect::new(x, banner.y, icon_px, banner.h),
        icon_px,
        rgba(color, 1.0),
        banner,
    );
    x += icon_px + gap;
    let max_w = (right - gap - x).max(0.0);
    if max_w > 8.0 {
        let shaped = p.styled(msg, LABEL, Some(max_w));
        p.emit_centered_y(&shaped, x, banner.y, banner.h, p.fg(0.95), banner);
    }
}

/// Draws the thin bottom status strip of a file editor tab (Problems counter,
/// worker activity badge, Ln/Col, indentation, line ending, UTF-8 encoding, and language).
fn render_editor_footer(
    p: &mut Painter,
    view: &FileView,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    params: &ViewerParams,
    footer: Rect,
) {
    if footer.h <= 1.0 || footer.w <= 1.0 {
        return;
    }
    let t = *p.tokens();
    let hl = p.hairline();
    p.base(footer, rgba(t.surface, 1.0), footer);
    p.rect(
        Rect::new(footer.x, footer.y, footer.w, hl),
        rgba(t.border, 1.0),
        None,
        0.0,
        footer,
    );

    let pad = p.s(SPACE[3]);
    let gap = p.s(SPACE[4]);
    let muted = rgba(t.text_muted, 1.0);
    let tab_size = usize::from(params.tab_size.clamp(1, 8));

    // Left: clickable diagnostic counter `✕ N  ⚠ M` + optional activity indicator.
    let (errors, warnings) = view.diagnostic_counts();
    let err_label = format!("\u{2715} {errors}");
    let warn_label = format!("\u{26a0} {warnings}");
    let err_shaped = p.styled(&err_label, CAPTION, None);
    let warn_shaped = p.styled(&warn_label, CAPTION, None);
    let inner_gap = p.s(SPACE[2]);
    let btn_pad_x = p.s(SPACE[2]);
    let diag_w = btn_pad_x * 2.0 + err_shaped.width + inner_gap + warn_shaped.width;
    let diag_rect = Rect::new(
        footer.x + p.s(SPACE[1]),
        footer.y + hl,
        diag_w,
        footer.h - hl,
    );
    let diag_id = WidgetId::ViewerAction(ViewerAction::ToggleProblems);
    if ui.hovered == Some(diag_id) {
        p.rect(
            diag_rect,
            rgba(t.accent_soft, 0.7),
            None,
            p.s(radius_sm()),
            footer,
        );
    }
    let err_color = if errors > 0 {
        rgba(t.error, 1.0)
    } else {
        muted
    };
    let warn_color = if warnings > 0 {
        rgba(t.warning, 1.0)
    } else {
        muted
    };
    let ex = diag_rect.x + btn_pad_x;
    p.emit_centered_y(&err_shaped, ex, footer.y, footer.h, err_color, footer);
    p.emit_centered_y(
        &warn_shaped,
        ex + err_shaped.width + inner_gap,
        footer.y,
        footer.h,
        warn_color,
        footer,
    );
    hits.push(HitRegion {
        rect: diag_rect,
        id: diag_id,
        cursor: CursorIcon::Pointer,
        tooltip: Some(if cfg!(target_os = "macos") {
            "Toggle Problems (\u{2318}\u{21e7}M)".to_string()
        } else {
            "Toggle Problems (Ctrl+Shift+M)".to_string()
        }),
        enabled: true,
    });

    let mut left_x = diag_rect.right() + gap;

    if view.formatting || view.cli_linting {
        let activity = if view.formatting {
            "Formatting\u{2026}"
        } else {
            "Linting\u{2026}"
        };
        let act_shaped = p.styled(activity, CAPTION, None);
        p.emit_centered_y(
            &act_shaped,
            left_x,
            footer.y,
            footer.h,
            rgba(t.accent, 0.95),
            footer,
        );
        left_x += act_shaped.width + gap;
    }

    let (ln, col, sel_chars) = if let Some(buf) = &view.buffer {
        let ln = buf.cursor.line + 1;
        let col = buf.visual_col(buf.cursor, tab_size) + 1;
        let sel = buf.selected_text().map(|s| s.chars().count());
        (ln, col, sel)
    } else if let Some(sel) = view.selection {
        let line_idx = sel.head.line as usize;
        let col =
            code::column_of_byte_tab(view.line_str(line_idx), sel.head.byte as usize, tab_size) + 1;
        let selected = view.selected_text().map(|s| s.chars().count());
        (line_idx + 1, col, selected)
    } else {
        (view.line_at_scroll(view.scroll_line) + 1, 1, None)
    };

    let left_text = match sel_chars {
        Some(n) if n > 0 => format!("Ln {ln}, Col {col}  ({n} selected)"),
        _ => format!("Ln {ln}, Col {col}"),
    };
    let left_shaped = p.styled(&left_text, CAPTION, None);
    let left_end = left_x + left_shaped.width;
    p.emit_centered_y(&left_shaped, left_x, footer.y, footer.h, muted, footer);

    let (line_ending, encoding) = if let Some(buf) = &view.buffer {
        (buf.line_ending, buf.encoding)
    } else if let Some(doc) = &view.doc {
        (doc.line_ending, doc.encoding)
    } else {
        (LineEnding::Lf, crate::files::code_buffer::Encoding::Utf8)
    };
    let indent = view
        .effective_indent(params.tab_size, params.insert_spaces)
        .footer_label();
    let encoding = encoding.label();
    let lang = language_label(&view.path);

    // Paint right-to-left so narrower panes gracefully drop less critical items first.
    let mut items: Vec<(&str, Option<ViewerAction>)> = vec![
        (lang, None),
        (encoding, None),
        (line_ending.label(), None),
        (&indent, Some(ViewerAction::CycleIndent)),
    ];
    if let Some(ref lsp_label) = view.lsp_status {
        items.push((lsp_label.as_str(), None));
    }
    let mut right = footer.right() - pad;
    let min_x = left_end + gap;
    for (item, action) in items {
        let shaped = p.styled(item, CAPTION, None);
        let x = right - shaped.width;
        if x < min_x {
            break;
        }
        let color = if let Some(act) = action {
            let id = WidgetId::ViewerAction(act);
            let rect = Rect::new(x - p.s(4.0), footer.y, shaped.width + p.s(8.0), footer.h);
            let hovered = ui.hovered == Some(id);
            if hovered {
                p.rect(rect, p.hover_fill(1.0), None, p.s(radius_md()), footer);
            }
            hits.push(HitRegion {
                id,
                rect,
                cursor: CursorIcon::Pointer,
                tooltip: Some("Change indentation for this tab".to_owned()),
                enabled: true,
            });
            if hovered {
                rgba(p.theme.foreground, 1.0)
            } else {
                muted
            }
        } else {
            muted
        };
        p.emit_centered_y(&shaped, x, footer.y, footer.h, color, footer);
        right = x - gap;
    }
}

/// Human-readable language label shown in the editor footer (allocation-free).
pub fn language_label(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match name.as_str() {
        "dockerfile" | "containerfile" => return "Dockerfile",
        "makefile" | "gnumakefile" => return "Makefile",
        "justfile" => return "Justfile",
        "cmakelists.txt" => return "CMake",
        "cargo.lock" => return "TOML",
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".dockerignore" => return "Git Ignore",
        ".env" => return "Env",
        _ if name.starts_with("dockerfile.") => return "Dockerfile",
        _ if name.starts_with(".env.") => return "Env",
        _ => {}
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "rs" => "Rust",
        "ts" | "mts" | "cts" => "TypeScript",
        "tsx" => "TSX",
        "js" | "mjs" | "cjs" => "JavaScript",
        "jsx" => "JSX",
        "py" | "pyi" | "pyw" => "Python",
        "go" => "Go",
        "c" | "h" => "C",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "C++",
        "cs" => "C#",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "swift" => "Swift",
        "rb" => "Ruby",
        "php" => "PHP",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "scss" | "sass" => "SCSS",
        "less" => "Less",
        "json" => "JSON",
        "jsonc" | "json5" => "JSONC",
        "toml" => "TOML",
        "yml" | "yaml" => "YAML",
        "md" | "markdown" => "Markdown",
        "mdx" => "MDX",
        "sql" => "SQL",
        "sh" | "bash" | "zsh" | "fish" => "Shell",
        "ps1" | "psm1" | "psd1" => "PowerShell",
        "bat" | "cmd" => "Batch",
        "lua" => "Lua",
        "zig" => "Zig",
        "ex" | "exs" => "Elixir",
        "hs" => "Haskell",
        "vue" => "Vue",
        "svelte" => "Svelte",
        "astro" => "Astro",
        "graphql" | "gql" => "GraphQL",
        "prisma" => "Prisma",
        "xml" => "XML",
        "svg" => "SVG",
        "ini" | "cfg" | "conf" => "INI",
        "diff" | "patch" => "Diff",
        "wgsl" | "glsl" | "hlsl" => "Shader",
        _ => "Plain Text",
    }
}

/// `text` in [`MONO`], cut in the middle with `…` to fit `max_w`.
fn truncate_middle(p: &mut Painter, text: &str, max_w: f32, style: TypeStyle) -> ShapedText {
    let full = p.styled(text, style, None);
    if full.width <= max_w {
        return full;
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    let cut = |keep: usize| -> String {
        let head = keep / 2;
        let tail = keep - head;
        let mut s: String = chars[..head].iter().collect();
        s.push('…');
        s.extend(&chars[chars.len() - tail..]);
        s
    };
    // The most characters that still fit.
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if p.styled(&cut(mid), style, None).width <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    p.styled(&cut(lo), style, None)
}

/// A plain-text toggle of a compact header, its right edge at `right`:
/// the foreground when `active`, `accent` on hover, else muted. Returns
/// its left edge.
#[allow(clippy::too_many_arguments)]
fn compact_text(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    right: f32,
    header: Rect,
    label: &str,
    active: bool,
    id: WidgetId,
) -> f32 {
    let t = *p.tokens();
    let style = if active { LABEL_STRONG } else { LABEL };
    let shaped = p.styled(label, style, None);
    let pad = p.s(SPACE[1]);
    let w = shaped.width + pad * 2.0;
    let x = right - w;
    let color = if ui.hovered == Some(id) {
        rgba(t.accent, 1.0)
    } else if active {
        p.fg(1.0)
    } else {
        rgba(t.text_muted, 1.0)
    };
    p.emit_centered_y(&shaped, x + pad, header.y, header.h, color, header);
    hits.push(HitRegion {
        id,
        rect: Rect::new(x, header.y, w, header.h),
        cursor: CursorIcon::Pointer,
        tooltip: None,
        enabled: true,
    });
    x
}

/// Width of a [`widgets::button`] with `label` and `icon`.
fn button_width(p: &mut Painter, label: &str, icon: bool) -> f32 {
    let w = p.styled(label, LABEL, None).width;
    let icon_w = if icon {
        p.s(ICON_MD) + p.s(SPACE[2])
    } else {
        0.0
    };
    (w + p.s(SPACE[4]) * 2.0 + icon_w).ceil()
}

/// Human size: `N KB` under a megabyte, else `N.N MB`.
pub fn size_label(size: u64) -> String {
    const MB: u64 = 1024 * 1024;
    if size < MB {
        format!("{} KB", size.div_ceil(1024))
    } else {
        format!("{:.1} MB", size as f64 / MB as f64)
    }
}

fn render_error(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
    err: &OpenError,
    diff: bool,
) {
    let (icon, title, hint, buttons): (Icon, String, String, Vec<(&str, ViewerAction, bool)>) =
        match err {
            OpenError::Binary { .. } | OpenError::Media(..) if diff => (
                Icon::FileArchive,
                "Binary file changed".to_owned(),
                "Binary files have no line diff".to_owned(),
                vec![("Open in editor", ViewerAction::OpenInEditor, true)],
            ),
            OpenError::TooLarge { size, .. } if diff => (
                Icon::FileText,
                format!("Large diff · {}", size_label(*size)),
                "Diffs of files over 5 MB (images, 64 MB) or 100 000 lines are not shown"
                    .to_owned(),
                vec![("Open in editor", ViewerAction::OpenInEditor, true)],
            ),
            OpenError::Io(message) if diff => (
                Icon::AlertCircle,
                "Cannot read the diff".to_owned(),
                message.clone(),
                vec![("Close", ViewerAction::Close, true)],
            ),
            #[cfg(feature = "sql")]
            OpenError::Database => (
                Icon::Database,
                "SQLite database".to_owned(),
                "Turn on SQL Client to browse it.".to_owned(),
                vec![("Turn on", ViewerAction::TurnOnSql, true)],
            ),
            // Never kept as an error: the media viewer takes it.
            OpenError::Media(..) => return,
            OpenError::Binary { size } => (
                Icon::FileArchive,
                format!("Binary file · {}", size_label(*size)),
                "Binary files are not shown".to_owned(),
                vec![
                    ("Open in editor", ViewerAction::OpenInEditor, true),
                    ("Reveal", ViewerAction::Reveal, false),
                ],
            ),
            OpenError::TooLarge { size, lines } if *size <= document::HARD_CAP => (
                Icon::FileText,
                format!("Large file · {}", size_label(*size)),
                match lines {
                    Some(n) => format!(
                        "{} lines: highlighting is off for files over 100 000 lines",
                        crate::ui::files::panel::group_thousands(*n as usize)
                    ),
                    None => "Highlighting is off for files over 5 MB".to_owned(),
                },
                vec![
                    ("Open without highlighting", ViewerAction::OpenPlain, true),
                    ("Open in editor", ViewerAction::OpenInEditor, false),
                ],
            ),
            OpenError::TooLarge { size, .. } => (
                Icon::FileText,
                format!("Large file · {}", size_label(*size)),
                "Files over 64 MB open only in an editor".to_owned(),
                vec![("Open in editor", ViewerAction::OpenInEditor, true)],
            ),
            OpenError::Io(message) => (
                Icon::AlertCircle,
                "Cannot read the file".to_owned(),
                message.clone(),
                vec![("Close", ViewerAction::Close, true)],
            ),
        };
    let bottom = widgets::empty_state(p, body, icon, &title, &hint);
    let gap = p.s(SPACE[3]);
    let widths: Vec<f32> = buttons
        .iter()
        .map(|(label, _, _)| button_width(p, label, false))
        .collect();
    let total = widths.iter().sum::<f32>() + gap * (widths.len().saturating_sub(1)) as f32;
    let mut x = body.x + ((body.w - total) * 0.5).floor();
    let y = bottom + p.s(SPACE[5]);
    for ((label, action, primary), w) in buttons.into_iter().zip(widths) {
        let kind = if primary {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        };
        widgets::button(
            p,
            ui,
            hits,
            x,
            y,
            label,
            None,
            kind,
            WidgetId::ViewerAction(action),
            body,
        );
        x += w + gap;
    }
}

/// Registers the text area for the pointer (I-beam, selection).
pub(crate) fn push_text_hit(hits: &mut Vec<HitRegion>, rect: Rect) {
    hits.push(HitRegion {
        id: WidgetId::ViewerText,
        rect,
        cursor: CursorIcon::Text,
        tooltip: None,
        enabled: true,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn doc(text: &str) -> Document {
        let starts = document::line_starts(text);
        Document {
            id: 1,
            path: PathBuf::from("/x/a.rs"),
            text: Arc::from(text),
            line_starts: Arc::from(starts),
            plain: false,
            max_columns: 10,
            line_ending: crate::files::code_buffer::LineEnding::Lf,
            encoding: Default::default(),
            mtime: None,
        }
    }

    fn view(text: &str) -> FileView {
        let mut v = FileView::new(PathBuf::from("/x/a.rs"), "a.rs".into(), 1);
        v.doc = Some(doc(text));
        v.layout = ViewerLayout {
            body: Rect::new(0.0, 40.0, 400.0, 100.0),
            text: Rect::new(50.0, 40.0, 350.0, 100.0),
            line_h: 20.0,
            char_w: 10.0,
            ..ViewerLayout::default()
        };
        v
    }

    #[test]
    fn hit_test_select_and_copy() {
        let mut v = view("hello\n\tworld\nend");
        let a = v.pos_at(50.0 + 12.0, 41.0, 0.0).unwrap();
        assert_eq!(a, TextPos { line: 0, byte: 1 });
        // Line 1, column 5 is inside `world` after the tab (byte 2).
        let b = v.pos_at(50.0 + 50.0, 61.0, 0.0).unwrap();
        assert_eq!(b, TextPos { line: 1, byte: 2 });
        v.selection = Some(TextRange { anchor: b, head: a });
        assert_eq!(v.selected_text().as_deref(), Some("ello\n\tw"));
        // Below the last line: the last line.
        assert_eq!(v.pos_at(0.0, 139.0, 0.0).unwrap().line, 2);
        v.select_all();
        assert_eq!(v.selected_text().as_deref(), Some("hello\n\tworld\nend"));
        assert_eq!(v.editor_line(), 3);
    }

    #[test]
    fn word_wrap_maps_rows_clicks_and_jumps() {
        let long = "word ".repeat(20);
        let mut v = view(&format!("a\n{long}\nb"));
        v.set_wrap(Some((20, 4)));
        // 100 columns in rows of 20: five rows for line 1.
        assert_eq!(v.row_count(), 7);
        assert_eq!((v.row_of(0), v.row_of(1), v.row_of(2)), (0, 1, 6));
        assert_eq!(v.line_at(3), (1, 2));
        assert_eq!(v.place_of(1, 45), (3, 5));
        assert_eq!(v.max_scroll_x(), 0.0);
        // Row 3, column 5 is column 45 of the line.
        let l = v.layout;
        let x = l.text.x + 5.0 * l.char_w;
        let y = l.body.y + 3.5 * l.line_h;
        assert_eq!(v.pos_at(x, y, 0.0), Some(TextPos { line: 1, byte: 45 }));
        v.set_wrap(None);
        assert_eq!(v.row_count(), 3);
        assert_eq!(v.place_of(1, 45), (1, 45));
    }

    #[test]
    fn a_hidden_env_gives_nothing_away() {
        let mut v = view("A=hunter2\nB=1");
        v.path = PathBuf::from("/p/.env.local");
        v.hidden_values = true;
        v.select_all();
        assert_eq!(v.selected_text(), None);
        assert!(!v.is_editable());
        v.set_wrap(Some((40, 4)));
        assert!(v.shown_line(0).starts_with("A=") && !v.shown_line(0).contains("hunter2"));
        assert!(v.toggle_hidden());
        assert_eq!(v.shown_line(0), "A=hunter2");
        assert!(v.selected_text().is_some_and(|t| t.contains("hunter2")));
        v.path = PathBuf::from("/p/a.rs");
        assert!(!v.toggle_hidden());
    }

    #[test]
    fn go_to_line_scrolls_and_clamps() {
        let text = (1..=100)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let mut v = view(&text);
        v.go_to_line(50);
        assert_eq!(v.selection.unwrap().head.line, 49);
        assert_eq!(v.scroll_line, 49.0 - 1.0);
        assert_eq!(v.editor_line(), 50);
        v.go_to_line(1000);
        assert_eq!(v.selection.unwrap().head.line, 99);
        assert_eq!(v.scroll_line, v.max_scroll_line());
        assert_eq!(v.max_scroll_line(), 95.0);
    }

    #[test]
    fn reload_keeps_scroll_and_unchanged_doc() {
        let text = (1..=100)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let mut v = view(&text);
        v.scroll_line = 40.0;
        v.apply_loaded(Ok(doc(&text)));
        assert_eq!(v.scroll_line, 40.0);
        v.apply_loaded(Ok(doc("short")));
        assert_eq!(v.scroll_line, 0.0);
        v.apply_loaded(Err(OpenError::Io("gone".into())));
        assert!(v.doc.is_none());
        assert_eq!(v.error, Some(OpenError::Io("gone".into())));
    }

    #[test]
    fn highlight_cache_evicts_the_least_recently_used() {
        let mut c = HighlightCache::default();
        assert_eq!(c.missing(0..10), Some((0, 9)));
        c.insert((0..5).map(|i| (i, Vec::new())).collect());
        assert_eq!(c.missing(0..10), Some((5, 9)));
        assert_eq!(c.missing(2..4), None);
        // Line 0 is painted again: it outlives the others.
        c.insert((5..LINE_CACHE as u32).map(|i| (i, Vec::new())).collect());
        assert!(c.get(0).is_some());
        c.insert(vec![(LINE_CACHE as u32, Vec::new())]);
        assert!(c.len() <= LINE_CACHE * 7 / 8 + 1);
        assert!(c.get(0).is_some());
        assert!(c.get(1).is_none());
        c.doc = Some(3);
        assert_eq!(c.reset(), Some(3));
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn search_steps_and_counts() {
        let mut s = ViewerSearch {
            query: "x".into(),
            ..ViewerSearch::default()
        };
        assert_eq!(s.counter(), "…");
        s.set_matches(vec![(1, 0, 1), (5, 0, 1), (5, 3, 4), (9, 0, 1)], 4);
        assert_eq!(s.current, Some(1));
        assert_eq!(s.counter(), "2 / 4");
        assert_eq!(s.step(true), Some((5, 3, 4)));
        assert_eq!(s.step(true), Some((9, 0, 1)));
        assert_eq!(s.step(true), Some((1, 0, 1)));
        assert_eq!(s.step(false), Some((9, 0, 1)));
        assert_eq!(s.on_line(5), (1, &[(5, 0, 1), (5, 3, 4)][..]));
        assert!(s.on_line(6).1.is_empty());
        // Below the last match: wraps to the first.
        s.set_matches(vec![(1, 0, 1)], 50);
        assert_eq!(s.current, Some(0));
        s.set_matches(Vec::new(), 0);
        assert_eq!(s.counter(), "No results");
        assert_eq!(s.step(true), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(size_label(10), "1 KB");
        assert_eq!(size_label(6 * 1024 * 1024), "6.0 MB");
    }

    #[test]
    fn editor_window_manages_tabs_dedup_reorder_cycle_and_close() {
        let a = FileView::new(PathBuf::from("/p/a.rs"), "a.rs".into(), 1);
        let b = FileView::new(PathBuf::from("/p/b.rs"), "b.rs".into(), 2);
        let c = FileView::new(PathBuf::from("/p/c.rs"), "c.rs".into(), 3);
        let mut ed = EditorWindow::single(a);
        ed.tabs.push(b);
        ed.tabs.push(c);
        ed.active = 2;

        assert_eq!(ed.find_path(Path::new("/p/b.rs")), Some(1));
        assert!(ed.cycle(1));
        assert_eq!(ed.active, 0);
        assert!(ed.cycle(-1));
        assert_eq!(ed.active, 2);

        ed.reorder(2, 0);
        assert_eq!(ed.active, 0);
        assert_eq!(ed.tabs[0].file_name(), "c.rs");

        let closed = ed.close_tab(0).expect("closed");
        assert_eq!(closed.file_name(), "c.rs");
        assert_eq!(ed.active, 0);
        assert_eq!(ed.active_view().unwrap().file_name(), "a.rs");
    }

    #[test]
    fn apply_loaded_creates_editable_buffer_and_preserves_dirty_on_conflict() {
        let mut v = FileView::new(PathBuf::from("/p/main.rs"), "main.rs".into(), 1);
        v.apply_loaded(Ok(doc("fn main() {}\n")));
        assert!(v.is_editable());
        assert!(!v.read_only);
        assert_eq!(v.line_count(), 2);

        // Make an edit so the buffer is dirty; external reload flags conflict without clobbering.
        v.buffer.as_mut().unwrap().insert_text("// edited\n");
        assert!(v.is_dirty());
        v.apply_loaded(Ok(doc("fn other() {}\n")));
        assert!(v.is_dirty());
        assert_eq!(
            v.buffer.as_ref().unwrap().external_state,
            ExternalFileState::ChangedOnDisk
        );
        assert_eq!(v.line_str(0), "// edited");

        // Large plain file opens read-only without a mutable buffer.
        let mut ro = FileView::new(PathBuf::from("/p/big.log"), "big.log".into(), 2);
        let mut plain_doc = doc("big line");
        plain_doc.plain = true;
        ro.apply_loaded(Ok(plain_doc));
        assert!(ro.read_only);
        assert!(!ro.is_editable());
        assert!(ro.buffer.is_none());
    }

    #[test]
    fn a_search_match_is_selected_in_an_editable_and_a_read_only_view() {
        let text = "one\ntwo é three\n";
        let mut v = FileView::new(PathBuf::from("/x/a.rs"), "a.rs".into(), 1);
        v.apply_loaded(Ok(doc(text)));
        // «three» starts after «two é » (7 bytes with the accent).
        v.select_match(2, 7, 5);
        let buf = v.buffer.as_ref().expect("buffer");
        assert_eq!(buf.selected_text().as_deref(), Some("three"));
        // A line that is gone is the last one; a byte inside a char moves back.
        v.select_match(99, 5, 1);
        let buf = v.buffer.as_ref().expect("buffer");
        assert_eq!(buf.cursor.line, 2);

        let mut ro = view(text);
        ro.select_match(2, 4, 2);
        let range = ro.selection.expect("selection");
        assert_eq!(range.ordered().0, TextPos { line: 1, byte: 4 });
        assert_eq!(range.ordered().1, TextPos { line: 1, byte: 6 });
        // «é» is two bytes: a cut in its middle moves to its start.
        ro.select_match(2, 5, 1);
        assert_eq!(ro.selection.expect("selection").ordered().0.byte, 4);
    }

    #[test]
    fn a_view_follows_the_other_one_of_its_file() {
        let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
        let open = || FileView::new(PathBuf::from("a.rs"), "a.rs".into(), 1);
        let (mut a, mut b) = (open(), open());
        let buf = CodeBuffer::from_str_with_meta(&text, None);
        b.buffer = Some(buf.share());
        a.buffer = Some(buf);
        for view in [&mut a, &mut b] {
            view.prev_line_count = view.line_count();
            view.layout.line_h = 10.0;
            view.layout.body.h = 100.0;
        }
        b.scroll_line = 50.5;
        b.search = Some(ViewerSearch {
            query: "line".into(),
            matches: vec![(0, 0, 4)],
            ..ViewerSearch::default()
        });
        let on_change = OnChange {
            auto_save: Some(Duration::from_secs(1)),
            local_validation: true,
        };
        let now = Instant::now();
        let edit = |a: &mut FileView, b: &mut FileView, line: usize, text: &str| {
            let buf = a.buffer.as_mut().unwrap();
            buf.set_cursor(CursorPos::new(line, 0), false);
            buf.insert_text(text);
            let edit = buf.take_shared_edit().expect("shared");
            b.follow(&edit, now, on_change, 4);
        };
        edit(&mut a, &mut b, 10, "one\ntwo\n");
        assert_eq!(b.line_count(), a.line_count());
        assert_eq!(b.scroll_line, 52.5, "the same line is on top");
        assert!(b.is_dirty() && b.fold_due.is_some() && b.auto_save_due.is_some());
        assert_eq!(b.highlight_due.unwrap().1, 10);
        let search = b.search.as_ref().unwrap();
        assert!(search.stale && search.matches.is_empty());
        edit(&mut a, &mut b, 100, "below\n");
        assert_eq!(b.scroll_line, 52.5);
    }

    #[test]
    fn language_label_maps_common_extensions_and_filenames() {
        assert_eq!(language_label(Path::new("src/main.rs")), "Rust");
        assert_eq!(language_label(Path::new("app/page.tsx")), "TSX");
        assert_eq!(language_label(Path::new("Dockerfile")), "Dockerfile");
        assert_eq!(language_label(Path::new("Cargo.lock")), "TOML");
        assert_eq!(language_label(Path::new("unknown.xyz")), "Plain Text");
    }
}
