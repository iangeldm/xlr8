//! Lazy single-threaded LSP lifecycle manager (`lsp-manager`, SPEC 26).
//!
//! Zero cost at rest: the thread is only spawned when the user opens a file
//! matching an enabled LSP server. Manages `(language, root)` instances with
//! LRU eviction (`max_servers`), idle shutdown (`idle_timeout_secs`), single
//! crash retry with 30 s cooldown, 45 ms `didChange` coalescing with immediate
//! flush before interactive requests, and guaranteed process-tree cleanup.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use winit::event_loop::EventLoopProxy;

use crate::config::LspConfig;
use crate::event::UserEvent;

use super::protocol::{
    CodeActionItem, CompletionEntry, FileChangeType, FileEvent, HoverInfo, IncomingMessage,
    LspDiagnostic, LspLocation, LspPosition, LspRange, LspTextEdit, ParsedServerCapabilities,
    PublishDiagnosticsParams, ServerKey, ServerState, SignatureHelpInfo,
    TextDocumentContentChangeEvent, TextDocumentSyncKind, extract_markup_text,
    parse_completion_item,
};
use super::registry::{BinaryCache, ResolveOutcome, ResolvedServer};
use super::transport::{LspTransport, TransportEvent};
use super::utf16::{file_uri_to_path, path_starts_with_root, path_to_file_uri, paths_equal};

/// Coalescing debounce for `textDocument/didChange` notifications.
const DID_CHANGE_DEBOUNCE: Duration = Duration::from_millis(45);
/// Minimum window between unexpected crashes before giving up (`Failed`).
const CRASH_COOLDOWN: Duration = Duration::from_secs(30);

/// How long the Quick Fix list waits for the edits the server left out.
const ACTION_RESOLVE_WAIT: Duration = Duration::from_secs(1);
/// Maximum diagnostics forwarded to the UI per document (SPEC 26 budget).
const MAX_DIAGNOSTICS_PER_DOC: usize = 200;

/// Commands sent from the UI thread to `lsp-manager`.
#[derive(Debug)]
pub enum LspCommand {
    UpdateConfig(LspConfig),
    DidOpen {
        path: PathBuf,
        version: u64,
        text: String,
    },
    DidChange {
        path: PathBuf,
        version: u64,
        changes: Vec<TextDocumentContentChangeEvent>,
        full_text_fallback: Option<String>,
    },
    DidSave {
        path: PathBuf,
        text: Option<String>,
    },
    DidClose {
        path: PathBuf,
    },
    WatchedFilesChanged {
        events: Vec<(PathBuf, FileChangeType)>,
    },
    Completion {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        pos: LspPosition,
        trigger_char: Option<String>,
    },
    CompletionResolve {
        path: PathBuf,
        request_id: u64,
        payload: Value,
    },
    Hover {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        pos: LspPosition,
        line: usize,
        byte_col: usize,
    },
    Definition {
        path: PathBuf,
        request_id: u64,
        pos: LspPosition,
    },
    SignatureHelp {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        pos: LspPosition,
        trigger_char: Option<String>,
    },
    CodeAction {
        path: PathBuf,
        request_id: u64,
        range: LspRange,
    },
    /// `textDocument/documentColor` (SPEC 40).
    Colors {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
    },
    /// `textDocument/colorPresentation` (SPEC 40).
    ColorTexts {
        path: PathBuf,
        request_id: u64,
        range: LspRange,
        rgba: [f32; 4],
    },
    CancelRequest {
        path: PathBuf,
        request_id: u64,
    },
    RestartServer {
        path: PathBuf,
    },
    ClearCache,
    StopAll,
    Shutdown,
}

impl LspCommand {
    /// The file and id of a request the editor shows the answer of. While
    /// the server starts, the last one of each kind waits for it.
    fn request(&self) -> Option<(&Path, u64)> {
        match self {
            Self::Completion {
                path, request_id, ..
            }
            | Self::Hover {
                path, request_id, ..
            }
            | Self::Definition {
                path, request_id, ..
            }
            | Self::SignatureHelp {
                path, request_id, ..
            }
            | Self::CodeAction {
                path, request_id, ..
            } => Some((path, *request_id)),
            _ => None,
        }
    }
}

/// Events sent from `lsp-manager` back to the UI thread via `UserEvent::Lsp`.
#[derive(Debug)]
pub enum LspEvent {
    ServerStatus {
        key: ServerKey,
        server_name: String,
        state: ServerState,
        capabilities: Option<ParsedServerCapabilities>,
    },
    Diagnostics {
        path: PathBuf,
        server_name: String,
        version: Option<u64>,
        diagnostics: Vec<LspDiagnostic>,
    },
    Completion {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        is_incomplete: bool,
        items: Vec<CompletionEntry>,
    },
    CompletionResolved {
        path: PathBuf,
        request_id: u64,
        entry: CompletionEntry,
    },
    Hover {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        line: usize,
        byte_col: usize,
        info: Option<HoverInfo>,
    },
    Definition {
        path: PathBuf,
        request_id: u64,
        locations: Vec<LspLocation>,
    },
    SignatureHelp {
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        info: Option<SignatureHelpInfo>,
    },
    CodeActions {
        path: PathBuf,
        request_id: u64,
        actions: Vec<CodeActionItem>,
    },
    Colors {
        path: PathBuf,
        doc_version: u64,
        colors: Vec<(LspRange, [f32; 4])>,
    },
    /// The ways to write a color, the server's favorite first.
    ColorTexts { path: PathBuf, texts: Vec<String> },
}

/// Internal message routed into the `lsp-manager` loop.
enum ManagerMsg {
    Cmd(LspCommand),
    FromServer {
        key: ServerKey,
        event: TransportEvent,
    },
}

/// Colors of one document taken from a server.
const MAX_COLORS: usize = 5_000;

/// Handle owned by `App` once the first compatible file is opened.
pub struct LspManager {
    tx: Sender<ManagerMsg>,
    thread: Option<JoinHandle<()>>,
}

impl LspManager {
    /// Spawns the `lsp-manager` thread lazily.
    pub fn spawn(config: LspConfig, proxy: EventLoopProxy<UserEvent>) -> Self {
        let (tx, rx) = mpsc::channel::<ManagerMsg>();
        let self_tx = tx.clone();
        let thread = thread::Builder::new()
            .name("lsp-manager".to_owned())
            .spawn(move || {
                let mut core = ManagerCore::new(config, self_tx, move |ev| {
                    let _ = proxy.send_event(UserEvent::Lsp(Box::new(ev)));
                });
                core.run(rx);
            })
            .ok();
        Self { tx, thread }
    }

    pub fn send(&self, cmd: LspCommand) {
        let _ = self.tx.send(ManagerMsg::Cmd(cmd));
    }
}

impl Drop for LspManager {
    fn drop(&mut self) {
        let _ = self.tx.send(ManagerMsg::Cmd(LspCommand::Shutdown));
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

#[derive(Debug)]
enum PendingRequestKind {
    Initialize,
    Completion {
        path: PathBuf,
        doc_version: u64,
    },
    CompletionResolve {
        path: PathBuf,
    },
    Hover {
        path: PathBuf,
        doc_version: u64,
        line: usize,
        byte_col: usize,
    },
    Definition {
        path: PathBuf,
    },
    SignatureHelp {
        path: PathBuf,
        doc_version: u64,
    },
    CodeAction {
        path: PathBuf,
    },
    Colors {
        path: PathBuf,
        doc_version: u64,
    },
    ColorTexts {
        path: PathBuf,
        range: LspRange,
    },
    /// The edit of action `index` of the Quick Fix list being gathered.
    CodeActionResolve {
        index: usize,
    },
}

/// A Quick Fix list waiting for the edits the server left out.
struct PendingActions {
    path: PathBuf,
    request_id: u64,
    /// In the server's order; `None` until its edit arrives, and for good
    /// when it cannot be offered.
    actions: Vec<Option<CodeActionItem>>,
    waiting: usize,
    /// When the list is shown with what there is.
    due: Instant,
}

struct PendingDidChange {
    version: u64,
    changes: Vec<TextDocumentContentChangeEvent>,
    full_text_fallback: Option<String>,
    due: Instant,
}

struct OpenDocState {
    uri: String,
    language_id: String,
    version: u64,
    text: String,
}

struct ManagedServer {
    resolved: ResolvedServer,
    state: ServerState,
    transport: Option<LspTransport>,
    capabilities: ParsedServerCapabilities,
    open_docs: HashMap<PathBuf, OpenDocState>,
    pending_changes: HashMap<PathBuf, PendingDidChange>,
    /// Maps JSON-RPC id -> (ui_request_id, kind).
    pending_requests: HashMap<u64, (u64, PendingRequestKind)>,
    /// Maps ui_request_id -> JSON-RPC id for `$/cancelRequest`.
    ui_to_rpc_id: HashMap<u64, u64>,
    /// The last request of each kind made while the server is `Starting`.
    deferred: Vec<LspCommand>,
    /// Last diagnostics of each document exactly as the server sent them: it
    /// only offers fixes for the ones it gets back.
    raw_diagnostics: HashMap<PathBuf, Vec<Value>>,
    pending_actions: Option<PendingActions>,
    last_used: Instant,
    idle_since: Option<Instant>,
    last_crash: Option<Instant>,
}

struct ManagerCore<F> {
    config: LspConfig,
    cache: BinaryCache,
    servers: HashMap<ServerKey, ManagedServer>,
    file_to_key: HashMap<PathBuf, ServerKey>,
    next_rpc_id: u64,
    self_tx: Sender<ManagerMsg>,
    emit: F,
}

impl<F: Fn(LspEvent)> ManagerCore<F> {
    fn new(config: LspConfig, self_tx: Sender<ManagerMsg>, emit: F) -> Self {
        Self {
            config,
            cache: BinaryCache::default(),
            servers: HashMap::new(),
            file_to_key: HashMap::new(),
            next_rpc_id: 1,
            self_tx,
            emit,
        }
    }

    fn alloc_rpc_id(&mut self) -> u64 {
        let id = self.next_rpc_id;
        self.next_rpc_id = self.next_rpc_id.wrapping_add(1).max(1);
        id
    }

    fn run(&mut self, rx: Receiver<ManagerMsg>) {
        loop {
            let timeout = self.next_wakeup_timeout();
            let msg = match timeout {
                Some(dur) => match rx.recv_timeout(dur) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
            };

            if let Some(m) = msg {
                match m {
                    ManagerMsg::Cmd(LspCommand::Shutdown) => {
                        self.stop_all_servers();
                        break;
                    }
                    ManagerMsg::Cmd(cmd) => self.handle_command(cmd),
                    ManagerMsg::FromServer { key, event } => {
                        self.handle_transport_event(key, event);
                    }
                }
            }

            let now = Instant::now();
            self.flush_due_changes(now);
            self.show_due_actions(now);
            self.reap_idle_servers(now);
        }
    }

    fn next_wakeup_timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut earliest: Option<Duration> = None;
        let idle_dur = Duration::from_secs(u64::from(self.config.idle_timeout_secs.max(10)));

        for srv in self.servers.values() {
            for pending in srv.pending_changes.values() {
                let rem = pending.due.saturating_duration_since(now);
                earliest = Some(earliest.map_or(rem, |e| e.min(rem)));
            }
            if let Some(pending) = &srv.pending_actions {
                let rem = pending.due.saturating_duration_since(now);
                earliest = Some(earliest.map_or(rem, |e| e.min(rem)));
            }
            if let Some(since) = srv.idle_since {
                let rem = (since + idle_dur).saturating_duration_since(now);
                earliest = Some(earliest.map_or(rem, |e| e.min(rem)));
            }
        }
        earliest
    }

    /// Keeps `cmd` for when its server is ready, if it is starting.
    fn defer(&mut self, cmd: LspCommand) -> Option<LspCommand> {
        let srv = cmd
            .request()
            .and_then(|(path, _)| self.file_to_key.get(path))
            .and_then(|key| self.servers.get_mut(key));
        let Some(srv) = srv.filter(|s| s.state == ServerState::Starting) else {
            return Some(cmd);
        };
        let kind = std::mem::discriminant(&cmd);
        srv.deferred.retain(|c| std::mem::discriminant(c) != kind);
        srv.deferred.push(cmd);
        None
    }

    fn handle_command(&mut self, cmd: LspCommand) {
        let Some(cmd) = self.defer(cmd) else {
            return;
        };
        match cmd {
            LspCommand::UpdateConfig(cfg) => {
                let was_enabled = self.config.enabled;
                self.config = cfg;
                if was_enabled && !self.config.enabled {
                    self.stop_all_servers();
                }
            }
            LspCommand::DidOpen {
                path,
                version,
                text,
            } => self.on_did_open(path, version, text),
            LspCommand::DidChange {
                path,
                version,
                changes,
                full_text_fallback,
            } => self.on_did_change(path, version, changes, full_text_fallback),
            LspCommand::DidSave { path, text } => self.on_did_save(&path, text),
            LspCommand::DidClose { path } => self.on_did_close(&path),
            LspCommand::WatchedFilesChanged { events } => self.on_watched_files(events),
            LspCommand::Completion {
                path,
                request_id,
                doc_version,
                pos,
                trigger_char,
            } => self.on_completion(path, request_id, doc_version, pos, trigger_char),
            LspCommand::CompletionResolve {
                path,
                request_id,
                payload,
            } => self.on_completion_resolve(path, request_id, payload),
            LspCommand::Hover {
                path,
                request_id,
                doc_version,
                pos,
                line,
                byte_col,
            } => self.on_hover(path, request_id, doc_version, pos, line, byte_col),
            LspCommand::Definition {
                path,
                request_id,
                pos,
            } => self.on_definition(path, request_id, pos),
            LspCommand::SignatureHelp {
                path,
                request_id,
                doc_version,
                pos,
                trigger_char,
            } => self.on_signature_help(path, request_id, doc_version, pos, trigger_char),
            LspCommand::Colors {
                path,
                request_id,
                doc_version,
            } => self.on_colors(path, request_id, doc_version),
            LspCommand::ColorTexts {
                path,
                request_id,
                range,
                rgba,
            } => self.on_color_texts(path, request_id, range, rgba),
            LspCommand::CodeAction {
                path,
                request_id,
                range,
            } => self.on_code_action(path, request_id, range),
            LspCommand::CancelRequest { path, request_id } => {
                self.on_cancel_request(&path, request_id);
            }
            LspCommand::RestartServer { path } => self.on_restart_server(&path),
            LspCommand::ClearCache => {
                self.cache.clear();
            }
            LspCommand::StopAll => self.stop_all_servers(),
            LspCommand::Shutdown => self.stop_all_servers(),
        }
    }

    fn on_did_open(&mut self, path: PathBuf, version: u64, text: String) {
        let outcome = self.cache.resolve_for_file(&path, &self.config);
        match outcome {
            ResolveOutcome::NotApplicable => {}
            ResolveOutcome::Missing {
                key,
                server_name,
                install_hint,
            } => {
                (self.emit)(LspEvent::ServerStatus {
                    key,
                    server_name,
                    state: ServerState::Unavailable { install_hint },
                    capabilities: None,
                });
            }
            ResolveOutcome::NeedsRepair { key, server_name } => {
                (self.emit)(LspEvent::ServerStatus {
                    key,
                    server_name,
                    state: ServerState::NeedsRepair,
                    capabilities: None,
                });
            }
            ResolveOutcome::Found(resolved) => {
                let key = resolved.key.clone();
                self.file_to_key.insert(path.clone(), key.clone());
                self.ensure_server_started(resolved);

                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                let language_id = key.language.lsp_language_id(&ext).to_owned();
                let uri = path_to_file_uri(&path);
                let doc = OpenDocState {
                    uri: uri.clone(),
                    language_id: language_id.clone(),
                    version,
                    text: text.clone(),
                };

                if let Some(srv) = self.servers.get_mut(&key) {
                    srv.last_used = Instant::now();
                    srv.idle_since = None;
                    let reopened = srv.open_docs.insert(path.clone(), doc).is_some();
                    if reopened {
                        srv.pending_changes.remove(&path);
                    }
                    if reopened
                        && srv.state == ServerState::Ready
                        && let Some(ref tr) = srv.transport
                    {
                        // A document is opened only once: this is its text now.
                        tr.send_notification(
                            "textDocument/didChange",
                            Some(json!({
                                "textDocument": {
                                    "uri": uri,
                                    "version": version.saturating_add(1),
                                },
                                "contentChanges": [{ "text": text }],
                            })),
                        );
                    } else if srv.state == ServerState::Ready
                        && let Some(ref tr) = srv.transport
                    {
                        tr.send_notification(
                            "textDocument/didOpen",
                            Some(json!({
                                "textDocument": {
                                    "uri": uri,
                                    "languageId": language_id,
                                    "version": version.saturating_add(1),
                                    "text": text,
                                }
                            })),
                        );
                    }
                }
            }
        }
    }

    fn ensure_server_started(&mut self, resolved: ResolvedServer) {
        let key = resolved.key.clone();
        if let Some(existing) = self.servers.get(&key) {
            if matches!(existing.state, ServerState::Starting | ServerState::Ready) {
                return;
            }
            self.shutdown_server(&key);
        }
        // Enforce LRU max_servers cap before spawning a new server.
        let max_servers = usize::from(self.config.max_servers.max(1));
        while self.servers.len() >= max_servers {
            let Some(evict_key) = pick_lru_eviction(&self.servers) else {
                break;
            };
            self.shutdown_server(&evict_key);
        }

        let rpc_id = self.alloc_rpc_id();
        let tx = self.self_tx.clone();
        let cb_key = key.clone();
        let label = resolved.server_name.clone();
        let spawn_res = LspTransport::spawn(
            &label,
            &resolved.command,
            &resolved.args,
            &resolved.key.root,
            move |event| {
                let _ = tx.send(ManagerMsg::FromServer {
                    key: cb_key.clone(),
                    event,
                });
            },
        );

        match spawn_res {
            Ok(transport) => {
                let root_uri = path_to_file_uri(&resolved.key.root);
                let root_name = resolved
                    .key
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "workspace".to_owned());
                let mut init_params = json!({
                    "processId": std::process::id(),
                    "rootUri": root_uri,
                    "workspaceFolders": [{ "uri": root_uri, "name": root_name }],
                    "clientInfo": { "name": "xlr8", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": {
                        "textDocument": {
                            "synchronization": {
                                "didSave": true,
                                "dynamicRegistration": false
                            },
                            "completion": {
                                "completionItem": {
                                    "snippetSupport": true,
                                    "labelDetailsSupport": true,
                                    "documentationFormat": ["markdown", "plaintext"],
                                    "resolveSupport": {
                                        "properties": ["documentation", "detail", "additionalTextEdits"]
                                    }
                                }
                            },
                            "hover": {
                                "contentFormat": ["markdown", "plaintext"]
                            },
                            "signatureHelp": {
                                "signatureInformation": {
                                    "documentationFormat": ["markdown", "plaintext"]
                                }
                            },
                            "publishDiagnostics": {
                                "relatedInformation": false
                            },
                            "definition": { "linkSupport": true },
                            "colorProvider": { "dynamicRegistration": false },
                            "codeAction": {
                                "dataSupport": true,
                                "resolveSupport": { "properties": ["edit"] },
                                "codeActionLiteralSupport": {
                                    "codeActionKind": {
                                        "valueSet": ["quickfix", "source.organizeImports"]
                                    }
                                }
                            }
                        },
                        "workspace": {
                            "didChangeWatchedFiles": { "dynamicRegistration": false }
                        }
                    }
                });
                if let Some(ref opts) = resolved.init_options
                    && let Some(obj) = init_params.as_object_mut()
                {
                    obj.insert("initializationOptions".to_owned(), opts.clone());
                }
                transport.send_request(rpc_id, "initialize", Some(init_params));

                let mut pending_requests = HashMap::new();
                pending_requests.insert(rpc_id, (0, PendingRequestKind::Initialize));

                let server_name = resolved.server_name.clone();
                self.servers.insert(
                    key.clone(),
                    ManagedServer {
                        resolved,
                        state: ServerState::Starting,
                        transport: Some(transport),
                        capabilities: ParsedServerCapabilities::default(),
                        open_docs: HashMap::new(),
                        pending_changes: HashMap::new(),
                        pending_requests,
                        ui_to_rpc_id: HashMap::new(),
                        deferred: Vec::new(),
                        raw_diagnostics: HashMap::new(),
                        pending_actions: None,
                        last_used: Instant::now(),
                        idle_since: None,
                        last_crash: None,
                    },
                );
                (self.emit)(LspEvent::ServerStatus {
                    key,
                    server_name,
                    state: ServerState::Starting,
                    capabilities: None,
                });
            }
            Err(err) => {
                let msg = format!("Failed to spawn {}: {err}", resolved.command);
                (self.emit)(LspEvent::ServerStatus {
                    key,
                    server_name: resolved.server_name,
                    state: ServerState::Failed(msg),
                    capabilities: None,
                });
            }
        }
    }

    fn on_did_change(
        &mut self,
        path: PathBuf,
        version: u64,
        changes: Vec<TextDocumentContentChangeEvent>,
        full_text_fallback: Option<String>,
    ) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        srv.last_used = Instant::now();
        // They were asked for a text that is no longer there.
        srv.deferred
            .retain(|c| c.request().is_none_or(|(p, _)| p != path));
        if let Some(doc) = srv.open_docs.get_mut(&path) {
            doc.version = version;
            if let Some(ref full) = full_text_fallback {
                doc.text = full.clone();
            } else {
                for ch in &changes {
                    doc.text = crate::lsp::sync::apply_lsp_change(&doc.text, ch);
                }
            }
        }
        let due = Instant::now() + DID_CHANGE_DEBOUNCE;
        srv.pending_changes
            .entry(path)
            .and_modify(|p| {
                p.version = version;
                p.changes.extend(changes.clone());
                if full_text_fallback.is_some() {
                    p.full_text_fallback = full_text_fallback.clone();
                }
                p.due = due;
            })
            .or_insert(PendingDidChange {
                version,
                changes,
                full_text_fallback,
                due,
            });
    }

    fn flush_doc_changes(&mut self, key: &ServerKey, path: &Path) {
        let Some(srv) = self.servers.get_mut(key) else {
            return;
        };
        if srv.state != ServerState::Ready {
            return;
        }
        let Some(pending) = srv.pending_changes.remove(path) else {
            return;
        };
        let Some(ref tr) = srv.transport else {
            return;
        };
        let uri = path_to_file_uri(path);
        let content_changes = match srv.capabilities.sync_kind {
            TextDocumentSyncKind::None => return,
            TextDocumentSyncKind::Full => {
                let full = pending
                    .full_text_fallback
                    .or_else(|| srv.open_docs.get(path).map(|d| d.text.clone()));
                if let Some(full) = full {
                    vec![json!({ "text": full })]
                } else {
                    return;
                }
            }
            TextDocumentSyncKind::Incremental => pending
                .changes
                .into_iter()
                .filter_map(|c| serde_json::to_value(c).ok())
                .collect(),
        };
        if content_changes.is_empty() {
            return;
        }
        tr.send_notification(
            "textDocument/didChange",
            Some(json!({
                "textDocument": { "uri": uri, "version": pending.version.saturating_add(1) },
                "contentChanges": content_changes,
            })),
        );
    }

    fn flush_due_changes(&mut self, now: Instant) {
        let due_pairs: Vec<(ServerKey, PathBuf)> = self
            .servers
            .iter()
            .filter(|(_, s)| s.state == ServerState::Ready)
            .flat_map(|(k, s)| {
                s.pending_changes
                    .iter()
                    .filter(|(_, p)| p.due <= now)
                    .map(|(path, _)| (k.clone(), path.clone()))
            })
            .collect();
        for (key, path) in due_pairs {
            self.flush_doc_changes(&key, &path);
        }
    }

    fn on_did_save(&mut self, path: &Path, text: Option<String>) {
        let Some(key) = self.file_to_key.get(path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, path);
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        srv.last_used = Instant::now();
        if srv.state == ServerState::Ready
            && let Some(ref tr) = srv.transport
        {
            let mut params = json!({
                "textDocument": { "uri": path_to_file_uri(path) }
            });
            if let Some(t) = text
                && let Some(obj) = params.as_object_mut()
            {
                obj.insert("text".to_owned(), Value::String(t));
            }
            tr.send_notification("textDocument/didSave", Some(params));
        }
    }

    fn on_did_close(&mut self, path: &Path) {
        let Some(key) = self.file_to_key.remove(path) else {
            return;
        };
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        srv.pending_changes.remove(path);
        srv.raw_diagnostics.remove(path);
        srv.open_docs.remove(path);
        if srv.state == ServerState::Ready
            && let Some(ref tr) = srv.transport
        {
            tr.send_notification(
                "textDocument/didClose",
                Some(json!({
                    "textDocument": { "uri": path_to_file_uri(path) }
                })),
            );
        }
        if srv.open_docs.is_empty() {
            srv.idle_since = Some(Instant::now());
        }
    }

    fn on_watched_files(&mut self, events: Vec<(PathBuf, FileChangeType)>) {
        if events.is_empty() {
            return;
        }
        for (key, srv) in &self.servers {
            if srv.state != ServerState::Ready {
                continue;
            }
            let Some(ref tr) = srv.transport else {
                continue;
            };
            let changes: Vec<FileEvent> = events
                .iter()
                .filter(|(p, _)| path_starts_with_root(p, &key.root))
                .map(|(p, ty)| FileEvent {
                    uri: path_to_file_uri(p),
                    change_type: *ty as u8,
                })
                .collect();
            if !changes.is_empty() {
                tr.send_notification(
                    "workspace/didChangeWatchedFiles",
                    Some(json!({ "changes": changes })),
                );
            }
        }
    }

    fn on_completion(
        &mut self,
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        pos: LspPosition,
        trigger_char: Option<String>,
    ) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready {
            return;
        }
        let Some(ref tr) = srv.transport else {
            return;
        };
        srv.last_used = Instant::now();
        let context = match trigger_char {
            Some(ch) => json!({ "triggerKind": 2, "triggerCharacter": ch }),
            None => json!({ "triggerKind": 1 }),
        };
        tr.send_request(
            rpc_id,
            "textDocument/completion",
            Some(json!({
                "textDocument": { "uri": path_to_file_uri(&path) },
                "position": pos,
                "context": context,
            })),
        );
        srv.pending_requests.insert(
            rpc_id,
            (
                request_id,
                PendingRequestKind::Completion { path, doc_version },
            ),
        );
        srv.ui_to_rpc_id.insert(request_id, rpc_id);
    }

    fn on_completion_resolve(&mut self, path: PathBuf, request_id: u64, payload: Value) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready || !srv.capabilities.completion_resolve {
            return;
        }
        if let Some(ref tr) = srv.transport {
            tr.send_request(rpc_id, "completionItem/resolve", Some(payload));
            srv.pending_requests.insert(
                rpc_id,
                (request_id, PendingRequestKind::CompletionResolve { path }),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_hover(
        &mut self,
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        pos: LspPosition,
        line: usize,
        byte_col: usize,
    ) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready || !srv.capabilities.hover_provider {
            return;
        }
        if let Some(ref tr) = srv.transport {
            tr.send_request(
                rpc_id,
                "textDocument/hover",
                Some(json!({
                    "textDocument": { "uri": path_to_file_uri(&path) },
                    "position": pos,
                })),
            );
            srv.pending_requests.insert(
                rpc_id,
                (
                    request_id,
                    PendingRequestKind::Hover {
                        path,
                        doc_version,
                        line,
                        byte_col,
                    },
                ),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_definition(&mut self, path: PathBuf, request_id: u64, pos: LspPosition) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready || !srv.capabilities.definition_provider {
            return;
        }
        if let Some(ref tr) = srv.transport {
            tr.send_request(
                rpc_id,
                "textDocument/definition",
                Some(json!({
                    "textDocument": { "uri": path_to_file_uri(&path) },
                    "position": pos,
                })),
            );
            srv.pending_requests.insert(
                rpc_id,
                (request_id, PendingRequestKind::Definition { path }),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_signature_help(
        &mut self,
        path: PathBuf,
        request_id: u64,
        doc_version: u64,
        pos: LspPosition,
        trigger_char: Option<String>,
    ) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready {
            return;
        }
        if let Some(ref tr) = srv.transport {
            let mut params = json!({
                "textDocument": { "uri": path_to_file_uri(&path) },
                "position": pos,
            });
            if let Some(ch) = trigger_char
                && let Some(obj) = params.as_object_mut()
            {
                obj.insert(
                    "context".to_owned(),
                    json!({ "triggerKind": 2, "triggerCharacter": ch, "isRetrigger": false }),
                );
            }
            tr.send_request(rpc_id, "textDocument/signatureHelp", Some(params));
            srv.pending_requests.insert(
                rpc_id,
                (
                    request_id,
                    PendingRequestKind::SignatureHelp { path, doc_version },
                ),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_code_action(&mut self, path: PathBuf, request_id: u64, range: LspRange) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready || !srv.capabilities.code_action_provider {
            return;
        }
        let diagnostics: Vec<&Value> = srv
            .raw_diagnostics
            .get(&path)
            .into_iter()
            .flatten()
            .filter(|d| diagnostic_touches(d, range))
            .collect();
        if let Some(ref tr) = srv.transport {
            tr.send_request(
                rpc_id,
                "textDocument/codeAction",
                Some(json!({
                    "textDocument": { "uri": path_to_file_uri(&path) },
                    "range": range,
                    "context": {
                        "diagnostics": diagnostics,
                        "only": ["quickfix", "source.organizeImports"]
                    }
                })),
            );
            srv.pending_requests.insert(
                rpc_id,
                (request_id, PendingRequestKind::CodeAction { path }),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_colors(&mut self, path: PathBuf, request_id: u64, doc_version: u64) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready || !srv.capabilities.color_provider {
            return;
        }
        if let Some(ref tr) = srv.transport {
            tr.send_request(
                rpc_id,
                "textDocument/documentColor",
                Some(json!({ "textDocument": { "uri": path_to_file_uri(&path) } })),
            );
            srv.pending_requests.insert(
                rpc_id,
                (request_id, PendingRequestKind::Colors { path, doc_version }),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_color_texts(
        &mut self,
        path: PathBuf,
        request_id: u64,
        range: LspRange,
        [red, green, blue, alpha]: [f32; 4],
    ) {
        let Some(key) = self.file_to_key.get(&path).cloned() else {
            return;
        };
        self.flush_doc_changes(&key, &path);
        let rpc_id = self.alloc_rpc_id();
        let Some(srv) = self.servers.get_mut(&key) else {
            return;
        };
        if srv.state != ServerState::Ready || !srv.capabilities.color_provider {
            return;
        }
        if let Some(ref tr) = srv.transport {
            let color = json!({ "red": red, "green": green, "blue": blue, "alpha": alpha });
            tr.send_request(
                rpc_id,
                "textDocument/colorPresentation",
                Some(json!({
                    "textDocument": { "uri": path_to_file_uri(&path) },
                    "color": color,
                    "range": range,
                })),
            );
            srv.pending_requests.insert(
                rpc_id,
                (request_id, PendingRequestKind::ColorTexts { path, range }),
            );
            srv.ui_to_rpc_id.insert(request_id, rpc_id);
        }
    }

    fn on_cancel_request(&mut self, path: &Path, request_id: u64) {
        let Some(key) = self.file_to_key.get(path) else {
            return;
        };
        let Some(srv) = self.servers.get_mut(key) else {
            return;
        };
        srv.deferred
            .retain(|c| c.request().is_none_or(|(_, id)| id != request_id));
        if let Some(rpc_id) = srv.ui_to_rpc_id.remove(&request_id) {
            srv.pending_requests.remove(&rpc_id);
            if let Some(ref tr) = srv.transport {
                tr.cancel_request(rpc_id);
            }
        }
    }

    fn on_restart_server(&mut self, path: &Path) {
        self.cache.clear();
        let Some(key) = self.file_to_key.get(path).cloned() else {
            return;
        };
        let docs: Vec<(PathBuf, u64, String)> = self
            .servers
            .get(&key)
            .map(|s| {
                s.open_docs
                    .iter()
                    .map(|(p, d)| (p.clone(), d.version, d.text.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.shutdown_server(&key);
        for (p, v, t) in docs {
            self.on_did_open(p, v, t);
        }
    }

    fn handle_transport_event(&mut self, key: ServerKey, event: TransportEvent) {
        match event {
            TransportEvent::Message(msg) => self.handle_server_message(&key, *msg),
            TransportEvent::Closed(reason) => self.handle_server_closed(&key, reason),
        }
    }

    fn handle_server_message(&mut self, key: &ServerKey, msg: IncomingMessage) {
        // Server-to-client request (has both `id` and `method`, e.g. `workspace/configuration`
        // or `client/registerCapability` from astro-ls/Volar or typescript-language-server).
        if let (Some(method), Some(req_id)) = (&msg.method, &msg.id) {
            let reply = if method == "workspace/configuration" {
                let count = msg
                    .params
                    .as_ref()
                    .and_then(|p| p.get("items"))
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                Value::Array(vec![Value::Null; count])
            } else {
                Value::Null
            };
            if let Some(srv) = self.servers.get(key)
                && let Some(ref tr) = srv.transport
            {
                tr.send_response(req_id.clone(), reply);
            }
            return;
        }

        // Server notification (e.g. textDocument/publishDiagnostics).
        if let Some(ref method) = msg.method
            && msg.id.is_none()
        {
            if method == "textDocument/publishDiagnostics"
                && let Some(mut params) = msg.params
                && let raw = take_raw_diagnostics(&mut params)
                && let Ok(parsed) = serde_json::from_value::<PublishDiagnosticsParams>(params)
                && let Some(path) = file_uri_to_path(&parsed.uri)
            {
                let server_name = self.servers.get(key).map_or_else(
                    || key.language.short_label().to_owned(),
                    |s| s.resolved.server_name.clone(),
                );
                let diags = raw
                    .iter()
                    .filter_map(|d| LspDiagnostic::deserialize(d).ok())
                    .collect();
                if let Some(srv) = self.servers.get_mut(key) {
                    let path = srv
                        .open_docs
                        .keys()
                        .find(|p| paths_equal(p, &path))
                        .cloned();
                    if let Some(path) = path {
                        srv.raw_diagnostics.insert(path, raw);
                    }
                }
                (self.emit)(LspEvent::Diagnostics {
                    path,
                    server_name,
                    version: parsed.version.and_then(|v| u64::try_from(v).ok()),
                    diagnostics: diags,
                });
            }
            return;
        }

        // Response to one of our requests.
        let Some(rpc_id) = msg.id.as_ref().and_then(Value::as_u64) else {
            return;
        };
        let Some(srv) = self.servers.get_mut(key) else {
            return;
        };
        let Some((ui_req_id, kind)) = srv.pending_requests.remove(&rpc_id) else {
            return;
        };
        srv.ui_to_rpc_id.remove(&ui_req_id);

        if let Some(ref err) = msg.error {
            if matches!(kind, PendingRequestKind::Initialize) {
                let err_msg = if err.message.is_empty() {
                    "LSP initialize failed".to_owned()
                } else {
                    err.message.clone()
                };
                srv.state = ServerState::Failed(err_msg.clone());
                let server_name = srv.resolved.server_name.clone();
                (self.emit)(LspEvent::ServerStatus {
                    key: key.clone(),
                    server_name,
                    state: ServerState::Failed(err_msg),
                    capabilities: None,
                });
            }
            match kind {
                PendingRequestKind::CodeAction { path } => (self.emit)(LspEvent::CodeActions {
                    path,
                    request_id: ui_req_id,
                    actions: Vec::new(),
                }),
                PendingRequestKind::CodeActionResolve { index } => {
                    self.on_action_resolved(key, ui_req_id, index, None);
                }
                _ => {}
            }
            return;
        }
        let result = msg.result.unwrap_or(Value::Null);

        match kind {
            PendingRequestKind::Initialize => {
                let caps = result
                    .get("capabilities")
                    .map(ParsedServerCapabilities::from_json)
                    .unwrap_or_default();
                srv.capabilities = caps.clone();
                srv.state = ServerState::Ready;
                if let Some(ref tr) = srv.transport {
                    tr.send_notification("initialized", Some(json!({})));
                    // Replay any documents that were opened while the server was starting.
                    for doc in srv.open_docs.values() {
                        tr.send_notification(
                            "textDocument/didOpen",
                            Some(json!({
                                "textDocument": {
                                    "uri": doc.uri,
                                    "languageId": doc.language_id,
                                    "version": doc.version.saturating_add(1),
                                    "text": doc.text,
                                }
                            })),
                        );
                    }
                }
                let server_name = srv.resolved.server_name.clone();
                let deferred = std::mem::take(&mut srv.deferred);
                (self.emit)(LspEvent::ServerStatus {
                    key: key.clone(),
                    server_name,
                    state: ServerState::Ready,
                    capabilities: Some(caps),
                });
                for cmd in deferred {
                    self.handle_command(cmd);
                }
            }
            PendingRequestKind::Completion { path, doc_version } => {
                let (is_incomplete, items) = parse_completion_response(&result);
                (self.emit)(LspEvent::Completion {
                    path,
                    request_id: ui_req_id,
                    doc_version,
                    is_incomplete,
                    items,
                });
            }
            PendingRequestKind::CompletionResolve { path } => {
                if let Some(entry) = parse_completion_item(&result) {
                    (self.emit)(LspEvent::CompletionResolved {
                        path,
                        request_id: ui_req_id,
                        entry,
                    });
                }
            }
            PendingRequestKind::Hover {
                path,
                doc_version,
                line,
                byte_col,
            } => {
                let info = parse_hover_response(&result);
                (self.emit)(LspEvent::Hover {
                    path,
                    request_id: ui_req_id,
                    doc_version,
                    line,
                    byte_col,
                    info,
                });
            }
            PendingRequestKind::Definition { path } => {
                let locations = parse_definition_response(&result);
                (self.emit)(LspEvent::Definition {
                    path,
                    request_id: ui_req_id,
                    locations,
                });
            }
            PendingRequestKind::SignatureHelp { path, doc_version } => {
                let info = parse_signature_help_response(&result);
                (self.emit)(LspEvent::SignatureHelp {
                    path,
                    request_id: ui_req_id,
                    doc_version,
                    info,
                });
            }
            PendingRequestKind::Colors { path, doc_version } => {
                let items = result.as_array().map_or(&[][..], Vec::as_slice);
                let colors = items.iter().take(MAX_COLORS).filter_map(parse_color);
                (self.emit)(LspEvent::Colors {
                    path,
                    doc_version,
                    colors: colors.collect(),
                });
            }
            PendingRequestKind::ColorTexts { path, range } => {
                let items = result.as_array().map_or(&[][..], Vec::as_slice);
                let texts = items.iter().filter_map(|item| color_text(item, range));
                (self.emit)(LspEvent::ColorTexts {
                    path,
                    texts: texts.collect(),
                });
            }
            PendingRequestKind::CodeAction { path } => {
                self.on_code_actions(key, path, ui_req_id, &result);
            }
            PendingRequestKind::CodeActionResolve { index } => {
                self.on_action_resolved(key, ui_req_id, index, Some(&result));
            }
        }
    }

    /// Shows the Quick Fix list, after asking for the edits it lacks: only
    /// with them is it known which actions stay in this file.
    fn on_code_actions(&mut self, key: &ServerKey, path: PathBuf, request_id: u64, val: &Value) {
        let mut actions = Vec::new();
        let mut unresolved = Vec::new();
        let listed = val.as_array().map(Vec::as_slice).unwrap_or_default();
        for item in listed.iter().filter(|i| i.get("disabled").is_none()) {
            if item.get("edit").is_none() {
                unresolved.push((actions.len(), item));
            }
            actions.push(parse_code_action(item, &path));
        }
        let can_resolve = self
            .servers
            .get(key)
            .is_some_and(|s| s.capabilities.code_action_resolve && s.transport.is_some());
        if !can_resolve {
            unresolved.clear();
        }
        let ids: Vec<u64> = unresolved.iter().map(|_| self.alloc_rpc_id()).collect();
        let Some(srv) = self.servers.get_mut(key) else {
            return;
        };
        for (&(index, item), rpc_id) in unresolved.iter().zip(ids) {
            if let Some(tr) = &srv.transport {
                tr.send_request(rpc_id, "codeAction/resolve", Some(item.clone()));
                srv.pending_requests.insert(
                    rpc_id,
                    (request_id, PendingRequestKind::CodeActionResolve { index }),
                );
            }
        }
        srv.pending_actions = Some(PendingActions {
            path,
            request_id,
            actions,
            waiting: unresolved.len(),
            due: Instant::now() + ACTION_RESOLVE_WAIT,
        });
        if unresolved.is_empty() {
            self.show_actions(key);
        }
    }

    fn on_action_resolved(
        &mut self,
        key: &ServerKey,
        request_id: u64,
        index: usize,
        val: Option<&Value>,
    ) {
        let Some(pending) = self
            .servers
            .get_mut(key)
            .and_then(|s| s.pending_actions.as_mut())
            .filter(|p| p.request_id == request_id)
        else {
            return;
        };
        if let Some(slot) = pending.actions.get_mut(index) {
            *slot = val.and_then(|v| parse_code_action(v, &pending.path));
        }
        pending.waiting = pending.waiting.saturating_sub(1);
        if pending.waiting == 0 {
            self.show_actions(key);
        }
    }

    fn show_actions(&mut self, key: &ServerKey) {
        let pending = self
            .servers
            .get_mut(key)
            .and_then(|s| s.pending_actions.take());
        if let Some(pending) = pending {
            (self.emit)(LspEvent::CodeActions {
                path: pending.path,
                request_id: pending.request_id,
                actions: pending.actions.into_iter().flatten().collect(),
            });
        }
    }

    /// Shows the lists whose missing edits take too long.
    fn show_due_actions(&mut self, now: Instant) {
        let due: Vec<ServerKey> = self
            .servers
            .iter()
            .filter(|(_, s)| s.pending_actions.as_ref().is_some_and(|p| p.due <= now))
            .map(|(k, _)| k.clone())
            .collect();
        for key in due {
            self.show_actions(&key);
        }
    }

    fn handle_server_closed(&mut self, key: &ServerKey, reason: Option<String>) {
        let Some(mut srv) = self.servers.remove(key) else {
            return;
        };
        let now = Instant::now();
        let should_retry = should_retry_crash(srv.last_crash, now) && !srv.open_docs.is_empty();
        if should_retry {
            let docs: Vec<(PathBuf, u64, String)> = srv
                .open_docs
                .into_iter()
                .map(|(p, d)| (p, d.version, d.text))
                .collect();
            let resolved = srv.resolved;
            self.ensure_server_started(resolved);
            if let Some(restarted) = self.servers.get_mut(key) {
                restarted.last_crash = Some(now);
            }
            for (p, v, t) in docs {
                self.on_did_open(p, v, t);
            }
        } else {
            srv.transport = None;
            let err_msg =
                reason.unwrap_or_else(|| "Language server exited unexpectedly".to_owned());
            (self.emit)(LspEvent::ServerStatus {
                key: key.clone(),
                server_name: srv.resolved.server_name,
                state: ServerState::Failed(err_msg),
                capabilities: None,
            });
        }
    }

    fn reap_idle_servers(&mut self, now: Instant) {
        let idle_dur = Duration::from_secs(u64::from(self.config.idle_timeout_secs.max(10)));
        let expired: Vec<ServerKey> = self
            .servers
            .iter()
            .filter(|(_, s)| {
                s.open_docs.is_empty()
                    && s.idle_since
                        .is_some_and(|since| now.saturating_duration_since(since) >= idle_dur)
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            self.shutdown_server(&key);
        }
    }

    fn shutdown_server(&mut self, key: &ServerKey) {
        if let Some(mut srv) = self.servers.remove(key)
            && let Some(tr) = srv.transport.take()
        {
            let id = self.alloc_rpc_id();
            tr.shutdown(id);
        }
    }

    fn stop_all_servers(&mut self) {
        let keys: Vec<ServerKey> = self.servers.keys().cloned().collect();
        for key in keys {
            self.shutdown_server(&key);
        }
        self.file_to_key.clear();
    }
}

/// Selects the best server to evict under the `max_servers` LRU cap: prefers
/// the least-recently-used server with no open documents, falling back to the
/// least-recently-used server overall.
fn pick_lru_eviction(servers: &HashMap<ServerKey, ManagedServer>) -> Option<ServerKey> {
    servers
        .iter()
        .min_by_key(|(_, s)| (!s.open_docs.is_empty(), s.last_used))
        .map(|(k, _)| k.clone())
}

/// Returns `true` if a crashed server is eligible for a single automatic retry
/// (no crash in the last 30 s).
pub fn should_retry_crash(last_crash: Option<Instant>, now: Instant) -> bool {
    match last_crash {
        None => true,
        Some(prev) => now.saturating_duration_since(prev) >= CRASH_COOLDOWN,
    }
}

fn parse_completion_response(val: &Value) -> (bool, Vec<CompletionEntry>) {
    if let Some(arr) = val.as_array() {
        let items = arr.iter().filter_map(parse_completion_item).collect();
        return (false, items);
    }
    if let Some(obj) = val.as_object() {
        let is_incomplete = obj
            .get("isIncomplete")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let items = obj
            .get("items")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_completion_item).collect())
            .unwrap_or_default();
        return (is_incomplete, items);
    }
    (false, Vec::new())
}

fn parse_hover_response(val: &Value) -> Option<HoverInfo> {
    let obj = val.as_object()?;
    let contents = extract_markup_text(obj.get("contents"))?;
    let range = obj
        .get("range")
        .and_then(|r| serde_json::from_value::<LspRange>(r.clone()).ok());
    Some(HoverInfo { contents, range })
}

fn parse_definition_response(val: &Value) -> Vec<LspLocation> {
    if let Ok(loc) = serde_json::from_value::<LspLocation>(val.clone()) {
        return vec![loc];
    }
    if let Some(arr) = val.as_array() {
        let mut out = Vec::new();
        for item in arr {
            if let Ok(loc) = serde_json::from_value::<LspLocation>(item.clone()) {
                out.push(loc);
            } else if let (Some(uri), Some(range)) = (
                item.get("targetUri").and_then(Value::as_str),
                item.get("targetSelectionRange")
                    .or_else(|| item.get("targetRange"))
                    .and_then(|r| serde_json::from_value::<LspRange>(r.clone()).ok()),
            ) {
                out.push(LspLocation {
                    uri: uri.to_owned(),
                    range,
                });
            }
        }
        return out;
    }
    Vec::new()
}

fn parse_signature_help_response(val: &Value) -> Option<SignatureHelpInfo> {
    let obj = val.as_object()?;
    let sigs = obj.get("signatures")?.as_array()?;
    let active_sig = obj
        .get("activeSignature")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let sig = sigs.get(active_sig).or_else(|| sigs.first())?;
    let label = sig.get("label")?.as_str()?.to_owned();
    let active_parameter = sig
        .get("activeParameter")
        .or_else(|| obj.get("activeParameter"))
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    let parameter_labels = sig
        .get("parameters")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    p.get("label")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .collect()
        })
        .unwrap_or_default();
    Some(SignatureHelpInfo {
        label,
        active_parameter,
        parameter_labels,
    })
}

/// Takes the diagnostics out of a `publishDiagnostics`, within the limit.
fn take_raw_diagnostics(params: &mut Value) -> Vec<Value> {
    let mut raw = match params.get_mut("diagnostics").map(Value::take) {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    };
    if let Some(obj) = params.as_object_mut() {
        obj.remove("diagnostics");
    }
    raw.truncate(MAX_DIAGNOSTICS_PER_DOC);
    raw
}

/// Whether a diagnostic touches `range`, its ends included.
fn diagnostic_touches(diagnostic: &Value, range: LspRange) -> bool {
    let Some(at) = diagnostic
        .get("range")
        .and_then(|r| LspRange::deserialize(r).ok())
    else {
        return false;
    };
    let key = |p: LspPosition| (p.line, p.character);
    key(at.start) <= key(range.end) && key(range.start) <= key(at.end)
}

/// Reads a code action. `None` without an edit, and when it would change
/// anything besides `current_file`.
fn parse_color(item: &Value) -> Option<(LspRange, [f32; 4])> {
    let range = serde_json::from_value(item.get("range")?.clone()).ok()?;
    let channel = |name: &str| {
        let value = item.get("color")?.get(name)?.as_f64()? as f32;
        Some(value.clamp(0.0, 1.0))
    };
    let rgba = [
        channel("red")?,
        channel("green")?,
        channel("blue")?,
        channel("alpha")?,
    ];
    Some((range, rgba))
}

/// What a `ColorPresentation` writes at `range`.
fn color_text(item: &Value, range: LspRange) -> Option<String> {
    let Some(edit) = item.get("textEdit").filter(|edit| !edit.is_null()) else {
        return Some(item.get("label")?.as_str()?.to_owned());
    };
    let at: LspRange = serde_json::from_value(edit.get("range")?.clone()).ok()?;
    let text = edit.get("newText")?.as_str()?;
    (at == range).then(|| text.to_owned())
}

fn parse_code_action(item: &Value, current_file: &Path) -> Option<CodeActionItem> {
    let title = item.get("title")?.as_str()?.to_owned();
    let edit = item.get("edit")?;
    let mut files: Vec<(&str, &Value)> = Vec::new();
    if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
        for change in changes {
            // Creating, renaming or deleting a file has no `textDocument`.
            let uri = change.get("textDocument")?.get("uri")?.as_str()?;
            files.push((uri, change.get("edits")?));
        }
    } else if let Some(changes) = edit.get("changes").and_then(Value::as_object) {
        files.extend(changes.iter().map(|(uri, edits)| (uri.as_str(), edits)));
    }
    let mut edits: Vec<LspTextEdit> = Vec::new();
    for (uri, list) in files {
        if !paths_equal(&file_uri_to_path(uri)?, current_file) {
            return None;
        }
        edits.extend(Vec::<LspTextEdit>::deserialize(list).ok()?);
    }
    (!edits.is_empty()).then_some(CodeActionItem { title, edits })
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod server_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::protocol::LspLanguage;

    fn dummy_server(
        lang: LspLanguage,
        root: &str,
        last_used: Instant,
        open: bool,
    ) -> (ServerKey, ManagedServer) {
        let key = ServerKey {
            language: lang,
            root: PathBuf::from(root),
        };
        let mut open_docs = HashMap::new();
        if open {
            open_docs.insert(
                PathBuf::from(format!("{root}/a.ts")),
                OpenDocState {
                    uri: "file:///a.ts".to_owned(),
                    language_id: "typescript".to_owned(),
                    version: 1,
                    text: String::new(),
                },
            );
        }
        let srv = ManagedServer {
            resolved: ResolvedServer {
                key: key.clone(),
                server_name: lang.short_label().to_owned(),
                command: "mock".to_owned(),
                args: Vec::new(),
                init_options: None,
            },
            state: ServerState::Ready,
            transport: None,
            capabilities: ParsedServerCapabilities::default(),
            open_docs,
            pending_changes: HashMap::new(),
            pending_requests: HashMap::new(),
            ui_to_rpc_id: HashMap::new(),
            deferred: Vec::new(),
            raw_diagnostics: HashMap::new(),
            pending_actions: None,
            last_used,
            idle_since: if open { None } else { Some(last_used) },
            last_crash: None,
        };
        (key, srv)
    }

    #[test]
    fn lru_eviction_prefers_idle_servers_over_active_ones() {
        let now = Instant::now();
        let mut map = HashMap::new();
        // Active server is older than idle server, yet idle server must be evicted first.
        let (k_active, s_active) = dummy_server(
            LspLanguage::TypeScript,
            "/p1",
            now - Duration::from_secs(100),
            true,
        );
        let (k_idle_old, s_idle_old) = dummy_server(
            LspLanguage::Astro,
            "/p2",
            now - Duration::from_secs(50),
            false,
        );
        let (k_idle_new, s_idle_new) = dummy_server(
            LspLanguage::Rust,
            "/p3",
            now - Duration::from_secs(10),
            false,
        );
        map.insert(k_active, s_active);
        map.insert(k_idle_old.clone(), s_idle_old);
        map.insert(k_idle_new, s_idle_new);

        assert_eq!(pick_lru_eviction(&map), Some(k_idle_old));
    }

    #[test]
    fn crash_retry_enforces_30s_cooldown() {
        let t0 = Instant::now();
        assert!(should_retry_crash(None, t0));
        assert!(!should_retry_crash(Some(t0), t0 + Duration::from_secs(5)));
        assert!(should_retry_crash(Some(t0), t0 + Duration::from_secs(31)));
    }

    #[test]
    fn idle_reaping_removes_expired_servers() {
        let (tx, _rx) = mpsc::channel();
        let cfg = LspConfig {
            idle_timeout_secs: 10,
            ..Default::default()
        };
        let mut core = ManagerCore::new(cfg, tx, |_| {});
        let now = Instant::now();
        let (k_expired, s_expired) =
            dummy_server(LspLanguage::Go, "/g", now - Duration::from_secs(20), false);
        let (k_fresh, s_fresh) =
            dummy_server(LspLanguage::Rust, "/r", now - Duration::from_secs(2), false);
        core.servers.insert(k_expired.clone(), s_expired);
        core.servers.insert(k_fresh.clone(), s_fresh);

        core.reap_idle_servers(now);
        assert!(!core.servers.contains_key(&k_expired));
        assert!(core.servers.contains_key(&k_fresh));
    }

    #[test]
    #[ignore = "live end-to-end probe against installed TS and Astro LSP servers"]
    fn live_ts_and_astro_lsp_completion_and_hover() {
        let (ev_tx, ev_rx) = mpsc::channel::<LspEvent>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<ManagerMsg>();
        let self_tx = cmd_tx.clone();
        let handle = thread::spawn(move || {
            let mut core = ManagerCore::new(LspConfig::default(), self_tx, move |ev| {
                let _ = ev_tx.send(ev);
            });
            core.run(cmd_rx);
        });

        let ts_path = std::env::current_dir()
            .unwrap()
            .join("website")
            .join("src")
            .join("config")
            .join("release.ts");
        let ts_orig = std::fs::read_to_string(&ts_path).unwrap();
        let ts_text = format!("{ts_orig}\nconst arr = [1, 2, 3];\narr.\n");
        let arr_dot_line = ts_text.lines().count() as u32 - 1;

        let _ = cmd_tx.send(ManagerMsg::Cmd(LspCommand::DidOpen {
            path: ts_path.clone(),
            version: 0,
            text: ts_text,
        }));
        let _ = cmd_tx.send(ManagerMsg::Cmd(LspCommand::Completion {
            path: ts_path.clone(),
            request_id: 1,
            doc_version: 0,
            pos: LspPosition {
                line: arr_dot_line,
                character: 4,
            },
            trigger_char: Some(".".to_owned()),
        }));

        let astro_path = std::env::current_dir()
            .unwrap()
            .join("website")
            .join("src")
            .join("pages")
            .join("index.astro");
        let astro_orig = std::fs::read_to_string(&astro_path).unwrap();
        let astro_text = astro_orig.replacen(
            "---\n",
            "---\nimport { RELEASE_VERSION } from \"../config/release\";\nRELEASE_VERSION.\n",
            1,
        );
        let _ = cmd_tx.send(ManagerMsg::Cmd(LspCommand::DidOpen {
            path: astro_path.clone(),
            version: 0,
            text: astro_text,
        }));
        let _ = cmd_tx.send(ManagerMsg::Cmd(LspCommand::Completion {
            path: astro_path.clone(),
            request_id: 2,
            doc_version: 0,
            pos: LspPosition {
                line: 2,
                character: 16,
            },
            trigger_char: Some(".".to_owned()),
        }));

        let deadline = Instant::now() + Duration::from_secs(12);
        let mut ts_comp_ok = false;
        let mut astro_comp_ok = false;
        let mut ts_hover_sent = false;
        let mut ts_hover_ok = false;
        while Instant::now() < deadline && !(ts_comp_ok && astro_comp_ok && ts_hover_ok) {
            if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(200)) {
                match ev {
                    LspEvent::ServerStatus {
                        key,
                        server_name,
                        state,
                        ..
                    } => {
                        eprintln!("[STATUS] {server_name} ({:?}) -> {state:?}", key.language);
                        if key.language == LspLanguage::TypeScript
                            && state == ServerState::Ready
                            && !ts_hover_sent
                        {
                            ts_hover_sent = true;
                            let _ = cmd_tx.send(ManagerMsg::Cmd(LspCommand::Hover {
                                path: ts_path.clone(),
                                request_id: 3,
                                doc_version: 0,
                                pos: LspPosition {
                                    line: 7,
                                    character: 15,
                                },
                                line: 7,
                                byte_col: 15,
                            }));
                        }
                    }
                    LspEvent::Completion {
                        request_id, items, ..
                    } => {
                        let sample: Vec<&str> =
                            items.iter().take(6).map(|i| i.label.as_str()).collect();
                        eprintln!(
                            "[COMP req={request_id}] count={} sample={sample:?}",
                            items.len()
                        );
                        if request_id == 1 && items.iter().any(|i| i.label == "map") {
                            ts_comp_ok = true;
                        }
                        if request_id == 2
                            && items.iter().any(|i| i.label == "at" || i.label == "slice")
                        {
                            astro_comp_ok = true;
                        }
                    }
                    LspEvent::Hover {
                        request_id, info, ..
                    } => {
                        eprintln!("[HOVER req={request_id}] {info:?}");
                        if request_id == 3 && info.is_some() {
                            ts_hover_ok = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        let _ = cmd_tx.send(ManagerMsg::Cmd(LspCommand::Shutdown));
        let _ = handle.join();
        assert!(
            ts_comp_ok,
            "TypeScript LSP did not return array .map() completion"
        );
        assert!(
            astro_comp_ok,
            "Astro LSP did not return string .slice/.at completion"
        );
        assert!(ts_hover_ok, "TypeScript LSP did not return hover info");
    }

    /// A manager with real servers, asked as the editor asks it.
    struct Live {
        tx: Sender<ManagerMsg>,
        events: mpsc::Receiver<LspEvent>,
        next: u64,
        failed: Vec<String>,
        /// Every message about a file, as its diagnostics come unasked.
        told: Vec<(PathBuf, String)>,
    }

    /// A document whose text had `§x` where something is asked.
    struct LiveDoc {
        path: PathBuf,
        marks: HashMap<char, LspPosition>,
    }

    impl Live {
        fn new() -> Self {
            let (ev_tx, events) = mpsc::channel::<LspEvent>();
            let (tx, rx) = mpsc::channel::<ManagerMsg>();
            let self_tx = tx.clone();
            thread::spawn(move || {
                let mut core = ManagerCore::new(LspConfig::default(), self_tx, move |ev| {
                    let _ = ev_tx.send(ev);
                });
                core.run(rx);
            });
            Self {
                tx,
                events,
                next: 0,
                failed: Vec::new(),
                told: Vec::new(),
            }
        }

        fn send(&self, cmd: LspCommand) {
            let _ = self.tx.send(ManagerMsg::Cmd(cmd));
        }

        fn open(&self, path: PathBuf, marked: &str) -> LiveDoc {
            let mut marks = HashMap::new();
            let mut text = String::new();
            let mut chars = marked.chars();
            while let Some(c) = chars.next() {
                if c != '§' {
                    text.push(c);
                    continue;
                }
                let line = text.matches('\n').count() as u32;
                let start = text.rfind('\n').map_or(0, |i| i + 1);
                let character = text[start..].encode_utf16().count() as u32;
                marks.insert(chars.next().unwrap(), LspPosition { line, character });
            }
            self.send(LspCommand::DidOpen {
                path: path.clone(),
                version: 0,
                text,
            });
            LiveDoc { path, marks }
        }

        /// Asks again until `ok` or 40 s pass: a project takes time to load.
        fn until(
            &mut self,
            what: &str,
            cmd: impl Fn(u64) -> Option<LspCommand>,
            ok: impl Fn(&LspEvent) -> bool,
        ) {
            let end = Instant::now() + Duration::from_secs(40);
            while Instant::now() < end {
                self.next += 1;
                if let Some(cmd) = cmd(self.next) {
                    self.send(cmd);
                }
                let again = Instant::now() + Duration::from_secs(3);
                while let Ok(event) = self
                    .events
                    .recv_timeout(again.saturating_duration_since(Instant::now()))
                {
                    if let LspEvent::Diagnostics {
                        path, diagnostics, ..
                    } = &event
                    {
                        let messages = diagnostics.iter().map(|d| d.message.clone());
                        self.told.extend(messages.map(|m| (path.clone(), m)));
                    }
                    if ok(&event) {
                        eprintln!("ok      {what}");
                        return;
                    }
                }
            }
            eprintln!("FAILED  {what}");
            self.failed.push(what.to_owned());
        }

        fn hover(&mut self, doc: &LiveDoc, mark: char, says: &str) {
            let (path, pos) = (&doc.path, doc.marks[&mark]);
            self.until(
                &format!("hover {says} in {}", path.display()),
                |request_id| {
                    Some(LspCommand::Hover {
                        path: path.clone(),
                        request_id,
                        doc_version: 0,
                        pos,
                        line: 0,
                        byte_col: 0,
                    })
                },
                |event| {
                    matches!(event, LspEvent::Hover { path: p, info: Some(info), .. }
                        if p == path && info.contents.contains(says))
                },
            );
        }

        fn completes(&mut self, doc: &LiveDoc, mark: char, label: &str) {
            let (path, pos) = (&doc.path, doc.marks[&mark]);
            self.until(
                &format!("completion {label} in {}", path.display()),
                |request_id| {
                    Some(LspCommand::Completion {
                        path: path.clone(),
                        request_id,
                        doc_version: 0,
                        pos,
                        trigger_char: None,
                    })
                },
                |event| {
                    matches!(event, LspEvent::Completion { path: p, items, .. }
                        if p == path && items.iter().any(|i| i.label.trim_end_matches('?') == label))
                },
            );
        }

        fn defined_in(&mut self, doc: &LiveDoc, mark: char, file: &str) {
            let (path, pos) = (&doc.path, doc.marks[&mark]);
            self.until(
                &format!("definition in {file} from {}", path.display()),
                |request_id| {
                    Some(LspCommand::Definition {
                        path: path.clone(),
                        request_id,
                        pos,
                    })
                },
                |event| {
                    matches!(event, LspEvent::Definition { path: p, locations, .. }
                        if p == path && locations.iter().any(|l| l.uri.ends_with(file)))
                },
            );
        }

        fn signature(&mut self, doc: &LiveDoc, mark: char, says: &str) {
            let (path, pos) = (&doc.path, doc.marks[&mark]);
            self.until(
                &format!("signature in {}", path.display()),
                |request_id| {
                    Some(LspCommand::SignatureHelp {
                        path: path.clone(),
                        request_id,
                        doc_version: 0,
                        pos,
                        trigger_char: Some("(".to_owned()),
                    })
                },
                |event| {
                    matches!(event, LspEvent::SignatureHelp { path: p, info: Some(info), .. }
                        if p == path && info.label.contains(says))
                },
            );
        }

        /// The diagnostic of a name that is not imported, and its fix.
        fn imports(&mut self, doc: &LiveDoc, mark: char, name: &str) {
            let (path, pos) = (&doc.path, doc.marks[&mark]);
            // First, and without asking anything meanwhile: a request makes the
            // server start its diagnostics again.
            let tells = |(p, m): &(PathBuf, String)| p == path && m.contains(name);
            if !self.told.iter().any(tells) {
                self.until(
                    &format!("diagnostic of {name} in {}", path.display()),
                    |_| None,
                    |event| {
                        matches!(event, LspEvent::Diagnostics { path: p, diagnostics, .. }
                            if p == path && diagnostics.iter().any(|d| d.message.contains(name)))
                    },
                );
            }
            self.until(
                &format!("quick fix of {name} in {}", path.display()),
                |request_id| {
                    Some(LspCommand::CodeAction {
                        path: path.clone(),
                        request_id,
                        range: LspRange {
                            start: pos,
                            end: pos,
                        },
                    })
                },
                |event| {
                    matches!(event, LspEvent::CodeActions { path: p, actions, .. }
                        if p == path && actions.iter().any(|a| a.title.contains("import")
                            && !a.edits.is_empty()))
                },
            );
        }
    }

    /// The acceptance criteria of SPEC 40 on `website/`, whose dependencies
    /// must be installed. Nothing of it is written to.
    #[test]
    #[ignore = "live: needs the installed TS and Astro language servers"]
    fn live_types_in_ts_tsx_jsx_and_astro() {
        let src = std::env::current_dir().unwrap().join("website").join("src");
        let mut live = Live::new();

        let body = "\nconst done = copyToClipboard(§s\"a\");\ndone.§mthen(() => 0);\n\
                    export const p§hrobe = [1];\nis§iStorageAvailable(localStorage);\n";
        let import = "import { copyTo§dClipboard } from \"@/libs/clipboard\";\n";
        let ts = live.open(src.join("libs").join("dom.ts"), &format!("{import}{body}"));
        let tsx = live.open(
            src.join("features/landingpage/components/ThemePlayground.tsx"),
            &format!("{import}{body}export const View = () => <button on§cClick={{() => 1}} />;\n"),
        );
        for doc in [&ts, &tsx] {
            live.imports(doc, 'i', "isStorageAvailable");
            live.hover(doc, 'h', "number[]");
            live.completes(doc, 'm', "then");
            live.defined_in(doc, 'd', "clipboard.ts");
            live.signature(doc, 's', "text: string");
        }
        live.hover(&tsx, 'c', "MouseEvent");

        let astro = live.open(
            src.join("components").join("seo").join("JsonLd.astro"),
            "---\nimport { copyTo§dClipboard } from \"@/libs/clipboard\";\n\
             import BaseHead from \"@/components/seo/BaseHead.astro\";\n\
             interface Props { id: string }\nconst { i§pd } = Astro.props;\n\
             const done = copyToClipboard(§s\"a\");\ndone.§mthen(() => 0);\n\
             is§iStorageAvailable(localStorage);\n---\n\
             <p>{i§ed.length}</p>\n<BaseHead no§kindex />\n\
             <script>\nconst no§nde = document.createElement(\"a\");\nnode.§xhref;\n</script>\n\
             <style>\np { col§yor: red; }\n</style>\n",
        );
        live.imports(&astro, 'i', "isStorageAvailable");
        live.hover(&astro, 'p', "string");
        live.hover(&astro, 'e', "string");
        live.hover(&astro, 'k', "boolean");
        live.completes(&astro, 'm', "then");
        live.defined_in(&astro, 'd', "clipboard.ts");
        live.signature(&astro, 's', "text: string");
        live.hover(&astro, 'n', "HTMLAnchorElement");
        live.completes(&astro, 'x', "href");
        live.completes(&astro, 'y', "color");

        // An alias of `jsconfig.json`, and a file that appears later.
        let root = std::env::temp_dir().join(format!("xlr8-live-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src").join("libs")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write(
            "jsconfig.json",
            r#"{ "compilerOptions": { "checkJs": true, "jsx": "preserve", "baseUrl": ".",
                "paths": { "@/*": ["./src/*"] } }, "include": ["src"] }"#,
        );
        write("package.json", "{}");
        write(
            "src/libs/clip.js",
            "/** @param {string} text */\nexport function copyText(text) { return [text]; }\n\
             export function pasteText() { return 1; }\n",
        );
        write("src/App.jsx", "");
        let jsx = live.open(
            root.join("src").join("App.jsx"),
            "import { copy§dText } from \"@/libs/clip\";\nimport { late } from \"@/libs/late\";\n\
             export const pr§hobe = copyText(§s\"a\");\nprobe.§mmap(String);\n\
             paste§iText();\nexport const l§later = late;\n",
        );
        live.imports(&jsx, 'i', "pasteText");
        live.hover(&jsx, 'h', "string[]");
        live.completes(&jsx, 'm', "map");
        live.defined_in(&jsx, 'd', "clip.js");
        live.signature(&jsx, 's', "text: string");
        write("src/libs/late.js", "export const late = \"now\";\n");
        live.send(LspCommand::WatchedFilesChanged {
            events: vec![(
                root.join("src").join("libs").join("late.js"),
                FileChangeType::Created,
            )],
        });
        live.hover(&jsx, 'l', "now");

        live.send(LspCommand::Shutdown);
        // The server holds the folder until it ends.
        for _ in 0..40 {
            if std::fs::remove_dir_all(&root).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
        assert!(live.failed.is_empty(), "{:#?}", live.failed);
    }
}
