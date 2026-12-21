//! Terminals as sessions (v0.17.0): reopening the last closed terminal
//! with its profile, folder and output, spawning a terminal at a given
//! place in the list, and the sessions' context menu (rename, duplicate,
//! restart, move, close).

use std::path::PathBuf;
use std::time::SystemTime;

use winit::event_loop::ActiveEventLoop;

use super::App;
use super::files_ui::{FileMenu, FileMenuAction, MenuReturnFocus};
use crate::clipboard::ClipboardKind;
use crate::event::{TabId, UserEvent};
use crate::restore::prelude::Prelude;
use crate::session::TermSession;
use crate::shell::profiles::Profile;
use crate::tabs::Tab;
use crate::ui::anim::AnimKey;
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::toast::ToastKind;

/// Closed terminals kept for «Reopen Closed Terminal».
const CLOSED_KEPT: usize = 10;
/// Lines of output kept per closed terminal.
const CLOSED_LINES: usize = 2_000;

/// A terminal that was closed: what reopening it brings back.
pub(super) struct ClosedTab {
    pub profile: Profile,
    pub cwd: Option<PathBuf>,
    pub custom_title: Option<String>,
    /// Its output in the `.ansi` format.
    pub text: String,
    /// Where it was in the list.
    pub index: usize,
    /// Its group's name.
    pub group: Option<String>,
}

/// Where a terminal being spawned goes when it is ready.
pub(super) struct SpawnSlot {
    pub index: usize,
    pub custom_title: Option<String>,
}

/// What an item of a session's context menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionAction {
    Rename,
    Duplicate,
    Restart,
    MoveUp,
    MoveDown,
    CopyPath,
    OpenFolder,
    Close,
    CloseOthers,
    /// The group's windows by hand (SPEC 35).
    SplitRight,
    SplitDown,
    ResetLayout,
    /// A group's menu: a new terminal in the group.
    NewInGroup,
    /// A group's menu: every window of the group.
    CloseGroup,
}

impl App {
    /// Keeps what reopening `tab` (at `index`) needs: its profile, folder,
    /// name and output (the main screen, up to [`CLOSED_LINES`] lines).
    pub(super) fn remember_closed(&mut self, tab: &Tab, index: usize) {
        if tab.is_viewer() {
            return;
        }
        let text = {
            let term = tab.session.term().lock();
            crate::restore::snapshot::term_text(&term, CLOSED_LINES)
        };
        self.closed_tabs.push(ClosedTab {
            profile: tab.relaunch_profile(),
            cwd: tab.cwd.clone(),
            custom_title: tab.custom_title.clone(),
            text,
            index,
            group: self.group_name(tab.group).map(str::to_owned),
        });
        if self.closed_tabs.len() > CLOSED_KEPT {
            self.closed_tabs.remove(0);
        }
    }

    /// `reopen_closed_tab`: the last closed terminal again, at its place,
    /// with its output above a new prompt (its program is not restarted).
    pub(super) fn reopen_closed_tab(&mut self) {
        let Some(closed) = self.closed_tabs.pop() else {
            self.push_toast(ToastKind::Info, "No closed terminal to reopen".to_owned());
            return;
        };
        if let Some(name) = &closed.group {
            self.next_spawn_group = Some(self.group_named(name));
        }
        let start_dir = closed.cwd.filter(|d| d.is_dir());
        let mut launch = self.launch_in(&closed.profile, start_dir);
        if !closed.text.is_empty() {
            launch.prelude = Some(Prelude {
                ansi: None,
                text: Some(closed.text),
                blocks: Vec::new(),
                clean_shutdown: true,
                saved_at: SystemTime::now(),
                note: None,
            });
        }
        self.spawn_launch_at(
            closed.profile,
            launch,
            SpawnSlot {
                index: closed.index,
                custom_title: closed.custom_title,
            },
        );
    }

    /// Spawns `profile` in `cwd` (its own folder when `None`); it goes at
    /// `slot` when ready and becomes the active terminal.
    pub(super) fn spawn_tab_at(
        &mut self,
        profile: Profile,
        cwd: Option<PathBuf>,
        slot: SpawnSlot,
    ) -> TabId {
        let start_dir = cwd
            .filter(|d| d.is_dir())
            .or_else(|| profile.start_dir(&crate::shell::detect::RealSystem));
        let launch = self.launch_in(&profile, start_dir);
        self.spawn_launch_at(profile, launch, slot)
    }

    pub(super) fn spawn_launch_at(
        &mut self,
        profile: Profile,
        mut launch: crate::session::Launch,
        slot: SpawnSlot,
    ) -> TabId {
        let id = self.tabs.allocate_id();
        if let Some(command) = self.next_spawn_command.take() {
            self.spawn_commands.insert(id, command);
        }
        launch.ports = self.port_scanner(id);
        self.spawn_slots.insert(id, slot);
        let group = self
            .next_spawn_group
            .take()
            .unwrap_or_else(|| self.current_group());
        self.spawn_groups.insert(id, group);
        TermSession::spawn_async(
            id,
            profile,
            launch,
            self.current_term_size(),
            self.proxy.clone(),
            self.settings.config.clone(),
        );
        id
    }

    /// A spawned terminal that has a [`SpawnSlot`]: placed there, active.
    pub(super) fn place_spawned(&mut self, mut tab: Tab) -> Option<Tab> {
        let Some(slot) = self.spawn_slots.remove(&tab.id) else {
            return Some(tab);
        };
        tab.custom_title = slot.custom_title;
        let id = tab.id;
        self.tabs.insert_at(slot.index, tab);
        self.tabs.activate_id(id);
        self.on_active_tab_changed();
        self.mark_session_dirty();
        None
    }

    /// The context menu of the session `id` (a row of the Sessions panel or
    /// a top tab), at `anchor`.
    pub(super) fn open_session_menu(&mut self, id: TabId, anchor: Rect) {
        let Some(index) = self.tabs.index_of(id) else {
            return;
        };
        let count = self.tabs.len();
        let has_cwd = self.tabs.get(id).is_some_and(|t| t.cwd.is_some());
        let item =
            |label: &str, icon, action| MenuItem::new(label, icon, FileMenuAction::Session(action));
        let mut items = vec![
            item("Rename", Some(Icon::Pencil), SessionAction::Rename),
            item("Duplicate", Some(Icon::Plus), SessionAction::Duplicate),
            item("Restart", Some(Icon::RotateCw), SessionAction::Restart),
            item("Split Right", Some(Icon::Split), SessionAction::SplitRight).group(),
            item("Split Down", Some(Icon::Split), SessionAction::SplitDown),
            item(
                "Reset to Automatic Layout",
                Some(Icon::Merge),
                SessionAction::ResetLayout,
            ),
        ];
        let mut moves = Vec::new();
        if index > 0 {
            moves.push(item("Move up", Some(Icon::ArrowUp), SessionAction::MoveUp));
        }
        if index + 1 < count {
            moves.push(item(
                "Move down",
                Some(Icon::ArrowDown),
                SessionAction::MoveDown,
            ));
        }
        for (i, m) in moves.into_iter().enumerate() {
            items.push(if i == 0 { m.group() } else { m });
        }
        if has_cwd {
            items.push(item("Copy path", Some(Icon::Copy), SessionAction::CopyPath).group());
            items.push(item(
                "Open folder",
                Some(Icon::FolderOpen),
                SessionAction::OpenFolder,
            ));
        }
        items.push(
            item("Close", Some(Icon::Close), SessionAction::Close)
                .group()
                .danger(),
        );
        if count > 1 {
            let others = item(
                "Close others",
                Some(Icon::Close),
                SessionAction::CloseOthers,
            );
            items.push(others.danger());
        }
        let path = self
            .tabs
            .get(id)
            .and_then(|t| t.cwd.clone())
            .unwrap_or_default();
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            relative: path.display().to_string(),
            path,
            is_dir: true,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: None,
            editors: Vec::new(),
            tab: Some(id),
            link: None,
        });
    }

    /// A window of the Sessions panel was pressed: it gets the focus, on its
    /// file `file` (v1.10.0).
    pub(super) fn show_session_window(&mut self, id: TabId, file: usize) {
        self.focus_pane(id);
        if let Some(editor) = self.tabs.get_mut(id).and_then(|t| t.view.editor_mut())
            && editor.activate(file)
        {
            self.ui_state.anims.remove(AnimKey::ViewerScroll(id.0));
        }
        self.relayout();
        self.schedule_redraw();
    }

    /// Its close button: the file, or the whole window when it has no files.
    pub(super) fn close_session_window(
        &mut self,
        id: TabId,
        file: usize,
        event_loop: &ActiveEventLoop,
    ) {
        let files = self.tabs.get(id).and_then(|t| t.view.editor());
        if files.is_some_and(|editor| !editor.is_git_output()) {
            self.editor_tab_close(id, file);
        } else {
            self.request_close_tab(id, event_loop);
        }
    }

    /// The context menu of a group's header in the Sessions list.
    pub(super) fn open_group_menu(&mut self, group: u64, anchor: Rect) {
        let Some(id) = self
            .tabs
            .tabs()
            .iter()
            .find(|t| t.group == group)
            .map(|t| t.id)
        else {
            return;
        };
        let items = vec![
            MenuItem::new(
                "New terminal",
                Some(Icon::Plus),
                FileMenuAction::Session(SessionAction::NewInGroup),
            ),
            MenuItem::new(
                "Close group",
                Some(Icon::Close),
                FileMenuAction::Session(SessionAction::CloseGroup),
            )
            .group()
            .danger(),
        ];
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: PathBuf::new(),
            relative: String::new(),
            is_dir: true,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: None,
            editors: Vec::new(),
            tab: Some(id),
            link: None,
        });
    }

    /// Runs `action` of a session's context menu on `id`.
    pub(super) fn run_session_action(&mut self, id: TabId, action: SessionAction) {
        let Some(index) = self.tabs.index_of(id) else {
            return;
        };
        match action {
            SessionAction::Rename => self.start_rename_tab(id),
            SessionAction::Duplicate => {
                if let Some(tab) = self.tabs.get(id) {
                    let (profile, cwd) = (tab.relaunch_profile(), tab.cwd.clone());
                    self.next_spawn_group = Some(tab.group);
                    let slot = SpawnSlot {
                        index: index + 1,
                        custom_title: None,
                    };
                    self.spawn_tab_at(profile, cwd, slot);
                }
            }
            SessionAction::Restart => {
                if let Some(tab) = self.tabs.get(id) {
                    let (profile, cwd) = (tab.relaunch_profile(), tab.cwd.clone());
                    self.next_spawn_group = Some(tab.group);
                    let slot = SpawnSlot {
                        index,
                        custom_title: tab.custom_title.clone(),
                    };
                    self.pending_closes.push(id);
                    self.spawn_tab_at(profile, cwd, slot);
                }
            }
            SessionAction::MoveUp => {
                if index > 0 && self.tabs.reorder(index, index - 1) {
                    self.mark_session_dirty();
                }
            }
            SessionAction::MoveDown => {
                if self.tabs.reorder(index, index + 1) {
                    self.mark_session_dirty();
                }
            }
            SessionAction::CopyPath => {
                if let Some(cwd) = self.tabs.get(id).and_then(|t| t.cwd.clone()) {
                    self.clipboard
                        .store(ClipboardKind::Clipboard, cwd.display().to_string());
                }
            }
            SessionAction::OpenFolder => {
                if let Some(cwd) = self.tabs.get(id).and_then(|t| t.cwd.clone()) {
                    let proxy = self.proxy.clone();
                    crate::files::reveal::open_folder(cwd, move |message| {
                        let _ = proxy.send_event(UserEvent::Toast {
                            kind: ToastKind::Warning,
                            message,
                        });
                    });
                }
            }
            SessionAction::Close => self.pending_closes.push(id),
            SessionAction::NewInGroup => {
                if let Some(group) = self.tabs.get(id).map(|t| t.group) {
                    let profile = self.default_profile();
                    self.spawn_in_group(profile, group);
                }
            }
            SessionAction::CloseGroup => {
                if let Some(group) = self.tabs.get(id).map(|t| t.group) {
                    let all: Vec<TabId> = self
                        .tabs
                        .tabs()
                        .iter()
                        .filter(|t| t.group == group)
                        .map(|t| t.id)
                        .collect();
                    self.pending_closes.extend(all);
                }
            }
            SessionAction::CloseOthers => {
                let others: Vec<TabId> = self
                    .tabs
                    .tabs()
                    .iter()
                    .map(|t| t.id)
                    .filter(|&t| t != id)
                    .collect();
                self.pending_closes.extend(others);
            }
            SessionAction::SplitRight | SessionAction::SplitDown => {
                self.focus_pane(id);
                let axis = if action == SessionAction::SplitRight {
                    crate::ui::split::SplitAxis::Horizontal
                } else {
                    crate::ui::split::SplitAxis::Vertical
                };
                self.split_window(axis);
            }
            SessionAction::ResetLayout => {
                self.focus_pane(id);
                self.reset_layout();
            }
        }
        self.schedule_redraw();
    }
}
