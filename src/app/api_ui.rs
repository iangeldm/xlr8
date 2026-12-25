//! The API client inside the app (SPEC 28): its state (created when the API
//! tab or an endpoint window opens, freed when both are gone), the panel, the
//! endpoint windows, menus, dialogs and the requests' events.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::extensions_ui::Release;
use super::{App, Prompt};
use crate::api::capture::{path_at_line, path_of};
use crate::api::model::{
    ApiProject, Auth, Body, Capture, Endpoint, FormValue, HistoryEntry, Item, KeyLocation, Method,
    new_id,
};
use crate::api::run::Job;
use crate::api::secrets::{NO_KEYRING, accounts, auth_account};
use crate::api::store::{self, Location};
use crate::api::vars::Resolver;
use crate::api::{ApiEvent, ApiState, Pick, Sink, curl, history, import, request};
use crate::bindings::Action;
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::event::{TabId, UserEvent};
use crate::extensions::ExtensionId;
use crate::extensions::hangup::Hangup;
use crate::input::Mods;
use crate::input::reach::Reach;
use crate::ports::PortState;
use crate::project::ProjectEvent;
use crate::project::env::EnvSource;
use crate::ui::api::environments::{DialogAction, EnvDialog};
use crate::ui::api::tree::{self, ApiPanel, Renaming, RowDrag, RowKind};
use crate::ui::api::window::{
    ApiWindow, Focus, ResponseInfo, Run, WindowAction, WindowContext, method_labels,
};
use crate::ui::api::{ApiWidget, Field, RequestTab, ResponseTab};
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::settings::controls::{EditOutcome, LineEdit};
use crate::ui::sidebar::ToolsTab;
use crate::ui::state::WidgetId;
use crate::ui::toast::ToastKind;
use crate::ui::viewer::{DiffView, TabView};
use crate::ui::widgets::ButtonKind;

/// What a menu item of the client does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ApiMenuAction {
    SelectProject(u16),
    SelectEnv(u16),
    NoEnv,
    NewProject,
    Import,
    Environments,
    MoveToRepo,
    CopyToLocal,
    RenameProject,
    DeleteProject,
    NewEndpoint,
    NewFolder,
    Rename,
    Duplicate,
    Delete,
    Method(Method),
    ProjectAuth(u8),
    FolderAuth(u8),
    Port(u16),
    CopyCurl,
    CopyCurlSecrets,
    ImportCurl,
    SaveAsVariable,
    OpenItem,
    CopyUrl,
    CopyItemCurl,
    Cut,
    Copy,
    CopyAll,
    Paste,
    SelectAll,
    Find,
}

pub(super) struct ApiMenu {
    pub(super) menu: ContextMenu<ApiMenuAction>,
    /// The tree row it opened on.
    row: Option<String>,
    /// The endpoint window it opened from.
    window: Option<TabId>,
    /// The capture source of «Save as variable…».
    source: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) enum ApiConfirm {
    DeleteItem(String),
    DeleteProject,
    /// Send a request that is not idempotent again, to save it whole.
    SaveFull(u64, PathBuf),
}

/// The environments dialog and where it returns.
pub(super) struct ApiDialog {
    pub(super) dialog: EnvDialog,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl App {
    // -----------------------------------------------------------------------
    // Lifecycle

    /// Whether something of the client is on screen.
    fn api_wanted(&self) -> bool {
        self.extension_on(ExtensionId::Api)
            && wanted(
                self.tools_visible(),
                self.tools_tab,
                self.tabs
                    .tabs()
                    .iter()
                    .any(|t| matches!(t.view, TabView::Api(_))),
            )
    }

    /// The client's state, created on first use.
    fn api_ensure(&mut self) -> bool {
        if self.api.is_some() {
            return true;
        }
        let Some(data) = self.data_dir.clone() else {
            return false;
        };
        let proxy = self.proxy.clone();
        let sink: Sink = Arc::new(move |event| {
            let _ = proxy.send_event(UserEvent::Api(Box::new(event)));
        });
        let mut state = Box::new(ApiState::new(&data, sink));
        self.api_owns_highlighter = self.highlight_worker.is_none();
        self.api_owns_linter = self.lint_worker.is_none();
        state.list(self.active_cwd());
        self.api = Some(state);
        self.sidebar.api.message = Some("Loading…".to_owned());
        true
    }

    fn active_cwd(&self) -> Option<PathBuf> {
        self.active_tab().and_then(|t| t.cwd.clone())
    }

    /// Runs before the loop waits: creates or frees the state, writes what is
    /// due and returns the next deadline.
    pub(super) fn api_tick(&mut self, now: Instant) -> Option<Instant> {
        let wanted = self.api_wanted();
        if wanted {
            if self.api.is_none() && self.api_ensure() {
                self.schedule_redraw();
            }
        } else if self.api.is_some() {
            self.api_release();
        }
        let port = self.api_ports().first().copied();
        if self.api.is_some() && self.sidebar.api.port != port {
            self.sidebar.api.port = port;
            self.schedule_redraw();
        }
        let cwd = self.active_cwd();
        let state = self.api.as_mut()?;
        // Another folder may be in another repository.
        if state.listed() && cwd.is_some() && state.cwd != cwd {
            state.list(cwd);
        }
        let (saved, mut next) = state.flush(now, false);
        for id in saved {
            for tab in self.tabs.tabs_mut() {
                if let TabView::Api(w) = &mut tab.view
                    && w.project == id
                {
                    w.dirty = false;
                }
            }
            self.schedule_redraw();
        }
        // The «waiting for the keyring» hint needs one more frame.
        for tab in self.tabs.tabs() {
            if let TabView::Api(w) = &tab.view
                && let Run::Running {
                    started,
                    keyring: true,
                    ..
                } = w.run
            {
                let at = started + crate::ui::api::window::KEYRING_HINT;
                if at > now {
                    next = Some(next.map_or(at, |n| n.min(at)));
                } else if self.api_keyring_hinted != Some(started) {
                    self.api_keyring_hinted = Some(started);
                    self.redraw_at = Some(now);
                }
            }
        }
        next
    }

    /// What turning it off closes.
    pub(super) fn api_work(&self) -> Vec<String> {
        let running = self.api.as_ref().map_or(0, |s| s.in_flight.len());
        let is_window = |t: &&crate::tabs::Tab| matches!(t.view, TabView::Api(_));
        let windows = self.tabs.tabs().iter().filter(is_window).count();
        [
            (running, "request in progress", "requests in progress"),
            (windows, "request window", "request windows"),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
        .collect()
    }

    /// Turns the client off: once everything is written, its requests and
    /// windows go. [`Self::api_tick`] frees the rest.
    pub(super) fn api_off(&mut self) -> Release {
        if let Some(state) = &mut self.api {
            if !state.write_all() {
                return Release::Later;
            }
            state.cancel_all();
        }
        self.close_windows_of(|view| matches!(view, TabView::Api(_)));
        Release::Done
    }

    /// Frees the client: pending changes are written, requests cancelled.
    fn api_release(&mut self) {
        if let Some(mut state) = self.api.take() {
            state.flush(Instant::now(), true);
            state.io.finish();
        }
        self.sidebar.api = ApiPanel::default();
        // The workers the client's editors started go with it, unless a
        // file or diff still uses them.
        if self.tabs.tabs().iter().all(|t| t.view.is_terminal()) {
            if self.api_owns_highlighter {
                self.highlight_worker = None;
            }
            if self.api_owns_linter {
                self.lint_worker = None;
            }
        }
        // Shaped text of the client's rows and responses.
        self.text_cache.clear();
        self.schedule_redraw();
        if matches!(
            self.prompt,
            Prompt::ApiTree | Prompt::ApiMenu(_) | Prompt::ApiConfirm(_) | Prompt::ApiDialog(_)
        ) {
            self.prompt = Prompt::None;
        }
    }

    /// Writes pending changes before xlr8 closes.
    pub(super) fn api_shutdown(&mut self) {
        if let Some(state) = &mut self.api {
            state.flush(Instant::now(), true);
            state.cancel_all();
        }
    }

    // -----------------------------------------------------------------------
    // Events

    pub(super) fn on_api_event(&mut self, event: ApiEvent) {
        match event {
            ApiEvent::Listed {
                projects,
                index,
                repo,
            } => {
                let Some(state) = &mut self.api else { return };
                if let Some(path) = state.on_listed(projects, index, repo) {
                    state.load(path);
                }
                self.sidebar.api.message = None;
                self.api_sync_panel();
            }
            ApiEvent::Loaded { path, result } => {
                let Some(state) = &mut self.api else { return };
                match result {
                    Ok(found) => {
                        let (loaded, local) = *found;
                        state.on_loaded(path, loaded, local);
                        self.sidebar.api.message = None;
                    }
                    Err(error) => self.sidebar.api.message = Some(error),
                }
                self.api_sync_panel();
                self.api_sync_windows();
            }
            ApiEvent::Stage { id, keyring } => {
                self.api_with_run(id, |run| {
                    let started = match run {
                        Run::Running { started, .. } => *started,
                        _ => Instant::now(),
                    };
                    *run = Run::Running {
                        id,
                        started,
                        keyring,
                    };
                });
            }
            ApiEvent::Done { id, result } => self.on_api_done(id, result),
            ApiEvent::History { endpoint, entries } => {
                for tab in self.tabs.tabs_mut() {
                    if let TabView::Api(w) = &mut tab.view
                        && w.endpoint == endpoint
                    {
                        w.history = Some(entries.clone());
                        w.checked.clear();
                        w.list_scroll = 0;
                    }
                }
            }
            ApiEvent::Changed { open } => {
                let cwd = self.active_cwd();
                let Some(state) = &mut self.api else { return };
                if let Some(path) = open {
                    state.load(path);
                }
                state.list(cwd);
            }
            ApiEvent::Toast { error, text } => {
                let kind = if error {
                    ToastKind::Error
                } else {
                    ToastKind::Info
                };
                self.push_toast(kind, text);
            }
            ApiEvent::Written(result) => self.extension_released(ExtensionId::Api, result),
            ApiEvent::Picked { purpose, path } => self.on_api_picked(purpose, path),
            ApiEvent::Clipboard { text } => self.on_api_curl_ready(text),
            ApiEvent::Imported { id, path } => self.on_api_imported(id, path),
        }
        self.redraw_detached();
        self.schedule_redraw();
    }

    /// Applies `f` to the run of the window waiting for request `id`.
    fn api_with_run(&mut self, id: u64, f: impl FnOnce(&mut Run)) {
        for tab in self.tabs.tabs_mut() {
            if let TabView::Api(w) = &mut tab.view
                && w.run.in_flight() == Some(id)
            {
                f(&mut w.run);
                return;
            }
        }
    }

    fn on_api_done(&mut self, id: u64, result: Result<Box<crate::api::run::Outcome>, String>) {
        let keep = self.settings.config.api.history_per_endpoint;
        let doc = self.api_doc_id();
        let Some(state) = &mut self.api else { return };
        let (done, started) = state.finished(id);
        for next in started {
            self.api_with_run(next, |run| {
                *run = Run::Running {
                    id: next,
                    started: Instant::now(),
                    keyring: false,
                };
            });
        }
        let Some(done) = done else { return };
        // Cancelled: the window already shows it.
        if done.cancel.cancelled() {
            return;
        }
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                if done.saving {
                    self.push_toast(ToastKind::Error, error);
                } else {
                    self.api_with_run(id, |run| *run = Run::Failed(error));
                }
                return;
            }
        };
        let Some(state) = &mut self.api else { return };
        if let Some(path) = &outcome.saved {
            let text = format!("Saved to {}", path.display());
            self.push_toast(ToastKind::Info, text);
            return;
        }
        if !outcome.captured.is_empty()
            && let Some(p) = state.open.get_mut(&done.project)
        {
            for (scope, name, value) in &outcome.captured {
                p.local
                    .values
                    .entry(scope.clone())
                    .or_default()
                    .insert(name.clone(), value.clone());
            }
            state.touch_local(&done.project, Instant::now());
        }
        let store = state.store.clone();
        let (project, endpoint) = (done.project.clone(), done.endpoint.clone());
        let entry = outcome.history.clone();
        state.io.submit(move || {
            if let Err(err) = history::push(&store.history_dir(&project), &endpoint, entry, keep) {
                log::warn!("api: cannot save the history: {err}");
            }
        });
        let mut info = Some(*outcome.info);
        for tab in self.tabs.tabs_mut() {
            if let TabView::Api(w) = &mut tab.view
                && w.run.in_flight() == Some(id)
                && let Some(info) = info.take()
            {
                w.history = None;
                w.show(info, doc);
            }
        }
        self.api_sync_windows();
        self.api_open_highlights();
    }

    fn api_doc_id(&mut self) -> u64 {
        self.viewer_request += 1;
        self.viewer_request
    }

    /// Opens the highlighting of the editors that just loaded.
    fn api_open_highlights(&mut self) {
        let mut open = Vec::new();
        for tab in self.tabs.tabs_mut() {
            if let TabView::Api(w) = &mut tab.view {
                for hl in std::mem::take(&mut w.pending_highlight) {
                    let view = if w.body.doc_id == Some(hl.doc) {
                        &mut w.body
                    } else {
                        &mut w.response
                    };
                    open.push(view.open_highlight(hl));
                }
            }
        }
        self.send_highlights(open);
    }

    /// Sends `requests` to `highlight-worker`, which starts with the first.
    pub(super) fn send_highlights(
        &mut self,
        requests: Vec<crate::files::highlight::HighlightRequest>,
    ) {
        use crate::files::highlight::HighlightWorker;
        if requests.is_empty() {
            return;
        }
        let proxy = &self.proxy;
        let worker = self
            .highlight_worker
            .get_or_insert_with(|| HighlightWorker::spawn(proxy.clone()));
        for request in requests {
            worker.request(request);
        }
    }

    // -----------------------------------------------------------------------
    // Sync

    /// Rebuilds the panel's rows from the selected project.
    pub(super) fn api_sync_panel(&mut self) {
        let Some(state) = &self.api else { return };
        let panel = &mut self.sidebar.api;
        let Some(loaded) = state.current_project() else {
            panel.project = None;
            panel.environments.clear();
            panel.rows.clear();
            return;
        };
        let project = &loaded.project;
        panel.read_only = loaded.read_only;
        panel.project = Some(project.name.clone());
        panel.repo = loaded.location == Location::Repo;
        panel.requests = project.endpoint_ids().len();
        panel.environments = project
            .environments
            .iter()
            .map(|e| e.name.clone())
            .collect();
        panel.active_env = loaded
            .local
            .active_environment
            .as_deref()
            .and_then(|id| project.environments.iter().position(|e| e.id == id));
        let expanded = loaded.local.expanded.iter().cloned().collect();
        panel.rows = tree::rows(project, &expanded, &panel.filter);
        if loaded.read_only {
            panel.message = Some(store::NEWER_FORMAT.to_owned());
        }
    }

    fn api_ports(&self) -> Vec<u16> {
        let group = self.active_tab().map(|t| t.group);
        let mut found: Vec<(Instant, u16)> = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| Some(t.group) == group)
            .flat_map(|t| t.ports.urls.iter())
            .filter(|u| u.state == PortState::Listening)
            .map(|u| (u.seen, u.port))
            .collect();
        found.sort_by_key(|(seen, _)| std::cmp::Reverse(*seen));
        let mut out = Vec::new();
        for (_, port) in found {
            if !out.contains(&port) {
                out.push(port);
            }
        }
        out
    }

    /// Whether the client's project is the repository's.
    fn api_repo_of(&self, project: &str) -> Option<PathBuf> {
        let state = self.api.as_ref()?;
        let repo = state.repo.as_ref()?;
        let loaded = state.open.get(project)?;
        loaded
            .path
            .starts_with(crate::api::store::repo_dir(repo))
            .then(|| repo.clone())
    }

    /// Where `{{env.X}}` is read for `project`: the repository's chosen
    /// `.env`, else the focused terminal's.
    fn api_env_source(&self, project: &str) -> Option<EnvSource> {
        let (cwd, root) = match self.api_repo_of(project) {
            Some(repo) => (repo.clone(), repo),
            None => self.terminal_folders()?,
        };
        Some(EnvSource {
            cwd,
            root,
            recents: self.recent_path(),
        })
    }

    pub(super) fn terminal_folders(&self) -> Option<(PathBuf, PathBuf)> {
        let tab = self.search_terminal()?;
        let cwd = tab.cwd.clone()?;
        let root = tab.project_root.clone().unwrap_or_else(|| cwd.clone());
        Some((cwd, root))
    }

    fn api_env_keys(&self, project: &str) -> &[String] {
        if self.api_repo_of(project).is_some() {
            &self.api_env.repo_keys
        } else {
            &self.api_env.terminal_keys
        }
    }

    /// Lists the `.env` keys again when the client is in use and the folders
    /// it reads them from changed. Cheap: it runs before every wait.
    pub(super) fn sync_api_env(&mut self) {
        let Some(state) = &self.api else {
            self.api_env = ApiEnv::default();
            return;
        };
        let repo = state.repo.clone();
        let terminal = self.terminal_folders();
        if terminal != self.api_env.terminal {
            self.api_env.terminal.clone_from(&terminal);
            if let Some((cwd, root)) = terminal {
                self.load_env_keys(cwd, root, false);
            }
        }
        if repo != self.api_env.repo {
            self.api_env.repo.clone_from(&repo);
            if let Some(repo) = repo {
                self.load_env_keys(repo.clone(), repo, true);
            }
        }
    }

    /// Forgets what was listed, so the next wait lists it again.
    pub(super) fn refresh_api_env(&mut self) {
        self.api_env.terminal = None;
        self.api_env.repo = None;
    }

    fn load_env_keys(&self, cwd: PathBuf, root: PathBuf, repo: bool) {
        let source = EnvSource {
            cwd,
            root,
            recents: self.recent_path(),
        };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let keys = source.pairs().into_iter().map(|p| p.key).collect();
            let event = ProjectEvent::ApiEnv { repo, keys };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_api_env(&mut self, repo: bool, keys: Vec<String>) {
        let slot = if repo {
            &mut self.api_env.repo_keys
        } else {
            &mut self.api_env.terminal_keys
        };
        if *slot != keys {
            *slot = keys;
            self.api_sync_windows();
            self.schedule_redraw();
        }
    }

    fn api_context(&self, project: &str, endpoint: &str) -> Option<WindowContext> {
        let loaded = self.api.as_ref()?.open.get(project)?;
        let ports = self.api_ports();
        let (auth, owner, _) = loaded.project.effective_auth(endpoint);
        // The source of an inherited auth is the first ancestor that sets it.
        let auth_from = if owner == loaded.project.id {
            format!("Project {}", loaded.project.name)
        } else {
            loaded
                .project
                .item(&owner)
                .map_or_else(String::new, |i| format!("Folder {}", i.name()))
        };
        let config = &self.settings.config.api;
        let mut resolver = Resolver::new(&loaded.project, &loaded.local, ports.first().copied());
        for key in self.api_env_keys(project) {
            resolver.add_env(key, None);
        }
        Some(WindowContext {
            resolver,
            auth,
            auth_from,
            ports,
            default_timeout: config.timeout_secs,
            default_max_mb: config.max_response_mb,
            default_follow: config.follow_redirects,
            default_redirects: config.max_redirects,
            folders: loaded
                .project
                .ancestors(endpoint)
                .iter()
                .map(|f| f.name().to_owned())
                .collect(),
        })
    }

    /// Refreshes the windows from their projects; those of a deleted
    /// endpoint close.
    pub(super) fn api_sync_windows(&mut self) {
        let windows: Vec<(TabId, String, String)> = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|t| match &t.view {
                TabView::Api(w) => Some((t.id, w.project.clone(), w.endpoint.clone())),
                _ => None,
            })
            .collect();
        for (id, project, endpoint) in windows {
            let Some(loaded) = self.api.as_ref().and_then(|s| s.open.get(&project)) else {
                continue;
            };
            let Some(ep) = loaded.project.endpoint(&endpoint).cloned() else {
                self.pending_force_closes.push(id);
                continue;
            };
            let read_only = loaded.read_only;
            let context = self.api_context(&project, &endpoint);
            let doc = self.api_doc_id();
            if let Some(tab) = self.tabs.get_mut(id)
                && let TabView::Api(w) = &mut tab.view
            {
                if let Some(context) = context {
                    w.ctx = context;
                }
                w.read_only = read_only;
                let body_changed = w.ep.body != ep.body;
                w.ep = ep;
                if body_changed || w.body.buffer.is_none() {
                    w.load_body(doc);
                } else {
                    w.check_body();
                }
            }
        }
        self.api_open_highlights();
    }

    /// Writes the window's copy into its project.
    fn api_commit(&mut self, tab: TabId) {
        let Some(t) = self.tabs.get_mut(tab) else {
            return;
        };
        let TabView::Api(w) = &mut t.view else { return };
        let (project, ep) = (w.project.clone(), w.ep.clone());
        let Some(state) = &mut self.api else { return };
        let Some(loaded) = state.open.get_mut(&project) else {
            return;
        };
        if loaded.read_only {
            return;
        }
        let Some(target) = loaded.project.endpoint_mut(&ep.id) else {
            return;
        };
        if *target == ep {
            return;
        }
        let renamed = target.method != ep.method || target.name != ep.name;
        let filtering = !self.sidebar.api.filter.is_empty();
        *target = ep;
        state.touch(&project, Instant::now());
        let context = {
            let endpoint = match &self.tabs.get(tab).map(|t| &t.view) {
                Some(TabView::Api(w)) => w.endpoint.clone(),
                _ => return,
            };
            self.api_context(&project, &endpoint)
        };
        if let Some(t) = self.tabs.get_mut(tab)
            && let TabView::Api(w) = &mut t.view
        {
            w.dirty = true;
            if let Some(context) = context {
                w.ctx = context;
            }
            w.check_body();
        }
        if renamed || filtering {
            self.api_sync_panel();
        }
    }

    /// The body editor changed (called with the focused editor).
    pub(super) fn api_body_edited(&mut self) {
        let Some(tab) = self.tabs.active().map(|t| t.id) else {
            return;
        };
        if let Some(t) = self.tabs.get_mut(tab)
            && let TabView::Api(w) = &mut t.view
        {
            let changed = w.sync_body();
            w.complete_body();
            if changed {
                self.api_commit(tab);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Windows

    /// Opens (or focuses) the window of an endpoint of the current project.
    pub(super) fn api_open_endpoint(&mut self, endpoint: &str) {
        let existing = self.tabs.tabs().iter().find_map(|t| match &t.view {
            TabView::Api(w) if w.endpoint == endpoint => Some(t.id),
            _ => None,
        });
        if let Some(id) = existing {
            self.focus_pane(id);
            self.schedule_redraw();
            return;
        }
        let Some(loaded) = self.api.as_ref().and_then(|s| s.current_project()) else {
            return;
        };
        let project = loaded.project.id.clone();
        let Some(ep) = loaded.project.endpoint(endpoint).cloned() else {
            return;
        };
        let read_only = loaded.read_only;
        let Some(context) = self.api_context(&project, endpoint) else {
            return;
        };
        let doc = self.api_doc_id();
        let mut window = ApiWindow::new(&project, ep, context);
        window.read_only = read_only;
        window.load_body(doc);
        self.spawn_viewer_tab();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let old = std::mem::replace(&mut tab.view, TabView::Api(Box::new(window)));
        self.forget_highlights(old);
        self.prompt = Prompt::None;
        self.api_open_highlights();
        self.schedule_redraw();
    }

    fn api_window(&self, tab: TabId) -> Option<&ApiWindow> {
        match &self.tabs.get(tab)?.view {
            TabView::Api(w) => Some(w),
            _ => None,
        }
    }

    fn api_window_mut(&mut self, tab: TabId) -> Option<&mut ApiWindow> {
        match &mut self.tabs.get_mut(tab)?.view {
            TabView::Api(w) => Some(w),
            _ => None,
        }
    }

    /// The active tab, when it is an endpoint window.
    pub(super) fn api_active(&self) -> Option<TabId> {
        let tab = self.tabs.active()?;
        matches!(tab.view, TabView::Api(_)).then_some(tab.id)
    }

    fn api_actions(&mut self, tab: TabId, actions: Vec<WindowAction>) {
        for action in actions {
            self.api_action(tab, action);
        }
        self.schedule_redraw();
    }

    fn api_action(&mut self, tab: TabId, action: WindowAction) {
        let Some(window) = self.api_window(tab) else {
            return;
        };
        let (project, endpoint) = (window.project.clone(), window.endpoint.clone());
        match action {
            WindowAction::Edited => self.api_commit(tab),
            WindowAction::SendOrCancel => self.api_send(tab),
            WindowAction::SetSecret(value) => {
                let field = window.ep.auth.secret_field();
                if let Some(field) = field {
                    self.api_store_secret(auth_account(&project, &endpoint, field), value);
                }
            }
            WindowAction::MethodMenu => {
                let items = method_labels()
                    .map(|(m, label)| MenuItem::new(label, None, ApiMenuAction::Method(m)))
                    .collect();
                self.api_show_menu(items, None, Some(tab));
            }
            WindowAction::SetBody(kind) => self.api_set_body(tab, kind),
            WindowAction::SetAuth(kind) => {
                if let Some(w) = self.api_window_mut(tab) {
                    let next = auth_of(kind);
                    // Picking the current kind keeps what was typed.
                    if std::mem::discriminant(&w.ep.auth) != std::mem::discriminant(&next) {
                        w.ep.auth = next;
                        self.api_commit(tab);
                    }
                }
            }
            WindowAction::CopyCurl => self.api_copy_curl(tab, false),
            WindowAction::CopyBody => {
                if let Run::Done(info) = &window.run {
                    let text = info.text.to_string();
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    self.push_toast(ToastKind::Info, "Response copied".to_owned());
                }
            }
            WindowAction::Find => {
                if let Some(w) = self.api_window_mut(tab) {
                    w.focus = Focus::Response;
                    self.open_viewer_search();
                }
            }
            WindowAction::PortMenu => {
                let ports = window.ctx.ports.clone();
                let mut items = vec![MenuItem::new(
                    "Latest detected",
                    None,
                    ApiMenuAction::Port(0),
                )];
                items.extend(
                    ports
                        .into_iter()
                        .map(|p| MenuItem::new(p.to_string(), None, ApiMenuAction::Port(p))),
                );
                self.api_show_menu(items, None, Some(tab));
            }
            WindowAction::WindowMenu => {
                let items = vec![
                    MenuItem::new("Copy as cURL", Some(Icon::Copy), ApiMenuAction::CopyCurl),
                    MenuItem::new(
                        "Copy as cURL with secrets",
                        Some(Icon::Warning),
                        ApiMenuAction::CopyCurlSecrets,
                    ),
                    MenuItem::new(
                        "Import cURL from clipboard…",
                        Some(Icon::Download),
                        ApiMenuAction::ImportCurl,
                    )
                    .group(),
                ];
                self.api_show_menu(items, None, Some(tab));
            }
            WindowAction::ToggleHistory => {
                let Some(window) = self.api_window_mut(tab) else {
                    return;
                };
                if window.history.take().is_some() {
                    window.checked.clear();
                    return;
                }
                let Some(state) = &self.api else { return };
                let dir = state.store.history_dir(&project);
                let sink = Arc::clone(&state.sink);
                state.io.submit(move || {
                    let entries = history::load(&dir, &endpoint);
                    sink(ApiEvent::History { endpoint, entries });
                });
            }
            WindowAction::HistoryPick(index) => {
                let entry = window
                    .history
                    .as_ref()
                    .and_then(|h| h.get(usize::from(index)))
                    .cloned();
                if let Some(entry) = entry {
                    let doc = self.api_doc_id();
                    if let Some(window) = self.api_window_mut(tab) {
                        if window.run.in_flight().is_some() {
                            return;
                        }
                        window.history = None;
                        window.show(from_history(&entry), doc);
                    }
                    self.api_open_highlights();
                }
            }
            WindowAction::Compare => self.api_compare(tab),
            WindowAction::SaveBody => self.api_pick_save(Pick::SaveBody(tab.0)),
            WindowAction::SaveFull => self.api_pick_save(Pick::SaveFull(tab.0)),
            WindowAction::ChooseBinary => self.api_pick_open(Pick::Binary(tab.0)),
            WindowAction::ChooseFormFile(i) => self.api_pick_open(Pick::FormFile(tab.0, i)),
            WindowAction::CopyHeaders => {
                if let Run::Done(info) = &window.run {
                    let text: Vec<String> = info
                        .headers
                        .iter()
                        .map(|(n, v)| format!("{n}: {v}"))
                        .collect();
                    self.clipboard
                        .store(ClipboardKind::Clipboard, text.join("\n"));
                }
            }
            WindowAction::ImportCurl(text) => self.api_apply_curl(tab, &text),
            WindowAction::Format => {
                let doc = self.api_doc_id();
                if let Some(w) = self.api_window_mut(tab)
                    && !w.format_body(doc)
                {
                    self.push_toast(ToastKind::Error, "The body is not valid JSON".to_owned());
                }
                self.api_commit(tab);
                self.api_open_highlights();
            }
        }
    }

    /// Writes a secret to the keyring on `api-io`.
    fn api_store_secret(&mut self, account: String, value: String) {
        let Some(state) = &self.api else { return };
        let (secrets, sink) = (state.secrets.clone(), Arc::clone(&state.sink));
        state.io.submit(move || {
            if !secrets.set(&account, &value) {
                sink(ApiEvent::Toast {
                    error: true,
                    text: NO_KEYRING.to_owned(),
                });
            }
        });
    }

    fn api_delete_secrets(&mut self, found: Vec<String>) {
        let Some(state) = &self.api else { return };
        let secrets = state.secrets.clone();
        state.io.submit(move || {
            for account in found {
                secrets.delete(&account);
            }
        });
    }

    // -----------------------------------------------------------------------
    // Requests

    /// `api_send` and the button: sends, or cancels the one in flight.
    pub(super) fn api_send(&mut self, tab: TabId) {
        let actions = self
            .api_window_mut(tab)
            .and_then(ApiWindow::blur)
            .into_iter()
            .collect::<Vec<_>>();
        for action in actions {
            self.api_action(tab, action);
        }
        let Some(window) = self.api_window(tab) else {
            return;
        };
        if let Some(id) = window.run.in_flight() {
            if let Some(state) = &mut self.api {
                state.cancel(id);
            }
            if let Some(w) = self.api_window_mut(tab) {
                w.run = Run::Failed("Cancelled".to_owned());
            }
            self.schedule_redraw();
            return;
        }
        if let Some(job) = self.api_job(tab, None) {
            let id = job.id;
            let Some(state) = &mut self.api else { return };
            let running = state.submit(job);
            if let Some(w) = self.api_window_mut(tab) {
                w.history = None;
                w.run = if running {
                    Run::Running {
                        id,
                        started: Instant::now(),
                        keyring: false,
                    }
                } else {
                    Run::Queued(id)
                };
            }
        }
        self.schedule_redraw();
    }

    fn api_job(&mut self, tab: TabId, save_to: Option<PathBuf>) -> Option<Job> {
        self.api_commit(tab);
        let window = self.api_window(tab)?;
        let (project, endpoint) = (window.project.clone(), window.endpoint.clone());
        let port = window.ctx.ports.first().copied();
        let config = self.settings.config.api.clone();
        let env = self.api_env_source(&project);
        let state = self.api.as_mut()?;
        let loaded = state.open.get(&project)?;
        let (project, local) = (loaded.project.clone(), loaded.local.clone());
        Some(Job {
            id: state.next_id(),
            project,
            local,
            port,
            endpoint,
            config,
            secrets: state.secrets.clone(),
            env,
            roots: state.roots.clone(),
            cancel: Hangup::default(),
            save_to,
        })
    }

    /// The diff of the two checked history entries, in its own window.
    fn api_compare(&mut self, tab: TabId) {
        let Some(window) = self.api_window(tab) else {
            return;
        };
        let Some(history) = &window.history else {
            return;
        };
        let mut picked: Vec<usize> = window.checked.iter().map(|&i| usize::from(i)).collect();
        // Older on the left.
        picked.sort_unstable_by(|a, b| b.cmp(a));
        let [old, new] = picked[..] else { return };
        let (Some(old), Some(new)) = (history.get(old), history.get(new)) else {
            return;
        };
        let title = format!("{} · responses", window.ep.name);
        let now = now_ms();
        let side = |e: &HistoryEntry| {
            let media = media_of(&e.headers);
            (
                crate::api::run::shown_text(e.body.as_bytes(), &media).0,
                format!(
                    "{} · {}",
                    e.status,
                    crate::ui::api::window::age(now - e.at_unix_ms)
                ),
            )
        };
        let (old_text, old_label) = side(old);
        let (new_text, new_label) = side(new);
        let mut view = DiffView::from_texts(&title, &old_label, &new_label);
        let request = self.api_doc_id();
        view.request = request;
        self.spawn_viewer_tab();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let old = std::mem::replace(&mut tab.view, TabView::Diff(Box::new(view)));
        self.forget_highlights(old);
        // The diff is computed off the UI thread.
        let proxy = self.proxy.clone();
        if let Some(state) = &self.api {
            state.io.submit(move || {
                let model = crate::files::diff::compute(
                    crate::files::diff::DiffMode::All,
                    &old_text,
                    &new_text,
                );
                let _ = proxy.send_event(UserEvent::DiffReady {
                    request,
                    version: None,
                    result: Ok(model),
                    media: None,
                });
            });
        }
    }

    // -----------------------------------------------------------------------
    // cURL

    fn api_copy_curl(&mut self, tab: TabId, with_secrets: bool) {
        self.api_commit(tab);
        let Some(window) = self.api_window(tab) else {
            return;
        };
        let (project, endpoint) = (window.project.clone(), window.endpoint.clone());
        let port = window.ctx.ports.first().copied();
        let config = self.settings.config.api.clone();
        let Some(state) = &self.api else { return };
        let Some(loaded) = state.open.get(&project) else {
            return;
        };
        if !with_secrets {
            match request::prepare(
                &loaded.project,
                &loaded.local,
                port,
                &endpoint,
                &config,
                None,
                None,
            ) {
                Ok(prepared) => {
                    self.clipboard
                        .store(ClipboardKind::Clipboard, curl::export(&prepared));
                    self.push_toast(ToastKind::Info, "Copied as cURL".to_owned());
                }
                Err(err) => self.push_toast(ToastKind::Error, err),
            }
            return;
        }
        let env = self.api_env_source(&project);
        let Some(state) = &self.api else { return };
        let Some(loaded) = state.open.get(&project) else {
            return;
        };
        // Reading the keyring can block: not here.
        let (project, local) = (loaded.project.clone(), loaded.local.clone());
        let (secrets, sink) = (state.secrets.clone(), Arc::clone(&state.sink));
        state.io.submit(move || {
            match request::prepare(
                &project,
                &local,
                port,
                &endpoint,
                &config,
                Some(&secrets),
                env.as_ref(),
            ) {
                Ok(prepared) => sink(ApiEvent::Clipboard {
                    text: curl::export(&prepared),
                }),
                Err(text) => sink(ApiEvent::Toast { error: true, text }),
            }
        });
    }

    pub(super) fn on_api_curl_ready(&mut self, text: String) {
        self.clipboard.store(ClipboardKind::Clipboard, text);
        self.push_toast(
            ToastKind::Warning,
            "Copied as cURL with secrets in the clipboard".to_owned(),
        );
    }

    /// Fills the window's endpoint from a pasted command.
    fn api_apply_curl(&mut self, tab: TabId, text: &str) {
        let parsed = match curl::parse(text) {
            Ok(parsed) => parsed,
            Err(err) => {
                self.push_toast(ToastKind::Error, err);
                return;
            }
        };
        let doc = self.api_doc_id();
        let Some(window) = self.api_window_mut(tab) else {
            return;
        };
        let mut ep = parsed.endpoint;
        ep.id.clone_from(&window.ep.id);
        // A new endpoint takes the command's name.
        if !window.ep.name.starts_with("New endpoint") {
            ep.name.clone_from(&window.ep.name);
        }
        ep.captures.clone_from(&window.ep.captures);
        window.ep = ep;
        window.load_body(doc);
        let account = window
            .ep
            .auth
            .secret_field()
            .map(|f| auth_account(&window.project, &window.endpoint, f));
        let insecure = window.ep.options.insecure_tls;
        if let (Some(account), Some(secret)) = (account, parsed.secret) {
            self.api_store_secret(account, secret);
        }
        self.api_commit(tab);
        self.api_open_highlights();
        let mut notes = Vec::new();
        if !parsed.ignored.is_empty() {
            notes.push(format!("Ignored: {}", parsed.ignored.join(" ")));
        }
        if insecure {
            notes.push("Certificate checks are off for this endpoint (-k)".to_owned());
        }
        if !notes.is_empty() {
            self.push_toast(ToastKind::Warning, notes.join(". "));
        }
    }

    // -----------------------------------------------------------------------
    // File dialogs

    fn api_pick_open(&mut self, purpose: Pick) {
        let mut dialog = rfd::AsyncFileDialog::new();
        if let Some(window) = &self.window {
            dialog = dialog.set_parent(window.as_ref());
        }
        if purpose == Pick::Import {
            dialog = dialog.add_filter("Postman or OpenAPI", &["json", "yaml", "yml"]);
        }
        let future = dialog.pick_file();
        self.api_await_file(purpose, future);
    }

    fn api_pick_save(&mut self, purpose: Pick) {
        let mut dialog = rfd::AsyncFileDialog::new().set_file_name("response");
        if let Some(window) = &self.window {
            dialog = dialog.set_parent(window.as_ref());
        }
        let future = dialog.save_file();
        self.api_await_file(purpose, future);
    }

    fn api_await_file(
        &mut self,
        purpose: Pick,
        future: impl std::future::Future<Output = Option<rfd::FileHandle>> + Send + 'static,
    ) {
        let proxy = self.proxy.clone();
        let spawned = crate::extensions::threads::spawn(
            crate::extensions::ExtensionId::Api,
            "api-dialog",
            move || {
                if let Some(file) = pollster::block_on(future) {
                    let path = file.path().to_path_buf();
                    let event = ApiEvent::Picked { purpose, path };
                    let _ = proxy.send_event(UserEvent::Api(Box::new(event)));
                }
            },
        );
        if let Err(err) = spawned {
            log::warn!("api: cannot open the file dialog: {err}");
        }
    }

    fn on_api_picked(&mut self, purpose: Pick, path: PathBuf) {
        match purpose {
            Pick::Import => self.api_import(path),
            Pick::Binary(tab) => {
                if let Some(w) = self.api_window_mut(TabId(tab))
                    && let Body::Binary { path: chosen } = &mut w.ep.body
                {
                    *chosen = Some(path);
                    self.api_commit(TabId(tab));
                }
            }
            Pick::FormFile(tab, i) => {
                if let Some(w) = self.api_window_mut(TabId(tab))
                    && let Body::FormData { fields } = &mut w.ep.body
                    && let Some(field) = fields.get_mut(usize::from(i))
                {
                    field.value = FormValue::File(path);
                    self.api_commit(TabId(tab));
                }
            }
            Pick::SaveBody(tab) => {
                let Some(w) = self.api_window(TabId(tab)) else {
                    return;
                };
                let Run::Done(info) = &w.run else { return };
                let raw = Arc::clone(&info.raw);
                let Some(state) = &self.api else { return };
                let sink = Arc::clone(&state.sink);
                state.io.submit(move || {
                    let (error, text) = match std::fs::write(&path, raw.as_slice()) {
                        Ok(()) => (false, format!("Saved to {}", path.display())),
                        Err(err) => (true, format!("{}: {err}", path.display())),
                    };
                    sink(ApiEvent::Toast { error, text });
                });
            }
            Pick::SaveFull(tab) => {
                let method = self.api_window(TabId(tab)).map(|w| w.ep.method);
                match method {
                    Some(m) if !m.is_idempotent() => {
                        let message = format!(
                            "Saving the whole body sends the {} request again.",
                            m.as_str()
                        );
                        self.api_confirm(
                            "Send the request again?",
                            message,
                            "Send",
                            ApiConfirm::SaveFull(tab, path),
                        );
                    }
                    Some(_) => self.api_save_full(TabId(tab), path),
                    None => {}
                }
            }
        }
    }

    fn api_save_full(&mut self, tab: TabId, path: PathBuf) {
        if let Some(job) = self.api_job(tab, Some(path))
            && let Some(state) = &mut self.api
        {
            state.submit(job);
            self.push_toast(ToastKind::Info, "Downloading the whole body…".to_owned());
        }
    }

    fn api_import(&mut self, path: PathBuf) {
        let Some(state) = &self.api else { return };
        let (store, secrets, sink) = (
            state.store.clone(),
            state.secrets.clone(),
            Arc::clone(&state.sink),
        );
        state.io.submit(move || {
            let imported = std::fs::read_to_string(&path)
                .map_err(|err| format!("{}: {err}", path.display()))
                .and_then(|text| import::import(&text));
            let imported = match imported {
                Ok(imported) => imported,
                Err(text) => return sink(ApiEvent::Toast { error: true, text }),
            };
            let target = store.new_local_path(&imported.project.id);
            if let Err(err) = store::save(&target, &imported.project) {
                return sink(ApiEvent::Toast {
                    error: true,
                    text: format!("Could not save the import: {err}"),
                });
            }
            let mut stored = true;
            for (account, value) in &imported.secrets {
                stored &= secrets.set(account, value);
            }
            if !stored {
                sink(ApiEvent::Toast {
                    error: true,
                    text: NO_KEYRING.to_owned(),
                });
            }
            let mut text = imported.summary();
            if !imported.warnings.is_empty() {
                text.push_str(": ");
                text.push_str(&imported.warnings.join("; "));
            }
            sink(ApiEvent::Toast { error: false, text });
            sink(ApiEvent::Imported {
                id: imported.project.id,
                path: target,
            });
        });
    }

    pub(super) fn on_api_imported(&mut self, id: String, path: PathBuf) {
        let cwd = self.active_cwd();
        let Some(state) = &mut self.api else { return };
        state.current = Some(id);
        state.load(path);
        state.list(cwd);
    }

    // -----------------------------------------------------------------------
    // Menus, confirmations and the environments dialog

    fn api_show_menu(
        &mut self,
        items: Vec<MenuItem<ApiMenuAction>>,
        row: Option<String>,
        window: Option<TabId>,
    ) {
        let [x, y] = self.api_menu_anchor;
        let menu = ContextMenu::new(items, Rect::new(x, y, 0.0, 0.0));
        self.prompt = Prompt::ApiMenu(Box::new(ApiMenu {
            menu,
            row,
            window,
            source: None,
        }));
        self.schedule_redraw();
    }

    fn api_confirm(&mut self, title: &str, message: String, yes: &str, purpose: ApiConfirm) {
        self.prompt = Prompt::ApiConfirm(Box::new(ConfirmDialog {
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

    pub(super) fn api_confirm_button(&mut self, button: u8) {
        if button == crate::ui::confirm_dialog::SURFACE
            || button == crate::ui::confirm_dialog::DONT_ASK
        {
            return;
        }
        let Prompt::ApiConfirm(dialog) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        if button != 0 {
            return;
        }
        match dialog.purpose {
            ApiConfirm::DeleteItem(id) => self.api_delete_item(&id),
            ApiConfirm::DeleteProject => self.api_delete_project(),
            ApiConfirm::SaveFull(tab, path) => self.api_save_full(TabId(tab), path),
        }
        self.schedule_redraw();
    }

    pub(super) fn api_confirm_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.api_confirm_button(0),
            Key::Named(NamedKey::Escape) => self.api_confirm_button(1),
            _ => {}
        }
        self.schedule_redraw();
    }

    fn api_delete_item(&mut self, id: &str) {
        let Some(state) = &mut self.api else { return };
        let Some(project) = state.current.clone() else {
            return;
        };
        let Some(loaded) = state.open.get_mut(&project) else {
            return;
        };
        let Some(item) = loaded.project.take(id) else {
            return;
        };
        // The secrets of everything under it.
        let mut gone = ApiProject::new("");
        gone.id.clone_from(&project);
        gone.items = vec![item];
        let endpoints = gone.endpoint_ids();
        let dir = state.store.history_dir(&project);
        state.io.submit(move || {
            for id in endpoints {
                let _ = std::fs::remove_file(history::path(&dir, &id));
            }
        });
        let found = accounts(&gone);
        state.touch(&project, Instant::now());
        self.api_delete_secrets(found);
        self.api_sync_panel();
        self.api_sync_windows();
    }

    fn api_delete_project(&mut self) {
        let Some(state) = &mut self.api else { return };
        let Some(id) = state.current.take() else {
            return;
        };
        let Some(loaded) = state.open.remove(&id) else {
            return;
        };
        let found = accounts(&loaded.project);
        let (store, sink, path) = (state.store.clone(), Arc::clone(&state.sink), loaded.path);
        state.projects.retain(|p| p.id != id);
        let project = id.clone();
        state.io.submit(move || {
            if let Err(err) = store.delete(&path, &project) {
                sink(ApiEvent::Toast {
                    error: true,
                    text: format!("Could not delete the project: {err}"),
                });
            }
            sink(ApiEvent::Changed { open: None });
        });
        for tab in self.tabs.tabs() {
            if let TabView::Api(w) = &tab.view
                && w.project == id
            {
                self.pending_force_closes.push(tab.id);
            }
        }
        self.api_delete_secrets(found);
        self.api_sync_panel();
    }

    /// Changes the current project's file, unless it is read-only.
    fn api_edit_project(&mut self, f: impl FnOnce(&mut ApiProject)) {
        let Some(state) = &mut self.api else { return };
        let Some(id) = state.current.clone() else {
            return;
        };
        let Some(loaded) = state.open.get_mut(&id) else {
            return;
        };
        if loaded.read_only {
            return;
        }
        f(&mut loaded.project);
        state.touch(&id, Instant::now());
        self.api_sync_panel();
        self.api_sync_windows();
    }

    /// Changes what never goes to the file.
    fn api_edit_local(&mut self, f: impl FnOnce(&mut crate::api::model::ProjectLocalState)) {
        let Some(state) = &mut self.api else { return };
        let Some(id) = state.current.clone() else {
            return;
        };
        let Some(loaded) = state.open.get_mut(&id) else {
            return;
        };
        f(&mut loaded.local);
        state.touch_local(&id, Instant::now());
        self.api_sync_panel();
        self.api_sync_windows();
    }

    pub(super) fn api_new_project(&mut self) {
        let project = ApiProject::new("New project");
        let id = project.id.clone();
        let Some(state) = &mut self.api else { return };
        let path = state.store.new_local_path(&id);
        state.on_loaded(
            path.clone(),
            store::Loaded {
                project,
                read_only: false,
            },
            Default::default(),
        );
        state.projects.push(store::ProjectMeta {
            id: id.clone(),
            name: "New project".to_owned(),
            location: Location::Local,
            path,
            error: None,
        });
        state.select(&id);
        state.touch(&id, Instant::now());
        // On disk before the next listing looks for it.
        state.flush(Instant::now(), true);
        self.api_sync_panel();
        self.api_start_rename(Renaming::Project, "New project");
    }

    fn api_start_rename(&mut self, what: Renaming, text: &str) {
        self.sidebar.api.rename = Some((what, LineEdit::new(text)));
        self.sidebar.api.filter_focused = false;
        self.prompt = Prompt::ApiTree;
        self.schedule_redraw();
    }

    fn api_commit_rename(&mut self) {
        let Some((what, edit)) = self.sidebar.api.rename.take() else {
            return;
        };
        let name = edit.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        match what {
            // Handled by its own key.
            Renaming::Secret(..) => {}
            Renaming::Project => self.api_edit_project(|p| p.name = name),
            Renaming::Item(id) => self.api_edit_project(|p| {
                if let Some(item) = p.item_mut(&id) {
                    item.set_name(&name);
                }
            }),
        }
    }

    /// The folder new items go in: the cursor's folder, or the root.
    fn api_target_folder(&self) -> Option<String> {
        let cursor = self.sidebar.api.cursor.as_deref()?;
        let project = &self.api.as_ref()?.current_project()?.project;
        match project.item(cursor)? {
            Item::Folder { id, .. } => Some(id.clone()),
            Item::Endpoint(_) => project.position(cursor)?.0,
        }
    }

    pub(super) fn api_new_item(&mut self, folder: bool) {
        let target = self.api_target_folder();
        let (item, name) = if folder {
            let name = "New folder";
            (
                Item::Folder {
                    id: new_id("f"),
                    name: name.to_owned(),
                    auth: Auth::Inherit,
                    items: Vec::new(),
                },
                name,
            )
        } else {
            let name = "New endpoint";
            (Item::Endpoint(Box::new(Endpoint::new(name))), name)
        };
        let id = item.id().to_owned();
        if let Some(target) = &target {
            let target = target.clone();
            self.api_edit_local(|l| {
                if !l.expanded.contains(&target) {
                    l.expanded.push(target);
                }
            });
        }
        self.sidebar.api.filter.clear();
        self.api_edit_project(|p| {
            p.insert(target.as_deref(), usize::MAX, item);
        });
        self.sidebar.api.cursor = Some(id.clone());
        self.api_start_rename(Renaming::Item(id), name);
    }

    fn api_toggle_folder(&mut self, id: &str) {
        let id = id.to_owned();
        self.api_edit_local(|l| {
            if let Some(at) = l.expanded.iter().position(|e| *e == id) {
                l.expanded.remove(at);
            } else {
                l.expanded.push(id);
            }
        });
    }

    fn api_open_row(&mut self, id: &str) {
        let Some(row) = self.sidebar.api.rows.iter().find(|r| r.id == id) else {
            return;
        };
        match row.kind {
            RowKind::Folder { .. } => self.api_toggle_folder(id),
            RowKind::Endpoint(_) => self.api_open_endpoint(id),
        }
    }

    fn api_row_menu(&mut self, id: String) {
        let folder = self
            .sidebar
            .api
            .rows
            .iter()
            .any(|r| r.id == id && matches!(r.kind, RowKind::Folder { .. }));
        let mut items = Vec::new();
        if !folder {
            items.push(MenuItem::new(
                "Open",
                Some(Icon::Eye),
                ApiMenuAction::OpenItem,
            ));
            items.push(MenuItem::new(
                "Copy URL",
                Some(Icon::Copy),
                ApiMenuAction::CopyUrl,
            ));
            items.push(MenuItem::new(
                "Copy as cURL",
                Some(Icon::FileCode),
                ApiMenuAction::CopyItemCurl,
            ));
        }
        let rename =
            MenuItem::new("Rename", Some(Icon::Pencil), ApiMenuAction::Rename).shortcut("F2");
        items.push(if folder { rename } else { rename.group() });
        items.push(MenuItem::new(
            "Duplicate",
            Some(Icon::Copy),
            ApiMenuAction::Duplicate,
        ));
        items.push(
            MenuItem::new("Delete\u{2026}", Some(Icon::Trash), ApiMenuAction::Delete)
                .shortcut("Del")
                .danger(),
        );
        if folder {
            items.push(
                MenuItem::new("New endpoint", Some(Icon::Plus), ApiMenuAction::NewEndpoint).group(),
            );
            items.push(MenuItem::new(
                "New folder",
                Some(Icon::Folder),
                ApiMenuAction::NewFolder,
            ));
            for (i, item) in auth_items(true, ApiMenuAction::FolderAuth)
                .into_iter()
                .enumerate()
            {
                let item = MenuItem {
                    label: format!("Auth: {}", item.label),
                    ..item
                };
                items.push(if i == 0 { item.group() } else { item });
            }
        }
        self.api_show_menu(items, Some(id), None);
    }

    /// The menu that drops from the project card: the projects, a new one,
    /// and what can be done with the current one.
    fn api_panel_menu(&mut self) {
        let Some(state) = &self.api else { return };
        let current = state.current_project();
        let mut items: Vec<_> = state
            .projects
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let label = match (&p.error, p.location) {
                    (Some(_), _) => format!("{} (unreadable)", p.name),
                    (None, Location::Repo) => format!("{} (repo)", p.name),
                    (None, Location::Local) => p.name.clone(),
                };
                let icon = if p.error.is_some() {
                    Icon::Error
                } else if state.current.as_deref() == Some(p.id.as_str()) {
                    Icon::Check
                } else {
                    Icon::Folder
                };
                MenuItem::new(label, Some(icon), ApiMenuAction::SelectProject(i as u16))
            })
            .collect();
        let new = MenuItem::new("New project", Some(Icon::Plus), ApiMenuAction::NewProject);
        items.push(if items.is_empty() { new } else { new.group() });
        items.push(MenuItem::new(
            "Import\u{2026}",
            Some(Icon::Download),
            ApiMenuAction::Import,
        ));
        if let Some(loaded) = current {
            items.push(
                MenuItem::new(
                    "Environments\u{2026}",
                    Some(Icon::Settings),
                    ApiMenuAction::Environments,
                )
                .group(),
            );
            items.push(MenuItem::new(
                "Rename project",
                Some(Icon::Pencil),
                ApiMenuAction::RenameProject,
            ));
            items.push(match loaded.location {
                Location::Local => MenuItem::new(
                    "Move to repo",
                    Some(Icon::Upload),
                    ApiMenuAction::MoveToRepo,
                )
                .enabled(state.repo.is_some()),
                Location::Repo => MenuItem::new(
                    "Copy to local",
                    Some(Icon::Copy),
                    ApiMenuAction::CopyToLocal,
                ),
            });
            items.push(
                MenuItem::new(
                    "Delete project\u{2026}",
                    Some(Icon::Trash),
                    ApiMenuAction::DeleteProject,
                )
                .danger(),
            );
        }
        self.api_show_menu(items, None, None);
        let card = self.sidebar.api.card;
        if let Prompt::ApiMenu(menu) = &mut self.prompt
            && card.w > 0.0
        {
            menu.menu.anchor = card;
            menu.menu.min_width = card.w;
            // It drops from a control: taller rows.
            menu.menu.roomy = true;
        }
    }

    fn api_env_menu(&mut self) {
        let Some(loaded) = self.api.as_ref().and_then(|s| s.current_project()) else {
            return;
        };
        let mut items = vec![MenuItem::new("No environment", None, ApiMenuAction::NoEnv)];
        items.extend(
            loaded
                .project
                .environments
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    MenuItem::new(e.name.clone(), None, ApiMenuAction::SelectEnv(i as u16))
                }),
        );
        items.push(
            MenuItem::new("Edit…", Some(Icon::Settings), ApiMenuAction::Environments).group(),
        );
        self.api_show_menu(items, None, None);
    }

    /// Picks an environment; the active one is let go.
    fn api_toggle_env(&mut self, index: u16) {
        let id = self
            .api
            .as_ref()
            .and_then(|s| s.current_project())
            .and_then(|p| p.project.environments.get(usize::from(index)))
            .map(|e| e.id.clone());
        self.api_edit_local(|l| {
            l.active_environment = id.filter(|id| l.active_environment.as_ref() != Some(id));
        });
    }

    /// A new request to the server detected in the terminals.
    fn api_use_port(&mut self) {
        let Some(port) = self.sidebar.api.port else {
            return;
        };
        let mut endpoint = Endpoint::new(&format!("localhost:{port}"));
        endpoint.url = format!("http://localhost:{port}/");
        let id = endpoint.id.clone();
        self.api_edit_project(|p| {
            p.insert(None, usize::MAX, Item::Endpoint(Box::new(endpoint)));
        });
        self.sidebar.api.cursor = Some(id.clone());
        self.api_open_endpoint(&id);
    }

    fn api_open_environments(&mut self) {
        let Some(loaded) = self.api.as_ref().and_then(|s| s.current_project()) else {
            return;
        };
        let dialog = EnvDialog::new(
            loaded.project.clone(),
            loaded.local.active_environment.as_deref(),
        );
        self.prompt = Prompt::ApiDialog(Box::new(ApiDialog { dialog }));
        self.schedule_redraw();
    }

    fn api_dialog_actions(&mut self, actions: Vec<DialogAction>) {
        for action in actions {
            match action {
                DialogAction::Edited => {
                    let Prompt::ApiDialog(d) = &self.prompt else {
                        continue;
                    };
                    let edited = d.dialog.project.clone();
                    self.api_edit_project(|p| {
                        // The tree is not edited here.
                        let items = std::mem::take(&mut p.items);
                        *p = edited;
                        p.items = items;
                    });
                }
                DialogAction::SetSecret(account, value) => {
                    self.api_store_secret(account, value);
                }
                DialogAction::DeleteSecrets(found) => self.api_delete_secrets(found),
                DialogAction::ProjectAuthMenu => {
                    let items = auth_items(false, ApiMenuAction::ProjectAuth);
                    let Prompt::ApiDialog(d) = std::mem::replace(&mut self.prompt, Prompt::None)
                    else {
                        continue;
                    };
                    self.api_dialog_behind = Some(d);
                    self.api_show_menu(items, None, None);
                }
                DialogAction::Close => {
                    if matches!(self.prompt, Prompt::ApiDialog(_)) {
                        self.prompt = Prompt::None;
                    }
                }
            }
        }
        self.schedule_redraw();
    }

    pub(super) fn api_menu_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let Prompt::ApiMenu(menu) = &mut self.prompt else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => menu.menu.move_by(-1),
            Key::Named(NamedKey::ArrowDown) => menu.menu.move_by(1),
            Key::Named(NamedKey::Home) => menu.menu.select(0),
            Key::Named(NamedKey::End) => menu.menu.select(menu.menu.items.len().saturating_sub(1)),
            Key::Named(NamedKey::Enter) => {
                let action = menu.menu.selected_action();
                self.api_close_menu(action);
            }
            Key::Named(NamedKey::Escape) => self.api_close_menu(None),
            _ => {}
        }
        self.schedule_redraw();
    }

    pub(super) fn api_menu_press(&mut self, pos: [f32; 2], left: bool) {
        let Prompt::ApiMenu(menu) = &self.prompt else {
            return;
        };
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        if let Some(WidgetId::ContextMenuItem(i)) = hit {
            if left {
                let action = menu.menu.action_at(usize::from(i));
                self.api_close_menu(action);
            }
        } else if !menu.menu.rect.contains(pos[0], pos[1]) {
            self.api_close_menu(None);
        }
        self.schedule_redraw();
    }

    fn api_close_menu(&mut self, action: Option<ApiMenuAction>) {
        let Prompt::ApiMenu(menu) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        let ApiMenu {
            row,
            window,
            source,
            ..
        } = *menu;
        // The auth menu of the environments dialog returns to it.
        if let Some(behind) = self.api_dialog_behind.take() {
            self.prompt = Prompt::ApiDialog(behind);
        }
        let Some(action) = action else { return };
        match action {
            ApiMenuAction::SelectProject(i) => {
                let Some(state) = &mut self.api else { return };
                let Some(meta) = state.projects.get(usize::from(i)).cloned() else {
                    return;
                };
                if let Some(error) = meta.error {
                    self.sidebar.api.message = Some(format!("{}: {error}", meta.name));
                    return;
                }
                state.select(&meta.id);
                self.sidebar.api.message = None;
                self.sidebar.api.cursor = None;
                self.sidebar.api.first = 0;
                self.api_sync_panel();
            }
            ApiMenuAction::SelectEnv(i) => {
                let id = self
                    .api
                    .as_ref()
                    .and_then(|s| s.current_project())
                    .and_then(|p| p.project.environments.get(usize::from(i)))
                    .map(|e| e.id.clone());
                self.api_edit_local(|l| l.active_environment = id);
            }
            ApiMenuAction::NoEnv => self.api_edit_local(|l| l.active_environment = None),
            ApiMenuAction::NewProject => self.api_new_project(),
            ApiMenuAction::Import => self.api_pick_open(Pick::Import),
            ApiMenuAction::Environments => self.api_open_environments(),
            ApiMenuAction::MoveToRepo => self.api_relocate(true),
            ApiMenuAction::CopyToLocal => self.api_relocate(false),
            ApiMenuAction::RenameProject => {
                let name = self
                    .api
                    .as_ref()
                    .and_then(|s| s.current_project())
                    .map(|p| p.project.name.clone())
                    .unwrap_or_default();
                self.api_start_rename(Renaming::Project, &name);
            }
            ApiMenuAction::DeleteProject => {
                let name = self.sidebar.api.project.clone().unwrap_or_default();
                self.api_confirm(
                    "Delete the project?",
                    format!("«{name}», its history and its secrets are deleted."),
                    "Delete",
                    ApiConfirm::DeleteProject,
                );
            }
            ApiMenuAction::NewEndpoint | ApiMenuAction::NewFolder => {
                self.sidebar.api.cursor = row;
                self.api_new_item(action == ApiMenuAction::NewFolder);
            }
            ApiMenuAction::Rename => {
                if let Some(id) = row
                    && let Some(r) = self.sidebar.api.rows.iter().find(|r| r.id == id)
                {
                    let name = r.name.clone();
                    self.api_start_rename(Renaming::Item(id), &name);
                }
            }
            ApiMenuAction::Duplicate => {
                if let Some(id) = row {
                    self.api_edit_project(|p| {
                        p.duplicate(&id);
                    });
                    self.prompt = Prompt::ApiTree;
                }
            }
            ApiMenuAction::Delete => {
                if let Some(id) = row {
                    self.api_ask_delete(id);
                }
            }
            ApiMenuAction::Method(method) => {
                if let Some(tab) = window
                    && let Some(w) = self.api_window_mut(tab)
                {
                    w.ep.method = method;
                    self.api_commit(tab);
                }
            }
            ApiMenuAction::FolderAuth(kind) => {
                if let Some(id) = row {
                    self.api_edit_project(|p| {
                        if let Some(Item::Folder { auth, .. }) = p.item_mut(&id) {
                            *auth = auth_of(kind);
                        }
                    });
                    // Its secret is typed in the dialog that asks for it.
                    if let Some(field) = auth_of(kind).secret_field() {
                        self.api_ask_folder_secret(id, field);
                    }
                }
            }
            ApiMenuAction::ProjectAuth(kind) => {
                if let Prompt::ApiDialog(d) = &mut self.prompt {
                    d.dialog.project.auth = match auth_of(kind) {
                        Auth::Inherit => Auth::None,
                        other => other,
                    };
                    self.api_dialog_actions(vec![DialogAction::Edited]);
                }
            }
            ApiMenuAction::Port(port) => {
                self.api_edit_local(|l| l.pinned_port = (port != 0).then_some(port));
            }
            ApiMenuAction::CopyCurl | ApiMenuAction::CopyCurlSecrets => {
                if let Some(tab) = window {
                    self.api_copy_curl(tab, action == ApiMenuAction::CopyCurlSecrets);
                }
            }
            ApiMenuAction::ImportCurl => {
                if let Some(tab) = window {
                    if let Some(w) = self.api_window_mut(tab) {
                        w.begin(Field::Url);
                    }
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::ApiField);
                }
            }
            ApiMenuAction::OpenItem => {
                if let Some(id) = row {
                    self.api_open_endpoint(&id);
                }
            }
            ApiMenuAction::CopyUrl => {
                let url = row.and_then(|id| {
                    let loaded = self.api.as_ref()?.current_project()?;
                    Some(loaded.project.endpoint(&id)?.url.clone())
                });
                if let Some(url) = url {
                    self.clipboard.store(ClipboardKind::Clipboard, url);
                }
            }
            ApiMenuAction::CopyItemCurl => {
                if let Some(id) = row {
                    self.api_open_endpoint(&id);
                    if let Some(tab) = self.api_active() {
                        self.api_copy_curl(tab, false);
                    }
                }
            }
            ApiMenuAction::Cut
            | ApiMenuAction::Copy
            | ApiMenuAction::CopyAll
            | ApiMenuAction::Paste
            | ApiMenuAction::SelectAll
            | ApiMenuAction::Find => self.api_text_action(action, window),
            ApiMenuAction::SaveAsVariable => {
                if let (Some(tab), Some(source)) = (window, source) {
                    self.api_add_capture(tab, source);
                }
            }
        }
        self.schedule_redraw();
    }

    /// The token or password of a folder's auth, typed in the palette-like
    /// field of the tree.
    fn api_ask_folder_secret(&mut self, folder: String, field: &'static str) {
        self.sidebar.api.rename = Some((
            Renaming::Secret(folder, field),
            LineEdit::new(String::new()),
        ));
        self.sidebar.api.message = Some(format!(
            "Type the folder's {field} and press Enter (stored in the keyring)"
        ));
        self.prompt = Prompt::ApiTree;
    }

    fn api_add_capture(&mut self, tab: TabId, source: String) {
        let name = source
            .rsplit(['.', '['])
            .next()
            .map(|s| s.trim_matches(['"', ']', '$']).to_owned())
            .filter(|s| !s.is_empty() && !s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| "variable".to_owned());
        let Some(w) = self.api_window_mut(tab) else {
            return;
        };
        w.ep.captures.push(Capture {
            variable: name,
            source,
        });
        let last = w.ep.captures.len() as u16 - 1;
        w.request_tab = RequestTab::Captures;
        let _ = w.begin(Field::CaptureVariable(last));
        if let Some(edit) = &mut w.edit {
            edit.all_selected = true;
        }
        self.api_commit(tab);
    }

    fn api_set_body(&mut self, tab: TabId, kind: u8) {
        let doc = self.api_doc_id();
        let Some(w) = self.api_window_mut(tab) else {
            return;
        };
        let text = match &w.ep.body {
            Body::Json { text } | Body::Text { text, .. } => text.clone(),
            _ => String::new(),
        };
        w.ep.body = match kind {
            1 => Body::Json { text },
            2 => Body::Text {
                text,
                content_type: "text/plain".to_owned(),
            },
            3 => Body::Urlencoded { fields: Vec::new() },
            4 => Body::FormData { fields: Vec::new() },
            5 => Body::Binary { path: None },
            _ => Body::None,
        };
        w.load_body(doc);

        self.api_commit(tab);
        self.api_open_highlights();
    }

    fn api_relocate(&mut self, to_repo: bool) {
        let Some(state) = &mut self.api else { return };
        // The file must hold the latest changes.
        state.flush(Instant::now(), true);
        let Some(loaded) = state.current_project() else {
            return;
        };
        let (from, id) = (loaded.path.clone(), loaded.project.id.clone());
        let (store, repo, sink) = (
            state.store.clone(),
            state.repo.clone(),
            Arc::clone(&state.sink),
        );
        if to_repo {
            state.open.remove(&id);
        }
        state.io.submit(move || {
            let result = match (to_repo, &repo) {
                (true, Some(repo)) => store.move_to_repo(&from, repo),
                (true, None) => Err("Not in a git repository".to_owned()),
                (false, _) => store.copy_to_local(&from),
            };
            match result {
                Ok(path) => {
                    sink(ApiEvent::Toast {
                        error: false,
                        text: format!("Project saved to {}", path.display()),
                    });
                    sink(ApiEvent::Changed {
                        open: to_repo.then_some(path),
                    });
                }
                Err(text) => {
                    sink(ApiEvent::Toast { error: true, text });
                    sink(ApiEvent::Changed {
                        open: to_repo.then_some(from),
                    });
                }
            }
        });
    }

    fn api_ask_delete(&mut self, id: String) {
        let name = self
            .sidebar
            .api
            .rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        self.api_confirm(
            "Delete?",
            format!("«{name}» and everything in it is deleted."),
            "Delete",
            ApiConfirm::DeleteItem(id),
        );
    }

    // -----------------------------------------------------------------------
    // Input

    /// A left press on one of the client's widgets.
    pub(super) fn api_press(&mut self, widget: ApiWidget, pos: [f32; 2]) {
        self.api_menu_anchor = pos;
        if let Prompt::ApiDialog(d) = &mut self.prompt {
            let actions = d.dialog.click(widget);
            self.api_dialog_actions(actions);
            return;
        }
        // Panel widgets.
        match widget {
            ApiWidget::ProjectSelect => return self.api_panel_menu(),
            ApiWidget::EnvSelect => return self.api_env_menu(),
            ApiWidget::NewEndpoint => return self.api_new_item(false),
            ApiWidget::NewFolder => return self.api_new_item(true),
            ApiWidget::NewProject => return self.api_new_project(),
            ApiWidget::Import => return self.api_pick_open(Pick::Import),
            ApiWidget::EnvEdit => return self.api_open_environments(),
            ApiWidget::EnvPill(i) => return self.api_toggle_env(i),
            ApiWidget::UsePort => return self.api_use_port(),
            ApiWidget::Filter => {
                self.api_commit_rename();
                self.sidebar.api.filter_focused = true;
                self.prompt = Prompt::ApiTree;
                self.schedule_redraw();
                return;
            }
            ApiWidget::Row(i) => {
                self.api_commit_rename();
                self.sidebar.api.filter_focused = false;
                self.prompt = Prompt::ApiTree;
                if let Some(row) = self.sidebar.api.rows.get(usize::from(i)) {
                    let id = row.id.clone();
                    self.sidebar.api.cursor = Some(id.clone());
                    self.sidebar.api.drag = Some(RowDrag {
                        id,
                        start_y: pos[1],
                        y: pos[1],
                        active: false,
                    });
                }
                self.schedule_redraw();
                return;
            }
            ApiWidget::RowMenu(i) => {
                if let Some(id) = self
                    .sidebar
                    .api
                    .rows
                    .get(usize::from(i))
                    .map(|r| r.id.clone())
                {
                    self.sidebar.api.cursor = Some(id.clone());
                    self.api_row_menu(id);
                }
                return;
            }
            _ => {}
        }
        // Window widgets: the window under the pointer.
        let Some(tab) = self.api_window_at(pos) else {
            return;
        };
        if self.api_active() != Some(tab) {
            self.focus_pane(tab);
        }
        self.api_commit_rename();
        self.prompt = Prompt::None;
        let actions = self
            .api_window_mut(tab)
            .map(|w| match widget {
                ApiWidget::Field(field) => w.press_field(field, pos[0]),
                _ => w.click(widget),
            })
            .unwrap_or_default();
        self.api_actions(tab, actions);
    }

    /// The endpoint window on screen under `pos`.
    fn api_window_at(&self, pos: [f32; 2]) -> Option<TabId> {
        let inside = |t: &crate::tabs::Tab| match &t.view {
            TabView::Api(w) => w.content.contains(pos[0], pos[1]),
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

    /// A press on an editor of an endpoint window: gives it the keyboard.
    pub(super) fn api_focus_editor(&mut self, pos: [f32; 2]) {
        let Some(tab) = self.api_window_at(pos) else {
            return;
        };
        if self.api_active() != Some(tab) {
            self.focus_pane(tab);
        }
        self.prompt = Prompt::None;
        let Some(window) = self.api_window_mut(tab) else {
            return;
        };
        let focus = if window.body_rect.contains(pos[0], pos[1]) {
            Focus::Body
        } else if window.response_rect.contains(pos[0], pos[1]) {
            Focus::Response
        } else {
            return;
        };
        if window.focus != focus {
            let action = window.blur();
            window.focus = focus;
            if let Some(action) = action {
                self.api_action(tab, action);
            }
        }
    }

    /// Right-click on the text of an endpoint window: copy, paste and the
    /// rest, and «Save as variable…» on a value of a JSON response.
    pub(super) fn api_text_menu(&mut self, pos: [f32; 2]) -> bool {
        let Some(tab) = self.api_window_at(pos) else {
            return false;
        };
        let in_editor = self.api_window(tab).is_some_and(|w| {
            w.body_rect.contains(pos[0], pos[1]) || w.response_rect.contains(pos[0], pos[1])
        });
        if !in_editor {
            return false;
        }
        self.api_focus_editor(pos);
        let top = self.viewer_top(Instant::now());
        let Some(window) = self.api_window(tab) else {
            return false;
        };
        let Some(view) = window.editor() else {
            return false;
        };
        let body = window.focus == Focus::Body;
        let selected = view
            .buffer
            .as_ref()
            .and_then(|b| b.selected_text())
            .or_else(|| view.selected_text())
            .is_some_and(|s| !s.is_empty());
        // The JSON value under the pointer.
        let source = match &window.run {
            Run::Done(info) if !body && info.language == "json" => view
                .pos_at(pos[0], pos[1], top)
                .and_then(|at| path_at_line(&info.text, at.line as usize))
                .map(|path| path_of(&path)),
            _ => None,
        };
        let mut items = Vec::new();
        if body {
            items.push(MenuItem::new("Cut", None, ApiMenuAction::Cut).enabled(selected));
        }
        items.push(
            MenuItem::new("Copy", Some(Icon::Copy), ApiMenuAction::Copy)
                .shortcut(primary_hint("C"))
                .enabled(selected),
        );
        items.push(MenuItem::new("Copy all", None, ApiMenuAction::CopyAll));
        if body {
            items.push(
                MenuItem::new("Paste", None, ApiMenuAction::Paste).shortcut(primary_hint("V")),
            );
        }
        items.push(
            MenuItem::new("Select all", None, ApiMenuAction::SelectAll)
                .shortcut(primary_hint("A"))
                .group(),
        );
        if !body {
            items.push(
                MenuItem::new("Find\u{2026}", Some(Icon::Search), ApiMenuAction::Find)
                    .shortcut(primary_hint("F")),
            );
        }
        if source.is_some() {
            items.push(
                MenuItem::new(
                    "Save as variable\u{2026}",
                    Some(Icon::Plus),
                    ApiMenuAction::SaveAsVariable,
                )
                .group(),
            );
        }
        self.api_menu_anchor = pos;
        self.api_show_menu(items, None, Some(tab));
        if let Prompt::ApiMenu(menu) = &mut self.prompt {
            menu.source = source;
        }
        true
    }

    /// The menu of a one-line field, the tree's filter included.
    fn api_field_menu(&mut self, pos: [f32; 2], widget: ApiWidget) -> bool {
        let mut window = None;
        let selected;
        let mut secret = false;
        match widget {
            ApiWidget::Filter => {
                self.sidebar.api.filter_focused = true;
                selected = !self.sidebar.api.filter.is_empty();
            }
            ApiWidget::Field(field) => {
                secret = field == Field::AuthSecret;
                if let Prompt::ApiDialog(d) = &mut self.prompt {
                    if d.dialog.focus != Some(field) {
                        let actions = d.dialog.begin(field);
                        self.api_dialog_actions(actions);
                    }
                    let Prompt::ApiDialog(d) = std::mem::replace(&mut self.prompt, Prompt::None)
                    else {
                        return false;
                    };
                    selected = d.dialog.edit.as_ref().is_some_and(|e| !e.text.is_empty());
                    self.api_dialog_behind = Some(d);
                } else {
                    let Some(tab) = self.api_window_at(pos) else {
                        return false;
                    };
                    if self.api_active() != Some(tab) {
                        self.focus_pane(tab);
                    }
                    self.prompt = Prompt::None;
                    let Some(w) = self.api_window_mut(tab) else {
                        return false;
                    };
                    if w.focus != Focus::Field(field) {
                        let action = w.begin(field);
                        w.select_all_field();
                        if let Some(action) = action {
                            self.api_action(tab, action);
                        }
                    }
                    selected = self
                        .api_window(tab)
                        .is_some_and(|w| w.selection().is_some());
                    window = Some(tab);
                }
            }
            _ => return false,
        }
        let items = vec![
            MenuItem::new("Cut", None, ApiMenuAction::Cut)
                .shortcut(primary_hint("X"))
                .enabled(selected && !secret),
            MenuItem::new("Copy", Some(Icon::Copy), ApiMenuAction::Copy)
                .shortcut(primary_hint("C"))
                .enabled(selected && !secret),
            MenuItem::new("Paste", None, ApiMenuAction::Paste).shortcut(primary_hint("V")),
            MenuItem::new("Select all", None, ApiMenuAction::SelectAll)
                .shortcut(primary_hint("A"))
                .group(),
        ];
        self.api_menu_anchor = pos;
        self.api_show_menu(items, None, window);
        true
    }

    /// «Cut», «Copy», «Paste»… on whatever has the keyboard.
    fn api_text_action(&mut self, action: ApiMenuAction, window: Option<TabId>) {
        use ApiMenuAction as M;
        let Some(tab) = window else {
            // The environments dialog, else the tree's filter.
            if let Prompt::ApiDialog(d) = &mut self.prompt {
                let text = d.dialog.edit.as_ref().map(|e| e.text.clone());
                match action {
                    M::Copy | M::Cut => {
                        if let Some(text) = text {
                            self.clipboard.store(ClipboardKind::Clipboard, text);
                        }
                        if action == M::Cut {
                            if let Some(edit) = &mut d.dialog.edit {
                                edit.all_selected = true;
                            }
                            let actions = d.dialog.paste("");
                            self.api_dialog_actions(actions);
                        }
                    }
                    M::SelectAll => {
                        if let Some(edit) = &mut d.dialog.edit {
                            edit.all_selected = true;
                        }
                    }
                    M::Paste => self
                        .clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::ApiField),
                    _ => {}
                }
                return;
            }
            match action {
                M::Copy | M::Cut => {
                    let text = self.sidebar.api.filter.clone();
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    if action == M::Cut {
                        self.sidebar.api.filter.clear();
                        self.api_sync_panel();
                    }
                }
                M::Paste => self
                    .clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::ApiField),
                _ => {}
            }
            self.prompt = Prompt::ApiTree;
            return;
        };
        if self.api_active() != Some(tab) {
            self.focus_pane(tab);
        }
        let Some(w) = self.api_window(tab) else {
            return;
        };
        let focus = w.focus;
        if let Focus::Field(_) = focus {
            match action {
                M::Copy | M::Cut => {
                    let text = w.selected_text();
                    if let Some(text) = text {
                        self.clipboard.store(ClipboardKind::Clipboard, text);
                    }
                    if action == M::Cut {
                        let actions = self
                            .api_window_mut(tab)
                            .map(ApiWindow::delete_selection)
                            .unwrap_or_default();
                        self.api_actions(tab, actions);
                    }
                }
                M::SelectAll => {
                    if let Some(w) = self.api_window_mut(tab) {
                        w.select_all_field();
                    }
                }
                M::Paste => self.api_request_paste(tab),
                _ => {}
            }
            return;
        }
        match action {
            M::Copy => self.viewer_copy_or_line(None),
            M::CopyAll => {
                let text = w.editor().map(|v| {
                    v.buffer.as_ref().map_or_else(
                        || {
                            v.doc
                                .as_ref()
                                .map(|d| d.text.to_string())
                                .unwrap_or_default()
                        },
                        |b| b.to_arc_text_and_line_starts().0.to_string(),
                    )
                });
                if let Some(text) = text {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            M::Cut => {
                let cut = self
                    .active_file_view_mut()
                    .and_then(|v| v.buffer.as_mut())
                    .and_then(|b| b.cut_selection());
                if let Some((text, edited)) = cut {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    self.note_active_buffer_edited(edited);
                }
            }
            M::Paste => self.api_request_paste(tab),
            M::SelectAll => {
                if let Some(view) = self.active_file_view_mut() {
                    view.select_all();
                }
            }
            M::Find => self.open_viewer_search(),
            _ => {}
        }
    }

    /// Asks for the clipboard on behalf of `tab`'s window, which may be
    /// detached.
    fn api_request_paste(&mut self, tab: TabId) {
        self.api_paste_tab = Some(tab);
        self.clipboard
            .load(ClipboardKind::Clipboard, PasteTarget::ApiField);
    }

    /// Right-click on a tree row.
    pub(super) fn api_right_press(&mut self, widget: ApiWidget, pos: [f32; 2]) -> bool {
        if matches!(widget, ApiWidget::Field(_) | ApiWidget::Filter) {
            return self.api_field_menu(pos, widget);
        }
        if let ApiWidget::Row(i) | ApiWidget::RowMenu(i) = widget
            && let Some(id) = self
                .sidebar
                .api
                .rows
                .get(usize::from(i))
                .map(|r| r.id.clone())
        {
            self.api_menu_anchor = pos;
            self.sidebar.api.cursor = Some(id.clone());
            self.api_row_menu(id);
            return true;
        }
        false
    }

    /// The pointer moved with the button down: a row or the divider drags.
    pub(super) fn api_drag(&mut self, pos: [f32; 2]) -> bool {
        if let Some(drag) = &mut self.sidebar.api.drag {
            drag.y = pos[1];
            drag.active |= (pos[1] - drag.start_y).abs() > 6.0;
            if drag.active {
                self.schedule_redraw();
            }
            return true;
        }
        if let Some(tab) = self.api_active()
            && let Some(w) = self.api_window_mut(tab)
            && w.field_drag
        {
            w.drag_field(pos[0]);
            self.schedule_redraw();
            return true;
        }
        if let Some(tab) = self.api_active()
            && let Some(w) = self.api_window_mut(tab)
            && w.dragging_split
        {
            w.drag_split(pos[0], pos[1]);
            self.schedule_redraw();
            return true;
        }
        false
    }

    /// The button came up.
    pub(super) fn api_release_drag(&mut self) {
        if let Some(tab) = self.api_active()
            && let Some(w) = self.api_window_mut(tab)
        {
            w.dragging_split = false;
            w.field_drag = false;
        }
        let Some(drag) = self.sidebar.api.drag.take() else {
            return;
        };
        if !drag.active {
            // A click: opens the endpoint or toggles the folder.
            self.api_open_row(&drag.id);
            self.schedule_redraw();
            return;
        }
        let target = self
            .api
            .as_ref()
            .and_then(|s| s.current_project())
            .and_then(|p| self.sidebar.api.drop_target(&p.project, drag.y));
        if let Some(target) = target {
            self.api_edit_project(|p| {
                p.move_item(&drag.id, target.folder.as_deref(), target.index);
            });
        }
        self.schedule_redraw();
    }

    /// The wheel over the client; `false` elsewhere.
    pub(super) fn api_wheel(&mut self, rows: i32, x: f32, y: f32) -> bool {
        if let Prompt::ApiDialog(d) = &mut self.prompt {
            d.dialog.wheel(rows);
            self.schedule_redraw();
            return true;
        }
        if self.api.is_some()
            && self.tools_tab == ToolsTab::Api
            && self.sidebar.api.list.contains(x, y)
        {
            self.sidebar.api.scroll_by(rows);
            self.schedule_redraw();
            return true;
        }
        let Some(tab) = self.api_window_at([x, y]) else {
            return false;
        };
        let Some(w) = self.api_window_mut(tab) else {
            return false;
        };
        let view = if w.body_rect.contains(x, y) {
            Some(&mut w.body)
        } else if w.response_rect.contains(x, y) {
            Some(&mut w.response)
        } else {
            None
        };
        match view {
            Some(view) => {
                view.scroll_line =
                    (view.scroll_line + rows as f32).clamp(0.0, view.max_scroll_line());
            }
            None => {
                w.wheel(x, y, rows);
            }
        }
        self.schedule_redraw();
        true
    }

    /// Keys while the tree (its filter or a name) has the keyboard.
    pub(super) fn api_tree_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let text = event.text.as_ref().map(|t| t.as_str());
        if let Some((what, edit)) = &mut self.sidebar.api.rename {
            match edit.handle_key(&event.logical_key, text, mods) {
                EditOutcome::Submit => {
                    if let Renaming::Secret(folder, field) = what.clone() {
                        let value = edit.text.clone();
                        self.sidebar.api.rename = None;
                        self.sidebar.api.message = None;
                        let project = self.api.as_ref().and_then(|s| s.current.clone());
                        if let Some(project) = project
                            && !value.is_empty()
                        {
                            let account = auth_account(&project, &folder, field);
                            self.api_store_secret(account, value);
                        }
                    } else {
                        self.api_commit_rename();
                    }
                }
                EditOutcome::Cancel => {
                    self.sidebar.api.rename = None;
                    self.sidebar.api.message = None;
                }
                _ => {}
            }
            self.schedule_redraw();
            return;
        }
        if let Some(action) = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods)
            && matches!(action, Action::ToggleApiPanel | Action::OpenPalette)
        {
            self.prompt = Prompt::None;
            self.api_pending_action = Some(action);
            return;
        }
        let filtering = self.sidebar.api.filter_focused;
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => self.sidebar.api.move_cursor(-1),
            Key::Named(NamedKey::ArrowDown) => self.sidebar.api.move_cursor(1),
            Key::Named(NamedKey::Enter) => {
                if let Some(id) = self.sidebar.api.cursor.clone() {
                    self.sidebar.api.filter_focused = false;
                    self.api_open_row(&id);
                }
            }
            Key::Named(NamedKey::Escape) => {
                if self.sidebar.api.filter.is_empty() {
                    self.sidebar.api.filter_focused = false;
                    self.prompt = Prompt::None;
                } else {
                    self.sidebar.api.filter.clear();
                    self.api_sync_panel();
                }
            }
            Key::Named(NamedKey::F2) => {
                if let Some(i) = self.sidebar.api.cursor_index() {
                    let row = &self.sidebar.api.rows[i];
                    let (id, name) = (row.id.clone(), row.name.clone());
                    self.api_start_rename(Renaming::Item(id), &name);
                }
            }
            Key::Named(NamedKey::Delete) => {
                if !filtering && let Some(id) = self.sidebar.api.cursor.clone() {
                    self.api_ask_delete(id);
                }
            }
            Key::Named(NamedKey::Backspace) if filtering => {
                Reach::of(mods).pop(&mut self.sidebar.api.filter);
                self.api_sync_panel();
            }
            _ => {
                let typed = text.filter(|t| {
                    !mods.ctrl() && !mods.super_key() && !t.chars().any(char::is_control)
                });
                if filtering && let Some(typed) = typed {
                    self.sidebar.api.filter.push_str(typed);
                    self.sidebar.api.first = 0;
                    self.api_sync_panel();
                }
            }
        }
        self.schedule_redraw();
    }

    /// Keys of the environments dialog.
    pub(super) fn api_dialog_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let paste = matches!(&event.logical_key, Key::Character(c)
            if (mods.ctrl() || mods.super_key()) && c.eq_ignore_ascii_case("v"));
        if paste {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::ApiField);
            return;
        }
        let Prompt::ApiDialog(d) = &mut self.prompt else {
            return;
        };
        let text = event.text.as_ref().map(|t| t.as_str());
        let actions = d.dialog.key(&event.logical_key, text, mods);
        self.api_dialog_actions(actions);
    }

    /// The keys an endpoint window takes before the editor and the keymap.
    /// `None`: the key is for the focused editor.
    pub(super) fn api_window_key(&mut self, event: &KeyEvent) -> Option<bool> {
        let tab = self.api_active()?;
        let mods = Mods::from_winit(&self.modifiers);
        let pressed = event.state == ElementState::Pressed;
        let primary = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.ctrl()
        };
        let action = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods);
        if action == Some(Action::ApiSend) {
            if pressed && !event.repeat {
                self.api_send(tab);
            }
            return Some(true);
        }
        let focus = self.api_window(tab)?.focus;
        let escape = event.logical_key == Key::Named(NamedKey::Escape);
        if pressed && escape {
            let window = self.api_window(tab)?;
            if window.run.in_flight().is_some() {
                self.api_send(tab);
                return Some(true);
            }
            if window.history.is_some() {
                if let Some(w) = self.api_window_mut(tab) {
                    w.history = None;
                    w.response_tab = ResponseTab::Body;
                }
                self.schedule_redraw();
                return Some(true);
            }
        }
        match focus {
            Focus::Field(_) => {
                if !pressed {
                    return Some(true);
                }
                if let Key::Character(c) = &event.logical_key
                    && primary
                {
                    let lower = c.to_lowercase();
                    let action = match lower.as_str() {
                        "v" => Some(ApiMenuAction::Paste),
                        "c" => Some(ApiMenuAction::Copy),
                        "x" => Some(ApiMenuAction::Cut),
                        _ => None,
                    };
                    let secret = focus == Focus::Field(Field::AuthSecret);
                    if let Some(action) = action {
                        if !secret || action == ApiMenuAction::Paste {
                            self.api_text_action(action, Some(tab));
                        }
                        return Some(true);
                    }
                }
                let text = event.text.as_ref().map(|t| t.as_str());
                // Shortcuts that are not editing keys go to the keymap.
                if action.is_some() && (primary || mods.alt()) {
                    let is_edit = matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("a"));
                    if !is_edit {
                        return Some(false);
                    }
                }
                let actions = self
                    .api_window_mut(tab)
                    .map(|w| w.field_key(&event.logical_key, text, mods))
                    .unwrap_or_default();
                self.api_actions(tab, actions);
                Some(true)
            }
            Focus::Body | Focus::Response => {
                // Find always searches the response; there is no go-to-line.
                if pressed
                    && primary
                    && let Key::Character(c) = &event.logical_key
                {
                    if c.eq_ignore_ascii_case("g") || c.eq_ignore_ascii_case("l") {
                        return Some(true);
                    }
                    if c.eq_ignore_ascii_case("f")
                        && let Some(w) = self.api_window_mut(tab)
                        && matches!(w.run, Run::Done(_))
                    {
                        w.focus = Focus::Response;
                        w.response_tab = ResponseTab::Body;
                        return None;
                    }
                }
                // The variable popup takes its keys first.
                if focus == Focus::Body
                    && pressed
                    && let Some(w) = self.api_window_mut(tab)
                    && let Some(completion) = &mut w.completion
                {
                    use crate::ui::api::CompletionKey;
                    match completion.key(&event.logical_key) {
                        CompletionKey::Moved => {
                            self.schedule_redraw();
                            return Some(true);
                        }
                        CompletionKey::Accept => {
                            w.accept_completion();
                            let line = w.body.buffer.as_ref().map_or(0, |b| b.cursor.line);
                            self.note_active_buffer_edited(line);
                            return Some(true);
                        }
                        CompletionKey::Close => {
                            w.completion = None;
                            self.schedule_redraw();
                            return Some(true);
                        }
                        // Moving the caret leaves the name behind.
                        CompletionKey::Ignored => {
                            if matches!(event.logical_key, Key::Named(_)) {
                                w.completion = None;
                            }
                        }
                    }
                }
                if pressed && escape {
                    let searching = self
                        .api_window(tab)?
                        .editor()
                        .is_some_and(|v| v.search.is_some() || v.completion.is_some());
                    if searching {
                        return None;
                    }
                    if let Some(w) = self.api_window_mut(tab) {
                        w.focus = Focus::None;
                    }
                    self.schedule_redraw();
                    return Some(true);
                }
                None
            }
            Focus::None => {
                if pressed && primary {
                    // Find goes to the response.
                    if matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("f"))
                        && let Some(w) = self.api_window_mut(tab)
                        && matches!(w.run, Run::Done(_))
                    {
                        w.focus = Focus::Response;
                        return None;
                    }
                }
                if pressed && escape {
                    self.close_viewer();
                    return Some(true);
                }
                Some(false)
            }
        }
    }

    /// Clipboard text for the focused field.
    pub(super) fn api_paste(&mut self, text: &str) {
        if let Prompt::ApiDialog(d) = &mut self.prompt {
            let actions = d.dialog.paste(text);
            self.api_dialog_actions(actions);
            return;
        }
        if let Some(Prompt::ApiTree) = Some(&self.prompt)
            && self.sidebar.api.filter_focused
        {
            let line = text.lines().next().unwrap_or_default();
            self.sidebar.api.filter.push_str(line);
            self.api_sync_panel();
            self.schedule_redraw();
            return;
        }
        let asked = self.api_paste_tab.take();
        let Some(tab) = asked.or_else(|| self.api_active()) else {
            return;
        };
        let body = self.api_window(tab).is_some_and(|w| w.focus == Focus::Body);
        if body {
            let edited = self.api_window_mut(tab).and_then(|w| {
                let buffer = w.body.buffer.as_mut()?;
                buffer.insert_text(text)?;
                w.sync_body().then_some(())
            });
            if edited.is_some() {
                self.api_commit(tab);
                self.redraw_detached();
            }
            return;
        }
        let actions = self
            .api_window_mut(tab)
            .map(|w| w.paste(text))
            .unwrap_or_default();
        self.api_actions(tab, actions);
    }

    /// Opens the panel on the API tab (palette and `toggle_api_panel`).
    pub(super) fn api_open_panel(&mut self) {
        self.open_tools(ToolsTab::Api);
        self.api_ensure();
        self.prompt = Prompt::ApiTree;
        self.schedule_redraw();
    }

    /// The palette's «New endpoint», «Import…» and «Change environment».
    pub(super) fn api_palette(&mut self, what: PaletteApi) {
        self.api_open_panel();
        let ready = self.api.as_ref().is_some_and(|s| s.listed());
        if !ready {
            // Runs once the projects are listed.
            self.api_pending_palette = Some(what);
            return;
        }
        self.api_run_palette(what);
    }

    pub(super) fn api_run_palette(&mut self, what: PaletteApi) {
        let Some(size) = self.window.as_ref().map(|w| w.inner_size()) else {
            return;
        };
        self.api_menu_anchor = [size.width as f32 * 0.4, size.height as f32 * 0.25];
        match what {
            PaletteApi::NewEndpoint => {
                if self.api.as_ref().is_some_and(|s| s.current.is_none()) {
                    self.api_new_project();
                    self.api_commit_rename();
                }
                self.api_new_item(false);
            }
            PaletteApi::Import => self.api_pick_open(Pick::Import),
            PaletteApi::Environment => self.api_env_menu(),
        }
    }

    /// A project file that must be there before a palette command runs.
    pub(super) fn api_after_load(&mut self) {
        let loaded = self
            .api
            .as_ref()
            .is_some_and(|s| s.listed() && (s.current.is_none() || s.current_project().is_some()));
        if loaded && let Some(what) = self.api_pending_palette.take() {
            self.api_run_palette(what);
        }
    }
}

/// The palette's commands of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteApi {
    NewEndpoint,
    Import,
    Environment,
}

fn auth_of(kind: u8) -> Auth {
    match kind {
        1 => Auth::None,
        2 => Auth::Bearer,
        3 => Auth::Basic {
            username: String::new(),
        },
        4 => Auth::ApiKey {
            name: "X-API-Key".to_owned(),
            location: KeyLocation::Header,
        },
        _ => Auth::Inherit,
    }
}

fn auth_items(inherit: bool, action: fn(u8) -> ApiMenuAction) -> Vec<MenuItem<ApiMenuAction>> {
    ["Inherit", "No auth", "Bearer token", "Basic", "API key"]
        .into_iter()
        .enumerate()
        .skip(usize::from(!inherit))
        .map(|(i, label)| MenuItem::new(label, None, action(i as u8)))
        .collect()
}

fn media_of(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, v)| v.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// A stored response as one on screen.
fn from_history(entry: &HistoryEntry) -> ResponseInfo {
    let (text, language) =
        crate::api::run::shown_text(entry.body.as_bytes(), &media_of(&entry.headers));
    ResponseInfo {
        status: entry.status,
        status_text: String::new(),
        elapsed_ms: entry.elapsed_ms,
        size: entry.size_bytes,
        truncated_at: None,
        redirects: Vec::new(),
        headers: entry.headers.clone(),
        insecure_tls: entry.insecure_tls,
        binary: None,
        raw: Arc::default(),
        text: Arc::from(text),
        language,
        captures: Vec::new(),
        from_history: true,
    }
}

/// `Ctrl+C`, or `Cmd+C` on macOS, as a menu shows it.
fn primary_hint(key: &str) -> &'static str {
    let mac = cfg!(target_os = "macos");
    match key {
        "C" if mac => "Cmd+C",
        "C" => "Ctrl+C",
        "X" if mac => "Cmd+X",
        "X" => "Ctrl+X",
        "V" if mac => "Cmd+V",
        "V" => "Ctrl+V",
        "A" if mac => "Cmd+A",
        "A" => "Ctrl+A",
        _ if mac => "Cmd+F",
        _ => "Ctrl+F",
    }
}

/// The `.env` keys the client's windows know, without their values.
#[derive(Debug, Default)]
pub(super) struct ApiEnv {
    terminal: Option<(PathBuf, PathBuf)>,
    terminal_keys: Vec<String>,
    repo: Option<PathBuf>,
    repo_keys: Vec<String>,
}

/// Whether the client's state must exist.
fn wanted(tools_visible: bool, tab: ToolsTab, has_window: bool) -> bool {
    tools_visible && tab == ToolsTab::Api || has_window
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_exists_only_while_something_of_it_is_on_screen() {
        assert!(!wanted(false, ToolsTab::Api, false), "panel closed");
        assert!(!wanted(true, ToolsTab::Files, false), "another tab");
        assert!(wanted(true, ToolsTab::Api, false));
        assert!(wanted(false, ToolsTab::Files, true), "an endpoint window");
    }

    #[test]
    fn auth_menus() {
        assert_eq!(auth_items(true, ApiMenuAction::FolderAuth).len(), 5);
        assert_eq!(auth_items(false, ApiMenuAction::ProjectAuth).len(), 4);
        assert_eq!(auth_of(2), Auth::Bearer);
        assert_eq!(auth_of(0), Auth::Inherit);
    }
}
