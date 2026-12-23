//! `lsp-manager` against a fake server (SPEC 40): the test reads what it is
//! sent and writes the answers, without a process.

use super::super::transport::OutboundFrame;
use super::*;

/// A [`ManagerCore`] with one document open in one fake server.
struct Harness {
    core: ManagerCore<Box<dyn Fn(LspEvent)>>,
    events: Receiver<LspEvent>,
    outbound: Receiver<OutboundFrame>,
    key: ServerKey,
    path: PathBuf,
}

impl Harness {
    fn new(language: LspLanguage, file: &str, text: &str, state: ServerState) -> Self {
        let root = std::env::temp_dir().join("xlr8-fake-server");
        let path = root.join(file);
        let key = ServerKey {
            language,
            root: root.clone(),
        };
        let (transport, outbound) = LspTransport::fake();
        let (ev_tx, events) = mpsc::channel();
        let (self_tx, _) = mpsc::channel();
        let emit: Box<dyn Fn(LspEvent)> = Box::new(move |ev| {
            let _ = ev_tx.send(ev);
        });
        let mut core = ManagerCore::new(LspConfig::default(), self_tx, emit);
        let mut pending_requests = HashMap::new();
        if state == ServerState::Starting {
            pending_requests.insert(1, (0, PendingRequestKind::Initialize));
            core.next_rpc_id = 2;
        }
        let doc = OpenDocState {
            uri: path_to_file_uri(&path),
            language_id: language.lsp_language_id("tsx").to_owned(),
            version: 0,
            text: text.to_owned(),
        };
        core.servers.insert(
            key.clone(),
            ManagedServer {
                resolved: ResolvedServer {
                    key: key.clone(),
                    server_name: language.short_label().to_owned(),
                    command: "fake".to_owned(),
                    args: Vec::new(),
                    init_options: None,
                },
                state,
                transport: Some(transport),
                capabilities: ParsedServerCapabilities {
                    completion_resolve: true,
                    hover_provider: true,
                    definition_provider: true,
                    code_action_provider: true,
                    ..Default::default()
                },
                open_docs: HashMap::from([(path.clone(), doc)]),
                pending_changes: HashMap::new(),
                pending_requests,
                ui_to_rpc_id: HashMap::new(),
                deferred_completion: None,
                last_used: Instant::now(),
                idle_since: None,
                last_crash: None,
            },
        );
        core.file_to_key.insert(path.clone(), key.clone());
        Self {
            core,
            events,
            outbound,
            key,
            path,
        }
    }

    /// The next message of `method` the server got, skipping the others.
    fn sent(&self, method: &str) -> Option<Value> {
        while let Ok(frame) = self.outbound.try_recv() {
            let OutboundFrame::Payload(bytes) = frame else {
                continue;
            };
            let message: Value = serde_json::from_slice(&bytes).expect("json");
            if message["method"] == method {
                return Some(message);
            }
        }
        None
    }

    fn receive(&mut self, message: Value) {
        let message = serde_json::from_value(message).expect("message");
        let key = self.key.clone();
        self.core
            .handle_transport_event(key, TransportEvent::Message(Box::new(message)));
    }

    fn uri(&self) -> String {
        path_to_file_uri(&self.path)
    }
}

fn at(line: u32, character: u32) -> LspPosition {
    LspPosition { line, character }
}

const UNKNOWN_NAME: &str = "copyToClipboard(\"x\");";

fn unknown_name_diagnostic() -> Value {
    json!({
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 15 } },
        "message": "Cannot find name 'copyToClipboard'.",
        "severity": 1,
        "code": 2304,
        "source": "typescript"
    })
}

#[test]
#[ignore = "fails until SPEC 40 step 3"]
fn a_quick_fix_request_carries_the_diagnostics_at_the_cursor() {
    let mut h = Harness::new(
        LspLanguage::TypeScript,
        "a.tsx",
        UNKNOWN_NAME,
        ServerState::Ready,
    );
    let uri = h.uri();
    h.receive(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": { "uri": uri, "diagnostics": [unknown_name_diagnostic()] }
    }));
    h.core.handle_command(LspCommand::CodeAction {
        path: h.path.clone(),
        request_id: 1,
        range: LspRange {
            start: at(0, 4),
            end: at(0, 4),
        },
        diagnostics: Vec::new(),
    });
    let sent = h.sent("textDocument/codeAction").expect("sent");
    assert_eq!(
        sent["params"]["context"]["diagnostics"],
        json!([unknown_name_diagnostic()])
    );
}

#[test]
#[ignore = "fails until SPEC 40 step 3"]
fn document_changes_are_read_from_a_code_action() {
    let path = std::env::temp_dir().join("a.tsx");
    let actions = parse_code_actions_response(
        &json!([{
            "title": "Add import from \"@/libs/clipboard\"",
            "kind": "quickfix",
            "edit": { "documentChanges": [{
                "textDocument": { "uri": path_to_file_uri(&path), "version": 1 },
                "edits": [{
                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                    "newText": "import { copyToClipboard } from \"@/libs/clipboard\";\n"
                }]
            }] }
        }]),
        &path,
    );
    assert_eq!(actions.len(), 1);
}

#[test]
#[ignore = "fails until SPEC 40 step 4"]
fn a_hover_asked_while_the_server_starts_is_sent_once_it_is_ready() {
    let mut h = Harness::new(
        LspLanguage::TypeScript,
        "a.tsx",
        UNKNOWN_NAME,
        ServerState::Starting,
    );
    h.core.handle_command(LspCommand::Hover {
        path: h.path.clone(),
        request_id: 1,
        doc_version: 0,
        pos: at(0, 4),
        line: 0,
        byte_col: 4,
    });
    assert!(h.sent("textDocument/hover").is_none());
    h.receive(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": { "capabilities": { "hoverProvider": true } }
    }));
    assert!(h.sent("textDocument/hover").is_some());
    assert!(h.events.try_recv().is_ok());
}

#[test]
#[ignore = "fails until SPEC 40 step 8"]
fn the_module_of_an_auto_import_is_read() {
    let (_, items) = parse_completion_response(&json!([{
        "label": "copyToClipboard",
        "kind": 3,
        "labelDetails": { "description": "@/libs/clipboard" }
    }]));
    assert_eq!(items[0].detail.as_deref(), Some("@/libs/clipboard"));
}
