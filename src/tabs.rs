//! Multi-session tab state and manager (SPEC 07).

use std::path::{Path, PathBuf};

use crate::blocks::{BlockViewport, InputMode};
use crate::editor::InputEditor;
use crate::editor::render::EditorLayout;
use crate::event::TabId;
use crate::git::GitStatus;
use crate::scroll::{BELL_FLASH_MS, Timed};
use crate::search::SearchState;
use crate::session::TermSession;
use crate::shell::profiles::Profile;
use crate::ui::brands::{self, Brand};
use crate::ui::topbar;
use crate::ui::viewer::FileView;

/// Background indicator shown on inactive tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabActivity {
    #[default]
    None,
    /// An SSH tab waits for its host (SPEC 36): a grey dot, also on the
    /// active tab. Only for drawing.
    Connecting,
    /// A command is running (OSC 133;C without D) or output arrived in classic mode.
    Running,
    /// A command finished in the background (OSC 133;D).
    Finished { ok: bool },
}

/// What a window of the mosaic holds (v0.17.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabKind {
    /// A shell (or a program) in a PTY.
    #[default]
    Terminal,
    /// A file or a diff, with a detached session (no process).
    Viewer,
}

/// Per-session state owned by a single tab.
///
/// Generic over `S` (defaulting to [`TermSession`]) so unit tests can exercise
/// [`TabManager`] without spawning real PTYs.
pub struct Tab<S = TermSession> {
    pub id: TabId,
    /// Saved session key (SPEC 14): names the tab's `.ansi` file and is
    /// kept across restores.
    pub key: String,
    pub session: S,
    pub profile: Profile,
    pub osc_title: Option<String>,
    pub custom_title: Option<String>,
    pub cwd: Option<PathBuf>,
    pub git_status: Option<GitStatus>,
    pub activity: TabActivity,
    pub last_finished_cmd_id: Option<u64>,
    pub search: SearchState,
    pub bell: Timed,
    pub editor: InputEditor,
    pub blocks: BlockViewport,
    pub editor_layout: EditorLayout,
    pub input_mode: InputMode,
    /// Git root containing `cwd` (SPEC 09 project bonus); `None` outside a
    /// repo or until resolved.
    pub project_root: Option<PathBuf>,
    /// Record the editor sent with a leading space (private): never stored
    /// in the history even if the shell strips the space from `OSC 633;E`.
    pub private_cmd_id: Option<u64>,
    /// Highest record id already handed to the history and statistics.
    pub last_recorded_cmd_id: u64,
    /// `↑`/`↓` list (session + persistent history), built when the walk
    /// starts and reused while it lasts.
    pub history_nav: Vec<String>,
    /// Command line of the command running now (shell integration), for
    /// the title and the avatar (SPEC 12).
    pub running_command: Option<String>,
    /// The project task this terminal runs (SPEC 32).
    pub task: Option<Box<crate::project::run::TaskRun>>,
    /// What the terminal area shows: the grid, or a file view that
    /// replaces it (SPEC 13).
    pub view: crate::ui::viewer::TabView,
    /// Local server URLs found in the output (SPEC 14); not saved.
    pub ports: crate::ports::TabPorts,
    /// A notification arrived while the tab was not visible: its badge
    /// shows until it is (SPEC 14).
    pub attention: bool,
    /// Terminal or file/diff window (v0.17.0).
    pub kind: TabKind,
    /// The session it belongs to with `layout.terminals: "grouped"`: the
    /// windows of a group show side by side; without grouping every
    /// terminal is its own group.
    pub group: u64,
    /// The terminal a file or diff window was opened from (v1.10.0).
    pub opener: Option<TabId>,
    /// `host:~/dir` of an SSH tab, once the host reported its cwd
    /// (SPEC 36).
    pub remote_title: Option<String>,
    /// Lines in the history when the grid's smooth scroll was last applied
    /// (SPEC 39).
    pub scroll_seen: u64,
}

impl<S> Tab<S> {
    pub fn new(id: TabId, session: S, profile: Profile, cwd: Option<PathBuf>) -> Self {
        Self {
            id,
            key: crate::restore::model::new_key(),
            session,
            profile,
            osc_title: None,
            custom_title: None,
            cwd,
            git_status: None,
            activity: TabActivity::None,
            last_finished_cmd_id: None,
            search: SearchState::default(),
            bell: Timed::new(BELL_FLASH_MS),
            editor: InputEditor::new(),
            blocks: BlockViewport::new(),
            editor_layout: EditorLayout::default(),
            input_mode: InputMode::Classic,
            project_root: None,
            private_cmd_id: None,
            last_recorded_cmd_id: 0,
            history_nav: Vec::new(),
            running_command: None,
            task: None,
            view: crate::ui::viewer::TabView::Terminal,
            ports: crate::ports::TabPorts::default(),
            attention: false,
            kind: TabKind::Terminal,
            group: id.0,
            opener: None,
            remote_title: None,
            scroll_seen: 0,
        }
    }

    pub fn is_viewer(&self) -> bool {
        self.kind == TabKind::Viewer
    }

    /// Display title priority (SPEC 12): `custom_title` -> what runs
    /// (`Claude Code`, `pnpm dev`) -> `osc_title` unless it is only a path
    /// -> the shell (`Bash`, `PowerShell`) -> the profile name. The cwd is
    /// shown under the title in the sidebar, not in it.
    pub fn display_title(&self, _home_dir: Option<&Path>) -> String {
        // A file or diff window: the file's name.
        if self.kind == TabKind::Viewer
            && let Some(name) = self.view.path().and_then(Path::file_name)
        {
            return name.to_string_lossy().into_owned();
        }
        if let Some(custom) = self
            .custom_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            return custom.to_owned();
        }
        // An SSH tab: the folder on the host, else `user@host`.
        let ssh = self.profile.ssh.as_ref().map(|target| {
            self.remote_title
                .clone()
                .unwrap_or_else(|| target.address())
        });
        topbar::resolve_title(
            self.running_command.as_deref(),
            self.osc_title.as_deref(),
            brands::shell_label(&self.profile),
            ssh.as_deref().unwrap_or(&self.profile.name),
        )
    }

    /// The logo of the session's avatar: the running tool's, else the
    /// shell's (`None`: the generic terminal icon).
    pub fn brand(&self) -> Option<Brand> {
        if self.kind == TabKind::Viewer {
            return None;
        }
        self.running_command
            .as_deref()
            .and_then(brands::detect)
            .or_else(|| brands::shell_brand(&self.profile))
    }
}

impl Tab {
    /// The profile to open another terminal like this one: an SSH tab's
    /// starts in its last cwd on the host.
    pub fn relaunch_profile(&self) -> Profile {
        let mut profile = self.profile.clone();
        if let Some(target) = &mut profile.ssh
            && let Some(cwd) = self.session.remote_cwd()
        {
            target.remote_cwd = Some(cwd.path);
        }
        profile
    }
}

/// `host:~/dir`: the title of an SSH tab with a cwd. The home is guessed
/// from the usual places, since only the path comes from the host.
pub fn remote_title(host: &str, path: &str) -> String {
    let under = |root: &str| {
        path.strip_prefix(root)
            .map(|rest| rest.split_once('/').map_or("", |(_, rest)| rest))
    };
    let home =
        under("/home/")
            .or_else(|| under("/Users/"))
            .or_else(|| match path.strip_prefix("/root") {
                Some("") => Some(""),
                Some(rest) => rest.strip_prefix('/'),
                None => None,
            });
    match home {
        Some("") => format!("{host}:~"),
        Some(rest) => format!("{host}:~/{rest}"),
        None => format!("{host}:{path}"),
    }
}

/// Ordered collection of open tabs within a window.
pub struct TabManager<S = TermSession> {
    tabs: Vec<Tab<S>>,
    active: usize,
    next_id: u64,
}

impl<S> Default for TabManager<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> TabManager<S> {
    /// Every view that has the file `path`, in Files and in the diffs.
    pub fn views_of<'a>(
        &'a mut self,
        path: &'a Path,
    ) -> impl Iterator<Item = &'a mut FileView> + use<'a, S> {
        self.tabs_mut()
            .iter_mut()
            .flat_map(|t| t.view.file_views_mut())
            .filter(move |v| v.path == path)
    }

    /// Whether another view than number `index` of `pane` has its file open
    /// for editing: closing that one loses nothing.
    pub fn is_open_elsewhere(&self, pane: TabId, index: usize) -> bool {
        let views = || {
            self.tabs().iter().flat_map(|t| {
                let views = t.view.file_views().iter().enumerate();
                views.map(move |(i, view)| ((t.id, i), view))
            })
        };
        let Some((_, closing)) = views().find(|(at, _)| *at == (pane, index)) else {
            return false;
        };
        views().any(|(at, view)| {
            at != (pane, index) && view.path == closing.path && view.buffer.is_some()
        })
    }

    /// The names of the files whose unsaved changes go with `pane`: no other
    /// window has them open.
    pub fn unsaved_in_pane(&self, pane: TabId) -> Vec<String> {
        let views = self.get(pane).map(|t| t.view.file_views());
        views
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter(|(i, v)| v.is_dirty() && !self.is_open_elsewhere(pane, *i))
            .map(|(_, v)| v.file_name())
            .collect()
    }

    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
        }
    }

    /// Allocates the next monotonically increasing [`TabId`].
    pub fn allocate_id(&mut self) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        id
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    #[allow(dead_code)]
    pub fn active_index(&self) -> Option<usize> {
        (!self.tabs.is_empty()).then_some(self.active)
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active().map(|t| t.id)
    }

    pub fn active(&self) -> Option<&Tab<S>> {
        self.tabs.get(self.active)
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab<S>> {
        self.tabs.get_mut(self.active)
    }

    #[allow(dead_code)]
    pub fn tabs(&self) -> &[Tab<S>] {
        &self.tabs
    }

    pub fn tabs_mut(&mut self) -> &mut [Tab<S>] {
        &mut self.tabs
    }

    #[allow(dead_code)]
    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    #[allow(dead_code)]
    pub fn get(&self, id: TabId) -> Option<&Tab<S>> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab<S>> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Appends `tab` and makes it the active tab.
    pub fn push_and_activate(&mut self, mut tab: Tab<S>) {
        tab.activity = TabActivity::None;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }

    /// Inserts `tab` at `index` (clamped) without changing which tab is
    /// active (a restored tab that finished spawning, SPEC 14).
    pub fn insert_at(&mut self, index: usize, tab: Tab<S>) {
        let index = index.min(self.tabs.len());
        let had_tabs = !self.tabs.is_empty();
        self.tabs.insert(index, tab);
        if had_tabs && index <= self.active {
            self.active += 1;
        }
    }

    /// Activates the tab at `index`. Clears its background activity indicator.
    /// Returns `true` if the active tab changed.
    pub fn activate_index(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() || index == self.active {
            return false;
        }
        self.active = index;
        self.tabs[self.active].activity = TabActivity::None;
        true
    }

    /// Activates the tab with `id`. Returns `true` if the active tab changed.
    #[allow(dead_code)]
    pub fn activate_id(&mut self, id: TabId) -> bool {
        let Some(index) = self.index_of(id) else {
            return false;
        };
        self.activate_index(index)
    }

    /// Cycles to the next tab (wrapping around). Returns `true` if active changed.
    pub fn next_tab(&mut self) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let next = (self.active + 1) % self.tabs.len();
        self.activate_index(next)
    }

    /// Cycles to the previous tab (wrapping around). Returns `true` if active changed.
    pub fn prev_tab(&mut self) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let prev = if self.active == 0 {
            self.tabs.len() - 1
        } else {
            self.active - 1
        };
        self.activate_index(prev)
    }

    /// Handles `select_tab_1`..`select_tab_9` (0-based `slot` 0..=8):
    /// slots 0..=7 go to that exact tab if it exists; slot 8 (`select_tab_9`)
    /// goes to the last tab if there are at least 9 tabs.
    pub fn select_shortcut_slot(&mut self, slot: usize) -> bool {
        let target = if slot == 8 {
            if self.tabs.len() >= 9 {
                self.tabs.len() - 1
            } else {
                return false;
            }
        } else if slot < self.tabs.len() {
            slot
        } else {
            return false;
        };
        self.activate_index(target)
    }

    /// Removes the tab with `id`, returning it and whether the active tab changed.
    pub fn close(&mut self, id: TabId) -> Option<(Tab<S>, bool)> {
        let index = self.index_of(id)?;
        let removed = self.tabs.remove(index);
        let active_changed = if self.tabs.is_empty() {
            self.active = 0;
            true
        } else if index < self.active {
            self.active -= 1;
            false
        } else if index == self.active {
            if self.active >= self.tabs.len() {
                self.active = self.tabs.len() - 1;
            }
            self.tabs[self.active].activity = TabActivity::None;
            true
        } else {
            false
        };
        Some((removed, active_changed))
    }

    /// Sorts the tabs by `key` keeping equal keys in order and the active
    /// tab active (v0.17.0: a group's windows stay together).
    pub fn sort_stable_by_key<K: Ord>(&mut self, key: impl FnMut(&Tab<S>) -> K) {
        let active_id = self.active_id();
        self.tabs.sort_by_key(key);
        if let Some(id) = active_id
            && let Some(idx) = self.index_of(id)
        {
            self.active = idx;
        }
    }

    /// Moves the tab at `from` to `to`, keeping the currently active tab active.
    #[allow(dead_code)]
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return false;
        }
        let active_id = self.active_id();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if let Some(id) = active_id
            && let Some(idx) = self.index_of(id)
        {
            self.active = idx;
        }
        true
    }

    /// Sets or clears (`None` / blank string) the custom title of `id`.
    /// Returns `true` if the stored custom title changed.
    #[allow(dead_code)]
    pub fn rename(&mut self, id: TabId, title: Option<String>) -> bool {
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        let normalized = title.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        if tab.custom_title == normalized {
            return false;
        }
        tab.custom_title = normalized;
        true
    }

    /// Updates the background activity indicator of `id` when it is not active.
    /// Returns `true` if the indicator changed.
    pub fn set_background_activity(&mut self, id: TabId, activity: TabActivity) -> bool {
        if self.active_id() == Some(id) {
            return false;
        }
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        if tab.activity == activity {
            return false;
        }
        tab.activity = activity;
        true
    }

    /// Applies `status` to every tab whose `cwd` equals `cwd`.
    /// Returns `true` if at least one tab's git status changed.
    pub fn update_git_status_for_cwd(&mut self, cwd: &Path, status: Option<GitStatus>) -> bool {
        let mut changed = false;
        for tab in &mut self.tabs {
            if tab.cwd.as_deref() == Some(cwd) && tab.git_status != status {
                tab.git_status = status.clone();
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_titles() {
        assert_eq!(remote_title("box", "/home/me"), "box:~");
        assert_eq!(remote_title("box", "/home/me/dev/x"), "box:~/dev/x");
        assert_eq!(remote_title("box", "/Users/me/a"), "box:~/a");
        assert_eq!(remote_title("box", "/root/a"), "box:~/a");
        assert_eq!(remote_title("box", "/rootless"), "box:/rootless");
        assert_eq!(remote_title("box", "/tmp"), "box:/tmp");
    }

    fn profile(name: &str) -> Profile {
        Profile::detected(name, PathBuf::from(name))
    }

    fn make_tab(mgr: &mut TabManager<()>, name: &str, cwd: Option<&str>) -> TabId {
        let id = mgr.allocate_id();
        mgr.push_and_activate(Tab::new(id, (), profile(name), cwd.map(PathBuf::from)));
        id
    }

    #[test]
    fn allocate_push_and_cycle_tabs() {
        let mut mgr = TabManager::<()>::new();
        assert!(mgr.is_empty());
        assert_eq!(mgr.active_id(), None);

        let a = make_tab(&mut mgr, "pwsh", None);
        let b = make_tab(&mut mgr, "bash", None);
        let c = make_tab(&mut mgr, "zsh", None);
        assert_eq!((a, b, c), (TabId(1), TabId(2), TabId(3)));
        assert_eq!(mgr.active_id(), Some(c));
        assert_eq!(mgr.len(), 3);

        assert!(mgr.next_tab());
        assert_eq!(mgr.active_id(), Some(a));
        assert!(mgr.prev_tab());
        assert_eq!(mgr.active_id(), Some(c));
        assert!(mgr.prev_tab());
        assert_eq!(mgr.active_id(), Some(b));
    }

    #[test]
    fn insert_at_keeps_the_active_tab() {
        let mut mgr = TabManager::<()>::new();
        let active = make_tab(&mut mgr, "pwsh", None);
        let before = mgr.allocate_id();
        mgr.insert_at(0, Tab::new(before, (), profile("bash"), None));
        let after = mgr.allocate_id();
        mgr.insert_at(99, Tab::new(after, (), profile("zsh"), None));
        let order: Vec<TabId> = mgr.tabs().iter().map(|t| t.id).collect();
        assert_eq!(order, [before, active, after]);
        assert_eq!(mgr.active_id(), Some(active));

        let mut empty = TabManager::<()>::new();
        let only = empty.allocate_id();
        empty.insert_at(3, Tab::new(only, (), profile("fish"), None));
        assert_eq!(empty.active_id(), Some(only));
    }

    #[test]
    fn select_shortcut_slot_handles_1_to_9_and_last() {
        let mut mgr = TabManager::<()>::new();
        for i in 1..=11 {
            make_tab(&mut mgr, &format!("t{i}"), None);
        }
        assert!(mgr.select_shortcut_slot(0));
        assert_eq!(mgr.active_index(), Some(0));
        assert!(mgr.select_shortcut_slot(4));
        assert_eq!(mgr.active_index(), Some(4));
        // Slot 8 (select_tab_9) jumps to the last tab when >= 9 tabs exist.
        assert!(mgr.select_shortcut_slot(8));
        assert_eq!(mgr.active_index(), Some(10));

        // With fewer than 9 tabs, slot 8 does nothing.
        let mut small = TabManager::<()>::new();
        for i in 1..=3 {
            make_tab(&mut small, &format!("t{i}"), None);
        }
        assert!(small.select_shortcut_slot(0));
        assert!(!small.select_shortcut_slot(8));
        assert_eq!(small.active_index(), Some(0));
    }

    #[test]
    fn close_adjusts_active_index_cleanly() {
        let mut mgr = TabManager::<()>::new();
        let a = make_tab(&mut mgr, "a", None);
        let b = make_tab(&mut mgr, "b", None);
        let c = make_tab(&mut mgr, "c", None);
        mgr.activate_id(b);

        // Closing a tab before active shifts index down without changing active tab.
        let (removed, active_changed) = mgr.close(a).expect("close a");
        assert_eq!(removed.id, a);
        assert!(!active_changed);
        assert_eq!(mgr.active_id(), Some(b));

        // Closing the active tab activates the neighbor and clears its activity.
        mgr.set_background_activity(c, TabActivity::Finished { ok: true });
        let (removed, active_changed) = mgr.close(b).expect("close b");
        assert_eq!(removed.id, b);
        assert!(active_changed);
        assert_eq!(mgr.active_id(), Some(c));
        assert_eq!(mgr.active().unwrap().activity, TabActivity::None);

        // Closing the last tab leaves manager empty.
        let (_, active_changed) = mgr.close(c).expect("close c");
        assert!(active_changed);
        assert!(mgr.is_empty());
    }

    #[test]
    fn reorder_preserves_active_tab() {
        let mut mgr = TabManager::<()>::new();
        let a = make_tab(&mut mgr, "a", None);
        let b = make_tab(&mut mgr, "b", None);
        let c = make_tab(&mut mgr, "c", None);
        mgr.activate_id(b);

        assert!(mgr.reorder(0, 2));
        let ids: Vec<_> = mgr.tabs().iter().map(|t| t.id).collect();
        assert_eq!(ids, [b, c, a]);
        assert_eq!(mgr.active_id(), Some(b));
        assert_eq!(mgr.active_index(), Some(0));
    }

    #[test]
    fn rename_and_display_title_priority() {
        let mut mgr = TabManager::<()>::new();
        let id = make_tab(&mut mgr, "PowerShell", Some("/work/xlr8"));
        let tab = mgr.get(id).unwrap();
        assert_eq!(tab.display_title(None), "PowerShell");

        mgr.get_mut(id).unwrap().running_command = Some("pnpm dev".to_owned());
        assert_eq!(mgr.get(id).unwrap().display_title(None), "pnpm dev");
        mgr.get_mut(id).unwrap().running_command = None;

        mgr.get_mut(id).unwrap().osc_title = Some("cargo test".to_owned());
        assert_eq!(mgr.get(id).unwrap().display_title(None), "cargo test");

        assert!(mgr.rename(id, Some("  Agent  ".to_owned())));
        assert_eq!(mgr.get(id).unwrap().display_title(None), "Agent");

        // Blank title clears custom_title and falls back to osc_title.
        assert!(mgr.rename(id, Some("   ".to_owned())));
        assert_eq!(mgr.get(id).unwrap().display_title(None), "cargo test");
    }

    #[test]
    fn background_activity_ignored_on_active_and_cleared_on_activate() {
        let mut mgr = TabManager::<()>::new();
        let a = make_tab(&mut mgr, "a", None);
        let b = make_tab(&mut mgr, "b", None);
        assert_eq!(mgr.active_id(), Some(b));

        assert!(!mgr.set_background_activity(b, TabActivity::Running));
        assert!(mgr.set_background_activity(a, TabActivity::Running));
        assert!(!mgr.set_background_activity(a, TabActivity::Running));
        assert!(mgr.set_background_activity(a, TabActivity::Finished { ok: false }));
        assert_eq!(
            mgr.get(a).unwrap().activity,
            TabActivity::Finished { ok: false }
        );

        assert!(mgr.activate_id(a));
        assert_eq!(mgr.get(a).unwrap().activity, TabActivity::None);
    }

    #[test]
    fn update_git_status_propagates_to_matching_cwds() {
        let mut mgr = TabManager::<()>::new();
        let a = make_tab(&mut mgr, "a", Some("/repo"));
        let b = make_tab(&mut mgr, "b", Some("/repo"));
        let c = make_tab(&mut mgr, "c", Some("/other"));
        let status = Some(GitStatus {
            branch: "main".to_owned(),
            detached: false,
            ahead: 1,
            behind: 0,
            dirty: true,
            added: 5,
            deleted: 2,
        });

        assert!(mgr.update_git_status_for_cwd(Path::new("/repo"), status.clone()));
        assert!(!mgr.update_git_status_for_cwd(Path::new("/repo"), status.clone()));
        assert_eq!(mgr.get(a).unwrap().git_status, status);
        assert_eq!(mgr.get(b).unwrap().git_status, status);
        assert_eq!(mgr.get(c).unwrap().git_status, None);
    }

    #[test]
    fn a_file_open_in_two_windows_is_closed_with_the_last_one() {
        use crate::files::code_buffer::CodeBuffer;
        use crate::files::diff::DiffMode;
        use crate::ui::viewer::diff::DiffView;
        use crate::ui::viewer::{EditorWindow, TabView};

        let path = PathBuf::from("a.rs");
        let open = |text: &CodeBuffer| {
            let mut view = FileView::new(path.clone(), "a.rs".into(), 1);
            view.buffer = Some(text.share());
            view
        };
        let mut text = CodeBuffer::from_str_with_meta("one\n", None);
        text.insert_text("typed");

        fn find(mgr: &mut TabManager<()>, id: TabId) -> &mut Tab<()> {
            mgr.tabs_mut().iter_mut().find(|t| t.id == id).unwrap()
        }

        let mut mgr = TabManager::<()>::new();
        let diff = make_tab(&mut mgr, "diff", None);
        let mut view = DiffView::new(
            path.clone(),
            ".".into(),
            "a.rs".into(),
            None,
            DiffMode::All,
            1,
        );
        view.set_editor(open(&text));
        find(&mut mgr, diff).view = TabView::Diff(Box::new(view));
        assert_eq!(mgr.unsaved_in_pane(diff), ["a.rs"], "closing it asks");
        assert_eq!(mgr.views_of(&path).count(), 1);

        // Also open in Files: nothing is lost, and its server keeps it.
        let files = make_tab(&mut mgr, "files", None);
        find(&mut mgr, files).view = TabView::File(Box::new(EditorWindow::single(open(&text))));
        assert_eq!(mgr.views_of(&path).count(), 2);
        assert!(mgr.unsaved_in_pane(diff).is_empty());
        assert!(mgr.unsaved_in_pane(files).is_empty());

        mgr.close(files);
        assert_eq!(mgr.views_of(&path).count(), 1);
        assert_eq!(mgr.unsaved_in_pane(diff), ["a.rs"]);
        // Saved, or without changes, it never asks.
        let view = mgr.views_of(&path).next().unwrap();
        view.buffer = Some(CodeBuffer::from_str_with_meta("one\n", None));
        assert!(mgr.unsaved_in_pane(diff).is_empty());
    }
}
