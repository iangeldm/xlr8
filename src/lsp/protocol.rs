//! Minimal JSON-RPC 2.0 and LSP 3.17 protocol types (SPEC 26).
//!
//! Deliberately models only the ~18 messages xlr8 actually uses, avoiding the
//! compile-time and binary-size overhead of `lsp-types`.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// High-level LSP identity & state types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LspLanguage {
    TypeScript,
    Astro,
    Rust,
    Python,
    Go,
    Html,
    Css,
    Json,
    Custom(u16),
}

impl LspLanguage {
    /// Short display label used in the editor footer and diagnostic source tags.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::TypeScript => "ts",
            Self::Astro => "astro",
            Self::Rust => "rust-analyzer",
            Self::Python => "python",
            Self::Go => "gopls",
            Self::Html => "html",
            Self::Css => "css",
            Self::Json => "json",
            Self::Custom(_) => "lsp",
        }
    }

    /// LSP `languageId` string sent in `textDocument/didOpen`.
    pub fn lsp_language_id(self, ext: &str) -> &'static str {
        match self {
            Self::TypeScript => match ext {
                "tsx" => "typescriptreact",
                "jsx" => "javascriptreact",
                "js" | "mjs" | "cjs" => "javascript",
                _ => "typescript",
            },
            Self::Astro => "astro",
            Self::Rust => "rust",
            Self::Python => "python",
            Self::Go => "go",
            Self::Html => "html",
            Self::Css => match ext {
                "scss" => "scss",
                "less" => "less",
                _ => "css",
            },
            Self::Json => match ext {
                "jsonc" => "jsonc",
                _ => "json",
            },
            Self::Custom(_) => "plaintext",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServerKey {
    pub language: LspLanguage,
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerState {
    Starting,
    Ready,
    Unavailable {
        install_hint: String,
    },
    /// Installed by xlr8, but without a usable `tsserver.js` (SPEC 40).
    NeedsRepair,
    Failed(String),
}

// ---------------------------------------------------------------------------
// JSON-RPC 2.0 envelopes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcRequest {
    pub fn new(id: u64, method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcNotification {
    pub fn new(method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IncomingMessage {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub params: Option<Value>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<JsonRpcError>,
}

// ---------------------------------------------------------------------------
// Core LSP primitives
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspPosition {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspRange {
    pub start: LspPosition,
    pub end: LspPosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspLocation {
    pub uri: String,
    pub range: LspRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspTextEdit {
    pub range: LspRange,
    pub new_text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspWorkspaceEdit {
    #[serde(default)]
    pub changes: HashMap<String, Vec<LspTextEdit>>,
}

// ---------------------------------------------------------------------------
// Capabilities & document sync
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextDocumentSyncKind {
    None,
    Full,
    #[default]
    Incremental,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedServerCapabilities {
    pub sync_kind: TextDocumentSyncKind,
    pub completion_triggers: Vec<String>,
    pub completion_resolve: bool,
    pub signature_triggers: Vec<String>,
    pub hover_provider: bool,
    pub definition_provider: bool,
    pub code_action_provider: bool,
    /// Actions may come without their edit, asked with `codeAction/resolve`.
    pub code_action_resolve: bool,
    pub color_provider: bool,
}

impl ParsedServerCapabilities {
    /// Extracts the subset of capabilities xlr8 uses from `initialize.result.capabilities`.
    pub fn from_json(caps: &Value) -> Self {
        let sync_kind = match caps.get("textDocumentSync") {
            Some(Value::Number(n)) => match n.as_u64() {
                Some(0) => TextDocumentSyncKind::None,
                Some(1) => TextDocumentSyncKind::Full,
                _ => TextDocumentSyncKind::Incremental,
            },
            Some(Value::Object(obj)) => match obj.get("change").and_then(Value::as_u64) {
                Some(0) => TextDocumentSyncKind::None,
                Some(1) => TextDocumentSyncKind::Full,
                _ => TextDocumentSyncKind::Incremental,
            },
            _ => TextDocumentSyncKind::Full,
        };

        let completion_triggers = caps
            .get("completionProvider")
            .and_then(|c| c.get("triggerCharacters"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let completion_resolve = caps
            .get("completionProvider")
            .and_then(|c| c.get("resolveProvider"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let signature_triggers = caps
            .get("signatureHelpProvider")
            .and_then(|c| c.get("triggerCharacters"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let truthy_cap = |key: &str| match caps.get(key) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Object(_)) => true,
            _ => false,
        };

        Self {
            sync_kind,
            completion_triggers,
            completion_resolve,
            signature_triggers,
            hover_provider: truthy_cap("hoverProvider"),
            definition_provider: truthy_cap("definitionProvider"),
            code_action_provider: truthy_cap("codeActionProvider"),
            color_provider: truthy_cap("colorProvider"),
            code_action_resolve: caps
                .get("codeActionProvider")
                .and_then(|c| c.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDocumentContentChangeEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<LspRange>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileChangeType {
    Created = 1,
    Changed = 2,
    Deleted = 3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEvent {
    pub uri: String,
    #[serde(rename = "type")]
    pub change_type: u8,
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishDiagnosticsParams {
    pub uri: String,
    #[serde(default)]
    pub version: Option<i64>,
    #[serde(default)]
    pub diagnostics: Vec<LspDiagnostic>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspDiagnostic {
    pub range: LspRange,
    #[serde(default)]
    pub severity: Option<u8>,
    #[serde(default)]
    pub code: Option<Value>,
    #[serde(default)]
    pub source: Option<String>,
    pub message: String,
}

// ---------------------------------------------------------------------------
// Completion
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Snippet,
    Function,
    Method,
    Variable,
    Field,
    Property,
    Class,
    Interface,
    TypeParameter,
    Module,
    Keyword,
    File,
    Text,
}

impl CompletionKind {
    pub fn from_lsp_kind(kind: Option<u32>) -> Self {
        match kind {
            Some(2) => Self::Method,
            Some(3) | Some(4) => Self::Function,
            Some(5) => Self::Field,
            Some(6) | Some(21) => Self::Variable,
            Some(7) | Some(22) => Self::Class,
            Some(8) => Self::Interface,
            Some(9) => Self::Module,
            Some(10) => Self::Property,
            Some(14) => Self::Keyword,
            Some(15) => Self::Snippet,
            Some(17) | Some(19) => Self::File,
            Some(25) | Some(13) => Self::TypeParameter,
            _ => Self::Text,
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Snippet => "Snip",
            Self::Function => "Fn",
            Self::Method => "Fn",
            Self::Variable => "Var",
            Self::Field => "Field",
            Self::Property => "Prop",
            Self::Class => "Class",
            Self::Interface => "Iface",
            Self::TypeParameter => "Type",
            Self::Module => "Mod",
            Self::Keyword => "Kw",
            Self::File => "File",
            Self::Text => "abc",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompletionEntry {
    pub label: String,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    /// Module an auto-import would import it from (SPEC 40).
    pub source: Option<String>,
    /// Whether `source` is part of the project rather than a dependency.
    pub source_is_local: bool,
    pub insert_text: String,
    /// Start of the text the server means to replace.
    pub replaces_from: Option<LspPosition>,
    pub is_snippet: bool,
    pub additional_edits: Vec<LspTextEdit>,
    pub resolve_payload: Option<Value>,
}

/// Parses an LSP `CompletionItem` JSON object into [`CompletionEntry`].
pub fn parse_completion_item(item: &Value) -> Option<CompletionEntry> {
    let label = item.get("label")?.as_str()?.to_owned();
    let kind = CompletionKind::from_lsp_kind(
        item.get("kind")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
    );
    let filter_text = item
        .get("filterText")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let sort_text = item
        .get("sortText")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let detail = item
        .get("detail")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let documentation = extract_markup_text(item.get("documentation"));

    // insertTextFormat == 2 means LSP Snippet syntax.
    let is_snippet = item
        .get("insertTextFormat")
        .and_then(Value::as_u64)
        .is_some_and(|f| f == 2);

    let replaces_from = item
        .get("textEdit")
        .and_then(|te| te.get("range").or_else(|| te.get("insert")))
        .and_then(|range| serde_json::from_value(range.get("start")?.clone()).ok());

    let raw_insert = item
        .get("textEdit")
        .and_then(|te| te.get("newText"))
        .and_then(Value::as_str)
        .or_else(|| item.get("insertText").and_then(Value::as_str))
        .unwrap_or(&label);
    // Volar / astro-ls member completions often include the leading `.` in
    // `textEdit.newText` (e.g. `".title"` with `label: "title"`). Since the
    // editor replaces only the identifier prefix after `.`, strip that leading
    // `.` so accepting never produces `SITE..title`.
    let insert_text = if !label.starts_with('.') {
        raw_insert.strip_prefix('.').unwrap_or(raw_insert)
    } else {
        raw_insert
    }
    .to_owned();

    let additional_edits: Vec<LspTextEdit> = item
        .get("additionalTextEdits")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    let resolve_payload =
        if detail.is_none() || documentation.is_none() || additional_edits.is_empty() {
            Some(item.clone())
        } else {
            None
        };

    Some(CompletionEntry {
        label,
        filter_text,
        sort_text,
        kind,
        detail,
        documentation,
        source: import_source(item),
        source_is_local: false,
        insert_text,
        replaces_from,
        is_snippet,
        additional_edits,
        resolve_payload,
    })
}

#[cfg(test)]
impl CompletionEntry {
    pub fn named(label: &str) -> Self {
        parse_completion_item(&serde_json::json!({ "label": label })).expect("a label is enough")
    }
}

/// The module `item` would be imported from, for a symbol that is not in scope
/// yet. LSP has no field for it, so each server says it its own way.
fn import_source(item: &Value) -> Option<String> {
    let text = |v: Option<&Value>| Some(v.and_then(Value::as_str)?.trim().to_owned());
    let details = item.get("labelDetails");
    // rust-analyzer: `(use std::collections::HashMap)`.
    if let Some(path) = text(details.and_then(|d| d.get("detail")))
        .and_then(|d| Some(d.strip_prefix("(use ")?.split(')').next()?.to_owned()))
    {
        return Some(path);
    }
    // tsserver sorts what needs an import after everything else.
    let sorted_last = text(item.get("sortText")).is_some_and(|s| s.starts_with('\u{ffff}'));
    let brings_edits = item
        .get("additionalTextEdits")
        .and_then(Value::as_array)
        .is_some_and(|edits| !edits.is_empty());
    if !sorted_last && !brings_edits {
        return None;
    }
    let detail = text(item.get("detail"));
    text(details.and_then(|d| d.get("description")))
        .filter(|s| !s.is_empty())
        // gopls: `func(s string) (from "strings")`; once resolved, tsserver
        // says `Auto import from '@/libs/clipboard'`.
        .or_else(|| detail.as_deref().and_then(quoted).map(str::to_owned))
        .or_else(|| detail.filter(|d| !d.is_empty() && !d.contains(char::is_whitespace)))
}

/// The last text between quotes in `text`.
pub fn quoted(text: &str) -> Option<&str> {
    let end = text.rfind(['"', '\'', '`'])?;
    let quote = text[end..].chars().next()?;
    let start = text[..end].rfind(quote)? + 1;
    (start < end).then(|| &text[start..end])
}

/// Extracts plain/markdown string from LSP `MarkupContent | MarkedString | MarkedString[]`.
pub fn extract_markup_text(val: Option<&Value>) -> Option<String> {
    let val = val?;
    match val {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Object(obj) => obj
            .get("value")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned),
        Value::Array(arr) => {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(|v| extract_markup_text(Some(v)))
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n\n"))
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Hover, SignatureHelp & CodeAction
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    pub contents: String,
    pub range: Option<LspRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelpInfo {
    pub label: String,
    pub active_parameter: Option<usize>,
    pub parameter_labels: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CodeActionItem {
    pub title: String,
    pub edits: Vec<LspTextEdit>,
}
