//! The app side of the saved session (SPEC 14): the UI thread describes the
//! window, the layout and the tabs as a small [`SessionMeta`] and sends it
//! to the `session-store` thread when something may have changed. It never
//! serializes nor writes.

use std::time::{Duration, Instant};

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, WindowAttributes};

use super::App;
use crate::event::TabId;
use crate::extensions::ExtensionId;
use crate::restore::model::{
    self, ExpandedDirs, LayoutSnapshot, MAX_EXPANDED_PER_ROOT, MAX_EXPANDED_ROOTS, SessionFile,
    ViewSnapshot, WindowSnapshot,
};
use crate::restore::prelude::Prelude;
use crate::restore::store::{BlockMeta, SessionMeta, StoreLimits, StoreRequest, TabMeta};
use crate::restore::window::{MonitorInfo, place};
use crate::session::{Launch, TermSession};
use crate::shell::detect::RealSystem;
use crate::shell::profiles::{Profile, imported_alias, resolve_saved};
use crate::shell::record::{AbsLine, CommandRecord};
use crate::tabs::Tab;
use crate::ui::viewer::{DiffView, EditorWindow, FileView, TabView};

/// The grid line of `abs` when `lines_to_history` lines entered the
/// history (negative in the scrollback).
pub(super) fn grid_line(abs: AbsLine, lines_to_history: u64) -> alacritty_terminal::index::Line {
    let line = abs.0 as i64 - lines_to_history as i64;
    alacritty_terminal::index::Line(line.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// Most frequent metadata update: dragging the window or typing sends one
/// every 250 ms at most.
const META_THROTTLE: Duration = Duration::from_millis(250);

/// What a restored tab keeps from the saved session until its shell is
/// running (it is spawned on `tab-spawn`).
pub(super) struct PendingRestore {
    /// Position in the saved order.
    pub order: usize,
    pub key: String,
    pub custom_title: Option<String>,
    pub osc_title: Option<String>,
    /// The file or diff it had open.
    pub view: Option<ViewSnapshot>,
    /// Its group's name (v0.17.0).
    pub group: Option<String>,
}

/// A saved tab ready to spawn.
pub(super) struct RestoreTab {
    pub profile: Profile,
    pub launch: Launch,
    pub pending: PendingRestore,
}

impl App {
    /// Something the session saves may have changed (a tab, a title, the
    /// window, the sidebar…); the metadata is rebuilt and sent soon.
    pub(super) fn mark_session_dirty(&mut self) {
        if self.session_store.is_some() {
            self.session_meta_dirty = true;
        }
    }

    /// Sends the metadata if it is dirty and the throttle allows it;
    /// otherwise returns when to try again.
    pub(super) fn flush_session_meta(&mut self, now: Instant) -> Option<Instant> {
        if !self.session_meta_dirty {
            return None;
        }
        if let Some(sent) = self.session_meta_sent_at {
            let due = sent + META_THROTTLE;
            if now < due {
                return Some(due);
            }
        }
        // No window or tabs yet (startup): wait for them.
        let meta = self.session_meta(false)?;
        let store = self.session_store.as_ref()?;
        store.send(StoreRequest::Meta(Box::new(meta)));
        self.session_meta_dirty = false;
        self.session_meta_sent_at = Some(now);
        None
    }

    /// «Clear Saved Session» (SPEC 14): the `session-store` thread deletes
    /// `session.json`, `session.corrupt.json` and `session/`, and answers
    /// `SessionCleared`.
    pub(super) fn clear_saved_session(&mut self) {
        match &self.session_store {
            Some(store) => {
                store.send(StoreRequest::Clear);
                // A change already pending would save it all again.
                self.session_meta_dirty = false;
            }
            None => self.push_toast(
                crate::ui::toast::ToastKind::Info,
                "Another xlr8 window owns the saved session; clear it from there.".to_owned(),
            ),
        }
    }

    /// Tells the store that `tab` is gone (its `.ansi` goes at the next save).
    pub(super) fn session_tab_closed(&mut self, tab: crate::event::TabId) {
        if let Some(store) = &self.session_store {
            store.send(StoreRequest::TabClosed { tab });
        }
        self.mark_session_dirty();
    }

    /// The saved window's monitor, position, size, maximized and full
    /// screen state applied to `attrs`.
    pub(super) fn restored_window_attrs(
        &self,
        event_loop: &ActiveEventLoop,
        mut attrs: WindowAttributes,
    ) -> WindowAttributes {
        let Some(saved) = self.restored_session.as_ref().map(|f| &f.window) else {
            return attrs;
        };
        let monitors: Vec<_> = event_loop.available_monitors().collect();
        let infos: Vec<MonitorInfo> = monitors
            .iter()
            .map(|m| MonitorInfo {
                name: m.name(),
                position: (m.position().x, m.position().y),
                size: (m.size().width, m.size().height),
                scale_factor: m.scale_factor(),
            })
            .collect();
        let primary = event_loop
            .primary_monitor()
            .and_then(|p| monitors.iter().position(|m| *m == p));
        let placement = place(saved, &infos, primary);
        if let Some((w, h)) = placement.size {
            attrs = attrs.with_inner_size(PhysicalSize::new(w, h));
        }
        if let Some((x, y)) = placement.position {
            attrs = attrs.with_position(PhysicalPosition::new(x, y));
        }
        if saved.maximized {
            attrs = attrs.with_maximized(true);
        }
        if saved.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        attrs
    }

    /// The saved tabs, in order, with their profiles resolved (the default
    /// one, with a warning, when it no longer exists) and their shells set
    /// to start in their saved folder (the profile's when it is gone).
    pub(super) fn restore_plan(
        &self,
        file: &SessionFile,
        warnings: &mut Vec<String>,
    ) -> Vec<RestoreTab> {
        let session_dir = match self.bench.as_ref().and_then(|b| b.session.as_ref()) {
            Some(bench) => Some(bench.session_dir()),
            None => self.data_dir.as_ref().map(|d| d.join("session")),
        };
        let names: Vec<&str> = file.tabs.iter().map(|t| t.profile.as_str()).collect();
        let ssh_on = self.extension_on(ExtensionId::Ssh);
        let profiles = resolve_saved(&names, &self.settings.config, ssh_on);
        let mut missing = Vec::new();
        let plan = file
            .tabs
            .iter()
            .zip(profiles)
            .enumerate()
            .map(|(order, (saved, profile))| {
                // An SSH tab is never restored as a local shell (SPEC 36).
                let ssh = saved.remote_cwd.is_some();
                let mut profile = profile.unwrap_or_else(|| {
                    if ssh {
                        // Off, `~/.ssh/config` was not read.
                        let alias = imported_alias(&saved.profile).filter(|_| !ssh_on);
                        return missing_host(&saved.profile, alias.unwrap_or_default());
                    }
                    if !missing.contains(&saved.profile) {
                        missing.push(saved.profile.clone());
                    }
                    self.default_profile()
                });
                // Its folder is on the host; nothing is launched until the
                // user reconnects.
                if let Some(target) = &mut profile.ssh
                    && let Some(cwd) = saved.remote_cwd.as_ref().filter(|c| !c.is_empty())
                {
                    target.remote_cwd = Some(cwd.clone());
                }
                let mut note = None;
                let start_dir = match &saved.cwd {
                    Some(cwd) if cwd.is_dir() => Some(cwd.clone()),
                    Some(cwd) => {
                        log::info!(
                            "session: {} no longer exists; tab starts in the profile's folder",
                            cwd.display()
                        );
                        let dir = profile.start_dir(&RealSystem);
                        note = Some(format!(
                            "folder not found, started in {}",
                            dir.as_deref().map_or_else(
                                || "the home folder".to_owned(),
                                |d| d.display().to_string()
                            )
                        ));
                        dir
                    }
                    None => profile.start_dir(&RealSystem),
                };
                let mut launch = self.launch_in(&profile, start_dir);
                launch.disconnected = profile.ssh.is_some();
                launch.prelude = Some(Prelude {
                    ansi: session_dir
                        .as_deref()
                        .filter(|_| saved.output_lines > 0)
                        .and_then(|dir| saved.ansi_file(dir)),
                    text: None,
                    blocks: saved.blocks.clone(),
                    clean_shutdown: file.clean_shutdown,
                    saved_at: file.saved_at,
                    note,
                });
                let key = if model::is_valid_key(&saved.key) {
                    saved.key.to_ascii_lowercase()
                } else {
                    model::new_key()
                };
                RestoreTab {
                    profile,
                    launch,
                    pending: PendingRestore {
                        order,
                        key,
                        custom_title: saved.custom_title.clone(),
                        osc_title: saved.osc_title.clone(),
                        view: saved.view.clone(),
                        group: saved.group.clone(),
                    },
                }
            })
            .collect();
        for name in missing {
            warnings.push(format!(
                "Profile \"{name}\" no longer exists; its tabs were restored with the default profile."
            ));
        }
        plan
    }

    /// Spawns a restored tab on `tab-spawn`; it is placed in its saved
    /// position when ready, without becoming active.
    pub(super) fn spawn_restored(&mut self, restore: RestoreTab) {
        let id = self.tabs.allocate_id();
        self.pending_restore.insert(id, restore.pending);
        let mut launch = restore.launch;
        launch.ports = self.port_scanner(id);
        TermSession::spawn_async(
            id,
            restore.profile,
            launch,
            self.current_term_size(),
            self.proxy.clone(),
            self.settings.config.clone(),
        );
    }

    /// Gives `tab` what it had in the saved session.
    pub(super) fn apply_restore(&mut self, tab: &mut Tab, pending: &PendingRestore) {
        tab.key.clone_from(&pending.key);
        tab.custom_title.clone_from(&pending.custom_title);
        tab.osc_title.clone_from(&pending.osc_title);
        if let Some(name) = &pending.group {
            tab.group = self.group_named(name);
        }
        self.restore_order.insert(tab.id, pending.order);
    }

    /// The saved state of `id` if it is a restored tab still spawning.
    pub(super) fn take_pending_restore(&mut self, id: TabId) -> Option<PendingRestore> {
        self.pending_restore.remove(&id)
    }

    /// A restored tab finished spawning: it goes after the restored tabs
    /// that come before it, and the active tab stays.
    pub(super) fn place_restored_tab(&mut self, mut tab: Tab, pending: &PendingRestore) {
        self.apply_restore(&mut tab, pending);
        let index = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| {
                self.restore_order
                    .get(&t.id)
                    .is_some_and(|&order| order < pending.order)
            })
            .count();
        let id = tab.id;
        self.tabs.insert_at(index, tab);
        if let Some(view) = &pending.view {
            self.restore_view(id, view);
        }
        self.apply_saved_mosaic();
        self.mark_session_dirty();
    }

    /// Reopens the saved file(s) or diff of tab `id` at their saved lines.
    /// Files that no longer exist are skipped; if none exist, the tab stays
    /// on its terminal (logged only).
    pub(super) fn restore_view(&mut self, id: TabId, view: &ViewSnapshot) {
        let restored = match view {
            ViewSnapshot::File {
                path,
                top_line,
                tabs,
                active_tab,
            } => {
                let entries: Vec<(&std::path::Path, u32)> = if tabs.is_empty() {
                    vec![(path.as_path(), *top_line)]
                } else {
                    tabs.iter()
                        .map(|t| (t.path.as_path(), t.top_line))
                        .collect()
                };
                let mut open_tabs = Vec::new();
                let mut restored_active = 0usize;
                for (i, (p, line)) in entries.into_iter().enumerate() {
                    if !p.is_file() {
                        log::info!(
                            "session: {} no longer exists; its view was not reopened",
                            p.display()
                        );
                        continue;
                    }
                    if i == *active_tab {
                        restored_active = open_tabs.len();
                    }
                    let relative = self.viewer_relative(p);
                    let request = self.request_file(p.to_path_buf(), false);
                    let mut file = FileView::new(p.to_path_buf(), relative, request);
                    file.scroll_line = line as f32;
                    open_tabs.push(file);
                }
                let mut iter = open_tabs.into_iter();
                let Some(first) = iter.next() else {
                    return;
                };
                let mut ed = EditorWindow::single(first);
                ed.tabs.extend(iter);
                ed.active = restored_active.min(ed.tabs.len().saturating_sub(1));
                TabView::File(Box::new(ed))
            }
            ViewSnapshot::Diff {
                path,
                mode,
                top_row,
            } => {
                if !path.is_file() {
                    log::info!(
                        "session: {} no longer exists; its view was not reopened",
                        path.display()
                    );
                    return;
                }
                let Some(root) = path
                    .ancestors()
                    .skip(1)
                    .find(|dir| dir.join(".git").exists())
                else {
                    log::info!(
                        "session: {} is no longer in a git repository; its diff was not reopened",
                        path.display()
                    );
                    return;
                };
                let rel = crate::files::tree::relative_parts(path, root)
                    .unwrap_or_default()
                    .join("/");
                let mut diff = DiffView::new(path.clone(), root.to_path_buf(), rel, None, *mode, 0);
                diff.set_scroll(*top_row as f32);
                TabView::Diff(Box::new(diff))
            }
        };
        let is_diff = matches!(restored, TabView::Diff(_));
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        tab.view = restored;
        if is_diff && let Some(i) = self.tabs.index_of(id) {
            self.request_diff_at(i, false);
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// The tree's folders are about to be replaced (a new root): they are
    /// remembered for the next time that root shows, and saved.
    pub(super) fn remember_expanded(&mut self) {
        let Some(mut current) = self.current_expanded() else {
            return;
        };
        // Folders still waiting for their parent's listing count too.
        for rel in self.pending_expand.drain(..) {
            if !current.dirs.contains(&rel) {
                current.dirs.push(rel);
            }
        }
        self.expanded_roots.retain(|e| e.root != current.root);
        if !current.dirs.is_empty() {
            self.expanded_roots.insert(0, current);
            self.expanded_roots.truncate(MAX_EXPANDED_ROOTS);
        }
    }

    /// A new root shows: its remembered folders expand as their parents
    /// get listed.
    pub(super) fn start_pending_expand(&mut self) {
        let root = self.sidebar.files.tree.as_ref().map(|t| t.root.clone());
        self.pending_expand = root
            .and_then(|root| self.expanded_roots.iter().find(|e| e.root == root))
            .map(|e| e.dirs.clone())
            .unwrap_or_default();
    }

    /// A folder was listed: expands the remembered folders that are in
    /// the tree now (each expansion lists its folder in turn).
    pub(super) fn expand_pending(&mut self) {
        if self.pending_expand.is_empty() {
            return;
        }
        loop {
            let Some(tree) = self.sidebar.files.tree.as_ref() else {
                return;
            };
            let root = tree.root.clone();
            let mut found = Vec::new();
            self.pending_expand.retain(|rel| {
                let path = rel.split('/').fold(root.clone(), |p, part| p.join(part));
                match tree.find(&path) {
                    Some(node) => {
                        found.push(node);
                        false
                    }
                    None => true,
                }
            });
            if found.is_empty() {
                break;
            }
            for node in found {
                let command = self.sidebar.files.expand(node);
                self.run_tree_command(command);
            }
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// The expanded folders of the tree showing now, oldest first.
    fn current_expanded(&self) -> Option<ExpandedDirs> {
        let files = &self.sidebar.files;
        let tree = files.tree.as_ref()?;
        let mut dirs: Vec<String> = files
            .expand_order
            .iter()
            .filter(|id| files.expanded.contains(id))
            .filter_map(|&id| {
                let path = tree.path(id);
                let rel = path.strip_prefix(&tree.root).ok()?;
                let parts: Vec<_> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect();
                (!parts.is_empty()).then(|| parts.join("/"))
            })
            .collect();
        // The most recently expanded are kept.
        let skip = dirs.len().saturating_sub(MAX_EXPANDED_PER_ROOT);
        dirs.drain(..skip);
        Some(ExpandedDirs {
            root: tree.root.clone(),
            dirs,
        })
    }

    /// A restored tab could not start.
    pub(super) fn restored_tab_failed(&mut self, id: TabId) {
        self.pending_restore.remove(&id);
        self.apply_saved_mosaic();
    }

    #[cfg(not(feature = "sql"))]
    fn sql_snapshot(&self) -> Vec<crate::restore::model::SqlWindowSnapshot> {
        Vec::new()
    }

    #[cfg(not(feature = "sql"))]
    pub(super) fn sql_saved_windows(
        &mut self,
        windows: &[crate::restore::model::SqlWindowSnapshot],
    ) {
        if !windows.is_empty() {
            log::info!(
                "session: built without SQL; {} query windows skipped",
                windows.len()
            );
        }
    }

    /// The metadata to save; `allow_empty` for the final save after the
    /// last tab closed.
    pub(super) fn session_meta(&self, allow_empty: bool) -> Option<SessionMeta> {
        let window = self.window.as_ref()?;
        if self.tabs.is_empty() && !allow_empty {
            return None;
        }
        let size = window.inner_size();
        let window = WindowSnapshot {
            monitor: window.current_monitor().and_then(|m| m.name()),
            position: window.outer_position().ok().map(|p| (p.x, p.y)),
            size: (size.width, size.height),
            scale_factor: window.scale_factor(),
            maximized: window.is_maximized(),
            fullscreen: window.fullscreen().is_some(),
        };
        // File and diff windows are not saved (v0.17.0).
        let tabs = self
            .tabs
            .tabs()
            .iter()
            .filter(|tab| !tab.is_viewer())
            .map(|tab| {
                let group = self.group_name(tab.group).map(str::to_owned);
                tab_meta(tab, &self.closing_records, group)
            })
            .collect();
        let active_tab = self
            .tabs
            .tabs()
            .iter()
            .filter(|tab| !tab.is_viewer())
            .position(|tab| Some(tab.id) == self.tabs.active_id())
            .unwrap_or(0);
        let session = &self.settings.config.session;
        Some(SessionMeta {
            sql_windows: self.sql_snapshot(),
            window,
            layout: self.layout_snapshot(),
            active_tab,
            tabs,
            limits: StoreLimits {
                max_lines_per_tab: session.max_lines_per_tab as usize,
                max_save_delay: Duration::from_secs(session.max_save_delay_secs.into()),
            },
        })
    }

    /// How each group is arranged, by the group's name and the windows' keys.
    fn mosaic_snapshot(&self) -> Vec<crate::restore::model::GroupLayoutSnapshot> {
        let key = |id: TabId| {
            self.tabs
                .get(id)
                .filter(|t| !t.is_viewer())
                .map(|t| t.key.clone())
        };
        let mut layouts: Vec<_> = self.mosaic.layouts.iter().collect();
        layouts.sort_by_key(|(group, _)| **group);
        layouts
            .into_iter()
            .filter_map(|(group, layout)| {
                crate::restore::mosaic::snapshot(self.group_name(*group)?, layout, &key)
            })
            .collect()
    }

    /// Puts the saved arrangement of each group back, once every restored
    /// terminal has been placed (or failed).
    pub(super) fn apply_saved_mosaic(&mut self) {
        if !self.pending_restore.is_empty() || self.saved_mosaic.is_empty() {
            return;
        }
        let saved = std::mem::take(&mut self.saved_mosaic);
        for entry in saved {
            let Some(group) = self
                .groups
                .iter()
                .find(|g| g.name == entry.group)
                .map(|g| g.id)
            else {
                continue;
            };
            let windows: std::collections::HashMap<String, TabId> = self
                .tabs
                .tabs()
                .iter()
                .filter(|t| t.group == group && !t.is_viewer())
                .map(|t| (t.key.clone(), t.id))
                .collect();
            if let Some(layout) = crate::restore::mosaic::restore(&entry.layout, &windows) {
                self.mosaic.layouts.insert(group, layout);
            }
        }
        self.relayout();
    }

    fn layout_snapshot(&self) -> LayoutSnapshot {
        // The tree showing now first, then the other remembered roots.
        let current = self.current_expanded().map(|mut e| {
            for rel in &self.pending_expand {
                if !e.dirs.contains(rel) {
                    e.dirs.push(rel.clone());
                }
            }
            e
        });
        let current_root = current.as_ref().map(|e| e.root.clone());
        let expanded = current
            .into_iter()
            .filter(|e| !e.dirs.is_empty())
            .chain(
                self.expanded_roots
                    .iter()
                    .filter(|e| Some(&e.root) != current_root.as_ref())
                    .cloned(),
            )
            .take(MAX_EXPANDED_ROOTS)
            .collect();
        LayoutSnapshot {
            sidebar_open: self
                .dock
                .is_open(crate::ui::sidebar::SidebarSection::Sessions),
            sidebar_width: self
                .dock
                .width(crate::ui::sidebar::SidebarSection::Sessions),
            dock: Some(self.dock.clone()),
            sidebar_section: self.sidebar.section,
            project_folded: self.sidebar.project.folded,
            expanded,
            explorer_mode: self.explorer_mode,
            explorer_float: self.explorer_float,
            explorer_float_open: self.explorer_float_open,
            browser: crate::restore::model::BrowserSnapshot {
                open: self.browser.open,
                mode: self.browser.mode,
                dock_width: self.browser.dock_width,
                float_rect: self.browser.float_rect,
                url: self.browser.page.url.clone(),
                device: self.browser.device,
                zoom: self.browser.zoom,
            },
            mosaic: self.mosaic_snapshot(),
        }
    }
}

fn tab_meta(
    tab: &crate::tabs::Tab,
    closing: &std::collections::HashSet<(TabId, u64)>,
    group: Option<String>,
) -> TabMeta {
    let view = match &tab.view {
        // Endpoint windows are never saved (and viewer tabs are filtered out).
        TabView::Terminal | TabView::Api(_) => None,
        // Kept in `sql_windows` (SPEC 37).
        #[cfg(feature = "sql")]
        TabView::Sql(_) => None,
        // The Git Output window has no file to reopen.
        TabView::File(ed) if ed.is_git_output() => None,
        TabView::File(ed) => ed.active_view().map(|active| {
            let tabs: Vec<crate::restore::model::EditorTabSnapshot> = ed
                .tabs
                .iter()
                .filter(|v| v.git_output.is_none())
                .map(|v| crate::restore::model::EditorTabSnapshot {
                    path: v.path.clone(),
                    top_line: v.line_at_scroll(v.scroll_line) as u32,
                })
                .collect();
            ViewSnapshot::File {
                path: active.path.clone(),
                top_line: active.line_at_scroll(active.scroll_line) as u32,
                tabs,
                active_tab: ed.active,
            }
        }),
        TabView::Diff(view) => Some(ViewSnapshot::Diff {
            path: view.path.clone(),
            mode: view.mode,
            top_row: view.scroll().max(0.0) as u32,
        }),
    };
    let blocks = {
        let log = tab
            .session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        log.records()
            .iter()
            .filter(|r| !log.is_evicted(r.lines.prompt))
            .map(|r| {
                let mut block = block_meta(r);
                // Running when the close began and stopped since: cancelled
                // by the close, whatever its exit code (`ping` exits 0 after
                // Ctrl+C on Unix).
                if r.state != crate::shell::record::CommandState::Running
                    && closing.contains(&(tab.id, r.id))
                {
                    block.state = crate::shell::record::CommandState::Interrupted;
                    block.interrupted_on_close = true;
                }
                block
            })
            .collect()
    };
    TabMeta {
        tab: tab.id,
        key: tab.key.clone(),
        profile: tab.profile.name.clone(),
        custom_title: tab.custom_title.clone(),
        osc_title: tab.osc_title.clone(),
        cwd: tab.cwd.clone(),
        // A restored tab that never reconnected keeps the folder it had.
        remote_cwd: tab.profile.ssh.as_ref().map(|target| {
            tab.session
                .remote_cwd()
                .map(|cwd| cwd.path)
                .or_else(|| target.remote_cwd.clone())
                .unwrap_or_default()
        }),
        view,
        blocks,
        group,
    }
}

/// The profile of a restored SSH tab whose profile was not found: without a
/// `host`, its bar says so and offers nothing.
fn missing_host(name: &str, host: &str) -> Profile {
    Profile {
        ssh: Some(Box::new(crate::ssh::SshTarget {
            host: host.to_owned(),
            ..Default::default()
        })),
        detected: false,
        ..Profile::detected(name, std::path::PathBuf::from("ssh"))
    }
}

fn block_meta(record: &CommandRecord) -> BlockMeta {
    BlockMeta {
        command: record.command.clone(),
        cwd: record.cwd.clone(),
        started_at: record.started_at,
        finished_at: record.finished_at,
        duration_ms: record.duration.map(|d| d.as_millis() as u64),
        exit_code: record.exit_code,
        state: record.state,
        interrupted_on_close: false,
        prompt: record.lines.prompt,
        output: record.lines.output,
        end: record.lines.end,
    }
}
