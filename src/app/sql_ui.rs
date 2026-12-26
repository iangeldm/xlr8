//! The SQL client inside the app (SPEC 37): its state (created when the SQL
//! tab, a query window or the settings page opens, freed when all are gone),
//! the panel, the windows, menus, dialogs and the threads' events.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::extensions_ui::counted;
use super::{App, Prompt};
use crate::bindings::Action;
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::event::{TabId, UserEvent};
use crate::extensions::ExtensionId;
use crate::files::code_buffer::{CodeBuffer, CursorPos};
use crate::input::Mods;
use crate::input::mouse::MouseButton;
use crate::input::reach::Reach;
use crate::restore::model::SqlWindowSnapshot;
use crate::session::TermSession;
use crate::sql::engine::{SchemaPath, qualified};
use crate::sql::split;
use crate::sql::store::{self, SqlConnection, SqlTarget};
use crate::sql::{ConnWorker, RunJob, RunReport, Sink, SqlEvent, SqlState};
use crate::tabs::{Tab, TabKind};
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::settings::controls::EditOutcome;
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::sql::SqlCommand;
use crate::ui::sidebar::ToolsTab;
use crate::ui::sql::SqlWidget;
use crate::ui::sql::dialog::{PasswordDialog, Waiting};
use crate::ui::sql::panel::{
    ConnTree, ConnectionStatus, Group, Node, RowKey, RowKind, SqlPanel, TreeRow,
};
use crate::ui::sql::window::{ExportState, HistoryList, RunStatus, SqlWindow, Target, done_line};
use crate::ui::state::WidgetId;
use crate::ui::toast::ToastKind;
use crate::ui::viewer::TabView;
use crate::ui::widgets::ButtonKind;

/// Two presses of a tree row closer than this open the table.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// What a menu item of the client does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SqlMenuAction {
    NewQuery,
    Edit,
    Duplicate,
    Refresh,
    Disconnect,
    Delete,
    CopyName,
    Select(u16),
    Cut,
    Copy,
    Paste,
    SelectAll,
}

pub(super) struct SqlMenu {
    pub(super) menu: ContextMenu<SqlMenuAction>,
    /// The connection it is about.
    connection: Option<String>,
    /// The identifier **Copy name** copies.
    name: Option<String>,
    /// The window it opened from.
    window: Option<TabId>,
}

#[derive(Debug, Clone)]
pub(super) enum SqlConfirm {
    Delete(String),
    Unlock(TabId),
    Close(TabId),
}

/// The palette's commands of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteSql {
    NewQuery,
    NewConnection,
    Cancel,
}

/// What the client keeps between frames besides [`SqlState`].
#[derive(Default)]
pub(super) struct SqlUi {
    pub(super) state: Option<Box<SqlState>>,
    pub(super) menu_anchor: [f32; 2],
    /// The window a paste from its menu goes to.
    paste_tab: Option<TabId>,
    /// The client started the highlighter: it stops it too.
    owns_highlighter: bool,
    /// Query windows of the saved session, placed after the terminals.
    restore: Vec<SqlWindowSnapshot>,
}

fn primary(mods: Mods) -> bool {
    if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.ctrl()
    }
}

fn offset_of(buffer: &CodeBuffer, at: CursorPos) -> usize {
    buffer
        .lines
        .iter()
        .take(at.line)
        .map(|l| l.len() + 1)
        .sum::<usize>()
        + at.byte_col
}

fn position_of(buffer: &CodeBuffer, offset: usize) -> CursorPos {
    let mut rest = offset;
    for (line, text) in buffer.lines.iter().enumerate() {
        if rest <= text.len() || line + 1 == buffer.lines.len() {
            return CursorPos {
                line,
                byte_col: rest.min(text.len()),
            };
        }
        rest -= text.len() + 1;
    }
    CursorPos {
        line: 0,
        byte_col: 0,
    }
}

/// What **Run** sends: the selection's statements, or the one at the cursor;
/// all of them for **Run all**. Each with where it starts in the text.
pub(super) fn statements_to_run(buffer: &CodeBuffer, all: bool) -> Vec<(usize, String)> {
    let text = buffer.to_arc_text_and_line_starts().0;
    // The buffer's offsets are of its lines joined with `\n`.
    let text = text.replace("\r\n", "\n");
    let (base, part, ranges) = match buffer.selection() {
        _ if all => (0, text.as_str(), split::statements(&text)),
        Some((a, b)) => {
            let (a, b) = (offset_of(buffer, a), offset_of(buffer, b));
            let part = text.get(a..b.min(text.len())).unwrap_or_default();
            (a, part, split::statements(part))
        }
        None => {
            let cursor = offset_of(buffer, buffer.cursor);
            let found = split::statement_at(&text, cursor);
            (0, text.as_str(), found.into_iter().collect())
        }
    };
    ranges
        .into_iter()
        .map(|r| (base + r.start, part[r].to_owned()))
        .collect()
}

impl App {
    // -----------------------------------------------------------------------
    // Lifecycle

    fn sql_windows(&self) -> impl Iterator<Item = (TabId, &SqlWindow)> {
        self.tabs.tabs().iter().filter_map(|t| match &t.view {
            TabView::Sql(w) => Some((t.id, &**w)),
            _ => None,
        })
    }

    fn sql_window(&self, tab: TabId) -> Option<&SqlWindow> {
        match &self.tabs.get(tab)?.view {
            TabView::Sql(w) => Some(w),
            _ => None,
        }
    }

    fn sql_window_mut(&mut self, tab: TabId) -> Option<&mut SqlWindow> {
        match &mut self.tabs.get_mut(tab)?.view {
            TabView::Sql(w) => Some(w),
            _ => None,
        }
    }

    fn sql_tab_of(&self, key: u64) -> Option<TabId> {
        self.sql_windows()
            .find(|(_, w)| w.key == key)
            .map(|(id, _)| id)
    }

    fn sql_window_by_key(&mut self, key: u64) -> Option<&mut SqlWindow> {
        let tab = self.sql_tab_of(key)?;
        self.sql_window_mut(tab)
    }

    /// The active tab, when it is a query window.
    pub(super) fn sql_active(&self) -> Option<TabId> {
        let tab = self.tabs.active()?;
        matches!(tab.view, TabView::Sql(_)).then_some(tab.id)
    }

    /// Whether something of the client is on screen.
    fn sql_wanted(&self) -> bool {
        self.extension_on(ExtensionId::Sql)
            && ((self.tools_visible() && self.tools_tab == ToolsTab::Sql)
                || self.sql_windows().next().is_some()
                || self
                    .settings_ui
                    .as_ref()
                    .is_some_and(|s| s.page == SettingsPage::Sql))
    }

    /// What turning it off closes.
    pub(super) fn sql_work(&self) -> Vec<String> {
        let count = |what: fn(&SqlWindow) -> bool| self.sql_windows().filter(|w| what(w.1)).count();
        counted([
            (count(|_| true), "query window", "query windows"),
            (
                count(SqlWindow::cut_in_session),
                "of them over 256 KB: the rest of its text is lost",
                "of them over 256 KB: the rest of their text is lost",
            ),
            (
                count(SqlWindow::running),
                "query in progress",
                "queries in progress",
            ),
            (
                count(open_transaction),
                "open transaction, which is rolled back",
                "open transactions, which are rolled back",
            ),
            (
                count(|w| w.export.handle.is_some()),
                "export in progress",
                "exports in progress",
            ),
        ])
    }

    /// Turns the client off: its windows close and are kept for when it is
    /// on again. [`Self::sql_tick`] frees the rest.
    pub(super) fn sql_off(&mut self) {
        self.sql.restore = self.sql_snapshot();
        for tab in self.tabs.tabs_mut() {
            if let TabView::Sql(w) = &mut tab.view {
                // Their threads end; the window may wait for a terminal.
                w.worker = None;
                w.export = ExportState::default();
            }
        }
        self.close_windows_of(|view| matches!(view, TabView::Sql(_)));
        self.mark_session_dirty();
    }

    /// The client's state, created on first use.
    pub(super) fn sql_ensure(&mut self) -> bool {
        if self.sql.state.is_some() {
            return true;
        }
        if !self.extension_on(ExtensionId::Sql) {
            return false;
        }
        let Some(data) = self.data_dir.clone() else {
            return false;
        };
        // `--bench sql` keeps its connections with its data.
        let config = self
            .bench_sql_config_dir()
            .or_else(|| self.paths.as_ref().map(|p| p.config_dir.clone()));
        let Some(config) = config else {
            return false;
        };
        let proxy = self.proxy.clone();
        let sink: Sink = Arc::new(move |event| {
            let _ = proxy.send_event(UserEvent::Sql(Box::new(event)));
        });
        self.sql.owns_highlighter = self.highlight_worker.is_none();
        self.sql.state = Some(Box::new(SqlState::new(config, data, sink)));
        self.sidebar.sql = SqlPanel::default();
        true
    }

    /// Runs before the loop waits: creates or frees the state, cancels what
    /// timed out and returns the next deadline.
    pub(super) fn sql_tick(&mut self, now: Instant) -> Option<Instant> {
        if !self.sql_wanted() {
            if self.sql.state.is_some() {
                self.sql_release();
            }
            return None;
        }
        if self.sql.state.is_none() && self.sql_ensure() {
            self.schedule_redraw();
        }
        self.sql_sync_settings();
        // Restored or moved windows.
        self.sql_resolve_windows();
        self.sql_open_highlights();
        self.sql_forget_passwords();
        self.sql_sync_status();
        let max_chars = self.settings.config.sql.max_cell_chars as usize;
        for tab in self.tabs.tabs_mut() {
            if let TabView::Sql(w) = &mut tab.view {
                w.max_cell_chars = max_chars;
            }
        }
        let timeout = u64::from(self.settings.config.sql.query_timeout_secs);
        let mut next: Option<Instant> = None;
        let mut redraw = false;
        for tab in self.tabs.tabs_mut() {
            let TabView::Sql(w) = &mut tab.view else {
                continue;
            };
            let RunStatus::Running { since, timed_out } = &mut w.status else {
                continue;
            };
            let elapsed = now.saturating_duration_since(*since);
            if timeout > 0 && !*timed_out && elapsed >= Duration::from_secs(timeout) {
                *timed_out = true;
                if let Some(worker) = &w.worker {
                    worker.cancel();
                }
            }
            // The elapsed time counts whole seconds.
            let mut at = *since + Duration::from_secs(elapsed.as_secs() + 1);
            if timeout > 0 && !*timed_out {
                at = at.min(*since + Duration::from_secs(timeout));
            }
            next = Some(next.map_or(at, |n| n.min(at)));
            redraw = true;
        }
        if redraw {
            // One frame per second while something runs.
            let shown = self.last_frame;
            if shown.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1)) {
                self.schedule_redraw();
            }
        }
        next
    }

    /// Passes the state of the windows' connections to the panel.
    fn sql_sync_status(&mut self) {
        let same = {
            let mut now = self.sql_window_statuses();
            let shown = self.sidebar.sql.windows.iter();
            shown.map(|(id, s)| (id.as_str(), *s)).eq(&mut now)
        };
        if same {
            return;
        }
        let windows = self
            .sql_window_statuses()
            .map(|(id, status)| (id.to_owned(), status))
            .collect();
        self.sidebar.sql.windows = windows;
        self.sql_rebuild();
    }

    /// The connections open now: those of the tree and of the windows.
    pub(super) fn sql_open_connections(&self) -> u32 {
        let trees = self.sidebar.sql.trees.values().map(ConnTree::status);
        let windows = self.sql_window_statuses().map(|(_, status)| status);
        let open = trees.chain(windows);
        open.filter(|s| *s == ConnectionStatus::Connected).count() as u32
    }

    fn sql_window_statuses(&self) -> impl Iterator<Item = (&str, ConnectionStatus)> {
        self.sql_windows().filter_map(|(_, w)| {
            let connection = w.connection.as_ref()?;
            Some((connection.id.as_str(), w.connection_status()))
        })
    }

    /// Frees the client: connections closed, threads ended.
    fn sql_release(&mut self) {
        self.sql.state = None;
        self.sidebar.sql = SqlPanel::default();
        // The highlighter the client's editors started goes with it, unless
        // a file or diff still uses it.
        if self.sql.owns_highlighter && self.tabs.tabs().iter().all(|t| t.view.is_terminal()) {
            self.highlight_worker = None;
        }
        self.text_cache.clear();
        if matches!(
            self.prompt,
            Prompt::SqlTree | Prompt::SqlMenu(_) | Prompt::SqlConfirm(_) | Prompt::SqlPassword(_)
        ) {
            self.prompt = Prompt::None;
        }
        self.schedule_redraw();
    }

    /// A typed password lives only while its connection is in use.
    fn sql_forget_passwords(&mut self) {
        let Some(state) = &self.sql.state else { return };
        if state.passwords.is_empty() {
            return;
        }
        let used: Vec<String> = self
            .sql_windows()
            .filter_map(|(_, w)| w.connection.as_ref().map(|c| c.id.clone()))
            .chain(
                self.sidebar
                    .sql
                    .trees
                    .iter()
                    .filter(|(_, t)| !t.nodes.is_empty())
                    .map(|(id, _)| id.clone()),
            )
            .collect();
        if let Some(state) = &mut self.sql.state {
            state.passwords.retain(|id, _| used.contains(id));
        }
    }

    /// Fills each window's connection from the list.
    fn sql_resolve_windows(&mut self) {
        let Some(state) = &self.sql.state else { return };
        let mut changed = false;
        for tab in self.tabs.tabs_mut() {
            let TabView::Sql(w) = &mut tab.view else {
                continue;
            };
            let (found, missing) = match &w.target {
                Target::Temporary(path) => match &w.connection {
                    Some(_) => continue,
                    None => (Some(SqlConnection::temporary(path)), false),
                },
                Target::Saved(id) => {
                    if !state.loaded {
                        continue;
                    }
                    let found = state.connection(id).cloned();
                    let missing = found.is_none();
                    (found, missing)
                }
                Target::None => (None, false),
            };
            if w.connection == found && w.missing == missing {
                continue;
            }
            // Another server or file: the open connection is not it.
            if w.connection.as_ref().map(|c| (&c.target, c.production))
                != found.as_ref().map(|c| (&c.target, c.production))
            {
                w.worker = None;
                w.writes_unlocked = false;
                w.in_transaction = false;
                if w.running() {
                    w.status = RunStatus::Idle;
                }
            }
            w.connection = found;
            w.missing = missing;
            changed = true;
        }
        if changed {
            self.schedule_redraw();
        }
    }

    /// Opens the highlighting of the editors that just loaded.
    fn sql_open_highlights(&mut self) {
        let mut open = Vec::new();
        for tab in self.tabs.tabs_mut() {
            if let TabView::Sql(w) = &mut tab.view {
                for hl in std::mem::take(&mut w.pending_highlight) {
                    open.push(w.editor.open_highlight(hl));
                }
            }
        }
        self.send_highlights(open);
    }

    // -----------------------------------------------------------------------
    // Events

    pub(super) fn on_sql_event(&mut self, event: SqlEvent) {
        match event {
            SqlEvent::ConnectionsLoaded {
                connections,
                warnings,
                keyring,
            } => {
                let Some(state) = &mut self.sql.state else {
                    return;
                };
                state.connections = connections;
                state.loaded = true;
                state.keyring = keyring;
                self.sidebar.sql.loaded = true;
                for warning in warnings {
                    self.push_toast(ToastKind::Warning, warning);
                }
                self.sql_connections_changed();
            }
            SqlEvent::Failed(message) => self.push_toast(ToastKind::Error, message),
            SqlEvent::SchemaLoaded {
                connection,
                path,
                result,
            } => {
                // Collapsed or disconnected meanwhile.
                let Some(node) = self
                    .sidebar
                    .sql
                    .trees
                    .get_mut(&connection)
                    .and_then(|t| t.nodes.get_mut(&path))
                    .filter(|n| **n == Node::Loading)
                else {
                    return;
                };
                *node = match result {
                    Ok(items) => Node::Loaded(items),
                    Err(err) => {
                        if err.code.as_deref() == Some("28P01")
                            && let Some(state) = &mut self.sql.state
                        {
                            state.passwords.remove(&connection);
                        }
                        Node::Failed(err.to_string())
                    }
                };
                self.sql_rebuild();
            }
            SqlEvent::SchemaPassword { connection, path } => {
                self.sql_ask_password(connection.clone(), Waiting::Schema { connection, path });
            }
            SqlEvent::RunDone { window, report } => self.on_sql_run_done(window, *report),
            SqlEvent::RunPassword { window } => {
                let Some(w) = self.sql_window_by_key(window) else {
                    return;
                };
                w.status = RunStatus::Idle;
                let all = w.last_all;
                let Some(connection) = w.connection.as_ref().map(|c| c.id.clone()) else {
                    return;
                };
                self.sql_ask_password(connection, Waiting::Run { window, all });
            }
            SqlEvent::Unlocked { window, result } => match result {
                Ok(()) => {
                    if let Some(w) = self.sql_window_by_key(window) {
                        w.writes_unlocked = true;
                    }
                }
                Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
            },
            SqlEvent::ExportPicked { window, path } => self.sql_start_export(window, path),
            SqlEvent::ExportProgress { window, rows } => {
                if let Some(w) = self.sql_window_by_key(window) {
                    w.export.rows = rows;
                }
            }
            SqlEvent::ExportDone { window, result } => {
                if let Some(w) = self.sql_window_by_key(window) {
                    w.export.handle = None;
                    w.export.done = result.as_ref().ok().cloned();
                }
                if let Err(message) = result
                    && message != crate::sql::export::CANCELLED
                {
                    self.push_toast(ToastKind::Error, format!("Export failed: {message}"));
                }
            }
            SqlEvent::HistoryLoaded { window, entries } => {
                if let Some(history) = self
                    .sql_window_by_key(window)
                    .and_then(|w| w.history.as_mut())
                {
                    history.entries = Some(entries);
                }
            }
            SqlEvent::TestDone { request, result } => self.sql_settings_tested(request, result),
            SqlEvent::DatabasePicked(path) => self.sql_settings_picked(path),
        }
        self.redraw_detached();
        self.schedule_redraw();
    }

    fn on_sql_run_done(&mut self, key: u64, report: RunReport) {
        let timeout = self.settings.config.sql.query_timeout_secs;
        let Some(w) = self.sql_window_by_key(key) else {
            return;
        };
        let timed_out = matches!(
            w.status,
            RunStatus::Running {
                timed_out: true,
                ..
            }
        );
        let line = done_line(
            report.result.as_ref().map(|r| &r.0),
            report.affected,
            report.statements,
            report.elapsed,
        );
        match report.result {
            Some((set, statement)) => {
                w.result = Some(set);
                w.statement = statement;
                w.grid.reset();
            }
            None => {
                w.result = None;
                w.statement.clear();
            }
        }
        w.in_transaction = report.in_transaction;
        w.connected = report.connected;
        let mut bad_password = None;
        match &report.error {
            None => {
                w.status = RunStatus::Done(line);
                w.mark_clean();
            }
            Some(error) => {
                if error.code.as_deref() == Some("28P01") {
                    bad_password = w.connection.as_ref().map(|c| c.id.clone());
                }
                w.show_error(error, report.error_at);
                if timed_out && !error.lost {
                    w.status = RunStatus::Failed(format!("Query timed out after {timeout} s"));
                }
                if error.lost {
                    w.writes_unlocked = false;
                    w.status = RunStatus::Lost(format!("{error} \u{b7}"));
                }
            }
        }
        if let (Some(id), Some(state)) = (bad_password, &mut self.sql.state) {
            state.passwords.remove(&id);
        }
    }

    /// The list changed: rows, windows and the settings page follow.
    pub(super) fn sql_connections_changed(&mut self) {
        let ids: Vec<String> = self
            .sql
            .state
            .iter()
            .flat_map(|s| s.connections.iter().map(|c| c.id.clone()))
            .collect();
        self.sidebar.sql.trees.retain(|id, _| ids.contains(id));
        self.sql_resolve_windows();
        self.sql_rebuild();
    }

    fn sql_rebuild(&mut self) {
        if let Some(state) = &self.sql.state {
            self.sidebar.sql.rebuild(&state.connections);
        }
        self.schedule_redraw();
    }

    // -----------------------------------------------------------------------
    // Windows

    /// Opens a new query window.
    pub(super) fn sql_open_window(&mut self, target: Target, text: String) {
        if !self.sql_ensure() {
            return;
        }
        let key = self.sql.state.as_mut().map_or(0, |s| s.next_window());
        let doc = self.sql_doc_id();
        let mut window = SqlWindow::new(key, target);
        window.load(doc, text);
        self.spawn_viewer_tab();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let old = std::mem::replace(&mut tab.view, TabView::Sql(Box::new(window)));
        self.forget_highlights(old);
        self.mark_session_dirty();
        self.prompt = Prompt::None;
        self.sql_resolve_windows();
        self.sql_open_highlights();
        self.schedule_redraw();
    }

    fn sql_doc_id(&mut self) -> u64 {
        self.viewer_request += 1;
        self.viewer_request
    }

    pub(super) fn sql_saved_windows(&mut self, windows: &[SqlWindowSnapshot]) {
        self.sql.restore = windows.to_vec();
    }

    /// Puts the saved query windows back once every terminal is placed.
    /// Nothing connects until **Run**.
    pub(super) fn sql_restore_pending(&mut self) {
        if self.sql.restore.is_empty()
            || !self.extension_on(ExtensionId::Sql)
            || !self.pending_restore.is_empty()
            || !self.deferred_restore.is_empty()
            || self.tabs.active().is_none()
        {
            return;
        }
        let saved = std::mem::take(&mut self.sql.restore);
        if !self.sql_ensure() {
            return;
        }
        for snapshot in saved {
            let target = match (snapshot.connection, snapshot.path) {
                (Some(id), _) => Target::Saved(id),
                (None, Some(path)) => Target::Temporary(path),
                (None, None) => Target::None,
            };
            let key = self.sql.state.as_mut().map_or(0, |s| s.next_window());
            let doc = self.sql_doc_id();
            let mut window = SqlWindow::new(key, target);
            window.load(doc, snapshot.text);
            let group = match &snapshot.group {
                Some(name) => self.group_named(name),
                None => self.tabs.active().map_or(0, |t| t.group),
            };
            self.sql_insert_window(group, window);
        }
        self.relayout();
        self.mark_session_dirty();
        self.schedule_redraw();
    }

    /// A viewer tab of `group` holding `window`, without taking the focus.
    fn sql_insert_window(&mut self, group: u64, window: SqlWindow) {
        let Some(like) = self
            .tabs
            .tabs()
            .iter()
            .find(|t| t.group == group)
            .or_else(|| self.tabs.active())
        else {
            return;
        };
        let (profile, cwd) = (like.profile.clone(), like.cwd.clone());
        let index = self.group_end(group);
        let id = self.tabs.allocate_id();
        let session = TermSession::detached(
            id,
            self.current_term_size(),
            self.proxy.clone(),
            &self.settings.config,
        );
        let mut tab = Tab::new(id, session, profile, cwd);
        tab.kind = TabKind::Viewer;
        tab.group = group;
        tab.view = TabView::Sql(Box::new(window));
        let active = self.tabs.active_id();
        self.tabs.insert_at(index, tab);
        if let Some(active) = active {
            self.tabs.activate_id(active);
        }
    }

    /// The query windows `session.json` keeps.
    pub(super) fn sql_snapshot(&self) -> Vec<SqlWindowSnapshot> {
        if !self.extension_on(ExtensionId::Sql) {
            // The ones that are closing are in there.
            return self.sql.restore.clone();
        }
        self.sql_windows()
            .map(|(id, w)| {
                let (connection, path) = match &w.target {
                    Target::Saved(id) => (Some(id.clone()), None),
                    Target::Temporary(path) => (None, Some(path.clone())),
                    Target::None => (None, None),
                };
                let group = self
                    .tabs
                    .get(id)
                    .and_then(|t| self.group_name(t.group))
                    .map(str::to_owned);
                SqlWindowSnapshot {
                    group,
                    connection,
                    path,
                    text: w.session_text(),
                }
            })
            // Still waiting for the terminals: not lost by a save meanwhile.
            .chain(self.sql.restore.iter().cloned())
            .collect()
    }

    /// The editor's text changed.
    pub(super) fn sql_edited(&mut self) {
        self.mark_session_dirty();
    }

    /// A query window on a SQLite file, without saving the connection.
    pub(super) fn sql_open_file(&mut self, path: PathBuf) {
        let target = Target::Temporary(path);
        let open = self
            .sql_windows()
            .find(|(_, w)| w.target == target)
            .map(|(id, _)| id);
        match open {
            Some(tab) => self.focus_pane(tab),
            None => self.sql_open_window(target, String::new()),
        }
        self.schedule_redraw();
    }

    /// The connection a new query starts on: the panel's selected one, else
    /// the focused window's, else the first.
    fn sql_default_target(&self) -> Target {
        let panel = &self.sidebar.sql;
        let selected = panel
            .cursor
            .and_then(|c| panel.rows.get(c))
            .map(|r| r.connection.clone());
        let active = self
            .sql_active()
            .and_then(|id| self.sql_window(id))
            .map(|w| w.target.clone());
        let first = self
            .sql
            .state
            .as_ref()
            .and_then(|s| s.connections.first())
            .map(|c| Target::Saved(c.id.clone()));
        selected
            .map(Target::Saved)
            .or(active)
            .or(first)
            .unwrap_or(Target::None)
    }

    // -----------------------------------------------------------------------
    // Running

    pub(super) fn sql_run(&mut self, tab: TabId, all: bool) {
        let limits = self.settings.config.sql;
        let loaded = self.sql.state.as_ref().is_some_and(|s| s.loaded);
        let Some(w) = self.sql_window(tab) else {
            return;
        };
        if w.running() {
            return;
        }
        if w.connection.is_none() {
            // A restored window before the list arrived, or none chosen.
            if loaded {
                self.sql_connection_menu(tab);
            }
            return;
        }
        let Some(buffer) = &w.editor.buffer else {
            return;
        };
        let statements = statements_to_run(buffer, all);
        if statements.is_empty() {
            return;
        }
        let Some(state) = &self.sql.state else { return };
        let sink = state.sink();
        let data_dir = state.data_dir.clone();
        let password = w
            .connection
            .as_ref()
            .and_then(|c| state.passwords.get(&c.id).cloned());
        let Some(w) = self.sql_window_mut(tab) else {
            return;
        };
        let Some(connection) = w.connection.clone() else {
            return;
        };
        w.editor.local_diagnostics.clear();
        w.export.done = None;
        w.history = None;
        w.last_all = all;
        w.status = RunStatus::Running {
            since: Instant::now(),
            timed_out: false,
        };
        let key = w.key;
        let writes = w.writes_unlocked;
        w.connected &= w.worker.is_some();
        w.worker
            .get_or_insert_with(|| ConnWorker::start(key, sink))
            .run(RunJob {
                connection,
                statements,
                max_rows: limits.max_rows as usize,
                password,
                writes,
                history_limit: limits.history_limit as usize,
                data_dir,
            });
        self.schedule_redraw();
    }

    pub(super) fn sql_cancel(&mut self, tab: TabId) {
        if let Some(worker) = self.sql_window(tab).and_then(|w| w.worker.as_ref()) {
            worker.cancel();
        }
    }

    // -----------------------------------------------------------------------
    // Export and history

    fn sql_export(&mut self, tab: TabId) {
        let Some(w) = self.sql_window(tab) else {
            return;
        };
        if w.result.is_none() || w.export.handle.is_some() {
            return;
        }
        let key = w.key;
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_file_name("result.csv")
            .add_filter("CSV", &["csv"])
            .add_filter("JSON", &["json"]);
        if let Some(window) = &self.window {
            dialog = dialog.set_parent(window.as_ref());
        }
        let future = dialog.save_file();
        self.sql_await_file(future, move |path| SqlEvent::ExportPicked {
            window: key,
            path,
        });
    }

    /// Waits for a file dialog on a thread of its own.
    pub(super) fn sql_await_file(
        &mut self,
        future: impl std::future::Future<Output = Option<rfd::FileHandle>> + Send + 'static,
        event: impl FnOnce(PathBuf) -> SqlEvent + Send + 'static,
    ) {
        let proxy = self.proxy.clone();
        let spawned =
            crate::extensions::threads::spawn(ExtensionId::Sql, "sql-dialog", move || {
                if let Some(file) = pollster::block_on(future) {
                    let event = event(file.path().to_path_buf());
                    let _ = proxy.send_event(UserEvent::Sql(Box::new(event)));
                }
            });
        if let Err(err) = spawned {
            log::warn!("sql: cannot open the file dialog: {err}");
        }
    }

    pub(super) fn sql_start_export(&mut self, key: u64, path: PathBuf) {
        let Some(state) = &self.sql.state else { return };
        let sink = state.sink();
        let passwords = &state.passwords;
        let Some(tab) = self.sql_tab_of(key) else {
            return;
        };
        let Some(w) = self.sql_window(tab) else {
            return;
        };
        let Some(connection) = w.connection.clone() else {
            return;
        };
        if w.statement.is_empty() {
            return;
        }
        let password = passwords.get(&connection.id).cloned();
        let statement = w.statement.clone();
        let handle = crate::sql::start_export(key, connection, password, statement, path, sink);
        if let Some(w) = self.sql_window_mut(tab) {
            w.export = ExportState {
                handle: Some(handle),
                rows: 0,
                done: None,
            };
        }
    }

    fn sql_toggle_history(&mut self, tab: TabId) {
        let Some(w) = self.sql_window(tab) else {
            return;
        };
        if w.history.is_some() {
            if let Some(w) = self.sql_window_mut(tab) {
                w.history = None;
            }
            return;
        }
        let Some(connection) = w.connection.clone() else {
            return;
        };
        let key = w.key;
        let Some(state) = &self.sql.state else { return };
        state.load_history(key, connection);
        if let Some(w) = self.sql_window_mut(tab) {
            w.history = Some(HistoryList::default());
        }
    }

    /// Inserts the chosen entry into the editor, selected; `run` executes it.
    fn sql_pick_history(&mut self, tab: TabId, row: usize, run: bool) {
        let Some(w) = self.sql_window_mut(tab) else {
            return;
        };
        let Some(history) = w.history.take() else {
            return;
        };
        let Some(sql) = history
            .matches()
            .get(row)
            .and_then(|&i| history.entries.as_ref().and_then(|e| e.get(i)))
            .map(|e| e.sql.clone())
            .filter(|sql| sql != store::REDACTED)
        else {
            return;
        };
        let Some(buffer) = &mut w.editor.buffer else {
            return;
        };
        let line = buffer.cursor.line;
        let at = buffer.selection().map_or(buffer.cursor, |s| s.0);
        // On a line of its own.
        if !buffer.lines[at.line][..at.byte_col].trim().is_empty() {
            buffer.insert_text("\n");
        }
        let start = offset_of(buffer, buffer.selection().map_or(buffer.cursor, |s| s.0));
        buffer.insert_text(&sql);
        buffer.anchor = Some(position_of(buffer, start));
        w.grid_focus = false;
        self.note_active_buffer_edited(line);
        if run {
            self.sql_run(tab, false);
        }
    }

    // -----------------------------------------------------------------------
    // Connections

    fn sql_edit_list(&mut self, f: impl FnOnce(&mut Vec<SqlConnection>), forget: Vec<String>) {
        let Some(state) = &mut self.sql.state else {
            return;
        };
        if !state.loaded {
            return;
        }
        let mut connections = state.connections.clone();
        f(&mut connections);
        state.save(connections, None, forget);
        self.sql_connections_changed();
    }

    fn sql_duplicate(&mut self, id: &str) {
        let id = id.to_owned();
        self.sql_edit_list(
            |list| {
                let Some(at) = list.iter().position(|c| c.id == id) else {
                    return;
                };
                let mut copy = list[at].clone();
                copy.id = store::new_id();
                copy.name = unique_name(list, &format!("{} copy", copy.name));
                // The copy has no saved password of its own.
                if let SqlTarget::Postgres {
                    remember_password, ..
                } = &mut copy.target
                {
                    *remember_password = false;
                }
                list.insert(at + 1, copy);
            },
            Vec::new(),
        );
    }

    /// Saves a temporary connection under its file's name.
    fn sql_save_temporary(&mut self, tab: TabId) {
        let Some(w) = self.sql_window(tab) else {
            return;
        };
        let (Target::Temporary(path), Some(connection)) = (&w.target, &w.connection) else {
            return;
        };
        let mut saved = connection.clone();
        saved.id = store::new_id();
        saved.target = SqlTarget::Sqlite {
            path: path.to_string_lossy().into_owned(),
        };
        let Some(state) = &self.sql.state else { return };
        if !state.loaded {
            return;
        }
        saved.name = unique_name(&state.connections, &saved.name);
        let id = saved.id.clone();
        let name = saved.name.clone();
        if let Some(w) = self.sql_window_mut(tab) {
            w.target = Target::Saved(id);
        }
        self.sql_edit_list(|list| list.push(saved), Vec::new());
        self.push_toast(ToastKind::Info, format!("Saved connection {name}"));
    }

    fn sql_delete(&mut self, id: &str) {
        self.sidebar.sql.trees.remove(id);
        if let Some(state) = &mut self.sql.state {
            state.disconnect(id);
        }
        let gone = id.to_owned();
        self.sql_edit_list(|list| list.retain(|c| c.id != gone), vec![id.to_owned()]);
    }

    fn sql_disconnect(&mut self, id: &str) {
        if let Some(state) = &mut self.sql.state {
            state.disconnect(id);
            state.passwords.remove(id);
        }
        let tree = self.sidebar.sql.trees.entry(id.to_owned()).or_default();
        tree.nodes.clear();
        tree.groups.clear();
        tree.nodes.insert(SchemaPath::Root, Node::Disconnected);
        for tab in self.tabs.tabs_mut() {
            if let TabView::Sql(w) = &mut tab.view
                && w.connection.as_ref().is_some_and(|c| c.id == id)
            {
                w.worker = None;
                w.writes_unlocked = false;
                w.in_transaction = false;
                if w.running() {
                    w.status = RunStatus::Idle;
                }
            }
        }
        self.sql_rebuild();
    }

    // -----------------------------------------------------------------------
    // The tree

    /// Asks for one level and shows it loading.
    pub(super) fn sql_load_level(&mut self, id: &str, path: SchemaPath) {
        let Some(state) = &mut self.sql.state else {
            return;
        };
        let Some(connection) = state.connection(id).cloned() else {
            return;
        };
        self.sidebar
            .sql
            .trees
            .entry(id.to_owned())
            .or_default()
            .nodes
            .insert(path.clone(), Node::Loading);
        state.schema(&connection, path);
        self.sql_rebuild();
    }

    /// Frees a level and what is under it.
    fn sql_collapse(&mut self, id: &str, path: &SchemaPath) {
        let Some(tree) = self.sidebar.sql.trees.get_mut(id) else {
            return;
        };
        match path {
            SchemaPath::Root => {
                self.sidebar.sql.trees.remove(id);
                if let Some(state) = &mut self.sql.state {
                    state.disconnect(id);
                }
            }
            SchemaPath::Schema(schema) => {
                tree.nodes.retain(
                    |p, _| !matches!(p, SchemaPath::Table { schema: Some(s), .. } if s == schema),
                );
                tree.nodes.remove(path);
                tree.groups.retain(|(s, _)| s.as_ref() != Some(schema));
            }
            SchemaPath::Table { .. } => {
                tree.nodes.remove(path);
            }
        }
        self.sql_rebuild();
    }

    fn sql_toggle_level(&mut self, id: &str, path: SchemaPath) {
        let open = self
            .sidebar
            .sql
            .trees
            .get(id)
            .is_some_and(|t| t.nodes.contains_key(&path));
        if open {
            self.sql_collapse(id, &path);
        } else {
            self.sql_load_level(id, path);
        }
    }

    fn sql_toggle_group(&mut self, id: &str, schema: Option<String>, group: Group) {
        let tree = self.sidebar.sql.trees.entry(id.to_owned()).or_default();
        let key = (schema, group);
        if !tree.groups.remove(&key) {
            tree.groups.insert(key);
        }
        self.sql_rebuild();
    }

    /// Opens or closes a row.
    fn sql_activate(&mut self, row: &TreeRow) {
        let id = row.connection.as_str();
        match &row.key {
            RowKey::Connection => {
                // Connecting again after «Disconnected».
                let disconnected =
                    self.sidebar.sql.trees.get(id).is_some_and(|t| {
                        t.nodes.get(&SchemaPath::Root) == Some(&Node::Disconnected)
                    });
                if disconnected {
                    self.sql_load_level(id, SchemaPath::Root);
                } else {
                    self.sql_toggle_level(id, SchemaPath::Root);
                }
            }
            RowKey::Schema(name) => self.sql_toggle_level(id, SchemaPath::Schema(name.clone())),
            RowKey::Group(schema, group) => self.sql_toggle_group(id, schema.clone(), *group),
            RowKey::Object { schema, name } => self.sql_toggle_level(
                id,
                SchemaPath::Table {
                    schema: schema.clone(),
                    name: name.clone(),
                },
            ),
            RowKey::Status(path) => self.sql_load_level(id, path.clone()),
            RowKey::Column(_) => {}
        }
    }

    /// Double click on a table: its first rows, not run yet.
    fn sql_open_table(&mut self, row: &TreeRow) {
        let RowKey::Object { schema, name } = &row.key else {
            return;
        };
        let text = format!(
            "SELECT * FROM {} LIMIT 100;",
            qualified(schema.as_deref(), name)
        );
        self.sql_open_window(Target::Saved(row.connection.clone()), text);
    }

    // -----------------------------------------------------------------------
    // Menus and dialogs

    fn sql_show_menu(
        &mut self,
        items: Vec<MenuItem<SqlMenuAction>>,
        connection: Option<String>,
        name: Option<String>,
        window: Option<TabId>,
    ) {
        let [x, y] = self.sql.menu_anchor;
        let menu = ContextMenu::new(items, Rect::new(x, y, 0.0, 0.0));
        self.prompt = Prompt::SqlMenu(Box::new(SqlMenu {
            menu,
            connection,
            name,
            window,
        }));
        self.schedule_redraw();
    }

    fn sql_row_menu(&mut self, row: &TreeRow) {
        let mut items = Vec::new();
        if row.key == RowKey::Connection {
            items.extend([
                MenuItem::new("New query", Some(Icon::Plus), SqlMenuAction::NewQuery),
                MenuItem::new("Edit", Some(Icon::Pencil), SqlMenuAction::Edit),
                MenuItem::new("Duplicate", Some(Icon::Copy), SqlMenuAction::Duplicate),
                MenuItem::new(
                    "Refresh schema",
                    Some(Icon::Refresh),
                    SqlMenuAction::Refresh,
                )
                .group(),
                MenuItem::new("Disconnect", None, SqlMenuAction::Disconnect),
                MenuItem::new("Delete", Some(Icon::Trash), SqlMenuAction::Delete)
                    .danger()
                    .group(),
            ]);
        } else if row.identifier().is_some() {
            items.push(MenuItem::new(
                "Copy name",
                Some(Icon::Copy),
                SqlMenuAction::CopyName,
            ));
        } else {
            return;
        }
        self.sql_show_menu(items, Some(row.connection.clone()), row.identifier(), None);
    }

    /// The window's connection selector.
    fn sql_connection_menu(&mut self, tab: TabId) {
        let Some(w) = self.sql_window(tab) else {
            return;
        };
        let current = w.target.clone();
        let rect = w.connection_rect;
        let Some(state) = &self.sql.state else { return };
        let items: Vec<_> = state
            .connections
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let checked = current == Target::Saved(c.id.clone());
                let icon = checked.then_some(Icon::Check);
                MenuItem::new(
                    c.name.clone(),
                    icon,
                    SqlMenuAction::Select(i.min(usize::from(u16::MAX)) as u16),
                )
            })
            .collect();
        if items.is_empty() {
            return;
        }
        self.sql.menu_anchor = [rect.x, rect.bottom()];
        self.sql_show_menu(items, None, None, Some(tab));
    }

    fn sql_close_menu(&mut self, action: Option<SqlMenuAction>) {
        let Prompt::SqlMenu(menu) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        let SqlMenu {
            connection,
            name,
            window,
            ..
        } = *menu;
        let Some(action) = action else { return };
        use SqlMenuAction as A;
        match (action, connection, window) {
            (A::NewQuery, Some(id), _) => self.sql_open_window(Target::Saved(id), String::new()),
            (A::Edit, Some(id), _) => self.sql_open_settings(Some(id)),
            (A::Duplicate, Some(id), _) => self.sql_duplicate(&id),
            (A::Refresh, Some(id), _) => {
                self.sql_collapse(&id, &SchemaPath::Root);
                self.sql_load_level(&id, SchemaPath::Root);
            }
            (A::Disconnect, Some(id), _) => self.sql_disconnect(&id),
            (A::Delete, Some(id), _) => {
                let name = self
                    .sql
                    .state
                    .as_ref()
                    .and_then(|s| s.connection(&id))
                    .map_or_else(String::new, |c| c.name.clone());
                self.sql_confirm(
                    "Delete connection",
                    format!("Delete {name}? Its saved password is removed too."),
                    "Delete",
                    SqlConfirm::Delete(id),
                );
            }
            (A::CopyName, ..) => {
                if let Some(name) = name {
                    self.clipboard.store(ClipboardKind::Clipboard, name);
                }
            }
            (A::Select(i), _, Some(tab)) => {
                let id = self
                    .sql
                    .state
                    .as_ref()
                    .and_then(|s| s.connections.get(usize::from(i)))
                    .map(|c| c.id.clone());
                if let (Some(id), Some(w)) = (id, self.sql_window_mut(tab))
                    && w.target != Target::Saved(id.clone())
                {
                    w.target = Target::Saved(id);
                    w.result = None;
                    w.statement.clear();
                    w.history = None;
                    w.status = RunStatus::Idle;
                    self.sql_resolve_windows();
                }
            }
            (A::Cut | A::Copy | A::Paste | A::SelectAll, _, Some(tab)) => {
                self.sql_text_action(action, tab);
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    fn sql_text_action(&mut self, action: SqlMenuAction, tab: TabId) {
        let Some(w) = self.sql_window_mut(tab) else {
            return;
        };
        if w.grid_focus {
            match action {
                SqlMenuAction::Copy => {
                    let text = w.result.as_ref().and_then(|set| w.grid.copy(set));
                    if let Some(text) = text {
                        self.clipboard.store(ClipboardKind::Clipboard, text);
                    }
                }
                SqlMenuAction::SelectAll => w.grid.select_all(),
                _ => {}
            }
            return;
        }
        let Some(buffer) = &mut w.editor.buffer else {
            return;
        };
        match action {
            SqlMenuAction::Copy => {
                if let Some(text) = buffer.selected_text() {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            SqlMenuAction::Cut => {
                if let Some((text, line)) = buffer.cut_selection() {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    self.note_active_buffer_edited(line);
                }
            }
            SqlMenuAction::SelectAll => buffer.select_all(),
            SqlMenuAction::Paste => {
                self.sql.paste_tab = Some(tab);
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SqlField);
            }
            _ => {}
        }
    }

    fn sql_confirm(&mut self, title: &str, message: String, yes: &str, purpose: SqlConfirm) {
        self.prompt = Prompt::SqlConfirm(Box::new(ConfirmDialog {
            title: title.to_owned(),
            message: Some(message),
            warning: None,
            buttons: vec![
                DialogButton::new(yes, ButtonKind::Danger),
                DialogButton::new("Cancel", ButtonKind::Secondary),
            ],
            cancel: 1,
            dont_ask: None,
            purpose,
        }));
        self.schedule_redraw();
    }

    /// Asks before a window with an open transaction closes. Returns whether
    /// it did.
    pub(super) fn sql_confirm_close(&mut self, tab: TabId) -> bool {
        let open = self.sql_window(tab).is_some_and(open_transaction);
        if open {
            self.sql_confirm(
                "Transaction open",
                "Closing this window rolls the transaction back.".to_owned(),
                "Roll back and close",
                SqlConfirm::Close(tab),
            );
        }
        open
    }

    pub(super) fn sql_confirm_button(&mut self, button: u8) {
        if button == crate::ui::confirm_dialog::SURFACE
            || button == crate::ui::confirm_dialog::DONT_ASK
        {
            return;
        }
        let Prompt::SqlConfirm(dialog) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        self.schedule_redraw();
        if button != 0 {
            return;
        }
        match dialog.purpose {
            SqlConfirm::Delete(id) => self.sql_delete(&id),
            SqlConfirm::Unlock(tab) => {
                if let Some(w) = self.sql_window_mut(tab) {
                    match &w.worker {
                        // The badge turns amber once the engine answered.
                        Some(worker) => worker.unlock(),
                        None => w.writes_unlocked = true,
                    }
                }
            }
            SqlConfirm::Close(tab) => self.pending_force_closes.push(tab),
        }
    }

    pub(super) fn sql_confirm_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.sql_confirm_button(0),
            Key::Named(NamedKey::Escape) => self.sql_confirm_button(1),
            _ => {}
        }
        self.schedule_redraw();
    }

    fn sql_ask_password(&mut self, connection: String, waiting: Waiting) {
        let Some(name) = self
            .sql
            .state
            .as_ref()
            .and_then(|s| s.connection(&connection))
            .map(|c| c.name.clone())
        else {
            return;
        };
        self.prompt = Prompt::SqlPassword(Box::new(PasswordDialog::new(
            format!("Password for {name}"),
            connection,
            waiting,
        )));
        self.schedule_redraw();
    }

    fn sql_password_submit(&mut self, accept: bool) {
        let Prompt::SqlPassword(mut dialog) = std::mem::replace(&mut self.prompt, Prompt::None)
        else {
            return;
        };
        self.schedule_redraw();
        let waiting = dialog.waiting.clone();
        if !accept {
            if let Waiting::Schema { connection, path } = waiting {
                self.sql_collapse(&connection, &path);
            }
            return;
        }
        let password = std::mem::take(&mut dialog.edit.text).into_bytes();
        if let Some(state) = &mut self.sql.state {
            state.passwords.insert(
                dialog.connection.clone(),
                crate::sql::secret::SecretBytes::new(password),
            );
        }
        match waiting {
            Waiting::Run { window, all } => {
                if let Some(tab) = self.sql_tab_of(window) {
                    self.sql_run(tab, all);
                }
            }
            Waiting::Schema { connection, path } => self.sql_load_level(&connection, path),
        }
    }

    // -----------------------------------------------------------------------
    // Input

    pub(super) fn sql_press(&mut self, widget: SqlWidget, pos: [f32; 2]) {
        self.sql.menu_anchor = pos;
        if matches!(self.prompt, Prompt::SqlPassword(_)) {
            match widget {
                SqlWidget::PasswordOk => self.sql_password_submit(true),
                SqlWidget::PasswordCancel => self.sql_password_submit(false),
                _ => {}
            }
            return;
        }
        match widget {
            SqlWidget::NewConnection => return self.sql_open_settings(None),
            SqlWidget::Filter => {
                self.sidebar.sql.filter_focused = true;
                self.prompt = Prompt::SqlTree;
                self.schedule_redraw();
                return;
            }
            SqlWidget::Row(i) | SqlWidget::RowMenu(i) | SqlWidget::Retry(i) => {
                let index = usize::from(i);
                self.sidebar.sql.filter_focused = false;
                self.sidebar.sql.cursor = Some(index);
                self.prompt = Prompt::SqlTree;
                let Some(row) = self.sidebar.sql.rows.get(index).cloned() else {
                    return;
                };
                match widget {
                    SqlWidget::RowMenu(_) => self.sql_row_menu(&row),
                    SqlWidget::Retry(_) => self.sql_activate(&row),
                    _ => {
                        let now = Instant::now();
                        let double = self.sidebar.sql.clicked.is_some_and(|(at, when)| {
                            at == index && now.saturating_duration_since(when) < DOUBLE_CLICK
                        });
                        self.sidebar.sql.clicked = (!double).then_some((index, now));
                        let table = matches!(row.kind, RowKind::Object { .. });
                        if double && table {
                            self.sql_open_table(&row);
                        } else if !matches!(row.kind, RowKind::Status { .. }) {
                            self.sql_activate(&row);
                        }
                    }
                }
                self.schedule_redraw();
                return;
            }
            _ => {}
        }
        // Window widgets: the window under the pointer.
        let Some(tab) = self.sql_window_at(pos) else {
            return;
        };
        if self.sql_active() != Some(tab) {
            self.focus_pane(tab);
        }
        self.prompt = Prompt::None;
        let shift = Mods::from_winit(&self.modifiers).shift();
        match widget {
            SqlWidget::ConnectionSelect => self.sql_connection_menu(tab),
            SqlWidget::Run => self.sql_run(tab, false),
            SqlWidget::RunAll => self.sql_run(tab, true),
            SqlWidget::Reconnect => {
                let all = self.sql_window(tab).is_some_and(|w| w.last_all);
                self.sql_run(tab, all);
            }
            SqlWidget::Cancel => self.sql_cancel(tab),
            SqlWidget::Unlock => {
                let name = self
                    .sql_window(tab)
                    .map(SqlWindow::name)
                    .unwrap_or_default();
                self.sql_confirm(
                    "Unlock writes",
                    format!("Allow writes on {name} until this window closes?"),
                    "Allow writes",
                    SqlConfirm::Unlock(tab),
                );
            }
            SqlWidget::History | SqlWidget::HistorySearch => {
                if widget == SqlWidget::History {
                    self.sql_toggle_history(tab);
                }
            }
            SqlWidget::HistoryRow(i) => self.sql_pick_history(tab, usize::from(i), shift),
            SqlWidget::SaveConnection => self.sql_save_temporary(tab),
            SqlWidget::Export => self.sql_export(tab),
            SqlWidget::ExportCancel => {
                if let Some(handle) = self.sql_window(tab).and_then(|w| w.export.handle.as_ref()) {
                    handle.cancel();
                }
            }
            SqlWidget::OpenFolder => {
                let folder = self
                    .sql_window(tab)
                    .and_then(|w| w.export.done.as_ref())
                    .and_then(|(_, path)| path.parent().map(Path::to_path_buf));
                if let Some(folder) = folder {
                    crate::files::reveal::open_folder(folder, |err| {
                        log::warn!("sql: cannot open the folder: {err}");
                    });
                }
            }
            SqlWidget::Splitter => {
                if let Some(w) = self.sql_window_mut(tab) {
                    w.dragging_split = true;
                }
            }
            SqlWidget::Grid => {
                if let Some(w) = self.sql_window_mut(tab) {
                    w.grid_focus = true;
                    w.history = None;
                    w.grid.press(pos[0], pos[1], shift);
                }
            }
            SqlWidget::ColumnEdge(i) => {
                if let Some(w) = self.sql_window_mut(tab) {
                    w.grid.start_resize(usize::from(i), pos[0]);
                }
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    /// The query window on screen under `pos`.
    fn sql_window_at(&self, pos: [f32; 2]) -> Option<TabId> {
        let inside = |t: &crate::tabs::Tab| match &t.view {
            TabView::Sql(w) => w.content.contains(pos[0], pos[1]),
            _ => false,
        };
        // A detached OS window shows its own tab only.
        if let Some(super::detach_ui::DetachKind::Tab(id)) = self.solo {
            return self.tabs.get(id).filter(|t| inside(t)).map(|t| t.id);
        }
        let active = self.active_tab()?;
        if inside(active) {
            return Some(active.id);
        }
        // Maximized: the others are hidden and keep their last rects.
        if self.is_maximized(active.id) {
            return None;
        }
        self.tabs
            .tabs()
            .iter()
            .filter(|t| t.group == active.group && !self.is_detached(t.id))
            .find(|t| inside(t))
            .map(|t| t.id)
    }

    /// A press on a window's editor: the keyboard goes back to it.
    pub(super) fn sql_focus_editor(&mut self, pos: [f32; 2]) {
        let Some(tab) = self.sql_window_at(pos) else {
            return;
        };
        if !self
            .sql_window(tab)
            .is_some_and(|w| w.editor_rect.contains(pos[0], pos[1]))
        {
            return;
        }
        if self.sql_active() != Some(tab) {
            self.focus_pane(tab);
        }
        self.prompt = Prompt::None;
        if let Some(w) = self.sql_window_mut(tab) {
            w.grid_focus = false;
            w.history = None;
        }
    }

    pub(super) fn sql_right_press(&mut self, widget: SqlWidget, pos: [f32; 2]) -> bool {
        self.sql.menu_anchor = pos;
        match widget {
            SqlWidget::Row(i) | SqlWidget::RowMenu(i) | SqlWidget::Retry(i) => {
                let index = usize::from(i);
                self.sidebar.sql.cursor = Some(index);
                if let Some(row) = self.sidebar.sql.rows.get(index).cloned() {
                    self.sql_row_menu(&row);
                }
                true
            }
            SqlWidget::Grid => {
                let Some(tab) = self.sql_window_at(pos) else {
                    return false;
                };
                if self.sql_active() != Some(tab) {
                    self.focus_pane(tab);
                }
                if let Some(w) = self.sql_window_mut(tab) {
                    w.grid_focus = true;
                    if w.grid.selection.is_none() {
                        w.grid.press(pos[0], pos[1], false);
                        w.grid.release();
                    }
                }
                let items = vec![
                    MenuItem::new("Copy", Some(Icon::Copy), SqlMenuAction::Copy),
                    MenuItem::new("Select all", None, SqlMenuAction::SelectAll),
                ];
                self.sql_show_menu(items, None, None, Some(tab));
                true
            }
            _ => false,
        }
    }

    /// Right click on the SQL editor's text.
    pub(super) fn sql_text_menu(&mut self, pos: [f32; 2]) -> bool {
        let Some(tab) = self.sql_window_at(pos) else {
            return false;
        };
        self.sql_focus_editor(pos);
        let Some(w) = self.sql_window(tab) else {
            return false;
        };
        let selected = w
            .editor
            .buffer
            .as_ref()
            .is_some_and(|b| b.selection().is_some());
        let items = vec![
            MenuItem::new("Cut", None, SqlMenuAction::Cut).enabled(selected),
            MenuItem::new("Copy", Some(Icon::Copy), SqlMenuAction::Copy).enabled(selected),
            MenuItem::new("Paste", None, SqlMenuAction::Paste),
            MenuItem::new("Select all", None, SqlMenuAction::SelectAll).group(),
        ];
        self.sql.menu_anchor = pos;
        self.sql_show_menu(items, None, None, Some(tab));
        true
    }

    /// The pointer moved with the button down.
    pub(super) fn sql_drag(&mut self, pos: [f32; 2]) -> bool {
        if self.sql.state.is_none() {
            return false;
        }
        let Some(tab) = self.sql_active() else {
            return false;
        };
        let Some(w) = self.sql_window_mut(tab) else {
            return false;
        };
        if w.dragging_split {
            w.drag_split(pos[1]);
        } else if w.grid.selecting || w.grid.resizing.is_some() {
            w.grid.drag(pos[0], pos[1]);
        } else {
            return false;
        }
        self.redraw_detached();
        self.schedule_redraw();
        true
    }

    pub(super) fn sql_release_drag(&mut self) {
        if self.sql.state.is_none() {
            return;
        }
        for tab in self.tabs.tabs_mut() {
            if let TabView::Sql(w) = &mut tab.view {
                w.dragging_split = false;
                w.grid.release();
            }
        }
    }

    pub(super) fn sql_wheel(&mut self, rows: i32, x: f32, y: f32) -> bool {
        if self.sql.state.is_none() {
            return false;
        }
        if self.tools_visible()
            && self.tools_tab == ToolsTab::Sql
            && self.sidebar.sql.list.contains(x, y)
        {
            self.sidebar.sql.scroll_by(rows);
            self.schedule_redraw();
            return true;
        }
        let Some(tab) = self.sql_window_at([x, y]) else {
            return false;
        };
        let sideways = Mods::from_winit(&self.modifiers).shift();
        let Some(w) = self.sql_window_mut(tab) else {
            return false;
        };
        if let Some(history) = w.history.as_mut().filter(|h| h.rect.contains(x, y)) {
            let count = history.matches().len();
            history.cursor = history
                .cursor
                .saturating_add_signed(rows as isize)
                .min(count.saturating_sub(1));
        } else if w.grid.area.contains(x, y) {
            w.grid.wheel(rows, sideways);
        } else {
            return false;
        }
        self.redraw_detached();
        self.schedule_redraw();
        true
    }

    /// Keys while a query window is focused. `None`: the editor's keys.
    pub(super) fn sql_window_key(&mut self, event: &KeyEvent) -> Option<bool> {
        let tab = self.sql_active()?;
        let mods = Mods::from_winit(&self.modifiers);
        let pressed = event.state == ElementState::Pressed;
        let key = event.key_without_modifiers();
        if let Some(action) = self.settings.keymap.lookup_sql(&key, mods) {
            if pressed && !event.repeat {
                self.sql_run(tab, action == Action::SqlRunAll);
            }
            return Some(true);
        }
        let escape = event.logical_key == Key::Named(NamedKey::Escape);
        let w = self.sql_window(tab)?;
        if w.history.is_some() {
            if pressed {
                self.sql_history_key(tab, event, mods);
            }
            return Some(true);
        }
        if w.grid_focus {
            if !pressed {
                return Some(true);
            }
            let shift = mods.shift();
            let w = self.sql_window_mut(tab)?;
            let page = 20;
            match &event.logical_key {
                Key::Named(NamedKey::ArrowUp) => w.grid.move_selection(-1, 0, shift),
                Key::Named(NamedKey::ArrowDown) => w.grid.move_selection(1, 0, shift),
                Key::Named(NamedKey::ArrowLeft) => w.grid.move_selection(0, -1, shift),
                Key::Named(NamedKey::ArrowRight) => w.grid.move_selection(0, 1, shift),
                Key::Named(NamedKey::PageUp) => w.grid.move_selection(-page, 0, shift),
                Key::Named(NamedKey::PageDown) => w.grid.move_selection(page, 0, shift),
                Key::Named(NamedKey::Home) => w.grid.move_selection(isize::MIN / 2, 0, shift),
                Key::Named(NamedKey::End) => w.grid.move_selection(isize::MAX / 2, 0, shift),
                Key::Named(NamedKey::Escape) => w.grid_focus = false,
                Key::Character(c) if primary(mods) && c.eq_ignore_ascii_case("c") => {
                    self.sql_text_action(SqlMenuAction::Copy, tab);
                }
                Key::Character(c) if primary(mods) && c.eq_ignore_ascii_case("a") => {
                    w.grid.select_all();
                }
                // Other shortcuts go to the app; typing does nothing here.
                _ => {
                    return Some(!(primary(mods) || mods.alt()));
                }
            }
            self.redraw_detached();
            self.schedule_redraw();
            return Some(true);
        }
        if escape {
            // The editor's own fields and popups take it first.
            if w.editor.search.is_some() || w.editor.goto.is_some() {
                return None;
            }
            if pressed && w.running() {
                self.sql_cancel(tab);
            }
            return Some(true);
        }
        None
    }

    fn sql_history_key(&mut self, tab: TabId, event: &KeyEvent, mods: Mods) {
        let Some(history) = self.sql_window_mut(tab).and_then(|w| w.history.as_mut()) else {
            return;
        };
        let count = history.matches().len();
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => history.cursor = history.cursor.saturating_sub(1),
            Key::Named(NamedKey::ArrowDown) => {
                history.cursor = (history.cursor + 1).min(count.saturating_sub(1));
            }
            key => {
                let text = event.text.as_ref().map(|t| t.as_str());
                match history.search.handle_key(key, text, mods) {
                    EditOutcome::Submit => {
                        let row = history.cursor;
                        self.sql_pick_history(tab, row, mods.shift());
                    }
                    EditOutcome::Cancel => {
                        if let Some(w) = self.sql_window_mut(tab) {
                            w.history = None;
                        }
                    }
                    EditOutcome::Changed => history.cursor = 0,
                    _ => {}
                }
            }
        }
        self.redraw_detached();
        self.schedule_redraw();
    }

    /// Keys while the tree or its filter has the keyboard.
    pub(super) fn sql_tree_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let row = self
            .sidebar
            .sql
            .cursor
            .and_then(|c| self.sidebar.sql.rows.get(c))
            .cloned();
        let filtering = self.sidebar.sql.filter_focused;
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                if filtering && !self.sidebar.sql.filter.is_empty() {
                    self.sidebar.sql.filter.clear();
                    self.sql_rebuild();
                } else {
                    self.sidebar.sql.filter_focused = false;
                    self.prompt = Prompt::None;
                }
            }
            Key::Named(NamedKey::ArrowUp) => self.sidebar.sql.move_cursor(-1),
            Key::Named(NamedKey::ArrowDown) => self.sidebar.sql.move_cursor(1),
            Key::Named(NamedKey::Enter) => {
                if let Some(row) = row {
                    if matches!(row.kind, RowKind::Object { .. }) {
                        self.sql_open_table(&row);
                    } else {
                        self.sql_activate(&row);
                    }
                }
            }
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowLeft) if !filtering => {
                let right = event.logical_key == Key::Named(NamedKey::ArrowRight);
                let closed = row.as_ref().is_some_and(|r| {
                    matches!(
                        r.kind,
                        RowKind::Connection {
                            expanded: false,
                            ..
                        } | RowKind::Group {
                            expanded: false,
                            ..
                        } | RowKind::Schema { expanded: false }
                            | RowKind::Object {
                                expanded: false,
                                ..
                            }
                    )
                });
                if let Some(row) = row
                    && right == closed
                {
                    self.sql_activate(&row);
                }
            }
            Key::Named(NamedKey::Delete) if !filtering => {
                if let Some(row) = row.filter(|r| r.key == RowKey::Connection) {
                    self.sql.menu_anchor = [self.sidebar.sql.list.x, self.sidebar.sql.list.y];
                    self.sql_show_menu(Vec::new(), Some(row.connection), None, None);
                    self.sql_close_menu(Some(SqlMenuAction::Delete));
                }
            }
            Key::Named(NamedKey::Backspace) if filtering => {
                Reach::of(Mods::from_winit(&self.modifiers)).pop(&mut self.sidebar.sql.filter);
                self.sql_rebuild();
            }
            Key::Character(c) if primary(Mods::from_winit(&self.modifiers)) => {
                if c.eq_ignore_ascii_case("v") && filtering {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::SqlField);
                } else if c.eq_ignore_ascii_case("c")
                    && let Some(name) = row.and_then(|r| r.identifier())
                {
                    self.clipboard.store(ClipboardKind::Clipboard, name);
                }
            }
            _ => {
                if filtering
                    && let Some(text) = event.text.as_ref()
                    && !text.chars().any(char::is_control)
                {
                    self.sidebar.sql.filter.push_str(text);
                    self.sql_rebuild();
                }
            }
        }
        self.schedule_redraw();
    }

    pub(super) fn sql_menu_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let Prompt::SqlMenu(menu) = &mut self.prompt else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => menu.menu.move_by(-1),
            Key::Named(NamedKey::ArrowDown) => menu.menu.move_by(1),
            Key::Named(NamedKey::Home) => menu.menu.select(0),
            Key::Named(NamedKey::End) => menu.menu.select(menu.menu.items.len().saturating_sub(1)),
            Key::Named(NamedKey::Enter) => {
                let action = menu.menu.selected_action();
                self.sql_close_menu(action);
            }
            Key::Named(NamedKey::Escape) => self.sql_close_menu(None),
            _ => {}
        }
        self.schedule_redraw();
    }

    pub(super) fn sql_menu_press(&mut self, pos: [f32; 2], left: bool) {
        let Prompt::SqlMenu(menu) = &self.prompt else {
            return;
        };
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        if let Some(WidgetId::ContextMenuItem(i)) = hit {
            if left {
                let action = menu.menu.action_at(usize::from(i));
                self.sql_close_menu(action);
            }
        } else if !menu.menu.rect.contains(pos[0], pos[1]) {
            self.sql_close_menu(None);
        }
        self.schedule_redraw();
    }

    pub(super) fn sql_password_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        if let Key::Character(c) = &event.logical_key
            && primary(mods)
            && c.eq_ignore_ascii_case("v")
        {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::SqlField);
            return;
        }
        let Prompt::SqlPassword(dialog) = &mut self.prompt else {
            return;
        };
        let text = event.text.as_ref().map(|t| t.as_str());
        match dialog.edit.handle_key(&event.logical_key, text, mods) {
            EditOutcome::Submit => self.sql_password_submit(true),
            EditOutcome::Cancel => self.sql_password_submit(false),
            _ => {}
        }
        self.schedule_redraw();
    }

    /// Clipboard text for the password, the filter or a window's editor.
    pub(super) fn sql_paste(&mut self, text: &str) {
        if let Prompt::SqlPassword(dialog) = &mut self.prompt {
            dialog
                .edit
                .insert_str(text.lines().next().unwrap_or_default());
        } else if matches!(self.prompt, Prompt::SqlTree) && self.sidebar.sql.filter_focused {
            let line = text.lines().next().unwrap_or_default();
            self.sidebar.sql.filter.push_str(line);
            self.sql_rebuild();
        } else {
            let asked = self.sql.paste_tab.take();
            let Some(tab) = asked.filter(|&t| Some(t) == self.sql_active()) else {
                return;
            };
            let Some(buffer) = self
                .sql_window_mut(tab)
                .and_then(|w| w.editor.buffer.as_mut())
            else {
                return;
            };
            if let Some(line) = buffer.insert_text(text) {
                self.note_active_buffer_edited(line);
            }
        }
        self.redraw_detached();
        self.schedule_redraw();
    }

    // -----------------------------------------------------------------------
    // Palette and shortcuts

    /// Opens the panel on the SQL tab.
    pub(super) fn sql_open_panel(&mut self) {
        self.open_tools(ToolsTab::Sql);
        self.sql_ensure();
        self.prompt = Prompt::SqlTree;
        self.schedule_redraw();
    }

    pub(super) fn sql_perform(&mut self, action: Action) {
        match action {
            Action::ToggleSqlPanel => {
                if self.tools_visible() && self.tools_tab == ToolsTab::Sql {
                    self.toggle_tools(ToolsTab::Sql);
                } else {
                    self.sql_open_panel();
                }
            }
            Action::SqlRun | Action::SqlRunAll => {
                if let Some(tab) = self.sql_active() {
                    self.sql_run(tab, action == Action::SqlRunAll);
                }
            }
            _ => {}
        }
    }

    pub(super) fn sql_palette(&mut self, what: PaletteSql) {
        match what {
            PaletteSql::NewQuery => {
                if self.sql_ensure() {
                    let target = self.sql_default_target();
                    self.sql_open_window(target, String::new());
                }
            }
            PaletteSql::NewConnection => self.sql_open_settings(None),
            PaletteSql::Cancel => {
                if let Some(tab) = self.sql_active() {
                    self.sql_cancel(tab);
                }
            }
        }
    }
}

impl App {
    // -----------------------------------------------------------------------
    // Settings

    /// Opens the settings' SQL page, on `id` or with a new connection.
    pub(super) fn sql_open_settings(&mut self, id: Option<String>) {
        if !self.sql_ensure() {
            return;
        }
        self.open_settings(SettingsPage::Sql);
        self.sql_sync_settings();
        let connection = self
            .sql
            .state
            .as_ref()
            .and_then(|s| s.connection(id.as_deref()?))
            .cloned();
        if let Some(page) = self.settings_ui.as_mut().map(|s| &mut s.sql) {
            match connection {
                Some(connection) => page.edit(connection),
                None => page.new_draft(),
            }
        }
        self.schedule_redraw();
    }

    /// The page shows the list the client has.
    fn sql_sync_settings(&mut self) {
        let Some(state) = &self.sql.state else { return };
        let Some(settings) = &mut self.settings_ui else {
            return;
        };
        if settings.page != SettingsPage::Sql {
            return;
        }
        let page = &mut settings.sql;
        if page.loaded == state.loaded
            && page.keyring == state.keyring
            && page.connections == state.connections
        {
            return;
        }
        page.loaded = state.loaded;
        page.keyring = state.keyring.clone();
        page.connections = state.connections.clone();
        self.schedule_redraw();
    }

    pub(super) fn sql_command(&mut self, command: SqlCommand) {
        if !self.sql_ensure() {
            return;
        }
        match command {
            SqlCommand::Save {
                connection,
                password,
            } => {
                let Some(state) = &mut self.sql.state else {
                    return;
                };
                if !state.loaded {
                    return;
                }
                let mut list = state.connections.clone();
                let id = connection.id.clone();
                // Not remembered any more: its saved password goes.
                let forget = if matches!(
                    connection.target,
                    SqlTarget::Postgres {
                        remember_password: true,
                        ..
                    }
                ) {
                    Vec::new()
                } else {
                    list.iter()
                        .filter(|c| c.id == id && c.is_postgres())
                        .map(|c| c.id.clone())
                        .collect()
                };
                match list.iter_mut().find(|c| c.id == id) {
                    Some(slot) => *slot = connection,
                    None => list.push(connection),
                }
                // A tree of the old target is not of the new one.
                state.disconnect(&id);
                self.sidebar.sql.trees.remove(&id);
                state.save(list, password.map(|p| (id, p)), forget);
                self.sql_connections_changed();
            }
            SqlCommand::Delete(id) => self.sql_delete(&id),
            SqlCommand::Test {
                connection,
                password,
                request,
            } => {
                let Some(state) = &self.sql.state else { return };
                let password = password.or_else(|| state.passwords.get(&connection.id).cloned());
                crate::sql::start_test(request, connection, password, state.sink());
            }
            SqlCommand::PickDatabase => {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .add_filter("SQLite", &["db", "sqlite", "sqlite3"])
                    .add_filter("All files", &["*"]);
                if let Some(window) = &self.window {
                    dialog = dialog.set_parent(window.as_ref());
                }
                let future = dialog.pick_file();
                self.sql_await_file(future, SqlEvent::DatabasePicked);
            }
        }
    }

    pub(super) fn sql_settings_tested(&mut self, request: u64, result: Result<String, String>) {
        if let Some(page) = self.settings_ui.as_mut().map(|s| &mut s.sql)
            && page.request == request
            && page.test.is_some()
        {
            page.test = Some(Some(result));
        }
    }

    pub(super) fn sql_settings_picked(&mut self, picked: PathBuf) {
        if let Some(SqlTarget::Sqlite { path }) = self
            .settings_ui
            .as_mut()
            .and_then(|s| s.sql.draft.as_mut())
            .map(|d| &mut d.target)
        {
            *path = picked.to_string_lossy().into_owned();
        }
    }

    // -----------------------------------------------------------------------
    // Mouse

    /// The client's dialogs and menu take the press. Returns whether it did.
    pub(super) fn sql_mouse(&mut self, pressed: bool, button: MouseButton, pos: [f32; 2]) -> bool {
        let under = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| h.id);
        let left = button == MouseButton::Left;
        match &self.prompt {
            Prompt::SqlConfirm(_) => {
                if pressed
                    && left
                    && let Some(WidgetId::ConfirmButton(button)) = under
                {
                    self.sql_confirm_button(button);
                }
                return true;
            }
            Prompt::SqlPassword(_) => {
                if pressed
                    && left
                    && let Some(WidgetId::Sql(widget)) = under
                {
                    self.sql_press(widget, pos);
                }
                return true;
            }
            Prompt::SqlMenu(_) if pressed => {
                self.sql_menu_press(pos, left);
                return true;
            }
            _ => {}
        }
        if !pressed {
            return false;
        }
        // The tree keeps the keyboard only for presses on the client.
        if matches!(self.prompt, Prompt::SqlTree) && !matches!(under, Some(WidgetId::Sql(_))) {
            self.sidebar.sql.filter_focused = false;
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        if button == MouseButton::Right {
            match under {
                Some(WidgetId::Sql(widget)) => return self.sql_right_press(widget, pos),
                Some(WidgetId::ViewerText) => return self.sql_text_menu(pos),
                _ => {}
            }
        }
        false
    }

    /// `--bench sql` and `--bench extensions` override the config folder.
    fn bench_sql_config_dir(&self) -> Option<PathBuf> {
        let bench = self.bench.as_ref()?;
        match &bench.sql {
            Some(run) => Some(run.data.config_dir()),
            None => bench.sql_config.clone(),
        }
    }
}

fn open_transaction(window: &SqlWindow) -> bool {
    let worker = window.worker.as_ref();
    window.in_transaction || worker.is_some_and(ConnWorker::in_transaction)
}

/// By its extension: `.db`, `.sqlite` or `.sqlite3`.
pub(super) fn is_sqlite_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["db", "sqlite", "sqlite3"]
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    })
}

/// `name`, or `name 2`, `name 3`…
fn unique_name(list: &[SqlConnection], name: &str) -> String {
    let taken = |n: &str| list.iter().any(|c| c.name == n);
    if !taken(name) {
        return name.to_owned();
    }
    (2u32..)
        .map(|i| format!("{name} {i}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(text: &str) -> CodeBuffer {
        let mut buffer = CodeBuffer::empty();
        buffer.insert_text(text);
        buffer.cursor = CursorPos {
            line: 0,
            byte_col: 0,
        };
        buffer.anchor = None;
        buffer
    }

    #[test]
    fn run_takes_the_cursor_statement_the_selection_or_all() {
        let mut b = buffer("select 1;\nselect 2;\nselect 3;");
        b.cursor = CursorPos {
            line: 1,
            byte_col: 3,
        };
        assert_eq!(statements_to_run(&b, false), [(10, "select 2".to_owned())]);
        assert_eq!(statements_to_run(&b, true).len(), 3);
        b.anchor = Some(CursorPos {
            line: 2,
            byte_col: 0,
        });
        b.cursor = CursorPos {
            line: 2,
            byte_col: 6,
        };
        assert_eq!(statements_to_run(&b, false), [(20, "select".to_owned())]);
    }

    #[test]
    fn offsets_and_names() {
        let b = buffer("ab\ncd");
        let at = CursorPos {
            line: 1,
            byte_col: 1,
        };
        assert_eq!(offset_of(&b, at), 4);
        assert_eq!(position_of(&b, 4), at);
        let mut one = SqlConnection::temporary(Path::new("a.db"));
        one.name = "a".into();
        assert_eq!(unique_name(&[one], "a"), "a 2");
    }
}
