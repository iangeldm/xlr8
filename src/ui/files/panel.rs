//! The «Files» section of the sidebar (SPEC 13): the lazy tree of the active
//! tab's folder, its keyboard navigation and its empty states.
//!
//! The tree model is [`crate::files::tree`]; listing happens in `fs-worker`.
//! This module keeps what the UI needs between frames (expanded folders,
//! flattened rows, the keyboard cursor, scroll) and paints the visible rows
//! only.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use crate::config::theme::ResolvedUiTokens;
use crate::editor::InputEditor;
use crate::files::tree::{DirState, FileTree, FlatRow, GitBadge, NodeId, NodeKind, ROOT};
use crate::input::Mods;
use crate::ui::design::{
    CAPTION, Elevation, ICON_FILE, ICON_SM, LABEL, LABEL_STRONG, SPACE, metric_row_compact_h,
    radius_md, radius_sm,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::FuzzyQuery;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::{self, Painter};

use super::file_icons::{file_icon, folder_icon_named};

/// Where the shell integration is explained (empty state without a cwd).
pub const SHELL_INTEGRATION_DOCS: &str =
    "https://github.com/iangelmanuel/xlr8/blob/main/docs/shell-integration.md";

/// Header action buttons in the Files section (SPEC 18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilesHeaderAction {
    NewFile,
    NewFolder,
    CollapseAll,
    Refresh,
}

/// What an inline edit row inside the Files tree is creating or renaming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineEditKind {
    NewFile {
        parent: NodeId,
        parent_path: PathBuf,
    },
    NewFolder {
        parent: NodeId,
        parent_path: PathBuf,
    },
    Rename {
        node: NodeId,
        original: PathBuf,
        is_dir: bool,
    },
}

/// What a key in the inline field asks for besides a redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineKey {
    Redraw,
    Commit,
    Cancel,
    Copy(String),
    Paste,
    /// `ContextMenu` key or `Shift+F10`.
    Menu,
}

/// Active inline text field inside the Files tree (SPEC 18): the one-line
/// use of [`InputEditor`] (undo, selection, word moves).
#[derive(Debug, Clone)]
pub struct InlineEdit {
    pub kind: InlineEditKind,
    /// Indentation depth in the tree (`0` for direct children of `ROOT`).
    pub depth: u16,
    pub editor: InputEditor,
    /// Validation error shown when submission is rejected.
    pub error: Option<String>,
    /// The pointer is selecting text.
    pub dragging: bool,
    /// Last press: when, where and how many in a row.
    last_click: Option<(Instant, f32, u8)>,
    /// The field and the screen x of every char boundary in the last frame.
    pub rect: Rect,
    stops: Vec<(usize, f32)>,
}

impl InlineEdit {
    fn with(kind: InlineEditKind, depth: u16, text: &str) -> Self {
        Self {
            kind,
            depth,
            editor: InputEditor::with_text(text),
            error: None,
            dragging: false,
            last_click: None,
            rect: Rect::default(),
            stops: Vec::new(),
        }
    }

    pub fn new_file(parent: NodeId, parent_path: PathBuf, depth: u16) -> Self {
        let kind = InlineEditKind::NewFile {
            parent,
            parent_path,
        };
        Self::with(kind, depth, "")
    }

    pub fn new_folder(parent: NodeId, parent_path: PathBuf, depth: u16) -> Self {
        let kind = InlineEditKind::NewFolder {
            parent,
            parent_path,
        };
        Self::with(kind, depth, "")
    }

    /// Starts an inline rename of `node`. For files with an extension
    /// (`foo.rs`), preselects only the stem (`foo`); dotfiles without another
    /// dot (`.gitignore`), extensionless files (`Makefile`) and directories
    /// select the full name.
    pub fn rename(node: NodeId, original: PathBuf, name: &str, is_dir: bool, depth: u16) -> Self {
        let stem_end = if is_dir {
            name.len()
        } else {
            match name.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => stem.len(),
                _ => name.len(),
            }
        };
        let kind = InlineEditKind::Rename {
            node,
            original,
            is_dir,
        };
        let mut edit = Self::with(kind, depth, name);
        edit.set_cursor(0, false);
        edit.set_cursor(stem_end, true);
        edit
    }

    pub fn text(&self) -> &str {
        self.editor.text()
    }

    fn set_cursor(&mut self, byte: usize, extend: bool) {
        let (line, col) = self.editor.byte_to_line_col(byte);
        self.editor.set_cursor_at_line_col(line, col, extend);
    }

    /// Types or pastes `s`, without its control characters: a name has one
    /// line.
    pub fn insert(&mut self, s: &str) {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        if !clean.is_empty() {
            self.editor.insert_str(&clean);
            self.error = None;
        }
    }

    /// Handles a key; `text` is the key's text (`KeyEvent::text`).
    pub fn key(&mut self, key: &Key, text: Option<&str>, mods: Mods) -> InlineKey {
        let mac = cfg!(target_os = "macos");
        let shift = mods.shift();
        let cmd = if mac {
            mods.super_key() && !mods.ctrl() && !mods.alt()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let word = if mac {
            mods.alt() && !mods.ctrl() && !mods.super_key()
        } else {
            cmd
        };
        let before = self.editor.text().len();
        let ed = &mut self.editor;
        match key {
            Key::Named(NamedKey::Escape) => return InlineKey::Cancel,
            Key::Named(NamedKey::Enter) => return InlineKey::Commit,
            Key::Named(NamedKey::ContextMenu) => return InlineKey::Menu,
            Key::Named(NamedKey::F10) if shift => return InlineKey::Menu,
            Key::Named(NamedKey::Backspace) if word => {
                ed.delete_word_backward();
            }
            Key::Named(NamedKey::Backspace) => {
                ed.backspace();
            }
            Key::Named(NamedKey::Delete) if word => {
                ed.delete_word_forward();
            }
            Key::Named(NamedKey::Delete) => {
                ed.delete_forward();
            }
            Key::Named(NamedKey::ArrowLeft) if mac && cmd => ed.move_home(shift),
            Key::Named(NamedKey::ArrowRight) if mac && cmd => ed.move_end(shift),
            Key::Named(NamedKey::ArrowLeft) if word => ed.move_word_left(shift),
            Key::Named(NamedKey::ArrowRight) if word => ed.move_word_right(shift),
            Key::Named(NamedKey::ArrowLeft) => ed.move_left(shift),
            Key::Named(NamedKey::ArrowRight) => ed.move_right(shift),
            Key::Named(NamedKey::Home | NamedKey::ArrowUp) => ed.move_home(shift),
            Key::Named(NamedKey::End | NamedKey::ArrowDown) => ed.move_end(shift),
            Key::Character(c) if cmd => match c.to_ascii_lowercase().as_str() {
                "a" => ed.select_all(),
                "c" => return ed.copy().map_or(InlineKey::Redraw, InlineKey::Copy),
                "x" => {
                    self.error = None;
                    return self.editor.cut().map_or(InlineKey::Redraw, InlineKey::Copy);
                }
                "v" => return InlineKey::Paste,
                "z" if shift => {
                    ed.redo();
                }
                "z" => {
                    ed.undo();
                }
                "y" if !mac => {
                    ed.redo();
                }
                _ => {}
            },
            // `AltGr` types with Ctrl and Alt down.
            _ if !cmd && !mods.super_key() && (!mods.ctrl() || mods.alt()) => {
                if let Some(typed) = text {
                    self.insert(typed);
                }
            }
            _ => {}
        }
        if self.editor.text().len() != before {
            self.error = None;
        }
        InlineKey::Redraw
    }

    /// The char boundary closest to the screen position `x`.
    fn byte_at(&self, x: f32) -> usize {
        self.stops
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(self.editor.cursor(), |s| s.0)
    }

    /// A left press: places the cursor (`Shift` extends the selection), a
    /// second one selects the word and a third one everything.
    pub fn press(&mut self, x: f32, extend: bool, now: Instant) {
        let clicks = match self.last_click {
            Some((at, px, n))
                if !extend
                    && now.saturating_duration_since(at) <= MULTI_CLICK
                    && (x - px).abs() <= 6.0 =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, x, clicks));
        let byte = self.byte_at(x);
        match clicks {
            2 => {
                let (line, col) = self.editor.byte_to_line_col(byte);
                self.editor.select_word_at_line_col(line, col);
            }
            3 => self.editor.select_all(),
            _ => self.set_cursor(byte, extend),
        }
        self.dragging = clicks == 1;
    }

    /// The pointer moved with the button down: the selection follows it.
    pub fn drag(&mut self, x: f32) {
        self.set_cursor(self.byte_at(x), true);
    }
}

/// Longest time between the presses of a double click.
const MULTI_CLICK: Duration = Duration::from_millis(400);

/// Hover duration over a closed folder before auto-expanding during a drag.
pub const DRAG_EXPAND_DELAY: Duration = Duration::from_millis(500);

/// Active drag-and-drop state inside the Files tree (SPEC 18).
#[derive(Debug, Clone)]
pub struct FileDrag {
    /// Node being dragged (never `ROOT`).
    pub source: NodeId,
    /// Display name of the dragged entry (for the ghost row).
    pub name: String,
    /// Whether the dragged entry is a folder.
    pub is_dir: bool,
    /// Pointer position at mouse down.
    pub start: [f32; 2],
    /// Current pointer position in physical pixels.
    pub pos: [f32; 2],
    /// `true` once the pointer moved past the drag activation threshold.
    pub active: bool,
    /// Validated destination folder (`ROOT` for empty list space), or `None`
    /// when outside the list or dropping here is disallowed (cycle / no-op).
    pub target_dir: Option<NodeId>,
    /// The terminal of the mosaic under the pointer: dropping pastes the
    /// path there (SPEC 35).
    pub terminal: Option<crate::event::TabId>,
    /// Closed folder currently hovered and when the hover began, for
    /// auto-expansion after [`DRAG_EXPAND_DELAY`].
    pub hover_expand: Option<(NodeId, Instant)>,
}

/// UI state of the Files section.
#[derive(Debug, Default)]
pub struct FilesPanel {
    /// `None`: the active tab has no known folder.
    pub tree: Option<FileTree>,
    pub expanded: HashSet<NodeId>,
    /// Visible rows, recomputed after every expand, collapse or listing.
    pub rows: Vec<FlatRow>,
    /// Keyboard cursor (also the last clicked row).
    pub cursor: Option<NodeId>,
    /// Active inline create/rename field in the tree (SPEC 18).
    pub inline_edit: Option<InlineEdit>,
    /// Active drag-and-drop state in the tree (SPEC 18).
    pub drag: Option<FileDrag>,
    /// The **Tree / Search** switch is on **Search** (SPEC 35).
    pub searching: bool,
    /// The project search, only while it is open: closing the panel drops
    /// it.
    pub search: Option<Box<crate::project_search::ProjectSearch>>,
    /// Text of the sidebar search field while Files is the active section.
    pub filter: String,
    pub scroll_y: f32,
    pub max_scroll: f32,
    /// The scrollable rows area of the last frame.
    pub list_rect: Rect,
    /// Row height of the last frame, in physical pixels.
    pub row_h: f32,
    /// Expanded folders, the most recently expanded last (the watcher keeps
    /// the newest ones).
    pub expand_order: Vec<NodeId>,
    /// Folders the watcher covers now: an expanded folder outside it is
    /// relisted when expanded again.
    pub watched: HashSet<NodeId>,
    /// Git badges by relative path (files and their folders), from the
    /// last `ChangesUpdated`; empty outside a repository.
    pub badges: HashMap<String, GitBadge>,
    /// Every path under the root, built the first time the filter is used.
    pub index: Option<PathIndex>,
    /// Filter results: indices into `index.paths`, best first.
    pub hits: Vec<u32>,
    /// The filter or the index changed since `hits` was computed.
    pub hits_dirty: bool,
    /// Keyboard cursor in `hits`.
    pub hit_cursor: Option<usize>,
    pub hits_scroll_y: f32,
    pub hits_max_scroll: f32,
    /// `(score, path)` of the results, best first.
    scored: Vec<(i32, u32)>,
    /// What `scored` covers: index generation, query, paths scored.
    scored_for: Option<(u64, String, usize)>,
}

/// The filter's index (SPEC 13): relative paths, `/` separators.
#[derive(Debug, Default)]
pub struct PathIndex {
    pub generation: u64,
    pub paths: Vec<String>,
    pub done: bool,
    pub truncated: bool,
}

/// What a key or click in the tree asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeCommand {
    /// Nothing more than a redraw (or nothing at all).
    None,
    /// List this folder (`fs-worker`).
    Load(NodeId),
    /// List this already listed folder again (it was not watched).
    Reload(NodeId),
    /// Open this file.
    Open(NodeId),
    /// Open the context menu of this row.
    Menu(NodeId),
}

impl FilesPanel {
    /// Shows `tree` from its top, nothing expanded.
    pub fn set_tree(&mut self, tree: Option<FileTree>) {
        self.tree = tree;
        self.index = None;
        self.hits.clear();
        self.hits_dirty = true;
        self.hit_cursor = None;
        self.hits_scroll_y = 0.0;
        self.badges.clear();
        self.expanded.clear();
        self.expand_order.clear();
        self.watched.clear();
        self.rows.clear();
        self.cursor = None;
        self.inline_edit = None;
        self.drag = None;
        self.scroll_y = 0.0;
    }

    /// Collapses every expanded folder and moves the cursor to the top-level
    /// ancestor if it was inside one.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.expand_order.clear();
        self.drag = None;
        self.compact_tree();
        self.refresh_rows();
        self.scroll_y = 0.0;
    }

    /// Compacts orphan nodes out of `self.tree` and remaps every stored
    /// [`NodeId`] (skipped while an inline edit or drag holds a node id).
    pub fn compact_tree(&mut self) {
        if self.inline_edit.is_some() || self.drag.is_some() {
            return;
        }
        let Some(remap) = self.tree.as_mut().and_then(FileTree::compact) else {
            return;
        };
        let map = |id: NodeId| remap.get(id as usize).copied().flatten();
        self.expanded = self.expanded.drain().filter_map(map).collect();
        self.expand_order = self.expand_order.drain(..).filter_map(map).collect();
        self.watched = self.watched.drain().filter_map(map).collect();
        self.cursor = self.cursor.and_then(map);
    }

    /// Whether `source` can be moved into `dest_dir`: blocks moving a folder
    /// into itself or any descendant, and rejects moving an entry into its
    /// current parent (no-op).
    pub fn is_valid_drop_target(&self, source: NodeId, dest_dir: NodeId) -> bool {
        let Some(tree) = &self.tree else {
            return false;
        };
        if source == ROOT || source == dest_dir {
            return false;
        }
        let Some(src) = tree.node(source) else {
            return false;
        };
        if src.parent == Some(dest_dir) {
            return false;
        }
        if dest_dir != ROOT && !self.is_dir(dest_dir) {
            return false;
        }
        if matches!(src.kind, NodeKind::Dir { .. }) {
            let mut cur = Some(dest_dir);
            while let Some(id) = cur {
                if id == source {
                    return false;
                }
                cur = tree.node(id).and_then(|n| n.parent);
            }
        }
        true
    }

    /// Resolves the target directory node for a drop onto `hovered_row`
    /// (`None` means empty list space → `ROOT`): folders drop into themselves,
    /// files drop into their parent folder. Returns `None` if moving `source`
    /// there is invalid (cycle or already in that folder).
    pub fn resolve_drop_target(
        &self,
        source: NodeId,
        hovered_row: Option<NodeId>,
    ) -> Option<NodeId> {
        let tree = self.tree.as_ref()?;
        let candidate = match hovered_row {
            None => ROOT,
            Some(node) if self.is_dir(node) => node,
            Some(node) => tree.node(node).and_then(|n| n.parent).unwrap_or(ROOT),
        };
        self.is_valid_drop_target(source, candidate)
            .then_some(candidate)
    }

    /// Whether `folder` is a closed directory that can safely be auto-expanded
    /// while dragging `source` over it (not `source` itself or a descendant).
    pub fn can_auto_expand_on_drag(&self, source: NodeId, folder: NodeId) -> bool {
        let Some(tree) = &self.tree else {
            return false;
        };
        if folder == ROOT
            || folder == source
            || !self.is_dir(folder)
            || self.expanded.contains(&folder)
        {
            return false;
        }
        if self.is_dir(source) {
            let mut cur = Some(folder);
            while let Some(id) = cur {
                if id == source {
                    return false;
                }
                cur = tree.node(id).and_then(|n| n.parent);
            }
        }
        true
    }

    /// The filter has text: the section lists matching paths, not the tree.
    pub fn filtering(&self) -> bool {
        !self.filter.trim().is_empty()
    }

    /// Recomputes the filter results: paths that contain the filter's
    /// characters in order, scored like the palette (best first, then
    /// shorter paths).
    pub fn refilter(&mut self) {
        self.hits_dirty = false;
        let Some(index) = &self.index else {
            self.hits.clear();
            self.scored.clear();
            self.scored_for = None;
            self.hit_cursor = None;
            return;
        };
        // While the index grows, only the new paths are scored and merged
        // into the sorted results (a full pass over 50 000 paths per batch
        // cost frames).
        let same = self
            .scored_for
            .as_ref()
            .is_some_and(|(generation, query, upto)| {
                *generation == index.generation
                    && *query == self.filter
                    && *upto <= index.paths.len()
            });
        if !same {
            self.scored.clear();
            self.scored_for = Some((index.generation, self.filter.clone(), 0));
        }
        let from = self.scored_for.as_ref().map_or(0, |(_, _, upto)| *upto);
        let query = FuzzyQuery::new(&self.filter);
        let mut buf = Vec::new();
        let paths = &index.paths;
        let order = |a: &(i32, u32), b: &(i32, u32)| {
            b.0.cmp(&a.0).then_with(|| {
                let (pa, pb) = (&paths[a.1 as usize], &paths[b.1 as usize]);
                pa.len().cmp(&pb.len()).then_with(|| pa.cmp(pb))
            })
        };
        let mut fresh: Vec<(i32, u32)> = paths
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(i, path)| Some((query.score(path, &mut buf)?, i as u32)))
            .collect();
        fresh.sort_by(order);
        if self.scored.is_empty() {
            self.scored = fresh;
        } else if !fresh.is_empty() {
            let old = std::mem::take(&mut self.scored);
            let mut merged = Vec::with_capacity(old.len() + fresh.len());
            let (mut a, mut b) = (old.into_iter().peekable(), fresh.into_iter().peekable());
            while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
                if order(x, y) != std::cmp::Ordering::Greater {
                    merged.extend(a.next());
                } else {
                    merged.extend(b.next());
                }
            }
            merged.extend(a);
            merged.extend(b);
            self.scored = merged;
        }
        if let Some((_, _, upto)) = &mut self.scored_for {
            *upto = paths.len();
        }
        self.hits.clear();
        self.hits.extend(self.scored.iter().map(|&(_, i)| i));
        self.hit_cursor = match self.hit_cursor {
            _ if self.hits.is_empty() => None,
            Some(c) => Some(c.min(self.hits.len() - 1)),
            None => Some(0),
        };
    }

    /// The relative path of result `i`.
    pub fn hit_path(&self, i: usize) -> Option<&str> {
        let index = self.index.as_ref()?;
        index
            .paths
            .get(*self.hits.get(i)? as usize)
            .map(String::as_str)
    }

    /// Moves the result cursor `delta` rows.
    pub fn move_hit_cursor(&mut self, delta: isize) {
        if self.hits.is_empty() {
            return;
        }
        let last = self.hits.len() - 1;
        self.hit_cursor = Some(match self.hit_cursor {
            None => 0,
            Some(c) => c.saturating_add_signed(delta).min(last),
        });
        if let (Some(c), true) = (self.hit_cursor, self.row_h > 0.0) {
            let top = c as f32 * self.row_h;
            if top < self.hits_scroll_y {
                self.hits_scroll_y = top;
            } else if top + self.row_h > self.hits_scroll_y + self.list_rect.h {
                self.hits_scroll_y = (top + self.row_h - self.list_rect.h).max(0.0);
            }
        }
    }

    /// New git badges (`None`: outside a repository).
    pub fn set_badges(&mut self, badges: HashMap<String, GitBadge>) {
        self.badges = badges;
        if let Some(tree) = &mut self.tree {
            tree.apply_badges(&self.badges);
        }
    }

    /// Recomputes the visible rows (and the badges of newly listed rows); a
    /// cursor inside a collapsed folder moves to that folder.
    pub fn refresh_rows(&mut self) {
        if let Some(tree) = &mut self.tree {
            tree.apply_badges(&self.badges);
        }
        let Some(tree) = &self.tree else {
            self.rows.clear();
            self.cursor = None;
            return;
        };
        self.rows = tree.flatten(&self.expanded);
        if let Some(mut node) = self.cursor {
            while !self.rows.iter().any(|r| r.more == 0 && r.node == node) {
                match tree.node(node).and_then(|n| n.parent) {
                    Some(parent) if parent != ROOT => node = parent,
                    _ => {
                        self.cursor = None;
                        return;
                    }
                }
            }
            self.cursor = Some(node);
        }
    }

    fn is_dir(&self, node: NodeId) -> bool {
        matches!(
            self.tree
                .as_ref()
                .and_then(|t| t.node(node))
                .map(|n| &n.kind),
            Some(NodeKind::Dir { .. })
        )
    }

    /// Expands folder `node`; asks for its listing the first time (or after
    /// an error).
    pub fn expand(&mut self, node: NodeId) -> TreeCommand {
        if !self.is_dir(node) {
            return TreeCommand::None;
        }
        self.expanded.insert(node);
        self.expand_order.retain(|&n| n != node);
        self.expand_order.push(node);
        self.refresh_rows();
        let needs_load = matches!(
            self.tree
                .as_ref()
                .and_then(|t| t.node(node))
                .map(|n| &n.kind),
            Some(NodeKind::Dir {
                state: DirState::Unloaded | DirState::Error(_),
                ..
            })
        );
        if needs_load {
            TreeCommand::Load(node)
        } else if !self.watched.contains(&node) {
            TreeCommand::Reload(node)
        } else {
            TreeCommand::None
        }
    }

    pub fn collapse(&mut self, node: NodeId) {
        self.expand_order.retain(|&n| n != node);
        if self.expanded.remove(&node) {
            self.refresh_rows();
        }
    }

    /// A click (or `Enter`) on a row: folders expand or collapse, files
    /// open.
    pub fn activate(&mut self, node: NodeId) -> TreeCommand {
        self.cursor = Some(node);
        if self.is_dir(node) {
            if self.expanded.contains(&node) {
                self.collapse(node);
                TreeCommand::None
            } else {
                self.expand(node)
            }
        } else {
            TreeCommand::Open(node)
        }
    }

    /// Index in `rows` of the cursor.
    pub fn cursor_index(&self) -> Option<usize> {
        let cursor = self.cursor?;
        self.rows
            .iter()
            .position(|r| r.more == 0 && r.node == cursor)
    }

    /// Moves the cursor `delta` rows, skipping «N more» rows; with no
    /// cursor it lands on the first (down) or last (up) row.
    pub fn move_cursor(&mut self, delta: isize) {
        let entries: Vec<NodeId> = self
            .rows
            .iter()
            .filter(|r| r.more == 0)
            .map(|r| r.node)
            .collect();
        if entries.is_empty() {
            return;
        }
        let current = self
            .cursor
            .and_then(|c| entries.iter().position(|&n| n == c));
        let next = match current {
            None if delta >= 0 => 0,
            None => entries.len() - 1,
            Some(i) => i.saturating_add_signed(delta).min(entries.len() - 1),
        };
        self.cursor = Some(entries[next]);
    }

    /// `→`: expands a collapsed folder, enters an expanded one.
    pub fn key_right(&mut self) -> TreeCommand {
        let Some(node) = self.cursor else {
            self.move_cursor(1);
            return TreeCommand::None;
        };
        if !self.is_dir(node) {
            return TreeCommand::None;
        }
        if self.expanded.contains(&node) {
            if let Some(i) = self.cursor_index()
                && let Some(next) = self.rows.get(i + 1)
                && next.more == 0
                && self
                    .tree
                    .as_ref()
                    .and_then(|t| t.node(next.node))
                    .is_some_and(|n| n.parent == Some(node))
            {
                self.cursor = Some(next.node);
            }
            TreeCommand::None
        } else {
            self.expand(node)
        }
    }

    /// `←`: collapses an expanded folder, else goes to the parent.
    pub fn key_left(&mut self) {
        let Some(node) = self.cursor else {
            return;
        };
        if self.expanded.contains(&node) {
            self.collapse(node);
            return;
        }
        let parent = self
            .tree
            .as_ref()
            .and_then(|t| t.node(node))
            .and_then(|n| n.parent);
        if let Some(parent) = parent.filter(|&p| p != ROOT) {
            self.cursor = Some(parent);
        }
    }

    pub fn scroll_by(&mut self, delta_px: f32) -> bool {
        let filtering = self.filtering();
        let (scroll, max) = if filtering {
            (&mut self.hits_scroll_y, self.hits_max_scroll)
        } else {
            (&mut self.scroll_y, self.max_scroll)
        };
        let next = (*scroll + delta_px).clamp(0.0, max);
        if (next - *scroll).abs() < 0.5 {
            return false;
        }
        *scroll = next;
        true
    }

    /// The folders to watch, oldest first: the root, then the expanded
    /// folders in expansion order, keeping the newest [`MAX_WATCHED_DIRS`]
    /// in all.
    pub fn watch_set(&self) -> Vec<(NodeId, std::path::PathBuf)> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let room = crate::files::MAX_WATCHED_DIRS.saturating_sub(1);
        let skip = self.expand_order.len().saturating_sub(room);
        std::iter::once(ROOT)
            .chain(
                self.expand_order
                    .iter()
                    .skip(skip)
                    .copied()
                    .filter(|&n| tree.is_attached(n)),
            )
            .map(|n| (n, tree.path(n)))
            .collect()
    }

    /// Scrolls so the cursor row is inside the list.
    pub fn ensure_cursor_visible(&mut self) {
        let (Some(i), true) = (self.cursor_index(), self.row_h > 0.0) else {
            return;
        };
        let top = i as f32 * self.row_h;
        let bottom = top + self.row_h;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + self.list_rect.h {
            self.scroll_y = (bottom - self.list_rect.h).max(0.0);
        }
        let max = (self.rows.len() as f32 * self.row_h - self.list_rect.h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }

    /// The repo root to offer with «Go to repo root»: the tree is inside a
    /// repository but not at its root.
    pub fn repo_root_offer(&self) -> Option<&std::path::Path> {
        let tree = self.tree.as_ref()?;
        let repo = tree.repo_root.as_deref()?;
        (tree.root != repo && tree.root.starts_with(repo)).then_some(repo)
    }
}

/// Paints the Files section into `area` (below the sidebar header).
pub(crate) fn render_files(
    p: &mut Painter,
    state: &mut FilesPanel,
    ui_state: &UiState,
    area: Rect,
    search_tip: &str,
    now: Instant,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    state.list_rect = Rect::default();
    state.row_h = p.s(metric_row_compact_h());
    if area.h <= 0.0 || area.w <= 0.0 {
        return;
    }
    let pad = p.s(SPACE[2]);
    let Some(tree) = &state.tree else {
        widgets::panel_empty(
            p,
            ui_state,
            hits,
            area,
            Icon::Folder,
            "No folder",
            "The shell did not report its directory.",
            &[(
                "Set up shell integration",
                widgets::ButtonKind::Secondary,
                WidgetId::FilesDocsLink,
            )],
        );
        return;
    };

    // Section header: the root folder's name, CRUD action buttons and
    // «Go to repo root».
    let header_h = p.s(metric_row_compact_h());
    let header = Rect::new(
        area.x + pad,
        area.y,
        (area.w - pad * 2.0).max(0.0),
        header_h,
    );
    let mut name_right = header.right();
    let btn_size = header_h;
    let btn_gap = p.s(SPACE[1]);
    let mut header_btn = |id: WidgetId, icon: Icon, tip: &str| {
        let slot = Rect::new(name_right - btn_size, header.y, btn_size, btn_size);
        if slot.x < header.x + p.s(SPACE[6]) {
            return;
        }
        name_right = slot.x - btn_gap;
        if ui_state.hover_t(id, now) > 0.001 {
            let tint = p.hover_fill(1.0);
            p.rect(slot, tint, None, p.s(radius_md()), area);
        }
        let fg = if ui_state.hovered == Some(id) {
            p.fg(1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.icon(icon, slot, p.s(ICON_SM), fg, area);
        hits.push(HitRegion {
            id,
            rect: slot.intersect(area),
            cursor: CursorIcon::Pointer,
            tooltip: Some(tip.to_owned()),
            enabled: true,
        });
    };
    if state.repo_root_offer().is_some() {
        header_btn(WidgetId::FilesRepoRoot, Icon::GitBranch, "Go to repo root");
    }
    header_btn(
        WidgetId::FilesHeaderAction(FilesHeaderAction::Refresh),
        Icon::Refresh,
        "Refresh",
    );
    header_btn(
        WidgetId::FilesHeaderAction(FilesHeaderAction::CollapseAll),
        Icon::CollapseAll,
        "Collapse All",
    );
    header_btn(
        WidgetId::Search(super::search::SearchWidget::Search),
        Icon::FolderSearch,
        search_tip,
    );
    header_btn(
        WidgetId::FilesHeaderAction(FilesHeaderAction::NewFolder),
        Icon::FolderPlus,
        "New Folder",
    );
    header_btn(
        WidgetId::FilesHeaderAction(FilesHeaderAction::NewFile),
        Icon::FilePlus,
        "New File",
    );
    let filtering = state.filtering();
    let (title, title_style, title_color) = if filtering {
        let text = match &state.index {
            Some(index) if !index.done => {
                format!("Indexing… {} files", group_thousands(index.paths.len()))
            }
            _ => {
                let n = state.hits.len();
                format!(
                    "{} match{}",
                    group_thousands(n),
                    if n == 1 { "" } else { "es" }
                )
            }
        };
        (text, CAPTION, rgba(t.text_muted, 1.0))
    } else {
        let root_name = tree.nodes.first().map_or("", |n| n.name.as_str());
        (root_name.to_owned(), LABEL_STRONG, p.fg(0.86))
    };
    let name_w = (name_right - header.x - p.s(SPACE[3])).max(0.0);
    if name_w > 8.0 {
        let shaped = p.styled(&title, title_style, Some(name_w));
        p.emit_centered_y(
            &shaped,
            header.x + p.s(SPACE[3]),
            header.y,
            header.h,
            title_color,
            area,
        );
    }

    let list = Rect::new(
        area.x,
        header.bottom() + p.s(SPACE[1]),
        area.w,
        (area.bottom() - header.bottom() - p.s(SPACE[1])).max(0.0),
    );
    state.list_rect = list;

    if filtering {
        render_hits(p, state, ui_state, list, now, hits);
        return;
    }

    // Background hit region below rows (right-click menu on empty space).
    hits.push(HitRegion {
        id: WidgetId::FilesListBg,
        rect: list,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });

    // Root empty states.
    if let Some(NodeKind::Dir { state: dir, .. }) = tree.node(ROOT).map(|n| &n.kind) {
        match dir {
            DirState::Error(err) => {
                widgets::panel_empty(
                    p,
                    ui_state,
                    hits,
                    list,
                    Icon::Warning,
                    "Cannot read this folder",
                    err,
                    &[],
                );
                return;
            }
            DirState::Loaded if state.rows.is_empty() && state.inline_edit.is_none() => {
                widgets::panel_empty(
                    p,
                    ui_state,
                    hits,
                    list,
                    Icon::Folder,
                    "Empty folder",
                    "Nothing to show here.",
                    &[],
                );
                return;
            }
            _ => {}
        }
    }

    // Where an inline creation row inserts (None for Rename or no edit).
    let insert_at: Option<usize> = match state.inline_edit.as_ref().map(|e| &e.kind) {
        Some(InlineEditKind::NewFile { parent, .. } | InlineEditKind::NewFolder { parent, .. }) => {
            if *parent == ROOT {
                Some(0)
            } else {
                state
                    .rows
                    .iter()
                    .position(|r| r.more == 0 && r.node == *parent)
                    .map(|idx| idx + 1)
                    .or(Some(0))
            }
        }
        _ => None,
    };
    let rename_node: Option<NodeId> = match state.inline_edit.as_ref().map(|e| &e.kind) {
        Some(InlineEditKind::Rename { node, .. }) => Some(*node),
        _ => None,
    };

    let row_h = state.row_h;
    let total_rows = state.rows.len() + usize::from(insert_at.is_some());
    state.max_scroll = (total_rows as f32 * row_h - list.h).max(0.0);
    state.scroll_y = state.scroll_y.clamp(0.0, state.max_scroll);
    if row_h <= 0.0 {
        return;
    }
    let active_drag = state.drag.as_ref().filter(|d| d.active).cloned();
    if let Some(drag) = &active_drag
        && drag.target_dir == Some(ROOT)
    {
        let inset = Rect::new(
            list.x + pad * 0.5,
            list.y + 1.0,
            (list.w - pad).max(0.0),
            (list.h - 2.0).max(0.0),
        );
        p.rect(
            inset,
            rgba(t.accent_soft, 0.35),
            Some(rgba(t.focus, 0.9)),
            p.s(radius_md()),
            list,
        );
    }
    let first = (state.scroll_y / row_h).floor() as usize;
    let visible = (list.h / row_h).ceil() as usize + 1;
    let indent = p.s(SPACE[4]);
    let icon_px = p.s(ICON_SM);
    let chevron_w = p.s(ICON_SM);
    let gap = p.s(SPACE[2]);
    let row_w = (list.w - pad * 2.0).max(0.0);
    let Some(tree) = state.tree.as_ref() else {
        return;
    };
    // The brackets from each folder to its rows; the row being created or
    // renamed takes no part.
    let first_row = first.min(state.rows.len());
    let end_row = (first + visible).min(state.rows.len());
    let depths: Vec<u16> = state.rows[first_row..end_row]
        .iter()
        .map(|row| row.depth)
        .collect();
    let rest = state.rows[end_row..].iter().map(|row| row.depth);
    let guides = crate::ui::guides::continued(&depths, rest);
    let guide_x = list.x + pad + p.s(SPACE[2]) + (chevron_w * 0.5).floor();
    for display_idx in first..(first + visible).min(total_rows) {
        let rect = Rect::new(
            list.x + pad,
            list.y + display_idx as f32 * row_h - state.scroll_y,
            row_w,
            row_h,
        );
        let clip = rect.intersect(list);
        if clip.is_empty() {
            continue;
        }
        if insert_at == Some(display_idx) {
            if let Some(edit) = &mut state.inline_edit {
                render_inline_edit_row(p, edit, rect, clip, indent, chevron_w, icon_px, gap, hits);
            }
            continue;
        }
        let row_idx = match insert_at {
            Some(ins) if display_idx > ins => display_idx - 1,
            _ => display_idx,
        };
        let Some(row) = state.rows.get(row_idx) else {
            continue;
        };
        if row.more == 0 && rename_node == Some(row.node) {
            if let Some(edit) = &mut state.inline_edit {
                render_inline_edit_row(p, edit, rect, clip, indent, chevron_w, icon_px, gap, hits);
            }
            continue;
        }
        let x0 = rect.x + p.s(SPACE[2]) + f32::from(row.depth) * indent;
        if row.more > 0 {
            let text = format!("{} more — filter to find", row.more);
            let shaped = p.styled(&text, CAPTION, Some((rect.right() - x0).max(0.0)));
            p.emit_centered_y(
                &shaped,
                x0 + chevron_w + gap,
                rect.y,
                rect.h,
                rgba(t.text_muted, 1.0),
                clip,
            );
            continue;
        }
        let Some(node) = tree.node(row.node) else {
            continue;
        };
        let id = WidgetId::FileRow(row.node);
        let is_drag_source = active_drag.as_ref().is_some_and(|d| d.source == row.node);
        let is_drop_target = active_drag
            .as_ref()
            .is_some_and(|d| d.target_dir == Some(row.node));
        let selected = state.cursor == Some(row.node);
        if is_drop_target {
            p.rect(
                rect,
                rgba(t.accent_soft, 0.9),
                Some(rgba(t.focus, 1.0)),
                p.s(radius_md()),
                list,
            );
        } else if selected {
            let tint = rgba(t.accent_soft, 1.0);
            p.rect(rect, tint, None, p.s(radius_md()), list);
        } else if active_drag.is_none() {
            let hover = ui_state.hover_t(id, now);
            if hover > 0.001 {
                let tint = p.hover_fill(hover);
                p.rect(rect, tint, None, p.s(radius_md()), list);
            }
        }
        let row_alpha = if is_drag_source { 0.45 } else { 1.0 };
        let is_dir = matches!(node.kind, NodeKind::Dir { .. });
        crate::ui::guides::draw(
            p,
            rect,
            guide_x,
            indent,
            row.depth,
            guides.get(row_idx - first_row).copied().unwrap_or(0),
            if is_dir { x0 } else { x0 + chevron_w - gap },
            clip,
        );

        let (icon, tooltip, name_color) = match &node.kind {
            NodeKind::Dir { state: dir, .. } => {
                let expanded = state.expanded.contains(&row.node);
                let chevron = if expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let slot = Rect::new(x0, rect.y, chevron_w, rect.h);
                p.icon(chevron, slot, icon_px, rgba(t.text_muted, 1.0), clip);
                match dir {
                    DirState::Error(err) => (
                        folder_icon_named(&node.name, expanded),
                        Some(err.clone()),
                        rgba(t.error, 1.0),
                    ),
                    _ => (folder_icon_named(&node.name, expanded), None, p.fg(0.9)),
                }
            }
            NodeKind::File { .. } => (file_icon(&node.name), None, p.fg(0.9)),
            NodeKind::Symlink { target_is_dir } => {
                let icon = if *target_is_dir {
                    folder_icon_named(&node.name, false)
                } else {
                    file_icon(&node.name)
                };
                (icon, Some("Symbolic link".to_owned()), p.fg(0.7))
            }
        };
        let icon_slot = Rect::new(x0 + chevron_w + gap * 0.5, rect.y, icon_px, rect.h);
        p.file_icon(icon, icon_slot, p.s(ICON_FILE), row_alpha, clip);
        let name_x = icon_slot.right() + gap;
        let mut name_right = rect.right() - p.s(SPACE[2]);
        if let Some(badge) = node.git {
            let color = rgba(badge_color(&t, badge), row_alpha);
            if matches!(node.kind, NodeKind::Dir { .. }) {
                // A folder: a dot in the color of its most severe change.
                let dot = p.s(SPACE[2]).max(4.0);
                let slot = Rect::new(
                    name_right - dot - p.s(SPACE[1]),
                    rect.y + ((rect.h - dot) * 0.5).floor(),
                    dot,
                    dot,
                );
                p.rect(slot, color, None, dot * 0.5, clip);
                name_right = slot.x - gap;
            } else {
                let letter = p.styled(badge.letter(), LABEL_STRONG, None);
                let x = name_right - letter.width;
                p.emit_centered_y(&letter, x, rect.y, rect.h, color, clip);
                name_right = x - gap;
            }
        }
        let name_w = (name_right - name_x).max(0.0);
        if name_w > 4.0 {
            let shaped = p.styled(&node.name, LABEL, Some(name_w));
            let mut color = name_color;
            color[3] *= row_alpha;
            p.emit_centered_y(&shaped, name_x, rect.y, rect.h, color, clip);
        }
        hits.push(HitRegion {
            id,
            rect: clip,
            cursor: CursorIcon::Pointer,
            tooltip,
            enabled: true,
        });
    }

    if let Some(drag) = &active_drag {
        render_drag_ghost(p, drag, area, row_h, icon_px, gap);
    }
}

/// Draws the dimmed floating ghost row following the pointer during a drag.
fn render_drag_ghost(
    p: &mut Painter,
    drag: &FileDrag,
    bounds: Rect,
    row_h: f32,
    icon_px: f32,
    gap: f32,
) {
    let t = *p.tokens();
    let pad_x = p.s(SPACE[3]);
    let max_label_w = (bounds.w * 0.75 - pad_x * 2.0 - icon_px - gap).max(32.0);
    let label = p.styled(&drag.name, LABEL, Some(max_label_w));
    let ghost_w = (pad_x * 2.0 + icon_px + gap + label.width).min((bounds.w - 8.0).max(40.0));
    let gx = (drag.pos[0] + p.s(SPACE[3])).clamp(
        bounds.x + 2.0,
        (bounds.right() - ghost_w - 2.0).max(bounds.x + 2.0),
    );
    let gy = (drag.pos[1] - row_h * 0.5).clamp(
        bounds.y + 2.0,
        (bounds.bottom() - row_h - 2.0).max(bounds.y + 2.0),
    );
    let ghost = Rect::new(gx.round(), gy.round(), ghost_w.round(), row_h.round());
    let mut style = p.design.elevation(Elevation::Overlay);
    style.surface[3] = 0.9;
    if drag.target_dir.is_some() {
        style.border = rgba(t.focus, 0.9);
    }
    p.surface(ghost, &style, p.s(radius_md()), bounds);
    let icon = if drag.is_dir {
        folder_icon_named(&drag.name, false)
    } else {
        file_icon(&drag.name)
    };
    let icon_slot = Rect::new(ghost.x + pad_x, ghost.y, icon_px, ghost.h);
    p.file_icon(icon, icon_slot, icon_px, 0.85, ghost);
    p.emit_centered_y(
        &label,
        icon_slot.right() + gap,
        ghost.y,
        ghost.h,
        p.fg(0.85),
        ghost,
    );
}

/// Draws the inline create/rename text input row with a live file/folder icon.
#[allow(clippy::too_many_arguments)]
fn render_inline_edit_row(
    p: &mut Painter,
    edit: &mut InlineEdit,
    rect: Rect,
    clip: Rect,
    indent: f32,
    chevron_w: f32,
    icon_px: f32,
    gap: f32,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let x0 = rect.x + p.s(SPACE[2]) + f32::from(edit.depth) * indent;
    let is_dir = matches!(
        edit.kind,
        InlineEditKind::NewFolder { .. } | InlineEditKind::Rename { is_dir: true, .. }
    );
    let text = edit.editor.text().to_owned();
    let leaf = text
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    let icon = if is_dir {
        folder_icon_named(leaf, false)
    } else {
        file_icon(leaf)
    };
    let icon_slot = Rect::new(x0 + chevron_w + gap * 0.5, rect.y, icon_px, rect.h);
    p.file_icon(icon, icon_slot, icon_px, 1.0, clip);

    let field_x = icon_slot.right() + gap * 0.75;
    let field_w = (rect.right() - p.s(SPACE[1]) - field_x).max(24.0);
    let field = Rect::new(field_x, rect.y + 1.0, field_w, (rect.h - 2.0).max(4.0));
    let border = if edit.error.is_some() {
        rgba(t.error, 1.0)
    } else {
        rgba(t.focus, 1.0)
    };
    p.rect(
        field,
        rgba(t.surface_elevated, 1.0),
        Some(border),
        p.s(radius_sm()),
        clip,
    );
    let text_pad = p.s(SPACE[2]);
    let text_x = field.x + text_pad;
    let inner_clip =
        Rect::new(field.x + 2.0, field.y, (field.w - 4.0).max(0.0), field.h).intersect(clip);
    // The x of every char boundary: the caret, the selection and the clicks.
    let mut stops = vec![(0, 0.0)];
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        stops.push((end, p.styled(&text[..end], LABEL, None).width));
    }
    let x_of = |byte: usize| stops.iter().find(|s| s.0 == byte).map_or(0.0, |s| s.1);
    let cursor_w = x_of(edit.editor.cursor());
    let avail = (field.w - text_pad * 2.0).max(4.0);
    let scroll_x = (cursor_w - avail + 2.0).max(0.0);
    let draw_x = text_x - scroll_x;

    if let Some((sel_s, sel_e)) = edit.editor.selection_range() {
        let (s_w, e_w) = (x_of(sel_s), x_of(sel_e));
        let sel_rect = Rect::new(
            draw_x + s_w,
            field.y + 2.0,
            (e_w - s_w).max(1.0),
            (field.h - 4.0).max(2.0),
        );
        p.rect(
            sel_rect,
            rgba(p.theme.selection_background, 0.9),
            None,
            p.s(radius_sm()) * 0.5,
            inner_clip,
        );
    }

    if text.is_empty() {
        let placeholder = match edit.kind {
            InlineEditKind::NewFile { .. } => "path/file.ext",
            InlineEditKind::NewFolder { .. } => "folder/name",
            InlineEditKind::Rename { .. } => "New name",
        };
        let shaped = p.styled(placeholder, LABEL, None);
        p.emit_centered_y(
            &shaped,
            draw_x,
            field.y,
            field.h,
            rgba(t.text_muted, 0.7),
            inner_clip,
        );
    } else {
        let shaped = p.styled(&text, LABEL, None);
        p.emit_centered_y(&shaped, draw_x, field.y, field.h, p.fg(1.0), inner_clip);
    }

    let caret_x = (draw_x + cursor_w).round();
    let caret_h = (field.h - 6.0).max(8.0);
    let caret = Rect::new(
        caret_x,
        field.y + ((field.h - caret_h) * 0.5).floor(),
        1.5,
        caret_h,
    );
    p.rect(caret, rgba(t.accent, 1.0), None, 0.0, inner_clip);
    edit.rect = field;
    edit.stops = stops.iter().map(|&(b, x)| (b, draw_x + x)).collect();

    hits.push(HitRegion {
        id: WidgetId::FilesInlineInput,
        rect: field.intersect(clip),
        cursor: CursorIcon::Text,
        tooltip: edit.error.clone(),
        enabled: true,
    });
}

/// The filter results: icon, name and folder, the matched characters in
/// `accent`; a last «Index truncated» row when the walk hit the cap.
fn render_hits(
    p: &mut Painter,
    state: &mut FilesPanel,
    ui_state: &UiState,
    list: Rect,
    now: Instant,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    if state.hits_dirty {
        state.refilter();
    }
    let truncated = state.index.as_ref().is_some_and(|i| i.truncated);
    let indexing = state.index.as_ref().is_some_and(|i| !i.done);
    if state.hits.is_empty() && !indexing && !truncated {
        widgets::panel_empty(
            p,
            ui_state,
            hits,
            list,
            Icon::FolderSearch,
            "No match",
            "No file path contains these characters in order.",
            &[],
        );
        return;
    }
    let row_h = state.row_h;
    let rows = state.hits.len() + usize::from(truncated);
    state.hits_max_scroll = (rows as f32 * row_h - list.h).max(0.0);
    state.hits_scroll_y = state.hits_scroll_y.clamp(0.0, state.hits_max_scroll);
    let first = (state.hits_scroll_y / row_h).floor() as usize;
    let visible = (list.h / row_h).ceil() as usize + 1;
    let pad = p.s(SPACE[2]);
    let gap = p.s(SPACE[2]);
    let icon_px = p.s(ICON_SM);
    let query = state.filter.clone();
    for i in first..(first + visible).min(rows) {
        let rect = Rect::new(
            list.x + pad,
            list.y + i as f32 * row_h - state.hits_scroll_y,
            (list.w - pad * 2.0).max(0.0),
            row_h,
        );
        let clip = rect.intersect(list);
        if clip.is_empty() {
            continue;
        }
        let x0 = rect.x + p.s(SPACE[3]);
        let Some(path) = state.hit_path(i).map(str::to_owned) else {
            let text = format!(
                "Index truncated at {} files",
                group_thousands(crate::files::MAX_INDEX_ENTRIES)
            );
            let shaped = p.styled(&text, CAPTION, Some((rect.right() - x0).max(0.0)));
            p.emit_centered_y(&shaped, x0, rect.y, rect.h, rgba(t.text_muted, 1.0), clip);
            continue;
        };
        let id = WidgetId::FileHit(i as u32);
        if state.hit_cursor == Some(i) {
            let color = rgba(t.accent_soft, 1.0);
            p.rect(rect, color, None, p.s(radius_md()), list);
        } else {
            let hover = ui_state.hover_t(id, now);
            if hover > 0.001 {
                let tint = p.hover_fill(hover);
                p.rect(rect, tint, None, p.s(radius_md()), list);
            }
        }
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
        p.file_icon(
            file_icon(name),
            Rect::new(x0, rect.y, icon_px, rect.h),
            icon_px,
            1.0,
            clip,
        );
        let matched = match_positions(&query, &path);
        let name_start = path.chars().count() - name.chars().count();
        let right = rect.right() - p.s(SPACE[2]);
        let colors = (p.fg(0.9), rgba(t.accent, 1.0));
        let x = emit_runs(
            p,
            name,
            LABEL,
            |c| matched.contains(&(name_start + c)),
            colors,
            x0 + icon_px + gap,
            rect,
            right,
            clip,
        );
        if !dir.is_empty() && right - x > p.s(SPACE[5]) {
            emit_runs(
                p,
                dir,
                CAPTION,
                |c| matched.contains(&c),
                (rgba(t.text_muted, 1.0), rgba(t.accent, 1.0)),
                x + gap,
                rect,
                right,
                clip,
            );
        }
        hits.push(HitRegion {
            id,
            rect: clip,
            cursor: CursorIcon::Pointer,
            tooltip: Some(path.clone()),
            enabled: true,
        });
    }
}

/// Draws `text` in runs of plain and highlighted characters (`hl(char
/// index)`), clipped at `right`. Returns where the text ends.
#[allow(clippy::too_many_arguments)]
fn emit_runs(
    p: &mut Painter,
    text: &str,
    style: crate::ui::design::TypeStyle,
    hl: impl Fn(usize) -> bool,
    (plain, accent): ([f32; 4], [f32; 4]),
    mut x: f32,
    rect: Rect,
    right: f32,
    clip: Rect,
) -> f32 {
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0;
    while start < chars.len() && x < right {
        let on = hl(start);
        let mut end = start + 1;
        while end < chars.len() && hl(end) == on {
            end += 1;
        }
        let run: String = chars[start..end].iter().collect();
        let shaped = p.styled(&run, style, Some((right - x).max(0.0)));
        let run_clip = clip.intersect(Rect::new(x, rect.y, (right - x).max(0.0), rect.h));
        let color = if on { accent } else { plain };
        p.emit_centered_y(&shaped, x, rect.y, rect.h, color, run_clip);
        x += shaped.width;
        start = end;
    }
    x
}

/// Character indices of `text` that match `query` (case ignored): the
/// first contiguous occurrence when there is one, else the first
/// subsequence; empty when it does not match.
pub fn match_positions(query: &str, text: &str) -> Vec<usize> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    let t: Vec<char> = text
        .chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    if q.is_empty() || q.len() > t.len() {
        return Vec::new();
    }
    if let Some(start) = (0..=t.len() - q.len()).find(|&s| t[s..s + q.len()] == q[..]) {
        return (start..start + q.len()).collect();
    }
    let mut out = Vec::with_capacity(q.len());
    for (i, &c) in t.iter().enumerate() {
        if out.len() < q.len() && c == q[out.len()] {
            out.push(i);
        }
    }
    if out.len() == q.len() {
        out
    } else {
        Vec::new()
    }
}

/// `50000` → `50 000`, as the spec's texts write it.
pub fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Badge colors: `M` warning, `A` git_added, `D` git_deleted, `U` error,
/// `?` text_muted, `R` accent.
pub fn badge_color(t: &ResolvedUiTokens, badge: GitBadge) -> crate::config::theme::Rgb {
    match badge {
        GitBadge::Modified => t.warning,
        GitBadge::Added => t.git_added,
        GitBadge::Deleted => t.git_deleted,
        GitBadge::Conflict => t.error,
        GitBadge::Untracked => t.text_muted,
        GitBadge::Renamed => t.accent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tree::{DirEntryInfo, EntryKind};
    use std::path::{Path, PathBuf};

    fn entry(name: &str, dir: bool) -> DirEntryInfo {
        DirEntryInfo {
            name: name.to_owned(),
            kind: if dir {
                EntryKind::Dir
            } else {
                EntryKind::File { size: 0 }
            },
        }
    }

    /// `/r` with `a/` (holding `x.rs`), `b/` and `c.txt`, all listed.
    fn panel() -> FilesPanel {
        let mut tree = FileTree::new(PathBuf::from("/r"), None, 1);
        tree.begin_load(ROOT);
        tree.apply_listing(
            ROOT,
            Ok(vec![
                entry("a", true),
                entry("b", true),
                entry("c.txt", false),
            ]),
            0,
        );
        let mut panel = FilesPanel::default();
        panel.set_tree(Some(tree));
        panel.refresh_rows();
        panel
    }

    fn id(panel: &FilesPanel, path: &str) -> NodeId {
        panel
            .tree
            .as_ref()
            .and_then(|t| t.find(&Path::new("/r").join(path)))
            .expect(path)
    }

    #[test]
    fn filter_ranks_paths_and_marks_matched_characters() {
        let mut p = panel();
        p.index = Some(PathIndex {
            generation: 1,
            paths: vec![
                "src/ui/files/panel.rs".to_owned(),
                "src/main.rs".to_owned(),
                "docs/plan.md".to_owned(),
                "README.md".to_owned(),
            ],
            done: true,
            truncated: false,
        });
        p.filter = "main".to_owned();
        p.refilter();
        assert_eq!(p.hit_path(0), Some("src/main.rs"));
        assert_eq!(p.hits.len(), 1);
        assert_eq!(p.hit_cursor, Some(0));
        p.filter = "pnl".to_owned();
        p.refilter();
        assert_eq!(p.hit_path(0), Some("src/ui/files/panel.rs"));
        p.filter = "zzz".to_owned();
        p.refilter();
        assert!(p.hits.is_empty());
        assert_eq!(p.hit_cursor, None);
        // A growing index merges the new paths into the order a full pass
        // gives.
        p.filter = "rs".to_owned();
        p.refilter();
        let before = p.hits.len();
        if let Some(index) = &mut p.index {
            index.paths.push("a.rs".to_owned());
            index.paths.push("zz/longer/path.rs".to_owned());
        }
        p.refilter();
        let incremental: Vec<String> = (0..p.hits.len())
            .map(|i| p.hit_path(i).unwrap().to_owned())
            .collect();
        assert_eq!(incremental.len(), before + 2);
        p.scored_for = None;
        p.refilter();
        let full: Vec<String> = (0..p.hits.len())
            .map(|i| p.hit_path(i).unwrap().to_owned())
            .collect();
        assert_eq!(incremental, full);

        assert_eq!(match_positions("main", "src/Main.rs"), [4, 5, 6, 7]);
        assert_eq!(match_positions("pnl", "panel.rs"), [0, 2, 4]);
        assert!(match_positions("xyz", "panel.rs").is_empty());
        assert_eq!(group_thousands(50_000), "50 000");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1_234_567), "1 234 567");
    }

    #[test]
    fn arrows_walk_the_rows() {
        let mut p = panel();
        p.move_cursor(1);
        assert_eq!(p.cursor, Some(id(&p, "a")));
        p.move_cursor(5);
        assert_eq!(p.cursor, Some(id(&p, "c.txt")));
        p.move_cursor(-1);
        assert_eq!(p.cursor, Some(id(&p, "b")));
    }

    #[test]
    fn right_expands_then_enters_and_left_collapses_then_climbs() {
        let mut p = panel();
        let a = id(&p, "a");
        p.cursor = Some(a);
        assert_eq!(p.key_right(), TreeCommand::Load(a));
        // The listing arrives.
        let tree = p.tree.as_mut().unwrap();
        tree.begin_load(a);
        tree.apply_listing(a, Ok(vec![entry("x.rs", false)]), 0);
        p.refresh_rows();
        assert_eq!(p.key_right(), TreeCommand::None);
        let x = id(&p, "a/x.rs");
        assert_eq!(p.cursor, Some(x));
        // A file: `←` goes to its folder, then collapses it.
        p.key_left();
        assert_eq!(p.cursor, Some(a));
        p.key_left();
        assert!(!p.expanded.contains(&a));
        assert_eq!(p.rows.len(), 3);
        // A top-level row has no parent row to climb to.
        p.key_left();
        assert_eq!(p.cursor, Some(a));
    }

    #[test]
    fn activate_toggles_folders_and_opens_files() {
        let mut p = panel();
        let b = id(&p, "b");
        assert_eq!(p.activate(b), TreeCommand::Load(b));
        assert!(p.expanded.contains(&b));
        assert_eq!(p.activate(b), TreeCommand::None);
        assert!(!p.expanded.contains(&b));
        let c = id(&p, "c.txt");
        assert_eq!(p.activate(c), TreeCommand::Open(c));
    }

    #[test]
    fn collapsing_moves_a_hidden_cursor_to_its_folder() {
        let mut p = panel();
        let a = id(&p, "a");
        p.expand(a);
        let tree = p.tree.as_mut().unwrap();
        tree.begin_load(a);
        tree.apply_listing(a, Ok(vec![entry("x.rs", false)]), 0);
        p.refresh_rows();
        p.cursor = Some(id(&p, "a/x.rs"));
        p.collapse(a);
        assert_eq!(p.cursor, Some(a));
    }

    #[test]
    fn repo_root_is_offered_only_below_it() {
        let mut p = FilesPanel::default();
        p.set_tree(Some(FileTree::new(
            PathBuf::from("/repo/src"),
            Some(PathBuf::from("/repo")),
            1,
        )));
        assert_eq!(p.repo_root_offer(), Some(Path::new("/repo")));
        p.set_tree(Some(FileTree::new(
            PathBuf::from("/repo"),
            Some(PathBuf::from("/repo")),
            2,
        )));
        assert_eq!(p.repo_root_offer(), None);
        p.set_tree(Some(FileTree::new(PathBuf::from("/other"), None, 3)));
        assert_eq!(p.repo_root_offer(), None);
    }

    #[test]
    fn inline_rename_preselects_stem_without_extension() {
        let selected = |e: &InlineEdit| e.editor.selected_text().map(str::to_owned);
        let e = InlineEdit::rename(1, PathBuf::from("/a/main.rs"), "main.rs", false, 0);
        assert_eq!(selected(&e).as_deref(), Some("main"));
        assert_eq!(e.editor.cursor(), 4);

        // Dotfile without secondary extension selects full name.
        let dot = InlineEdit::rename(2, PathBuf::from("/a/.gitignore"), ".gitignore", false, 0);
        assert_eq!(selected(&dot).as_deref(), Some(".gitignore"));

        // Directories select the full name even if they contain a dot.
        let dir = InlineEdit::rename(3, PathBuf::from("/a/v1.0"), "v1.0", true, 0);
        assert_eq!(selected(&dir).as_deref(), Some("v1.0"));

        // Typing replaces selection cleanly.
        let mut edit = e;
        edit.insert("lib");
        assert_eq!(edit.text(), "lib.rs");
        assert!(!edit.editor.has_selection());
    }

    #[test]
    fn the_name_field_copies_cuts_pastes_and_undoes() {
        let mac = cfg!(target_os = "macos");
        let none = Mods::default();
        let primary = Mods {
            lctrl: !mac,
            lsuper: mac,
            ..none
        };
        let ch = |c: &str| Key::Character(c.into());
        let mut e = InlineEdit::rename(1, PathBuf::from("/a/main.rs"), "main.rs", false, 0);
        // Nothing to undo in the name it starts with.
        assert_eq!(e.key(&ch("z"), None, primary), InlineKey::Redraw);
        assert_eq!(e.text(), "main.rs");
        assert_eq!(
            e.key(&ch("c"), None, primary),
            InlineKey::Copy("main".into())
        );
        assert_eq!(
            e.key(&ch("x"), None, primary),
            InlineKey::Copy("main".into())
        );
        assert_eq!(e.text(), ".rs");
        assert_eq!(e.key(&ch("v"), None, primary), InlineKey::Paste);
        // A pasted name keeps to one line.
        e.insert("li\nb\t");
        assert_eq!(e.text(), "lib.rs");
        e.key(&ch("z"), None, primary);
        e.key(&ch("z"), None, primary);
        assert_eq!(e.text(), "main.rs");
        e.key(&ch("a"), None, primary);
        assert_eq!(e.editor.selected_text(), Some("main.rs"));
        e.key(&ch("x"), Some("x"), none);
        assert_eq!(e.text(), "x");
        assert_eq!(
            e.key(&Key::Named(NamedKey::Enter), None, none),
            InlineKey::Commit
        );
    }

    #[test]
    fn the_pointer_selects_in_the_name_field() {
        let mut e = InlineEdit::rename(1, PathBuf::from("/a/main.rs"), "main.rs", false, 0);
        // Ten pixels per character, from x = 100.
        e.stops = (0..=7).map(|i| (i, 100.0 + i as f32 * 10.0)).collect();
        let now = Instant::now();
        e.press(121.0, false, now);
        assert_eq!(e.editor.cursor(), 2);
        assert!(!e.editor.has_selection() && e.dragging);
        e.drag(168.0);
        assert_eq!(e.editor.selected_text(), Some("in.rs"));
        // Past the edges it stops at the ends.
        e.drag(-50.0);
        assert_eq!(e.editor.selected_text(), Some("ma"));
        let later = now + Duration::from_secs(2);
        e.press(111.0, false, later);
        e.press(111.0, false, later);
        assert!(e.editor.has_selection() && !e.dragging);
        e.press(111.0, false, later);
        assert_eq!(e.editor.selected_text(), Some("main.rs"));
    }

    #[test]
    fn collapse_all_collapses_nested_folders_and_resets_scroll() {
        let mut p = panel();
        let a = id(&p, "a");
        p.expand(a);
        p.scroll_y = 40.0;
        p.collapse_all();
        assert!(p.expanded.is_empty());
        assert!(p.expand_order.is_empty());
        assert_eq!(p.scroll_y, 0.0);
    }

    #[test]
    fn drop_target_blocks_cycles_and_same_parent_and_resolves_root() {
        let mut p = panel();
        let a = id(&p, "a");
        let b = id(&p, "b");
        let c = id(&p, "c.txt");
        p.expand(a);
        let tree = p.tree.as_mut().unwrap();
        tree.begin_load(a);
        tree.apply_listing(a, Ok(vec![entry("sub", true), entry("inner.rs", false)]), 0);
        p.refresh_rows();
        let sub = id(&p, "a/sub");
        let inner = id(&p, "a/inner.rs");

        // Moving folder `a` into itself or its descendant `a/sub` is blocked.
        assert!(!p.is_valid_drop_target(a, a));
        assert!(!p.is_valid_drop_target(a, sub));
        assert!(!p.can_auto_expand_on_drag(a, sub));
        // Moving `a` into `ROOT` (its current parent) is a no-op -> rejected.
        assert!(!p.is_valid_drop_target(a, ROOT));
        // Moving `a` into sibling `b` is valid, and `b` can auto-expand.
        assert!(p.is_valid_drop_target(a, b));
        assert!(p.can_auto_expand_on_drag(a, b));

        // Dropping `a/inner.rs` onto empty space targets `ROOT`.
        assert_eq!(p.resolve_drop_target(inner, None), Some(ROOT));
        // Dropping `a/inner.rs` onto sibling file `c.txt` targets `c.txt`'s parent (`ROOT`).
        assert_eq!(p.resolve_drop_target(inner, Some(c)), Some(ROOT));
        // Dropping `c.txt` onto `a/inner.rs` targets `a`.
        assert_eq!(p.resolve_drop_target(c, Some(inner)), Some(a));
        // Dropping `a/inner.rs` onto `a` (already its parent) is rejected.
        assert_eq!(p.resolve_drop_target(inner, Some(a)), None);
    }
}
