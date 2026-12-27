//! The app side of the sidebar's Files section (SPEC 13): opening and
//! closing it, following the active tab's folder, talking to `fs-worker`
//! and the tree's keyboard and mouse.

use std::path::PathBuf;
use std::time::Instant;

use winit::event::KeyEvent;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::settings_text_ui::TextMenuAction;
use super::{App, Prompt};
use crate::clipboard::ClipboardKind;
use crate::config::LayoutMode;
use crate::event::UserEvent;
use crate::extensions::ExtensionId;
use crate::files::editors::{self, DetectedEditor, OpenTarget};
use crate::files::ops::{self, FsOpKind, FsOpOutcome};
use crate::files::tree::NodeKind;
use crate::files::tree::{DirEntryInfo, FileTree, NodeId, ROOT, badge_map};
use crate::files::worker::{FsRequest, FsWorker, WalkOpts};
use crate::git::RepoChanges;
use crate::input::Mods;
use crate::project_search;
use crate::scm::optimistic::Optimistic;
use crate::ui::confirm_dialog::{self, ConfirmDialog, DialogButton};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::dock::DockSide;
use crate::ui::files::panel::{
    DRAG_EXPAND_DELAY, FileDrag, FilesHeaderAction, InlineEdit, InlineEditKind, InlineKey,
    PathIndex, SHELL_INTEGRATION_DOCS, TreeCommand,
};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::sidebar::SidebarSection;
use crate::ui::state::WidgetId;
use crate::ui::toast::ToastKind;
use crate::ui::widgets::ButtonKind;

/// What to open in the external editor (owned, so it can wait for the
/// detection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EditorRequest {
    Folder(PathBuf),
    /// A file, at a line when known.
    File(PathBuf, Option<u32>),
}

impl EditorRequest {
    fn target(&self) -> OpenTarget<'_> {
        match self {
            EditorRequest::Folder(p) => OpenTarget::Folder(p),
            EditorRequest::File(p, None) => OpenTarget::File(p),
            EditorRequest::File(p, Some(line)) => OpenTarget::FileAt(p, *line),
        }
    }
}

/// Confirmation dialog purpose for destructive Files actions (SPEC 18).
#[derive(Debug, Clone)]
pub(super) enum FilesConfirm {
    Trash {
        path: PathBuf,
        is_dir: bool,
    },
    PermanentDelete {
        path: PathBuf,
        is_dir: bool,
    },
    /// **Replace All** of the project search (SPEC 35).
    ReplaceAll,
}

/// What an item of a row's context menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileMenuAction {
    /// «Run in focused terminal» of a task (SPEC 32).
    TaskHere(usize),
    /// A file of the Environment section's selector.
    EnvFile(usize),
    Open,
    /// A SQLite database in a query window (SPEC 37).
    #[cfg(feature = "sql")]
    OpenSql,
    OpenDiff,
    NewFile,
    NewFolder,
    Rename,
    Duplicate,
    MoveToTrash,
    DeletePermanently,
    CopyPath,
    CopyRelativePath,
    Reveal,
    OpenInEditor,
    /// The viewer's menu: the selection (or the line clicked).
    CopyText,
    /// The viewer's menu: `path:line`.
    CopyPathLine,
    /// The viewer's menu: the file at the line clicked.
    OpenInEditorAtLine,
    /// An image's menu: its pixels, or the PDF page at `line` (SPEC 23).
    CopyImage,
    /// An image's menu: the application the system opens it with.
    OpenWithSystem,
    /// The folder itself in the OS file manager (status line, v0.17.0).
    OpenFolder,
    /// The disabled item shown while the editors are looked for.
    DetectingEditors,
    /// «Open with»: the editor at this index of [`FileMenu::editors`].
    OpenWith(u8),
    /// The menu of a side panel's header (v1.10.0).
    Panel(SidebarSection, PanelMenuAction),
    /// A session's menu (v0.17.0): on [`FileMenu::tab`].
    Session(super::tabs_ui::SessionAction),
    /// A Source Control row's menu (SPEC 17): on [`FileMenu::change`].
    Scm(super::scm_ui::ScmMenuAction),
    /// Markdown preview read-only menu actions (SPEC 25).
    MarkdownCopy,
    MarkdownSelectAll,
    MarkdownCopyLink,
    MarkdownShowCode,
    /// Commit message box context menu actions (SPEC 25).
    /// The menu of the field that names a file (SPEC 39).
    Name(TextMenuAction),
    ScmMessageCut,
    ScmMessageCopy,
    ScmMessagePaste,
    ScmMessageSelectAll,
    ScmMessageUndo,
    ScmMessageRedo,
    /// Open an HTML file in Live Preview (SPEC 25).
    PreviewHtml,
}

/// What the menu of a side panel's header does (v1.10.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelMenuAction {
    Move,
    /// The tools inside the Sessions panel.
    Merge,
    Split,
    Detach,
    Close,
}

/// Where keyboard focus returns after closing a [`FileMenu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum MenuReturnFocus {
    #[default]
    None,
    FilesTree,
    ScmMessage,
    /// The field that creates or renames a file in the tree.
    InlineEdit,
}

/// The open context menu of a Files or Changes row.
#[derive(Debug, Clone)]
pub(super) struct FileMenu {
    pub(super) menu: ContextMenu<FileMenuAction>,
    pub(super) path: PathBuf,
    /// Relative to the tree root (Files) or the repo root (Changes).
    pub(super) relative: String,
    pub(super) is_dir: bool,
    /// `(index, staged)` of its change, for «Open diff».
    pub(super) change: Option<(usize, bool)>,
    /// Where keyboard focus returns when the menu closes.
    pub(super) return_focus: MenuReturnFocus,
    /// 1-based line it was opened on (the viewer's menu).
    pub(super) line: Option<u32>,
    /// Ids of the editors its «Open with» items open.
    pub(super) editors: Vec<String>,
    /// The session a session menu is about.
    pub(super) tab: Option<crate::event::TabId>,
    /// Link URL under the pointer (Markdown preview context menu).
    pub(super) link: Option<String>,
}

/// Index progress redraws at most this often.
const INDEX_REDRAW_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

/// Sections of the floating explorer's switcher.
const EXPLORER_SECTIONS: [SidebarSection; 2] = [SidebarSection::Files, SidebarSection::Changes];

impl App {
    /// Whether `section` (Files or Changes) is on screen: docked and open,
    /// or the floating explorer open on it.
    pub(super) fn section_on_screen(&self, section: SidebarSection) -> bool {
        match section {
            SidebarSection::Sessions => self.panel_visible(section),
            _ => self.tools_visible() && self.tools_tab.section() == Some(section),
        }
    }

    /// Whether the Files section is on screen.
    pub(super) fn files_visible(&self) -> bool {
        self.section_on_screen(SidebarSection::Files)
    }

    /// Whether Files or Changes is on screen: both follow the active tab's
    /// folder and its repository.
    pub(super) fn explorer_visible(&self) -> bool {
        self.section_on_screen(SidebarSection::Files)
            || self.section_on_screen(SidebarSection::Changes)
    }

    /// Sections the floating explorer's switcher offers.
    pub(super) fn sidebar_sections(&self) -> &'static [SidebarSection] {
        &EXPLORER_SECTIONS
    }

    /// The menu of the app and `toggle_files` / `toggle_sidebar`: opens
    /// or closes a side panel (v0.16.0). Files and Changes open in the
    /// floating explorer while it floats. Opening Files gives the keyboard
    /// to its tree.
    pub(super) fn toggle_panel(&mut self, section: SidebarSection) {
        match section {
            SidebarSection::Files => return self.toggle_tools(crate::ui::sidebar::ToolsTab::Files),
            SidebarSection::Changes => {
                return self.toggle_tools(crate::ui::sidebar::ToolsTab::Changes);
            }
            SidebarSection::Sessions => {}
        }
        let floating = self.explorer_mode == crate::ui::float::PanelMode::Floating;
        let on_screen = match section {
            SidebarSection::Sessions => self.panel_visible(section),
            _ => self.section_on_screen(section),
        };
        if on_screen {
            if floating && section != SidebarSection::Sessions {
                self.close_explorer_float();
            } else {
                self.close_panel(section);
            }
            return;
        }
        if section == SidebarSection::Sessions {
            if self.layout_mode == LayoutMode::Tabs {
                return;
            }
            self.dock.set_open(section, true);
        } else if floating {
            self.explorer_float_open = true;
            self.float_front = crate::ui::float::PanelKind::Explorer;
            self.sidebar.section = section;
        } else {
            self.dock.set_open(section, true);
            self.sidebar.section = section;
        }
        self.leave_files_prompt();
        if section != SidebarSection::Sessions {
            self.detect_editors(false);
            self.sync_files_root(false);
            self.request_changes();
        }
        if section == SidebarSection::Files {
            self.prompt = Prompt::FilesTree;
            if self.sidebar.files.cursor.is_none() {
                self.sidebar.files.move_cursor(1);
            }
        }
        self.sync_watch();
        self.sync_layout_anims();
        self.schedule_redraw();
    }

    /// `toggle_files` and Files in the menu of the app.
    pub(super) fn toggle_files(&mut self) {
        self.toggle_panel(SidebarSection::Files);
    }

    /// Closes a docked side panel and gives the keyboard back to the
    /// terminal if it had it.
    pub(super) fn close_panel(&mut self, section: SidebarSection) {
        self.dock.set_open(section, false);
        if section == SidebarSection::Files {
            self.sync_tools_browser();
        }
        let focused_here = self.sidebar.section == section
            || (section == SidebarSection::Files
                && matches!(
                    self.prompt,
                    Prompt::FilesTree | Prompt::ScmList | Prompt::ScmMessage
                ));
        if section == SidebarSection::Files && matches!(self.prompt, Prompt::ApiTree) {
            self.prompt = Prompt::None;
        }
        if focused_here
            && matches!(
                self.prompt,
                Prompt::FilesTree | Prompt::ScmList | Prompt::ScmMessage | Prompt::SidebarSearch
            )
        {
            self.prompt = Prompt::None;
        }
        self.sync_watch();
        self.sync_layout_anims();
        self.schedule_redraw();
    }

    /// The Sessions tab of merged panels: shows them, never closes.
    pub(super) fn toggle_panel_open(&mut self, section: SidebarSection) {
        if !self.panel_visible(section) {
            self.toggle_panel(section);
        }
    }

    /// Settings › Customize › «Reset positions»: the panels dock where
    /// `layout.panels` says (SPEC 27).
    pub(super) fn reset_panel_positions(&mut self) {
        let sides = self.settings.config.layout.panels;
        self.dock
            .set_side(SidebarSection::Sessions, sides.sessions.into());
        let tools = super::tools_side(sides, self.tools_tab);
        self.dock.set_side(SidebarSection::Files, tools.into());
        self.tools_side_from_config = true;
        self.session_meta_dirty = true;
        self.sync_layout_anims();
        self.relayout();
    }

    /// «Move to the other side» of a panel's header.
    pub(super) fn move_panel(&mut self, section: SidebarSection) {
        if section == SidebarSection::Files {
            self.tools_side_from_config = false;
        }
        self.dock.move_to_other_side(section);
        self.sync_layout_anims();
        self.schedule_redraw();
    }

    /// The menu of the header of `section`'s panel: where it goes and how it
    /// closes, so the header keeps only what creates something.
    pub(super) fn open_panel_menu(&mut self, section: SidebarSection, at: [f32; 2]) {
        let tools = section == SidebarSection::Files;
        let item = |label: &str, icon, action| {
            MenuItem::new(label, Some(icon), FileMenuAction::Panel(section, action))
        };
        let mut items = vec![match self.dock.side_of(section).other() {
            DockSide::Left => item("Move to the left", Icon::PanelLeft, PanelMenuAction::Move),
            DockSide::Right => item("Move to the right", Icon::PanelRight, PanelMenuAction::Move),
        }];
        // Without a Sessions panel there is nothing to join.
        if self.layout_mode != LayoutMode::Tabs {
            items.push(if self.dock.merged {
                item("Split panels", Icon::Split, PanelMenuAction::Split)
            } else {
                item("Merge panels", Icon::Merge, PanelMenuAction::Merge)
            });
        }
        if tools && !self.dock.merged {
            items.push(item(
                "Open in a new window",
                Icon::PictureInPicture,
                PanelMenuAction::Detach,
            ));
        }
        items.push(item("Close panel", Icon::Close, PanelMenuAction::Close).group());
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, Rect::new(at[0], at[1], 0.0, 0.0)),
            path: PathBuf::new(),
            relative: String::new(),
            is_dir: false,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: None,
            editors: Vec::new(),
            tab: None,
            link: None,
        });
    }

    fn panel_menu_action(&mut self, section: SidebarSection, action: PanelMenuAction) {
        match action {
            PanelMenuAction::Move => self.move_panel(section),
            PanelMenuAction::Close => self.close_panel(section),
            PanelMenuAction::Detach => {
                self.request_detach(super::detach_ui::DetachKind::Tools);
            }
            PanelMenuAction::Merge | PanelMenuAction::Split => {
                self.tools_side_from_config = false;
                self.dock.set_merged(action == PanelMenuAction::Merge);
                self.sync_files_root(false);
                self.sync_tools_browser();
                self.session_meta_dirty = true;
                self.sync_watch();
                self.sync_layout_anims();
                self.relayout();
            }
        }
        self.schedule_redraw();
    }

    /// Takes the keyboard from the panels' lists and fields.
    fn leave_files_prompt(&mut self) {
        if matches!(
            self.prompt,
            Prompt::FilesTree
                | Prompt::FilesInlineEdit
                | Prompt::ScmList
                | Prompt::ScmMessage
                | Prompt::SidebarSearch
                | Prompt::FloatSearch
        ) {
            self.sidebar.files.inline_edit = None;
            self.prompt = Prompt::None;
        }
    }

    /// A click on the floating explorer's section switcher.
    pub(super) fn select_sidebar_section(&mut self, section: SidebarSection) {
        if self.sidebar.section == section {
            return;
        }
        self.sidebar.section = section;
        self.leave_files_prompt();
        if section != SidebarSection::Sessions {
            self.sync_files_root(false);
            self.request_changes();
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// `open_changes`: the Changes panel and the diff of the first changed
    /// file (with no changes, only the panel).
    pub(super) fn open_changes(&mut self) {
        self.toggle_tools(crate::ui::sidebar::ToolsTab::Changes);
    }

    pub(super) fn walk_opts(&self) -> WalkOpts {
        WalkOpts::from(self.settings.config.files)
    }

    /// Points the tree at the active tab's folder (or the repo root the
    /// user went to from it). Only while Files is visible: a hidden tree is
    /// synced when it shows again. `force` rebuilds it even when the root
    /// did not change (new `files` settings).
    pub(super) fn sync_files_root(&mut self, force: bool) {
        if !self.explorer_visible() {
            return;
        }
        let (cwd, repo) = self
            .active_tab()
            .map(|t| (t.cwd.clone(), t.project_root.clone()))
            .unwrap_or_default();
        let root = match (&cwd, &self.files_root_override) {
            (Some(cwd), Some((for_cwd, root))) if for_cwd == cwd => Some(root.clone()),
            _ => {
                self.files_root_override = None;
                cwd
            }
        };
        let current = self.sidebar.files.tree.as_ref().map(|t| t.root.clone());
        if current != root || force {
            // A new root: the old walk is useless.
            if let Some(worker) = &self.files_worker {
                worker.cancel_index();
            }
            // Its expanded folders are remembered (SPEC 14).
            self.remember_expanded();
        }
        let panel = &mut self.sidebar.files;
        if !force && current == root {
            if let Some(tree) = &mut panel.tree
                && tree.repo_root != repo
            {
                tree.repo_root = repo;
                self.schedule_redraw();
            }
            return;
        }
        self.changes = None;
        self.changes_answered = false;
        self.repo_info = None;
        match root {
            None => {
                // No folder: nothing to ask git about.
                self.changes_answered = true;
                panel.set_tree(None);
            }
            Some(root) => {
                self.files_generation += 1;
                panel.set_tree(Some(FileTree::new(root, repo, self.files_generation)));
                self.start_pending_expand();
                self.request_dir(ROOT);
                self.request_changes();
            }
        }
        self.sync_watch();
        // A filter typed before the new root keeps filtering it.
        self.files_filter_changed();
        self.schedule_redraw();
    }

    /// Tells `fs-watch` which folders to watch: the root and the expanded
    /// folders while Files or Changes shows, nothing otherwise (no idle
    /// cost).
    pub(super) fn sync_watch(&mut self) {
        // Hiding the explorer drops the filter's index (and its walk).
        if !self.explorer_visible() && self.sidebar.files.index.is_some() {
            self.drop_file_index();
        }
        if self.bench.is_some() || self.files_watch_failed {
            return;
        }
        let set = if self.explorer_visible() {
            self.sidebar.files.watch_set()
        } else {
            Vec::new()
        };
        self.sidebar.files.watched = set.iter().map(|(n, _)| *n).collect();
        let mut dirs: Vec<PathBuf> = set.into_iter().map(|(_, p)| p).collect();
        // The folders of the files open in a viewer reload them.
        for dir in self.viewer_watch_dirs() {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        // The active HTML Live Preview root and served asset subfolders.
        if let Some(lp) = &self.live_preview {
            for dir in lp.watched_dirs() {
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
        if dirs == self.files_watched {
            return;
        }
        if self.files_watcher.is_none() {
            if dirs.is_empty() {
                return;
            }
            self.files_watcher = crate::files::watch::DirWatcher::spawn(self.proxy.clone());
            if self.files_watcher.is_none() {
                self.files_watch_failed = true;
                self.sidebar.files.watched.clear();
                return;
            }
        }
        if let Some(watcher) = &self.files_watcher {
            watcher.set(dirs.clone());
        }
        self.files_watched = dirs;
    }

    /// The Files filter text changed: builds the index the first time (in
    /// `fs-worker`) and refilters at the next frame.
    pub(super) fn files_filter_changed(&mut self) {
        if !self.files_visible() {
            return;
        }
        let panel = &mut self.sidebar.files;
        panel.hits_dirty = true;
        panel.hits_scroll_y = 0.0;
        panel.hit_cursor = None;
        if !panel.filtering() {
            return;
        }
        let Some(tree) = &panel.tree else {
            return;
        };
        if panel
            .index
            .as_ref()
            .is_some_and(|i| i.generation == tree.generation)
        {
            return;
        }
        let (generation, root) = (tree.generation, tree.root.clone());
        panel.index = Some(PathIndex {
            generation,
            ..PathIndex::default()
        });
        let opts = self.walk_opts();
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(FsRequest::BuildIndex {
                generation,
                root,
                opts,
            });
    }

    /// Forgets the filter's index and stops its walk.
    fn drop_file_index(&mut self) {
        self.sidebar.files.index = None;
        self.sidebar.files.hits.clear();
        self.sidebar.files.hits_dirty = true;
        if let Some(worker) = &self.files_worker {
            worker.cancel_index();
        }
    }

    /// `UserEvent::IndexProgress`: more paths; the results refilter at the
    /// next frame, at most every 100 ms while indexing.
    pub(super) fn on_index_progress(
        &mut self,
        generation: u64,
        paths: Vec<String>,
        done: bool,
        truncated: bool,
    ) {
        let panel = &mut self.sidebar.files;
        let Some(index) = panel.index.as_mut().filter(|i| i.generation == generation) else {
            return;
        };
        index.paths.extend(paths);
        index.done = done;
        index.truncated = truncated;
        panel.hits_dirty = true;
        let filtering = panel.filtering();
        if !self.files_visible() || !filtering {
            return;
        }
        let now = std::time::Instant::now();
        let at = self
            .index_redraw_at
            .map_or(now, |last| (last + INDEX_REDRAW_EVERY).max(now));
        self.index_redraw_at = Some(at);
        if done || at <= now {
            self.schedule_redraw();
        } else {
            self.redraw_at = Some(self.redraw_at.map_or(at, |t| t.min(at)));
        }
    }

    /// A click (or `Enter`) on a filter result: it gets the keyboard and
    /// the file opens.
    pub(super) fn files_hit_click(&mut self, i: usize) {
        self.prompt = Prompt::FilesTree;
        self.sidebar.files.hit_cursor = Some(i);
        let path = match (&self.sidebar.files.tree, self.sidebar.files.hit_path(i)) {
            (Some(tree), Some(rel)) => Some(tree.root.join(rel)),
            _ => None,
        };
        if let Some(path) = path {
            self.open_file(path);
        }
        self.schedule_redraw();
    }

    /// `UserEvent::FsChanged`: relists the changed folders that are still
    /// shown, and asks git again.
    pub(super) fn on_fs_changed(
        &mut self,
        dirs: &[PathBuf],
        files: Vec<(PathBuf, crate::lsp::protocol::FileChangeType)>,
    ) {
        self.reload_open_files(dirs);
        self.lsp_notify_watched_files_changed(files);
        if self
            .live_preview
            .as_ref()
            .is_some_and(|lp| dirs.iter().any(|d| lp.contains_path(d)))
        {
            self.reload_live_preview();
        }
        if !self.explorer_visible() {
            return;
        }
        let nodes: Vec<NodeId> = match &self.sidebar.files.tree {
            Some(tree) => dirs
                .iter()
                .filter_map(|d| tree.find(d))
                .filter(|&n| n == ROOT || self.sidebar.files.expanded.contains(&n))
                .collect(),
            None => Vec::new(),
        };
        for node in nodes {
            self.reload_dir(node);
        }
        self.request_changes();
    }

    /// Lists an already listed folder again (watcher, or no watcher).
    fn reload_dir(&mut self, node: NodeId) {
        let opts = self.walk_opts();
        let Some(tree) = self.sidebar.files.tree.as_mut() else {
            return;
        };
        let Some(path) = tree.begin_reload(node) else {
            return;
        };
        let generation = tree.generation;
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(FsRequest::ListDir {
                generation,
                node,
                path,
                opts,
            });
    }

    /// Asks the git worker for the changes of the repo the tree is in (only
    /// while Files is visible).
    pub(super) fn request_changes(&self) {
        // `--bench perf` measures the Changes menu, so it needs the rows.
        let perf = self.bench.as_ref().is_some_and(|r| r.perf.is_some());
        if (self.bench_without_git() && !perf) || !self.explorer_visible() {
            return;
        }
        if let Some(tree) = &self.sidebar.files.tree {
            let generation = self.git_worker.request_changes(tree.root.clone());
            self.outside_read.set(generation);
        }
    }

    /// `UserEvent::ChangesUpdated`: badges for the tree when it answers the
    /// tree's current root (the newest answer wins).
    pub(super) fn on_changes_updated(
        &mut self,
        generation: u64,
        root: PathBuf,
        changes: Option<RepoChanges>,
    ) {
        if generation <= self.changes_generation {
            return;
        }
        self.alerts_changed();
        self.bench_scm_answer(super::bench_scm::GitAnswer::Changes);
        let panel = &mut self.sidebar.files;
        let Some(tree) = panel.tree.as_ref().filter(|t| t.root == root) else {
            return;
        };
        let before = std::mem::replace(&mut self.changes_generation, generation);
        if let Some(changes) = &changes
            && tree.repo_root.is_none()
            && let Some(tree) = &mut panel.tree
        {
            tree.repo_root = Some(changes.repo_root.clone());
        }
        let root_of = |c: &Option<RepoChanges>| c.as_ref().map(|c| c.repo_root.clone());
        let other_repo = root_of(&self.changes) != root_of(&changes);
        self.scm_model = match (self.scm_model.take(), changes) {
            (Some(mut model), Some(changes)) if model.repo_root() == changes.repo_root => {
                model.confirm(changes, generation);
                Some(model)
            }
            (_, changes) => changes.map(Optimistic::new),
        };
        self.show_changes();
        self.changes_answered = true;
        // `RepoInfoUpdated` came first, when the graph still had no repository
        // to read, or had the one before.
        if other_repo {
            self.scm_graph_reload();
        }
        self.scm_pending.retain(|p| !p.awaiting_refresh);
        self.scm_changes_arrived();
        // Without a watcher, the git triggers (end of a command, focus, cd)
        // also refresh the shown folders.
        if self.files_watch_failed {
            let shown: Vec<NodeId> = std::iter::once(ROOT)
                .chain(self.sidebar.files.expand_order.iter().copied())
                .collect();
            for node in shown {
                self.reload_dir(node);
            }
        }
        // Open diffs follow the new state.
        self.refresh_diffs_after(before, generation);
        if self.explorer_visible() {
            self.schedule_redraw();
        }
    }

    /// Puts in the panel and in the tree what git said with what is on its
    /// way on top.
    pub(super) fn show_changes(&mut self) {
        self.changes = self.scm_model.as_ref().map(Optimistic::shown);
        let panel = &mut self.sidebar.files;
        let root = panel.tree.as_ref().map(|t| t.root.clone());
        let badges = root
            .zip(self.changes.as_ref())
            .map(|(root, changes)| badge_map(&root, changes));
        panel.set_badges(badges.unwrap_or_default());
        let (_, order) = self.scm_rows();
        self.sidebar.scm.retain_existing(&order);
    }

    /// «Go to repo root»: the tree shows the repository root until the tab's
    /// folder changes.
    pub(super) fn files_go_to_repo_root(&mut self) {
        let Some(repo) = self.sidebar.files.repo_root_offer().map(PathBuf::from) else {
            return;
        };
        let Some(cwd) = self.active_tab().and_then(|t| t.cwd.clone()) else {
            return;
        };
        self.files_root_override = Some((cwd, repo));
        self.sync_files_root(false);
    }

    /// Asks `fs-worker` for the listing of folder `node`.
    fn request_dir(&mut self, node: NodeId) {
        let opts = self.walk_opts();
        let Some(tree) = self.sidebar.files.tree.as_mut() else {
            return;
        };
        let Some(path) = tree.begin_load(node) else {
            return;
        };
        let generation = tree.generation;
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(FsRequest::ListDir {
                generation,
                node,
                path,
                opts,
            });
    }

    /// `UserEvent::DirListed`.
    pub(super) fn on_dir_listed(
        &mut self,
        generation: u64,
        node: NodeId,
        entries: Result<Vec<DirEntryInfo>, String>,
        truncated: u32,
    ) {
        let panel = &mut self.sidebar.files;
        let Some(tree) = panel.tree.as_mut().filter(|t| t.generation == generation) else {
            return;
        };
        if let Err(err) = &entries {
            log::warn!("files: cannot list {}: {err}", tree.path(node).display());
        }
        tree.apply_listing(node, entries, truncated);
        panel.compact_tree();
        panel.refresh_rows();
        self.expand_pending();
        if self.files_visible() {
            self.schedule_redraw();
        }
    }

    /// The repo root of a folder was resolved: the tree may offer «Go to
    /// repo root» now.
    pub(super) fn files_repo_root_resolved(
        &mut self,
        cwd: &std::path::Path,
        root: Option<&PathBuf>,
    ) {
        if let Some(tree) = &mut self.sidebar.files.tree
            && tree.root == cwd
            && tree.repo_root.as_ref() != root
        {
            tree.repo_root = root.cloned();
            self.schedule_redraw();
        }
    }

    /// A click on a tree row: it gets the keyboard; folders open or close.
    pub(super) fn files_click(&mut self, node: NodeId) {
        self.prompt = Prompt::FilesTree;
        let command = self.sidebar.files.activate(node);
        self.run_tree_command(command);
        self.sync_watch();
        self.schedule_redraw();
    }

    pub(super) fn run_tree_command(&mut self, command: TreeCommand) {
        match command {
            TreeCommand::None => {}
            TreeCommand::Load(node) => self.request_dir(node),
            TreeCommand::Reload(node) => self.reload_dir(node),
            // SPEC 13: the viewer (step 12) and the context menu (step 10).
            TreeCommand::Open(node) => {
                if let Some(path) = self.sidebar.files.tree.as_ref().map(|t| t.path(node)) {
                    self.open_file(path);
                }
            }
            TreeCommand::Menu(node) => {
                // Below the row (or the list's top when it was off screen
                // last frame).
                let id = WidgetId::FileRow(node);
                let anchor = self
                    .ui_state
                    .rect_of(id)
                    .unwrap_or(self.sidebar.files.list_rect);
                self.open_row_menu(id, anchor);
            }
        }
    }

    /// Keys while the tree has the keyboard: `↑`/`↓`, `→` expands, `←`
    /// collapses or climbs, `Enter` opens, `Shift+F10`/Menu opens the
    /// context menu, `Esc` gives the keyboard back to the terminal. Other
    /// shortcuts still work.
    pub(super) fn files_tree_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let mods = Mods::from_winit(&self.modifiers);
        if self.sidebar.files.filtering() && self.files_results_key(event) {
            return;
        }
        let panel = &mut self.sidebar.files;
        let page = if panel.row_h > 0.0 {
            ((panel.list_rect.h / panel.row_h).floor() as isize - 1).max(1)
        } else {
            10
        };
        let command = match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => {
                panel.move_cursor(-1);
                TreeCommand::None
            }
            Key::Named(NamedKey::ArrowDown) => {
                panel.move_cursor(1);
                TreeCommand::None
            }
            Key::Named(NamedKey::PageUp) => {
                panel.move_cursor(-page);
                TreeCommand::None
            }
            Key::Named(NamedKey::PageDown) => {
                panel.move_cursor(page);
                TreeCommand::None
            }
            Key::Named(NamedKey::Home) => {
                panel.move_cursor(isize::MIN / 2);
                TreeCommand::None
            }
            Key::Named(NamedKey::End) => {
                panel.move_cursor(isize::MAX / 2);
                TreeCommand::None
            }
            Key::Named(NamedKey::ArrowRight) => panel.key_right(),
            Key::Named(NamedKey::ArrowLeft) => {
                panel.key_left();
                TreeCommand::None
            }
            Key::Named(NamedKey::Enter) => panel
                .cursor
                .map_or(TreeCommand::None, |node| panel.activate(node)),
            Key::Named(NamedKey::F10) if mods.shift() => {
                panel.cursor.map_or(TreeCommand::None, TreeCommand::Menu)
            }
            Key::Named(NamedKey::ContextMenu) => {
                panel.cursor.map_or(TreeCommand::None, TreeCommand::Menu)
            }
            Key::Named(NamedKey::F2)
                if !mods.ctrl() && !mods.alt() && !mods.shift() && !mods.super_key() =>
            {
                if let Some(node) = panel.cursor {
                    self.files_start_rename(node);
                }
                return;
            }
            Key::Named(NamedKey::Delete)
                if mods.shift() && !mods.ctrl() && !mods.alt() && !mods.super_key() =>
            {
                if let Some(node) = panel.cursor {
                    self.files_delete_node(node, false);
                }
                return;
            }
            Key::Named(NamedKey::Delete)
                if !mods.ctrl() && !mods.alt() && !mods.shift() && !mods.super_key() =>
            {
                if let Some(node) = panel.cursor {
                    self.files_delete_node(node, true);
                }
                return;
            }
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.schedule_redraw();
                return;
            }
            _ => {
                let base = event.key_without_modifiers();
                if let Some(action) = self.settings.keymap.lookup(&base, mods) {
                    self.perform(action, event_loop);
                }
                return;
            }
        };
        self.sidebar.files.ensure_cursor_visible();
        self.run_tree_command(command);
        self.sync_watch();
        self.schedule_redraw();
    }

    /// Keys on the filter results; `false` for the keys they leave to the
    /// tree's handler (`Esc`, shortcuts).
    fn files_results_key(&mut self, event: &KeyEvent) -> bool {
        let panel = &mut self.sidebar.files;
        let page = if panel.row_h > 0.0 {
            ((panel.list_rect.h / panel.row_h).floor() as isize - 1).max(1)
        } else {
            10
        };
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) if panel.hit_cursor == Some(0) => {
                // Back to the filter field.
                self.prompt = Prompt::SidebarSearch;
            }
            Key::Named(NamedKey::ArrowUp) => panel.move_hit_cursor(-1),
            Key::Named(NamedKey::ArrowDown) => panel.move_hit_cursor(1),
            Key::Named(NamedKey::PageUp) => panel.move_hit_cursor(-page),
            Key::Named(NamedKey::PageDown) => panel.move_hit_cursor(page),
            Key::Named(NamedKey::Home) => panel.move_hit_cursor(isize::MIN / 2),
            Key::Named(NamedKey::End) => panel.move_hit_cursor(isize::MAX / 2),
            Key::Named(NamedKey::Enter) => {
                if let Some(i) = panel.hit_cursor {
                    self.files_hit_click(i);
                }
            }
            Key::Named(NamedKey::F10 | NamedKey::ContextMenu) => {
                let shift = Mods::from_winit(&self.modifiers).shift();
                let menu_key = matches!(event.logical_key, Key::Named(NamedKey::ContextMenu));
                if let Some(i) = panel.hit_cursor.filter(|_| shift || menu_key) {
                    let id = WidgetId::FileHit(i as u32);
                    if let Some(anchor) = self.ui_state.rect_of(id) {
                        self.open_row_menu(id, anchor);
                    }
                }
            }
            _ => return false,
        }
        self.schedule_redraw();
        true
    }

    /// Opens the context menu of a Files row, filter result or Changes row
    /// below `anchor`.
    pub(super) fn open_row_menu(&mut self, row: WidgetId, anchor: Rect) {
        if let WidgetId::ScmFile(id) = row {
            self.open_scm_row_menu(id, anchor);
            return;
        }
        let from_tree = matches!(self.prompt, Prompt::FilesTree | Prompt::FilesInlineEdit);
        let is_files_panel = matches!(
            row,
            WidgetId::FileRow(_) | WidgetId::FileHit(_) | WidgetId::FilesListBg
        );
        let is_root_bg = matches!(row, WidgetId::FilesListBg);
        let target = match row {
            WidgetId::FileRow(node) => self.sidebar.files.tree.as_ref().and_then(|tree| {
                let n = tree.node(node)?;
                let is_dir = matches!(
                    n.kind,
                    NodeKind::Dir { .. }
                        | NodeKind::Symlink {
                            target_is_dir: true
                        }
                );
                Some((tree.path(node), tree.relative_path(node), is_dir))
            }),
            WidgetId::FilesListBg => self
                .sidebar
                .files
                .tree
                .as_ref()
                .map(|tree| (tree.root.clone(), String::new(), true)),
            WidgetId::FileHit(i) => {
                let panel = &self.sidebar.files;
                match (&panel.tree, panel.hit_path(i as usize)) {
                    (Some(tree), Some(rel)) => Some((tree.root.join(rel), rel.to_owned(), false)),
                    _ => None,
                }
            }
            WidgetId::ScmFile(id) => {
                let (index, _) = crate::ui::scm::row_of_id(id);
                self.changes.as_ref().and_then(|c| {
                    let f = c.files.get(index)?;
                    Some((c.repo_root.join(&f.path), f.path.clone(), false))
                })
            }
            _ => None,
        };
        let Some((path, relative, is_dir)) = target else {
            return;
        };
        // «Open diff» when the file has changes: the row's own side in
        // Changes, else the first side it changed on.
        let change = match row {
            WidgetId::ScmFile(id) => Some(crate::ui::scm::row_of_id(id)),
            _ if is_dir => None,
            _ => self.change_of(&path),
        };
        let mut items = Vec::new();
        if !is_dir {
            let open = MenuItem::new("Open", Some(Icon::Eye), FileMenuAction::Open);
            #[cfg(feature = "sql")]
            let open =
                if self.extension_on(ExtensionId::Sql) && super::sql_ui::is_sqlite_file(&path) {
                    MenuItem::new("Open in SQL", Some(Icon::Database), FileMenuAction::OpenSql)
                } else {
                    open
                };
            items.push(open);
            if self.extension_on(ExtensionId::Browser)
                && crate::browser::live_preview::is_html_path(&path)
            {
                items.push(MenuItem::new(
                    "Live Preview",
                    Some(Icon::ExternalLink),
                    FileMenuAction::PreviewHtml,
                ));
            }
            if change.is_some() {
                items.push(MenuItem::new(
                    "Open diff",
                    Some(Icon::GitCompare),
                    FileMenuAction::OpenDiff,
                ));
            }
        }
        if is_files_panel {
            let new_file = MenuItem::new("New File", Some(Icon::FilePlus), FileMenuAction::NewFile);
            items.push(if items.is_empty() {
                new_file
            } else {
                new_file.group()
            });
            items.push(MenuItem::new(
                "New Folder",
                Some(Icon::FolderPlus),
                FileMenuAction::NewFolder,
            ));
            if !is_root_bg {
                items.push(
                    MenuItem::new("Rename", Some(Icon::Pencil), FileMenuAction::Rename)
                        .shortcut("F2")
                        .group(),
                );
                items.push(MenuItem::new(
                    "Duplicate",
                    Some(Icon::Copy),
                    FileMenuAction::Duplicate,
                ));
                items.push(
                    MenuItem::new(
                        "Move to Trash",
                        Some(Icon::Trash),
                        FileMenuAction::MoveToTrash,
                    )
                    .shortcut("Del")
                    .group()
                    .danger(),
                );
                items.push(
                    MenuItem::new(
                        "Delete Permanently",
                        Some(Icon::Trash),
                        FileMenuAction::DeletePermanently,
                    )
                    .shortcut("Shift+Del")
                    .danger(),
                );
            }
        }
        if !is_root_bg {
            let first_group = items.is_empty();
            let copy = MenuItem::new("Copy path", Some(Icon::Copy), FileMenuAction::CopyPath);
            items.push(if first_group { copy } else { copy.group() });
            items.push(MenuItem::new(
                "Copy relative path",
                None,
                FileMenuAction::CopyRelativePath,
            ));
        }
        items.push(
            MenuItem::new(
                "Reveal in file manager",
                Some(Icon::FolderOpen),
                FileMenuAction::Reveal,
            )
            .group(),
        );
        let name = self.editor_name();
        let editor = if is_dir {
            format!("Open folder in {name}")
        } else {
            format!("Open in {name}")
        };
        items.push(
            MenuItem::new(
                editor,
                Some(Icon::ExternalLink),
                FileMenuAction::OpenInEditor,
            )
            .group(),
        );
        let editors = self.open_with_items(is_dir, &mut items);
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path,
            relative,
            is_dir,
            change,
            return_focus: if from_tree {
                MenuReturnFocus::FilesTree
            } else {
                MenuReturnFocus::None
            },
            line: None,
            editors,
            tab: None,
            link: None,
        });
    }

    /// Appends one «Open with» item per installed editor that can open
    /// the target (a folder when `folder`); returns their ids.
    pub(super) fn open_with_items(
        &self,
        folder: bool,
        items: &mut Vec<MenuItem<FileMenuAction>>,
    ) -> Vec<String> {
        let mut ids = Vec::new();
        for (i, editor) in self.editors_for(folder).into_iter().take(24).enumerate() {
            let item = MenuItem::new(
                format!("Open with {}", editor.name),
                Some(Icon::FileCode),
                FileMenuAction::OpenWith(i as u8),
            )
            .brand(crate::ui::brands::editor_brand(&editor.id));
            items.push(if i == 0 { item.group() } else { item });
            ids.push(editor.id);
        }
        ids
    }

    /// The menu of the status line's folder: the file manager and each
    /// installed editor that opens folders.
    pub(super) fn open_cwd_menu(&mut self, anchor: Rect) {
        let Some(cwd) = self.active_tab().and_then(|t| t.cwd.clone()) else {
            self.push_toast(
                ToastKind::Warning,
                "No folder: the shell did not report its directory".to_owned(),
            );
            return;
        };
        self.detect_editors(false);
        let (items, editors) = self.cwd_menu_items();
        let relative = cwd.display().to_string();
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: cwd,
            relative,
            is_dir: true,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: None,
            editors,
            tab: None,
            link: None,
        });
    }

    /// The items of [`Self::open_cwd_menu`] and the ids of its editors.
    fn cwd_menu_items(&self) -> (Vec<MenuItem<FileMenuAction>>, Vec<String>) {
        let mut items = vec![
            MenuItem::new(
                "Open in file manager",
                Some(Icon::FolderOpen),
                FileMenuAction::OpenFolder,
            ),
            MenuItem::new("Copy path", Some(Icon::Copy), FileMenuAction::CopyPath),
        ];
        if self.editors.is_none() && self.editors_scanning {
            items.push(
                MenuItem::new("Detecting editors…", None, FileMenuAction::DetectingEditors)
                    .enabled(false)
                    .group(),
            );
            return (items, Vec::new());
        }
        let editors = self.open_with_items(true, &mut items);
        if editors.is_empty() {
            let name = self.editor_name();
            items.push(
                MenuItem::new(
                    format!("Open folder in {name}"),
                    Some(Icon::ExternalLink),
                    FileMenuAction::OpenInEditor,
                )
                .group(),
            );
        }
        (items, editors)
    }

    /// Adds the editors just found to a folder menu that waits for them,
    /// keeping its place and selection.
    fn complete_cwd_menu(&mut self) {
        let waits = |menu: &FileMenu| {
            menu.menu
                .items
                .iter()
                .any(|i| matches!(i.action, FileMenuAction::DetectingEditors))
        };
        if !matches!(&self.prompt, Prompt::ContextMenu(menu) if waits(menu)) {
            return;
        }
        let (items, editors) = self.cwd_menu_items();
        if let Prompt::ContextMenu(menu) = &mut self.prompt {
            menu.menu.items = items;
            menu.editors = editors;
        }
    }

    /// `(index, staged)` in the current changes of the file at `path`.
    fn change_of(&self, path: &std::path::Path) -> Option<(usize, bool)> {
        let changes = self.changes.as_ref()?;
        let parts = crate::files::tree::relative_parts(path, &changes.repo_root)?;
        let rel = parts.join("/");
        let index = changes.files.iter().position(|f| f.path == rel)?;
        let staged = changes.files[index].unstaged.is_none();
        Some((index, staged))
    }

    /// Keys of the open context menu.
    pub(super) fn context_menu_key(&mut self, event: &KeyEvent) {
        let Prompt::ContextMenu(menu) = &mut self.prompt else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => menu.menu.move_by(-1),
            Key::Named(NamedKey::ArrowDown) => menu.menu.move_by(1),
            Key::Named(NamedKey::Home) => menu.menu.select(0),
            Key::Named(NamedKey::End) => menu.menu.select(menu.menu.items.len().saturating_sub(1)),
            Key::Named(NamedKey::Enter) => {
                let action = menu.menu.selected_action();
                self.close_context_menu(action);
            }
            Key::Named(NamedKey::Escape) => self.close_context_menu(None),
            _ => {}
        }
        self.schedule_redraw();
    }

    /// A press while the menu is open: a left click on an item runs it,
    /// anything else outside closes the menu.
    pub(super) fn context_menu_press(&mut self, pos: [f32; 2], left: bool) {
        let Prompt::ContextMenu(menu) = &self.prompt else {
            return;
        };
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        if let Some(WidgetId::ContextMenuItem(i)) = hit {
            if left {
                let action = menu.menu.action_at(usize::from(i));
                self.close_context_menu(action);
            }
        } else if !menu.menu.rect.contains(pos[0], pos[1]) {
            self.close_context_menu(None);
        }
        self.schedule_redraw();
    }

    /// Closes the menu (the tree gets the keyboard back if it had it) and
    /// runs `action`.
    fn close_context_menu(&mut self, action: Option<FileMenuAction>) {
        let Prompt::ContextMenu(menu) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        match menu.return_focus {
            MenuReturnFocus::None => {}
            MenuReturnFocus::FilesTree => self.prompt = Prompt::FilesTree,
            MenuReturnFocus::ScmMessage => self.prompt = Prompt::ScmMessage,
            MenuReturnFocus::InlineEdit => self.prompt = Prompt::FilesInlineEdit,
        }
        let Some(action) = action else {
            return;
        };
        match action {
            FileMenuAction::Open => self.open_file(menu.path),
            #[cfg(feature = "sql")]
            FileMenuAction::OpenSql => self.sql_open_file(menu.path),
            FileMenuAction::OpenDiff => {
                if let Some((index, staged)) = menu.change {
                    self.open_change(index, staged);
                }
            }
            FileMenuAction::NewFile => {
                let target = self.files_dir_node_for(&menu.path, menu.is_dir);
                self.files_start_new_entry(target, false);
            }
            FileMenuAction::NewFolder => {
                let target = self.files_dir_node_for(&menu.path, menu.is_dir);
                self.files_start_new_entry(target, true);
            }
            FileMenuAction::Rename => {
                if let Some(node) = self
                    .sidebar
                    .files
                    .tree
                    .as_ref()
                    .and_then(|t| t.find(&menu.path))
                    .filter(|&n| n != ROOT)
                {
                    self.files_start_rename(node);
                }
            }
            FileMenuAction::Duplicate => self.files_duplicate_path(menu.path),
            FileMenuAction::MoveToTrash => {
                self.files_request_delete(menu.path, menu.is_dir, true);
            }
            FileMenuAction::DeletePermanently => {
                self.files_request_delete(menu.path, menu.is_dir, false);
            }
            FileMenuAction::CopyPath => self
                .clipboard
                .store(ClipboardKind::Clipboard, menu.path.display().to_string()),
            FileMenuAction::CopyRelativePath => {
                self.clipboard
                    .store(ClipboardKind::Clipboard, menu.relative);
            }
            FileMenuAction::Reveal => {
                let proxy = self.proxy.clone();
                crate::files::reveal::reveal(menu.path, move |message| {
                    let _ = proxy.send_event(UserEvent::Toast {
                        kind: ToastKind::Warning,
                        message,
                    });
                });
            }
            FileMenuAction::CopyText => self.viewer_copy_or_line(menu.line),
            FileMenuAction::MarkdownCopy => self.viewer_copy_or_line(None),
            FileMenuAction::MarkdownSelectAll => {
                if let Some(md) = self.active_markdown_mut() {
                    md.select_all();
                    self.schedule_redraw();
                }
            }
            FileMenuAction::MarkdownCopyLink => {
                if let Some(href) = menu.link {
                    self.clipboard.store(ClipboardKind::Clipboard, href);
                }
            }
            FileMenuAction::MarkdownShowCode => {
                self.markdown_toggle_preview();
            }
            FileMenuAction::Name(action) => self.files_inline_action(action),
            FileMenuAction::ScmMessageCut => {
                if let Some(text) = self.scm_draft_mut().and_then(|d| d.editor.cut()) {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            FileMenuAction::ScmMessageCopy => {
                if let Some(text) = self.scm_draft_mut().and_then(|d| d.editor.copy()) {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            FileMenuAction::ScmMessagePaste => {
                self.clipboard
                    .load(ClipboardKind::Clipboard, super::PasteTarget::ScmMessage);
            }
            FileMenuAction::ScmMessageSelectAll => {
                if let Some(draft) = self.scm_draft_mut() {
                    draft.editor.select_all();
                }
            }
            FileMenuAction::ScmMessageUndo => {
                if let Some(draft) = self.scm_draft_mut() {
                    draft.editor.undo();
                    draft.follow = true;
                }
            }
            FileMenuAction::ScmMessageRedo => {
                if let Some(draft) = self.scm_draft_mut() {
                    draft.editor.redo();
                    draft.follow = true;
                }
            }
            FileMenuAction::PreviewHtml => self.open_html_live_preview(&menu.path),
            FileMenuAction::CopyImage => self.media_copy_image(menu.line),
            FileMenuAction::OpenWithSystem => self.open_with_system(&menu.path),
            FileMenuAction::CopyPathLine => self.clipboard.store(
                ClipboardKind::Clipboard,
                format!("{}:{}", menu.path.display(), menu.line.unwrap_or(1)),
            ),
            FileMenuAction::OpenInEditorAtLine => {
                self.open_in_editor(EditorRequest::File(menu.path, menu.line));
            }
            FileMenuAction::OpenInEditor => {
                let target = if menu.is_dir {
                    EditorRequest::Folder(menu.path)
                } else {
                    EditorRequest::File(menu.path, None)
                };
                self.open_in_editor(target);
            }
            FileMenuAction::DetectingEditors => {}
            FileMenuAction::OpenFolder => {
                let proxy = self.proxy.clone();
                crate::files::reveal::open_folder(menu.path, move |message| {
                    let _ = proxy.send_event(UserEvent::Toast {
                        kind: ToastKind::Warning,
                        message,
                    });
                });
            }
            FileMenuAction::Scm(action) => self.scm_menu_action(action, menu.change),
            FileMenuAction::TaskHere(index) => self.run_task_here(index),
            FileMenuAction::EnvFile(index) => self.choose_env_file(index),
            FileMenuAction::Panel(section, action) => self.panel_menu_action(section, action),
            FileMenuAction::Session(action) => {
                if let Some(id) = menu.tab {
                    self.run_session_action(id, action);
                }
            }
            FileMenuAction::OpenWith(i) => {
                let target = if menu.is_dir {
                    EditorRequest::Folder(menu.path)
                } else {
                    EditorRequest::File(menu.path, menu.line)
                };
                match menu.editors.get(usize::from(i)) {
                    Some(id) => self.open_with_editor(target, id),
                    None => self.open_in_editor(target),
                }
            }
        }
    }

    /// Starts `editor-detect`: the first time it is needed, or again with
    /// `rescan`.
    pub(super) fn detect_editors(&mut self, rescan: bool) {
        if self.editors_scanning || (self.editors.is_some() && !rescan) || self.bench.is_some() {
            return;
        }
        self.editors_scanning = true;
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("editor-detect".into())
            .spawn(move || {
                let editors = editors::detect();
                log::info!(
                    "files: editors found: {:?}",
                    editors.iter().map(|e| e.id.as_str()).collect::<Vec<_>>()
                );
                let _ = proxy.send_event(UserEvent::EditorsDetected(editors));
            });
        if let Err(err) = spawned {
            log::warn!("files: editor-detect thread failed to start: {err}");
            self.editors_scanning = false;
            self.editors = Some(Vec::new());
        }
        self.schedule_redraw();
    }

    /// `UserEvent::EditorsDetected`: cache them and run a waiting request.
    pub(super) fn on_editors_detected(&mut self, editors: Vec<DetectedEditor>) {
        self.editors = Some(editors);
        self.editors_scanning = false;
        self.complete_cwd_menu();
        if let Some(request) = self.pending_editor_open.take() {
            self.open_in_editor(request);
        }
        self.schedule_redraw();
    }

    /// The name of the editor «Open in …» uses («Editor» while unknown).
    pub(super) fn editor_name(&self) -> String {
        let preferred = &self.settings.config.external_editor.preferred;
        if preferred == "custom" {
            return self
                .settings
                .config
                .external_editor
                .custom
                .as_ref()
                .and_then(|c| c.program.file_stem())
                .map_or_else(|| "Editor".to_owned(), |s| s.to_string_lossy().into_owned());
        }
        let editors = self.editors.as_deref().unwrap_or_default();
        editors
            .iter()
            .find(|e| e.id == *preferred)
            .or_else(|| editors.first())
            .map_or_else(|| "Editor".to_owned(), |e| e.name.clone())
    }

    /// `open_in_editor` and the palette's «Open Folder in Editor»: the
    /// active tab's folder.
    pub(super) fn open_cwd_in_editor(&mut self) {
        match self.active_tab().and_then(|t| t.cwd.clone()) {
            Some(cwd) => self.open_in_editor(EditorRequest::Folder(cwd)),
            None => self.push_toast(
                ToastKind::Warning,
                "No folder: the shell did not report its directory".to_owned(),
            ),
        }
    }

    /// The palette's «Reveal Current Folder».
    pub(super) fn reveal_cwd(&mut self) {
        let Some(cwd) = self.active_tab().and_then(|t| t.cwd.clone()) else {
            self.push_toast(
                ToastKind::Warning,
                "No folder: the shell did not report its directory".to_owned(),
            );
            return;
        };
        let proxy = self.proxy.clone();
        crate::files::reveal::reveal(cwd, move |message| {
            let _ = proxy.send_event(UserEvent::Toast {
                kind: ToastKind::Warning,
                message,
            });
        });
    }

    /// Opens `request` in the external editor of `external_editor`:
    /// `"custom"`, an id (not installed: a warning and `"auto"`), or
    /// `"auto"` (the first detected). With no editor at all, the OS default
    /// app opens it.
    pub(super) fn open_in_editor(&mut self, request: EditorRequest) {
        if self.editors.is_none() {
            self.pending_editor_open = Some(request);
            self.detect_editors(false);
            return;
        }
        let target = request.target();
        let mut warning = None;
        let config = &self.settings.config.external_editor;
        let launch = if config.preferred == "custom"
            && let Some(custom) = &config.custom
        {
            let (program, args) = editors::command_for_custom(custom, target);
            let name = program
                .file_stem()
                .map_or_else(|| "editor".to_owned(), |s| s.to_string_lossy().into_owned());
            Some((name, program, args, custom.terminal))
        } else {
            let editors = self.editors.as_deref().unwrap_or_default();
            let preferred = (config.preferred != "auto" && config.preferred != "custom")
                .then(|| editors.iter().find(|e| e.id == config.preferred));
            let editor = match preferred {
                Some(Some(editor)) => Some(editor),
                Some(None) => {
                    warning = Some(format!(
                        "Editor \"{}\" not found — using the first one detected",
                        config.preferred
                    ));
                    editors.first()
                }
                None => editors.first(),
            };
            editor.map(|e| {
                let (program, args) = editors::command_for(e, target);
                (e.name.clone(), program, args, e.terminal)
            })
        };
        if let Some(message) = warning {
            self.push_toast(ToastKind::Warning, message);
        }
        let Some((name, program, args, terminal)) = launch else {
            self.open_with_system_default(target.path().to_path_buf());
            return;
        };
        let work_dir = target.work_dir();
        self.launch_editor(name, program, args, terminal, work_dir);
    }

    /// The installed editors that can open `request` («Open with»): every
    /// one for a file, the ones that open folders for a folder.
    pub(super) fn editors_for(&self, folder: bool) -> Vec<DetectedEditor> {
        self.editors
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|e| !folder || e.folders)
            .cloned()
            .collect()
    }

    /// «Open with»: `request` in the detected editor `id`.
    pub(super) fn open_with_editor(&mut self, request: EditorRequest, id: &str) {
        let Some(editor) = self
            .editors
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|e| e.id == id)
            .cloned()
        else {
            self.open_in_editor(request);
            return;
        };
        let target = request.target();
        let (program, args) = editors::command_for(&editor, target);
        let work_dir = target.work_dir();
        self.launch_editor(editor.name, program, args, editor.terminal, work_dir);
    }

    /// Starts an editor: a terminal editor in its own xlr8 tab, any other
    /// off the UI thread.
    fn launch_editor(
        &mut self,
        name: String,
        program: PathBuf,
        args: Vec<std::ffi::OsString>,
        terminal: bool,
        work_dir: PathBuf,
    ) {
        log::info!(
            "files: {name}: {} {:?} in {}",
            program.display(),
            args,
            work_dir.display()
        );
        if terminal {
            // Terminal editors get their own xlr8 tab, from the default
            // profile, in the file's folder.
            let mut profile = self.default_profile();
            profile.name = name;
            profile.command = program;
            profile.args = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            profile.cwd = Some(work_dir);
            profile.integration = crate::config::IntegrationMode::Off;
            self.spawn_tab(profile);
            return;
        }
        let proxy = self.proxy.clone();
        super::run_in_background("open-editor", move || {
            match editors::process(&program, &args, &work_dir).spawn() {
                // Reaped here so it never lingers as a zombie.
                Ok(mut child) => drop(child.wait()),
                Err(err) => {
                    log::warn!("files: cannot start {}: {err}", program.display());
                    let _ = proxy.send_event(UserEvent::Toast {
                        kind: ToastKind::Error,
                        message: format!("Cannot open {name}: {err}"),
                    });
                }
            }
        });
    }

    /// No editor detected: the OS default app, and a hint.
    fn open_with_system_default(&mut self, path: PathBuf) {
        let proxy = self.proxy.clone();
        super::run_in_background("open-default", move || {
            if let Err(err) = open::that_detached(&path) {
                let _ = proxy.send_event(UserEvent::Toast {
                    kind: ToastKind::Error,
                    message: format!("Cannot open {}: {err}", path.display()),
                });
            }
        });
        self.push_toast(
            ToastKind::Info,
            "No editor found — opened with the system default. Choose one in Settings › Files"
                .to_owned(),
        );
    }

    /// The Files empty state's link, opened off the UI thread.
    pub(super) fn open_shell_integration_docs(&self) {
        super::run_in_background("open-url", || {
            if let Err(err) = open::that_detached(SHELL_INTEGRATION_DOCS) {
                log::warn!("files: cannot open {SHELL_INTEGRATION_DOCS}: {err}");
            }
        });
    }

    // -----------------------------------------------------------------------
    // Files CRUD UI (SPEC 18): header buttons, inline edit, confirm dialogs
    // -----------------------------------------------------------------------

    /// Opens the Files panel if hidden and starts inline New File / New Folder
    /// creation (Command Palette / keybinding actions, SPEC 18).
    pub(super) fn files_palette_new_entry(&mut self, is_dir: bool) {
        if !self.section_on_screen(SidebarSection::Files) {
            self.toggle_tools(crate::ui::sidebar::ToolsTab::Files);
        }
        let action = if is_dir {
            FilesHeaderAction::NewFolder
        } else {
            FilesHeaderAction::NewFile
        };
        self.files_header_action(action);
    }

    /// Handles a click on one of the Files header buttons.
    pub(super) fn files_header_action(&mut self, action: FilesHeaderAction) {
        match action {
            FilesHeaderAction::NewFile => {
                let target = self.files_target_dir_from_cursor();
                self.files_start_new_entry(target, false);
            }
            FilesHeaderAction::NewFolder => {
                let target = self.files_target_dir_from_cursor();
                self.files_start_new_entry(target, true);
            }
            FilesHeaderAction::CollapseAll => {
                self.sidebar.files.inline_edit = None;
                self.sidebar.files.collapse_all();
                self.sync_watch();
                self.schedule_redraw();
            }
            FilesHeaderAction::Refresh => {
                self.files_refresh_all();
            }
        }
    }

    /// Reloads the root and every expanded folder, refreshes git changes, and
    /// rebuilds the filter index if filtering.
    pub(super) fn files_refresh_all(&mut self) {
        let shown: Vec<NodeId> = std::iter::once(ROOT)
            .chain(self.sidebar.files.expand_order.iter().copied())
            .collect();
        for node in shown {
            self.reload_dir(node);
        }
        let was_filtering = self.sidebar.files.filtering();
        self.drop_file_index();
        if was_filtering {
            self.files_filter_changed();
        }
        self.request_changes();
        self.schedule_redraw();
    }

    /// Target directory node for «New File» / «New Folder» from the current
    /// cursor: the cursor itself when it is a directory, its parent when it is
    /// a file, else `ROOT`.
    fn files_target_dir_from_cursor(&self) -> NodeId {
        let Some(tree) = &self.sidebar.files.tree else {
            return ROOT;
        };
        let Some(cursor) = self.sidebar.files.cursor else {
            return ROOT;
        };
        let Some(node) = tree.node(cursor) else {
            return ROOT;
        };
        match node.kind {
            NodeKind::Dir { .. } => cursor,
            _ => node.parent.unwrap_or(ROOT),
        }
    }

    /// Directory node corresponding to `path` (itself when `is_dir`, else its
    /// parent), falling back to `ROOT`.
    fn files_dir_node_for(&self, path: &std::path::Path, is_dir: bool) -> NodeId {
        let Some(tree) = &self.sidebar.files.tree else {
            return ROOT;
        };
        let dir_path = if is_dir {
            path
        } else {
            path.parent().unwrap_or(&tree.root)
        };
        tree.find(dir_path).unwrap_or(ROOT)
    }

    /// Opens an inline input row in `parent` to create a new file or folder.
    pub(super) fn files_start_new_entry(&mut self, parent: NodeId, is_dir: bool) {
        if self.sidebar.files.tree.is_none() {
            return;
        }
        // Clear any active search filter so the tree row is visible.
        if self.sidebar.files.filtering() {
            self.sidebar.files.filter.clear();
            self.files_filter_changed();
        }
        if parent != ROOT && !self.sidebar.files.expanded.contains(&parent) {
            let cmd = self.sidebar.files.expand(parent);
            self.run_tree_command(cmd);
            self.sync_watch();
        }
        let Some(tree) = &self.sidebar.files.tree else {
            return;
        };
        let parent_path = tree.path(parent);
        let depth = if parent == ROOT {
            0
        } else {
            self.sidebar
                .files
                .rows
                .iter()
                .find(|r| r.more == 0 && r.node == parent)
                .map_or(0, |r| r.depth + 1)
        };
        self.sidebar.files.inline_edit = Some(if is_dir {
            InlineEdit::new_folder(parent, parent_path, depth)
        } else {
            InlineEdit::new_file(parent, parent_path, depth)
        });
        if parent == ROOT {
            self.sidebar.files.scroll_y = 0.0;
        } else {
            self.sidebar.files.cursor = Some(parent);
            self.sidebar.files.ensure_cursor_visible();
        }
        self.prompt = Prompt::FilesInlineEdit;
        self.schedule_redraw();
    }

    /// Opens an inline input row replacing `node` to rename it (`F2`).
    pub(super) fn files_start_rename(&mut self, node: NodeId) {
        if node == ROOT {
            return;
        }
        let Some(tree) = &self.sidebar.files.tree else {
            return;
        };
        let Some(n) = tree.node(node) else {
            return;
        };
        let original = tree.path(node);
        let name = n.name.clone();
        let is_dir = matches!(n.kind, NodeKind::Dir { .. });
        let depth = self
            .sidebar
            .files
            .rows
            .iter()
            .find(|r| r.more == 0 && r.node == node)
            .map_or(0, |r| r.depth);
        self.sidebar.files.cursor = Some(node);
        self.sidebar.files.ensure_cursor_visible();
        self.sidebar.files.inline_edit =
            Some(InlineEdit::rename(node, original, &name, is_dir, depth));
        self.prompt = Prompt::FilesInlineEdit;
        self.schedule_redraw();
    }

    /// Cancels the active inline edit in the Files tree.
    pub(super) fn files_cancel_inline_edit(&mut self, keep_tree_focus: bool) {
        self.sidebar.files.inline_edit = None;
        if matches!(self.prompt, Prompt::FilesInlineEdit) {
            self.prompt = if keep_tree_focus {
                Prompt::FilesTree
            } else {
                Prompt::None
            };
        }
        self.schedule_redraw();
    }

    /// Pastes single-line text into the active Files inline input.
    pub(super) fn files_inline_paste(&mut self, text: &str) {
        if let Some(edit) = &mut self.sidebar.files.inline_edit {
            edit.insert(text);
            self.schedule_redraw();
        }
    }

    /// Keyboard handling while [`Prompt::FilesInlineEdit`] is active.
    pub(super) fn files_inline_key(&mut self, event: &KeyEvent) {
        if event.state != winit::event::ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let Some(edit) = &mut self.sidebar.files.inline_edit else {
            self.prompt = Prompt::FilesTree;
            return;
        };
        let field = edit.rect;
        match edit.key(&event.logical_key, event.text.as_deref(), mods) {
            InlineKey::Redraw => {}
            InlineKey::Commit => self.files_commit_inline_edit(),
            InlineKey::Cancel => self.files_cancel_inline_edit(true),
            InlineKey::Copy(text) => self.clipboard.store(ClipboardKind::Clipboard, text),
            InlineKey::Paste => self.clipboard.load(
                ClipboardKind::Clipboard,
                crate::clipboard::PasteTarget::SearchQuery,
            ),
            InlineKey::Menu => self.open_inline_edit_menu(field),
        }
        self.schedule_redraw();
    }

    /// A left press on the inline field.
    pub(super) fn files_inline_press(&mut self, x: f32) {
        let extend = Mods::from_winit(&self.modifiers).shift();
        if let Some(edit) = &mut self.sidebar.files.inline_edit {
            edit.press(x, extend, Instant::now());
            self.schedule_redraw();
        }
    }

    /// Selects with the pointer in the inline field. Returns whether it is
    /// doing so.
    pub(super) fn files_inline_drag(&mut self, x: f32) -> bool {
        let Some(edit) = &mut self.sidebar.files.inline_edit else {
            return false;
        };
        if !edit.dragging {
            return false;
        }
        edit.drag(x);
        self.schedule_redraw();
        true
    }

    /// The button went up: returns whether it was selecting in the field.
    pub(super) fn files_inline_release(&mut self) -> bool {
        self.sidebar
            .files
            .inline_edit
            .as_mut()
            .is_some_and(|e| std::mem::take(&mut e.dragging))
    }

    /// The context menu of the inline field; it keeps the selection.
    pub(super) fn open_inline_edit_menu(&mut self, anchor: Rect) {
        let Some(edit) = &self.sidebar.files.inline_edit else {
            return;
        };
        let selected = edit.editor.has_selection();
        let has_text = !edit.text().is_empty();
        let hint = super::settings_text_ui::primary_hint;
        let item = |label: &str, icon, action, key| {
            MenuItem::new(label, icon, FileMenuAction::Name(action)).shortcut(hint(key))
        };
        let items = vec![
            item("Cut", None, TextMenuAction::Cut, "X").enabled(selected),
            item("Copy", Some(Icon::Copy), TextMenuAction::Copy, "C").enabled(selected),
            item("Paste", None, TextMenuAction::Paste, "V"),
            item("Select all", None, TextMenuAction::SelectAll, "A")
                .enabled(has_text)
                .group(),
        ];
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: PathBuf::new(),
            relative: String::new(),
            is_dir: false,
            change: None,
            return_focus: MenuReturnFocus::InlineEdit,
            line: None,
            editors: Vec::new(),
            tab: None,
            link: None,
        });
    }

    /// An action of the inline field's menu.
    fn files_inline_action(&mut self, action: TextMenuAction) {
        let Some(edit) = &mut self.sidebar.files.inline_edit else {
            return;
        };
        match action {
            TextMenuAction::Cut | TextMenuAction::Copy => {
                let text = if action == TextMenuAction::Cut {
                    edit.editor.cut()
                } else {
                    edit.editor.copy()
                };
                if let Some(text) = text {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            TextMenuAction::Paste => self.clipboard.load(
                ClipboardKind::Clipboard,
                crate::clipboard::PasteTarget::SearchQuery,
            ),
            TextMenuAction::SelectAll => edit.editor.select_all(),
        }
    }

    /// `F2` with no other field or menu open renames the file under the
    /// pointer, or the selected one when it is the file being viewed (a click
    /// opens it, which takes the keyboard from the tree). Returns whether it
    /// did.
    pub(super) fn files_rename_key(&mut self, event: &KeyEvent) -> bool {
        let mods = Mods::from_winit(&self.modifiers);
        if event.state != winit::event::ElementState::Pressed
            || event.logical_key != Key::Named(NamedKey::F2)
            || mods.shift()
            || mods.ctrl()
            || mods.alt()
            || mods.super_key()
            || !matches!(self.prompt, Prompt::None)
            || self.settings_ui.is_some()
        {
            return false;
        }
        let files = &self.sidebar.files;
        let Some(tree) = &files.tree else {
            return false;
        };
        // Its row is in this window: the tools panel may have its own.
        let here = self.tools_visible()
            && self.tools_tab == crate::ui::sidebar::ToolsTab::Files
            && self.solo_tools() == self.tools_detached();
        let node = match self.ui_state.hovered {
            Some(WidgetId::FileRow(node)) => Some(node),
            Some(WidgetId::FileHit(i)) => files
                .hit_path(i as usize)
                .and_then(|rel| tree.find(&tree.root.join(rel))),
            _ if here => files.cursor.filter(|&n| {
                self.active_tab()
                    .and_then(|t| t.view.path())
                    .is_some_and(|open| crate::ui::viewer::paths_equal(open, &tree.path(n)))
            }),
            _ => None,
        };
        let Some(node) = node.filter(|&n| n != ROOT) else {
            return false;
        };
        self.files_start_rename(node);
        true
    }

    /// Validates and dispatches the active inline edit to `fs-worker`.
    fn files_commit_inline_edit(&mut self) {
        let Some(edit) = self.sidebar.files.inline_edit.clone() else {
            self.prompt = Prompt::FilesTree;
            return;
        };
        let req = match &edit.kind {
            InlineEditKind::NewFile { parent_path, .. } => {
                match ops::validate_relative_path(edit.text()) {
                    Ok(rel) => {
                        let id = self.next_files_op_id();
                        FsRequest::CreateFile {
                            request: id,
                            path: parent_path.join(rel),
                        }
                    }
                    Err(err) => {
                        if let Some(e) = &mut self.sidebar.files.inline_edit {
                            e.error = Some(err.clone());
                        }
                        self.push_toast(ToastKind::Warning, err);
                        self.schedule_redraw();
                        return;
                    }
                }
            }
            InlineEditKind::NewFolder { parent_path, .. } => {
                match ops::validate_relative_path(edit.text()) {
                    Ok(rel) => {
                        let id = self.next_files_op_id();
                        FsRequest::CreateDir {
                            request: id,
                            path: parent_path.join(rel),
                        }
                    }
                    Err(err) => {
                        if let Some(e) = &mut self.sidebar.files.inline_edit {
                            e.error = Some(err.clone());
                        }
                        self.push_toast(ToastKind::Warning, err);
                        self.schedule_redraw();
                        return;
                    }
                }
            }
            InlineEditKind::Rename { original, .. } => {
                match ops::validate_single_name(edit.text()) {
                    Ok(name) => {
                        let Some(parent) = original.parent() else {
                            self.files_cancel_inline_edit(true);
                            return;
                        };
                        let to = parent.join(&name);
                        if to == *original {
                            self.files_cancel_inline_edit(true);
                            return;
                        }
                        let id = self.next_files_op_id();
                        FsRequest::RenamePath {
                            request: id,
                            from: original.clone(),
                            to,
                        }
                    }
                    Err(err) => {
                        if let Some(e) = &mut self.sidebar.files.inline_edit {
                            e.error = Some(err.clone());
                        }
                        self.push_toast(ToastKind::Warning, err);
                        self.schedule_redraw();
                        return;
                    }
                }
            }
        };
        self.sidebar.files.inline_edit = None;
        self.prompt = Prompt::FilesTree;
        self.send_fs_request(req);
        self.schedule_redraw();
    }

    pub(super) fn next_files_op_id(&mut self) -> u64 {
        self.files_op_seq = self.files_op_seq.wrapping_add(1).max(1);
        self.files_op_seq
    }

    pub(super) fn send_fs_request(&mut self, request: FsRequest) {
        let proxy = &self.proxy;
        self.files_worker
            .get_or_insert_with(|| FsWorker::spawn(proxy.clone()))
            .request(request);
    }

    /// Whether moving a file/folder to trash should ask for confirmation.
    fn files_confirm_trash(&self) -> bool {
        self.settings.config.code_editor.confirm_trash
    }

    fn files_duplicate_path(&mut self, source: PathBuf) {
        let request = self.next_files_op_id();
        self.send_fs_request(FsRequest::DuplicatePath { request, source });
    }

    fn files_delete_node(&mut self, node: NodeId, to_trash: bool) {
        if node == ROOT {
            return;
        }
        let Some((path, is_dir)) = self.sidebar.files.tree.as_ref().and_then(|t| {
            let n = t.node(node)?;
            let is_dir = matches!(n.kind, NodeKind::Dir { .. });
            Some((t.path(node), is_dir))
        }) else {
            return;
        };
        self.files_request_delete(path, is_dir, to_trash);
    }

    /// Requests deletion of `path`: permanent delete always asks for
    /// confirmation; trash asks when [`Self::files_confirm_trash`] is true.
    fn files_request_delete(&mut self, path: PathBuf, is_dir: bool, to_trash: bool) {
        if to_trash && !self.files_confirm_trash() {
            self.dispatch_delete(path, is_dir, true);
            return;
        }
        self.files_open_delete_confirm(path, is_dir, to_trash, None);
    }

    fn files_open_delete_confirm(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        to_trash: bool,
        custom_warning: Option<String>,
    ) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let kind_word = if is_dir { "folder" } else { "file" };
        let (title, message, warning, action_label, purpose) = if to_trash {
            (
                "Move to Trash?".to_owned(),
                Some(if is_dir {
                    format!("Move folder \"{name}\" and its contents to the Trash?")
                } else {
                    format!("Move {kind_word} \"{name}\" to the Trash?")
                }),
                custom_warning,
                "Move to Trash",
                FilesConfirm::Trash { path, is_dir },
            )
        } else {
            (
                "Delete Permanently?".to_owned(),
                Some(if is_dir {
                    format!("Permanently delete folder \"{name}\" and all of its contents?")
                } else {
                    format!("Permanently delete {kind_word} \"{name}\"?")
                }),
                Some(custom_warning.unwrap_or_else(|| "This action cannot be undone.".to_owned())),
                "Delete Permanently",
                FilesConfirm::PermanentDelete { path, is_dir },
            )
        };
        self.prompt = Prompt::FilesConfirm(Box::new(ConfirmDialog {
            title,
            message,
            warning,
            buttons: vec![
                DialogButton::new(action_label, ButtonKind::Danger),
                DialogButton::new("Cancel", ButtonKind::Secondary),
            ],
            cancel: 1,
            dont_ask: None,
            purpose,
        }));
        self.schedule_redraw();
    }

    fn dispatch_delete(&mut self, path: PathBuf, is_dir: bool, to_trash: bool) {
        let request = self.next_files_op_id();
        if to_trash {
            self.files_pending_deletes
                .insert(request, (path.clone(), is_dir));
        }
        self.send_fs_request(FsRequest::DeletePath {
            request,
            path,
            to_trash,
        });
    }

    /// Keyboard handling while [`Prompt::FilesConfirm`] is open.
    pub(super) fn files_confirm_key(&mut self, event: &KeyEvent) {
        if event.state != winit::event::ElementState::Pressed {
            return;
        }
        let Prompt::FilesConfirm(dialog) = &self.prompt else {
            return;
        };
        let cancel = dialog.cancel;
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.files_confirm_button(0),
            Key::Named(NamedKey::Escape) => self.files_confirm_button(cancel),
            _ => {}
        }
    }

    /// Click or key confirmation on [`Prompt::FilesConfirm`].
    pub(super) fn files_confirm_button(&mut self, button: u8) {
        if button == confirm_dialog::SURFACE || button == confirm_dialog::DONT_ASK {
            return;
        }
        let Prompt::FilesConfirm(dialog) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        self.prompt = if matches!(dialog.purpose, FilesConfirm::ReplaceAll) {
            Prompt::ProjectSearch
        } else {
            Prompt::FilesTree
        };
        self.schedule_redraw();
        if button != 0 {
            return;
        }
        match dialog.purpose {
            FilesConfirm::ReplaceAll => self.replace_in_project(project_search::Scope::All),
            FilesConfirm::Trash { path, is_dir } => self.dispatch_delete(path, is_dir, true),
            FilesConfirm::PermanentDelete { path, is_dir } => {
                self.dispatch_delete(path, is_dir, false);
            }
        }
    }

    /// `UserEvent::FsOpDone`: reloads affected tree folders, updates open
    /// viewer paths on rename/move, opens newly created files, and handles
    /// trash-unavailable fallback.
    pub(super) fn on_fs_op_done(
        &mut self,
        request: u64,
        kind: FsOpKind,
        result: Result<FsOpOutcome, String>,
    ) {
        let pending_trash = self.files_pending_deletes.remove(&request);
        if self
            .quick_create
            .as_ref()
            .is_some_and(|(id, _)| *id == request)
        {
            self.on_quick_create(kind, &result);
            // A new file or folder goes on as any other one.
            if result
                .as_ref()
                .is_err_and(|e| e.starts_with(ops::ALREADY_EXISTS))
                && kind == FsOpKind::CreateFile
            {
                return;
            }
        }
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(err) => {
                if matches!(kind, FsOpKind::Delete { to_trash: true })
                    && ops::is_trash_unavailable(&err)
                    && let Some((path, is_dir)) = pending_trash
                {
                    self.files_open_delete_confirm(
                        path,
                        is_dir,
                        false,
                        Some(
                            "OS Trash is unavailable on this system. Deleting permanently cannot be undone."
                                .to_owned(),
                        ),
                    );
                    return;
                }
                self.push_toast(ToastKind::Error, err);
                return;
            }
        };

        // Reload affected folders in the tree.
        let mut reload_dirs: Vec<PathBuf> = Vec::new();
        if let Some(parent) = outcome.path.parent() {
            reload_dirs.push(parent.to_path_buf());
        }
        if let Some(from) = &outcome.from
            && let Some(parent) = from.parent()
            && !reload_dirs.iter().any(|p| p == parent)
        {
            reload_dirs.push(parent.to_path_buf());
        }
        let mut reloaded_any = false;
        if let Some(tree) = &self.sidebar.files.tree {
            let mut nodes = Vec::new();
            for dir in &reload_dirs {
                // Walk up until we find an ancestor currently present in the tree
                // (handles newly created nested intermediate folders like `a/b/c.rs`).
                let mut cur = Some(dir.as_path());
                while let Some(p) = cur {
                    if let Some(node) = tree.find(p) {
                        if !nodes.contains(&node) {
                            nodes.push(node);
                        }
                        break;
                    }
                    if p == tree.root {
                        break;
                    }
                    cur = p.parent();
                }
            }
            for node in nodes {
                self.reload_dir(node);
                reloaded_any = true;
            }
        }
        if !reloaded_any && self.sidebar.files.tree.is_some() {
            self.reload_dir(ROOT);
        }

        // Invalidate filter index if one was built.
        if self.sidebar.files.index.is_some() {
            let was_filtering = self.sidebar.files.filtering();
            self.drop_file_index();
            if was_filtering {
                self.files_filter_changed();
            }
        }
        self.request_changes();

        match kind {
            FsOpKind::CreateFile => {
                self.open_file(outcome.path);
            }
            FsOpKind::Rename | FsOpKind::Move => {
                if let Some(from) = &outcome.from {
                    self.remap_open_file_paths(from, &outcome.path);
                }
            }
            FsOpKind::Import => {
                let name = outcome.path.file_name().unwrap_or_default();
                let message = format!("Added {}", name.to_string_lossy());
                self.push_toast(ToastKind::Info, message);
            }
            FsOpKind::CreateDir | FsOpKind::Duplicate | FsOpKind::Delete { .. } => {}
        }
        self.schedule_redraw();
    }

    // -----------------------------------------------------------------------
    // Drag & drop in the Files tree (SPEC 18)
    // -----------------------------------------------------------------------

    /// A file or folder dropped from the system on the window. On the Files
    /// tree it is copied into the folder under the pointer (the root on empty
    /// space); anywhere else nothing happens.
    pub(super) fn files_drop_from_system(&mut self, source: PathBuf) {
        let pos = self.drop_position();
        let on_tree = self.explorer_visible()
            && !self.sidebar.files.filtering()
            && pos.is_some_and(|p| self.sidebar.files.list_rect.contains(p[0], p[1]));
        if !on_tree {
            // On a terminal its path is pasted; the focused one when the
            // pointer position is not known.
            let terminal = pos.and_then(|p| self.terminal_at(p)).or_else(|| {
                self.tabs
                    .active()
                    .filter(|t| t.view.is_terminal())
                    .map(|t| t.id)
            });
            if let Some(terminal) = terminal {
                self.paste_path(terminal, &source);
            }
            return;
        }
        let Some(pos) = pos else {
            return;
        };
        let row = match self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id) {
            Some(WidgetId::FileRow(node)) => Some(node),
            _ => None,
        };
        let Some(tree) = &self.sidebar.files.tree else {
            return;
        };
        let dir = row
            .and_then(|id| {
                let node = tree.node(id)?;
                match node.kind {
                    NodeKind::Dir { .. } => Some(id),
                    _ => node.parent,
                }
            })
            .unwrap_or(ROOT);
        let dest_dir = tree.path(dir);
        let request = self.next_files_op_id();
        self.send_fs_request(FsRequest::ImportPath {
            request,
            source,
            dest_dir,
        });
    }

    /// The terminal of the mosaic under `pos`, if one is.
    pub(super) fn terminal_at(&self, pos: [f32; 2]) -> Option<crate::event::TabId> {
        self.mosaic
            .pane_at(pos[0], pos[1])
            .filter(|&id| !self.is_detached(id))
            .filter(|&id| self.tabs.get(id).is_some_and(|t| t.view.is_terminal()))
    }

    /// Pastes the name of `file` in `terminal`, with a space after it and
    /// never an `Enter` (SPEC 35). `Shift` makes it absolute.
    pub(super) fn paste_path(&mut self, terminal: crate::event::TabId, file: &std::path::Path) {
        let Some(tab) = self.tabs.get(terminal) else {
            return;
        };
        // A path of this machine means nothing on an SSH host (SPEC 36).
        if tab.session.ssh().is_some() {
            return;
        }
        let cwd = tab.cwd.as_ref().map(|p| p.to_string_lossy().into_owned());
        let syntax = crate::project::env_ref::Syntax::of(&tab.profile);
        let wsl = crate::project::env_ref::is_wsl(&tab.profile);
        let absolute = Mods::from_winit(&self.modifiers).shift();
        let text = crate::shell::quote::path_text(
            &file.to_string_lossy(),
            cwd.as_deref(),
            syntax,
            wsl,
            absolute,
        );
        let Some(mut text) = text else {
            self.push_toast(
                ToastKind::Warning,
                "The path has a line break or a control character: not pasted".to_owned(),
            );
            return;
        };
        text.push(' ');
        self.focus_pane(terminal);
        if self.active_input_mode() == crate::blocks::InputMode::Editor {
            if let Some(tab) = self.tabs.get_mut(terminal) {
                tab.editor.paste(&text);
            }
        } else {
            self.paste(&text);
        }
        self.schedule_redraw();
    }

    /// Where the pointer is during a drop. The system drag sends no cursor
    /// moves, so Windows is asked; elsewhere it is the last one seen.
    fn drop_position(&self) -> Option<[f32; 2]> {
        #[cfg(windows)]
        if let Some(window) = &self.window {
            return crate::ui::chrome::win::cursor_in(window);
        }
        self.ui_state.cursor_pos
    }

    /// Begins a potential drag on a left mouse press over `WidgetId::FileRow(node)`.
    pub(super) fn files_drag_start(&mut self, node: NodeId, pos: [f32; 2]) {
        if node == ROOT
            || self.sidebar.files.filtering()
            || self.sidebar.files.inline_edit.is_some()
        {
            return;
        }
        let Some((name, is_dir)) = self.sidebar.files.tree.as_ref().and_then(|t| {
            let n = t.node(node)?;
            Some((n.name.clone(), matches!(n.kind, NodeKind::Dir { .. })))
        }) else {
            return;
        };
        self.sidebar.files.drag = Some(FileDrag {
            source: node,
            name,
            is_dir,
            start: pos,
            pos,
            active: false,
            target_dir: None,
            terminal: None,
            hover_expand: None,
        });
    }

    /// Updates an in-progress Files tree drag on cursor motion. Returns `true`
    /// while the drag is active and consumes cursor motion.
    pub(super) fn files_drag_move(&mut self, pos: [f32; 2], threshold: f32) -> bool {
        let Some(drag) = &mut self.sidebar.files.drag else {
            return false;
        };
        drag.pos = pos;
        if !drag.active {
            let dx = pos[0] - drag.start[0];
            let dy = pos[1] - drag.start[1];
            if dx.hypot(dy) < threshold {
                return false;
            }
            drag.active = true;
        }
        let source = drag.source;
        let list_rect = self.sidebar.files.list_rect;
        let inside_list = list_rect.contains(pos[0], pos[1]);
        let hit_id = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        let hovered_row = match hit_id {
            Some(WidgetId::FileRow(n)) => Some(n),
            _ => None,
        };
        let target_dir = if inside_list {
            self.sidebar.files.resolve_drop_target(source, hovered_row)
        } else {
            None
        };
        let terminal = if inside_list {
            None
        } else {
            self.terminal_at(pos)
        };
        let now = std::time::Instant::now();
        let can_expand = hovered_row.filter(|&folder| {
            inside_list && self.sidebar.files.can_auto_expand_on_drag(source, folder)
        });
        if let Some(drag) = &mut self.sidebar.files.drag {
            drag.target_dir = target_dir;
            drag.terminal = terminal;
            match (can_expand, drag.hover_expand) {
                (Some(folder), Some((prev, _))) if prev == folder => {}
                (Some(folder), _) => drag.hover_expand = Some((folder, now)),
                (None, _) => drag.hover_expand = None,
            }
        }
        self.schedule_redraw();
        true
    }

    /// Completes a Files drag on left mouse release. Returns `true` if a drag
    /// was active (so the release does not also trigger a normal row click).
    pub(super) fn files_drag_finish(&mut self) -> bool {
        let Some(drag) = self.sidebar.files.drag.take() else {
            return false;
        };
        if !drag.active {
            return false;
        }
        if let Some(terminal) = drag.terminal {
            if let Some(path) = self
                .sidebar
                .files
                .tree
                .as_ref()
                .map(|t| t.path(drag.source))
            {
                self.paste_path(terminal, &path);
            }
            self.schedule_redraw();
            return true;
        }
        if let Some(dest_dir) = drag.target_dir
            && let Some((source_path, dest_path)) = self
                .sidebar
                .files
                .tree
                .as_ref()
                .map(|t| (t.path(drag.source), t.path(dest_dir)))
        {
            let request = self.next_files_op_id();
            self.send_fs_request(FsRequest::MovePath {
                request,
                source: source_path,
                dest_dir: dest_path,
            });
        }
        self.schedule_redraw();
        true
    }

    /// Auto-expands a hovered closed folder after [`DRAG_EXPAND_DELAY`] during
    /// an active drag, and returns the next wakeup instant (or `None` when idle).
    pub(super) fn files_drag_tick(
        &mut self,
        now: std::time::Instant,
    ) -> Option<std::time::Instant> {
        let (folder, since) = self
            .sidebar
            .files
            .drag
            .as_ref()
            .filter(|d| d.active)
            .and_then(|d| d.hover_expand)?;
        let due = since + DRAG_EXPAND_DELAY;
        if now < due {
            return Some(due);
        }
        if let Some(drag) = &mut self.sidebar.files.drag {
            drag.hover_expand = None;
        }
        let cmd = self.sidebar.files.expand(folder);
        self.run_tree_command(cmd);
        self.sync_watch();
        self.schedule_redraw();
        None
    }
}
