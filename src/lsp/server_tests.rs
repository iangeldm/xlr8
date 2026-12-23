//! `lsp-manager` against a fake server (SPEC 40): the test reads what it is
//! sent and writes the answers, without a process.

use super::super::protocol::LspLanguage;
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
                    color_provider: true,
                    ..Default::default()
                },
                open_docs: HashMap::from([(path.clone(), doc)]),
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
    });
    let sent = h.sent("textDocument/codeAction").expect("sent");
    assert_eq!(
        sent["params"]["context"]["diagnostics"],
        json!([unknown_name_diagnostic()])
    );
}

#[test]
fn an_action_is_read_from_both_kinds_of_edit() {
    let path = std::env::temp_dir().join("a.tsx");
    let uri = path_to_file_uri(&path);
    let edits = json!([{
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
        "newText": "import { copyToClipboard } from \"@/libs/clipboard\";\n"
    }]);
    let read =
        |edit: Value| parse_code_action(&json!({ "title": "Add import", "edit": edit }), &path);
    let documents = json!([{ "textDocument": { "uri": uri, "version": 1 }, "edits": edits }]);
    for edit in [
        json!({ "documentChanges": documents }),
        json!({ "changes": { uri.clone(): edits } }),
    ] {
        assert_eq!(read(edit).expect("an action").edits.len(), 1);
    }
}

#[test]
fn an_action_that_leaves_the_file_is_not_offered() {
    let path = std::env::temp_dir().join("a.tsx");
    let uri = path_to_file_uri(&path);
    let other = path_to_file_uri(&std::env::temp_dir().join("b.tsx"));
    let edits = json!([{
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
        "newText": "x"
    }]);
    for edit in [
        json!({ "changes": { uri.clone(): edits, other.clone(): edits } }),
        json!({ "documentChanges": [
            { "textDocument": { "uri": uri }, "edits": edits },
            { "textDocument": { "uri": other }, "edits": edits }
        ] }),
        json!({ "documentChanges": [
            { "kind": "create", "uri": other },
            { "textDocument": { "uri": uri }, "edits": edits }
        ] }),
    ] {
        assert!(parse_code_action(&json!({ "title": "Move", "edit": edit }), &path).is_none());
    }
}

fn hover_at(h: &Harness, request_id: u64, character: u32) -> LspCommand {
    LspCommand::Hover {
        path: h.path.clone(),
        request_id,
        doc_version: 0,
        pos: at(0, character),
        line: 0,
        byte_col: character as usize,
    }
}

fn starting() -> Harness {
    Harness::new(
        LspLanguage::TypeScript,
        "a.tsx",
        UNKNOWN_NAME,
        ServerState::Starting,
    )
}

fn become_ready(h: &mut Harness) {
    h.receive(
        json!({ "jsonrpc": "2.0", "id": 1, "result": { "capabilities": {
        "hoverProvider": true, "definitionProvider": true, "codeActionProvider": true
    } } }),
    );
}

#[test]
fn only_the_last_request_of_each_kind_waits_for_the_server() {
    let mut h = starting();
    for (id, character) in [(1, 2), (2, 9)] {
        h.core.handle_command(hover_at(&h, id, character));
    }
    h.core.handle_command(LspCommand::Definition {
        path: h.path.clone(),
        request_id: 3,
        pos: at(0, 1),
    });
    become_ready(&mut h);
    let hover = h.sent("textDocument/hover").expect("the last hover");
    assert_eq!(hover["params"]["position"]["character"], 9);
    let next = h.sent("textDocument/definition").expect("the definition");
    assert_eq!(next["params"]["position"]["character"], 1);
    assert!(h.sent("textDocument/hover").is_none());
}

#[test]
fn a_request_does_not_wait_past_an_edit_or_a_cancel() {
    let mut h = starting();
    h.core.handle_command(hover_at(&h, 1, 2));
    h.core.handle_command(LspCommand::DidChange {
        path: h.path.clone(),
        version: 1,
        changes: Vec::new(),
        full_text_fallback: Some("changed".to_owned()),
    });
    become_ready(&mut h);
    assert!(h.sent("textDocument/hover").is_none());

    let mut h = starting();
    h.core.handle_command(hover_at(&h, 1, 2));
    h.core.handle_command(LspCommand::CancelRequest {
        path: h.path.clone(),
        request_id: 1,
    });
    become_ready(&mut h);
    assert!(h.sent("textDocument/hover").is_none());
}

#[test]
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
fn the_module_of_an_auto_import_is_read() {
    let (_, items) = parse_completion_response(&json!([{
        "label": "copyToClipboard",
        "kind": 3,
        "sortText": "\u{ffff}16",
        "labelDetails": { "description": "@/libs/clipboard" }
    }]));
    assert_eq!(items[0].source.as_deref(), Some("@/libs/clipboard"));
    let source = |item: Value| parse_completion_item(&item).expect("item").source;
    let edits = json!([{ "range": { "start": { "line": 0, "character": 0 },
        "end": { "line": 0, "character": 0 } }, "newText": "x" }]);
    // rust-analyzer, gopls and pyright.
    assert_eq!(
        source(json!({ "label": "HashMap", "labelDetails":
            { "detail": "(use std::collections::HashMap)", "description": "HashMap<{unknown}>" } })),
        Some("std::collections::HashMap".to_owned())
    );
    assert_eq!(
        source(json!({ "label": "ToUpper", "additionalTextEdits": edits,
            "detail": "func(s string) string (from \"strings\")" })),
        Some("strings".to_owned())
    );
    assert_eq!(
        source(json!({ "label": "path", "additionalTextEdits": edits,
            "labelDetails": { "description": "os" } })),
        Some("os".to_owned())
    );
    // In scope: its type is not a module.
    assert_eq!(
        source(json!({ "label": "map", "sortText": "11", "detail": "Fn",
            "labelDetails": { "description": "fn(&self)" } })),
        None
    );
}

#[test]
fn a_recorded_auto_import_says_its_module() {
    for (mut server, count) in [(Recorded::typescript(), 2), (Recorded::astro(), 1)] {
        let mut items = server.completion("completion");
        let sources: Vec<_> = items.iter().filter_map(|i| i.source.clone()).collect();
        assert_eq!(sources.len(), count);
        assert_eq!(sources[0], "@/libs/clipboard");
        assert!(items.iter().all(|i| !i.source_is_local));
        items[0].source = Some("./clipboard".to_owned());
        crate::files::complete::mark_local_sources(&mut items, std::path::Path::new("/x/a.ts"));
        assert!(items[0].source_is_local);
    }
}

// ---------------------------------------------------------------------------
// Recorded answers
// ---------------------------------------------------------------------------

/// What typescript-language-server 6.1.0 (TypeScript 6.0.3) and astro-ls
/// 2.17.4 answered to xlr8's own parameters. `$URI` is the open document.
const TYPESCRIPT: &str = include_str!("../../tests/fixtures/lsp/typescript.json");
const ASTRO: &str = include_str!("../../tests/fixtures/lsp/astro.json");

/// A [`Harness`] whose server answers with a recording.
struct Recorded {
    h: Harness,
    answers: Value,
}

impl Recorded {
    /// Starts from `Starting`: the first answer is the one to `initialize`.
    fn new(language: LspLanguage, file: &str, recording: &str) -> Self {
        let mut h = Harness::new(language, file, "", ServerState::Starting);
        let answers: Value =
            serde_json::from_str(&recording.replace("$URI", &h.uri())).expect("recording");
        h.receive(json!({ "jsonrpc": "2.0", "id": 1, "result": answers["initialize"] }));
        Self { h, answers }
    }

    fn typescript() -> Self {
        Self::new(LspLanguage::TypeScript, "Demo.tsx", TYPESCRIPT)
    }

    fn astro() -> Self {
        Self::new(LspLanguage::Astro, "demo.astro", ASTRO)
    }

    fn publish_diagnostics(&mut self) {
        let params = json!({ "uri": self.h.uri(), "diagnostics": self.answers["diagnostics"] });
        self.h.receive(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": params
        }));
    }

    /// Answers the request of `method` the server got with `result`.
    fn answer(&mut self, method: &str, result: impl Fn(&Value, &Value) -> Value) {
        let sent = self.h.sent(method).expect("a request");
        let result = result(&self.answers, &sent["params"]);
        self.h
            .receive(json!({ "jsonrpc": "2.0", "id": sent["id"], "result": result }));
    }

    /// The answers of `key`: a completion list.
    fn completion(&mut self, key: &str) -> Vec<CompletionEntry> {
        self.h.core.handle_command(LspCommand::Completion {
            path: self.h.path.clone(),
            request_id: 1,
            doc_version: 0,
            pos: at(0, 0),
            trigger_char: None,
        });
        self.answer("textDocument/completion", |answers, _| answers[key].clone());
        self.h
            .events
            .try_iter()
            .find_map(|ev| match ev {
                LspEvent::Completion { items, .. } => Some(items),
                _ => None,
            })
            .expect("completion")
    }

    /// `Ctrl+.` at `pos`, answered as the server does: without diagnostics
    /// it has no fixes.
    fn ask_quick_fixes(&mut self, pos: LspPosition) {
        self.h.core.handle_command(LspCommand::CodeAction {
            path: self.h.path.clone(),
            request_id: 2,
            range: LspRange {
                start: pos,
                end: pos,
            },
        });
        self.answer("textDocument/codeAction", |answers, params| {
            let sent = params["context"]["diagnostics"].as_array();
            let key = if sent.is_none_or(Vec::is_empty) {
                "empty"
            } else {
                "withDiag"
            };
            answers["actions"][key].clone()
        });
    }

    /// The Quick Fix list shown, if any.
    fn shown_fixes(&mut self) -> Option<Vec<CodeActionItem>> {
        self.h.events.try_iter().find_map(|ev| match ev {
            LspEvent::CodeActions { actions, .. } => Some(actions),
            _ => None,
        })
    }

    /// `Ctrl+.`, with `resolve` answering each action that has no edit
    /// (`None`: an error).
    fn quick_fixes_with(
        &mut self,
        pos: LspPosition,
        resolve: impl Fn(&Value, &str) -> Option<Value>,
    ) -> Vec<CodeActionItem> {
        self.ask_quick_fixes(pos);
        let uri = self.h.uri();
        while let Some(sent) = self.h.sent("codeAction/resolve") {
            let mut reply = json!({ "jsonrpc": "2.0", "id": sent["id"] });
            match resolve(&sent["params"], &uri) {
                Some(result) => reply["result"] = result,
                None => reply["error"] = json!({ "code": -32603, "message": "no" }),
            }
            self.h.receive(reply);
        }
        self.shown_fixes().expect("code actions")
    }

    fn quick_fixes(&mut self, pos: LspPosition) -> Vec<CodeActionItem> {
        self.quick_fixes_with(pos, |_, _| None)
    }
}

fn titles(actions: Vec<CodeActionItem>) -> Vec<String> {
    actions.into_iter().map(|a| a.title).collect()
}

#[test]
fn recorded_servers_start_with_the_features_the_editor_uses() {
    for server in [Recorded::typescript(), Recorded::astro()] {
        let srv = &server.h.core.servers[&server.h.key];
        assert_eq!(srv.state, ServerState::Ready);
        let caps = &srv.capabilities;
        assert!(caps.completion_resolve && caps.hover_provider);
        assert!(caps.definition_provider && caps.code_action_provider);
    }
}

#[test]
fn recorded_diagnostics_name_the_unknown_symbol() {
    for mut server in [Recorded::typescript(), Recorded::astro()] {
        server.publish_diagnostics();
        let found = server.h.events.try_iter().any(|ev| {
            matches!(ev, LspEvent::Diagnostics { diagnostics, .. }
                if diagnostics.iter().any(|d| d.message == "Cannot find name 'copyToClipboard'."))
        });
        assert!(found);
    }
}

#[test]
fn recorded_auto_imports_bring_their_import_when_resolved() {
    for mut server in [Recorded::typescript(), Recorded::astro()] {
        let items = server.completion("completion");
        assert!(items.iter().all(|i| i.label == "copyToClipboard"));
        assert!(items[0].additional_edits.is_empty());
        server.h.core.handle_command(LspCommand::CompletionResolve {
            path: server.h.path.clone(),
            request_id: 3,
            payload: items[0].resolve_payload.clone().unwrap_or_default(),
        });
        server.answer("completionItem/resolve", |answers, _| {
            answers["resolved"][0].clone()
        });
        let edits = server.h.events.try_iter().find_map(|ev| match ev {
            LspEvent::CompletionResolved { entry, .. } => Some(entry.additional_edits),
            _ => None,
        });
        assert!(
            edits.expect("resolved")[0]
                .new_text
                .contains("copyToClipboard")
        );
    }
}

#[test]
fn recorded_quick_fixes_are_offered_in_order() {
    let mut ts = Recorded::typescript();
    ts.publish_diagnostics();
    let titles = titles(ts.quick_fixes(at(4, 6)));
    assert_eq!(titles[0], "Update import from \"@/libs/clipboard\"");
    assert_eq!(titles[1], "Add import from \"@/libs/legacy\"");
    let mut astro = Recorded::astro();
    astro.publish_diagnostics();
    let titles = self::titles(astro.quick_fixes(at(2, 6)));
    assert!(titles.contains(&"Add import from \"@/libs/clipboard\"".to_owned()));
}

#[test]
fn a_fix_without_its_edit_is_resolved_before_it_is_offered() {
    let mut ts = Recorded::typescript();
    ts.publish_diagnostics();
    // The last recorded action, "Add all missing…", has no edit.
    let listed = ts.answers["actions"]["withDiag"]
        .as_array()
        .map_or(0, Vec::len);
    let resolved = ts.quick_fixes_with(at(4, 6), |action, uri| {
        let mut action = action.clone();
        action["edit"] = json!({ "documentChanges": [{
            "textDocument": { "uri": uri, "version": 1 },
            "edits": [{
                "range": { "start": { "line": 7, "character": 2 }, "end": { "line": 7, "character": 2 } },
                "newText": "\n"
            }]
        }] });
        Some(action)
    });
    assert_eq!(resolved.len(), listed);
    // The server fails: the rest is still offered.
    assert_eq!(ts.quick_fixes_with(at(4, 6), |_, _| None).len(), listed - 1);
}

#[test]
fn a_late_edit_does_not_hold_the_other_fixes() {
    let mut ts = Recorded::typescript();
    ts.publish_diagnostics();
    ts.ask_quick_fixes(at(4, 6));
    assert!(ts.shown_fixes().is_none());
    ts.h.core
        .show_due_actions(Instant::now() + ACTION_RESOLVE_WAIT);
    assert!(ts.shown_fixes().is_some_and(|f| f.len() > 1));
}

#[test]
fn applying_a_recorded_fix_is_one_undo_step() {
    use crate::files::code_buffer::CodeBuffer;
    let text = "import { readClipboard } from \"@/libs/clipboard\";\n\n\n\n  copyToClipboard(\"x\");\n\n\n";
    let mut ts = Recorded::typescript();
    ts.publish_diagnostics();
    let fixes = ts.quick_fixes(at(4, 6));
    let mut buf = CodeBuffer::from_str_with_meta(text, None);
    crate::lsp::completion::apply_lsp_text_edits_atomic(&mut buf, &fixes[0].edits);
    assert_eq!(
        buf.line(0),
        "import { copyToClipboard, readClipboard } from \"@/libs/clipboard\";"
    );
    buf.undo();
    assert!(buf.equals_normalized(text));
}

#[test]
fn opening_an_open_document_again_only_sends_its_text() {
    let mut h = Harness::new(
        LspLanguage::TypeScript,
        "a.tsx",
        UNKNOWN_NAME,
        ServerState::Ready,
    );
    // Its server is found without looking for a program.
    let mut config = LspConfig::default();
    config.servers.insert(
        "typescript".to_owned(),
        crate::config::LspServerConfig {
            command: std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().into_owned()),
            root_markers: vec!["tsconfig.json".to_owned()],
            ..Default::default()
        },
    );
    let root = &h.key.root;
    std::fs::create_dir_all(root).expect("root");
    std::fs::write(root.join("tsconfig.json"), "{}").expect("marker");
    h.core.config = config;
    h.core.handle_command(LspCommand::DidOpen {
        path: h.path.clone(),
        version: 4,
        text: "changed".to_owned(),
    });
    let sent = h.sent("textDocument/didChange").expect("its new text");
    assert_eq!(sent["params"]["contentChanges"][0]["text"], "changed");
    assert_eq!(h.core.servers.len(), 1);
}

#[test]
fn changed_files_are_told_with_what_happened_to_them() {
    let mut h = Harness::new(
        LspLanguage::Astro,
        "a.astro",
        UNKNOWN_NAME,
        ServerState::Ready,
    );
    let inside = |name: &str| h.key.root.join(name);
    let (new, gone) = (inside("new.ts"), inside("gone.ts"));
    let elsewhere = std::env::temp_dir().join("elsewhere.ts");
    h.core.handle_command(LspCommand::WatchedFilesChanged {
        events: vec![
            (new.clone(), FileChangeType::Created),
            (gone.clone(), FileChangeType::Deleted),
            (elsewhere, FileChangeType::Changed),
        ],
    });
    let sent = h.sent("workspace/didChangeWatchedFiles").expect("sent");
    assert_eq!(
        sent["params"]["changes"],
        json!([
            { "uri": path_to_file_uri(&new), "type": 1 },
            { "uri": path_to_file_uri(&gone), "type": 3 }
        ])
    );
}

#[test]
fn astro_answers_inside_its_script_and_style() {
    let mut astro = Recorded::astro();
    let property = &astro.completion("style")[0];
    assert_eq!(property.label, "color");
    assert!(property.is_snippet && property.insert_text == "color: $0;");
    let member = &astro.completion("script")[0];
    assert_eq!((member.label.as_str(), member.kind.badge()), ("map", "Fn"));
}

#[test]
fn postcss_uses_the_css_server() {
    let css = |ext: &str| {
        super::super::registry::BUILTIN_PROFILES
            .iter()
            .find(|p| p.extensions.contains(&ext))
            .map(|p| p.language)
    };
    assert_eq!(css("postcss"), Some(LspLanguage::Css));
    assert_eq!(css("postcss"), css("pcss"));
}

#[test]
fn document_colors_are_read() {
    let mut h = Harness::new(LspLanguage::Css, "a.css", "a\nb", ServerState::Ready);
    h.core.handle_command(LspCommand::Colors {
        path: h.path.clone(),
        request_id: 5,
        doc_version: 3,
    });
    let sent = h.sent("textDocument/documentColor").expect("asked");
    let range = json!({
        "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 6 },
    });
    let color = json!({ "red": 1, "green": 0.5, "blue": 0, "alpha": 1 });
    h.receive(json!({
        "jsonrpc": "2.0", "id": sent["id"],
        "result": [{ "range": range, "color": color }, { "range": range }],
    }));
    let colors = h.events.try_iter().find_map(|ev| match ev {
        LspEvent::Colors {
            doc_version: 3,
            colors,
            ..
        } => Some(colors),
        _ => None,
    });
    let colors = colors.expect("colors");
    assert_eq!(colors.len(), 1);
    assert_eq!(colors[0].0.start, at(1, 2));
    assert_eq!(colors[0].1, [1.0, 0.5, 0.0, 1.0]);
}

#[test]
fn a_server_color_is_written_its_way() {
    let mut h = Harness::new(LspLanguage::Css, "a.css", "a\nb", ServerState::Ready);
    let range = LspRange {
        start: at(0, 2),
        end: at(0, 6),
    };
    h.core.handle_command(LspCommand::ColorTexts {
        path: h.path.clone(),
        request_id: 5,
        range,
        rgba: [1.0, 0.0, 0.0, 0.5],
    });
    let sent = h.sent("textDocument/colorPresentation").expect("asked");
    assert_eq!(sent["params"]["color"]["alpha"], json!(0.5));
    let other =
        json!({ "start": { "line": 9, "character": 0 }, "end": { "line": 9, "character": 1 } });
    h.receive(json!({
        "jsonrpc": "2.0", "id": sent["id"],
        "result": [
            { "label": "#f008" },
            { "label": "b", "textEdit": { "range": range, "newText": "bg-[#f008]" } },
            { "label": "c", "textEdit": { "range": other, "newText": "no" } },
        ],
    }));
    let texts = h.events.try_iter().find_map(|ev| match ev {
        LspEvent::ColorTexts { texts, .. } => Some(texts),
        _ => None,
    });
    assert_eq!(texts.expect("texts"), ["#f008", "bg-[#f008]"]);
}
