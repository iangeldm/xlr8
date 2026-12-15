//! Conversion of LSP `publishDiagnostics` into xlr8 [`Diagnostic`] items and
//! deduplication against CLI linters from SPEC 19 (SPEC 26).

use serde_json::Value;

use crate::bench::SPEC26_MAX_DIAGNOSTICS_PER_DOC;
use crate::lint::{Diagnostic, DiagnosticSource, Severity};

use super::protocol::LspDiagnostic;
use super::utf16::utf16_to_byte_col;

/// Converts raw LSP diagnostics into xlr8 [`Diagnostic`]s, clamping columns
/// safely from UTF-16 code units to 0-based character columns and capping the
/// list at [`SPEC26_MAX_DIAGNOSTICS_PER_DOC`] (200).
pub fn convert_lsp_diagnostics<'a>(
    raw: &[LspDiagnostic],
    server_name: &str,
    line_lookup: impl Fn(usize) -> &'a str,
) -> Vec<Diagnostic> {
    let mut out = Vec::with_capacity(raw.len().min(SPEC26_MAX_DIAGNOSTICS_PER_DOC));
    for d in raw.iter().take(SPEC26_MAX_DIAGNOSTICS_PER_DOC) {
        let severity = match d.severity {
            Some(1) | None => Severity::Error,
            Some(2) => Severity::Warning,
            _ => Severity::Info,
        };
        let start_line = d.range.start.line;
        let end_line = d.range.end.line.max(start_line);

        let start_line_str = line_lookup(start_line as usize);
        let start_byte = utf16_to_byte_col(start_line_str, d.range.start.character);
        let start_col = start_line_str[..start_byte].chars().count() as u32;

        let end_line_str = line_lookup(end_line as usize);
        let end_byte = utf16_to_byte_col(end_line_str, d.range.end.character);
        let mut end_col = end_line_str[..end_byte].chars().count() as u32;
        if end_line == start_line && end_col <= start_col {
            end_col = start_col.saturating_add(1);
        }

        let code = d.code.as_ref().and_then(|c| match c {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });

        let source_label = d
            .source
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(server_name);

        out.push(Diagnostic {
            severity,
            start_line,
            start_col,
            end_line,
            end_col,
            message: d.message.clone(),
            code,
            source: DiagnosticSource::Lsp(source_label.to_owned()),
        });
    }
    out
}

/// Removes CLI linter diagnostics that duplicate an LSP diagnostic at the same
/// line/column with an identical code or normalized message.
pub fn deduplicate_cli_against_lsp(cli: Vec<Diagnostic>, lsp: &[Diagnostic]) -> Vec<Diagnostic> {
    if lsp.is_empty() || cli.is_empty() {
        return cli;
    }
    cli.into_iter()
        .filter(|c| !lsp.iter().any(|l| diagnostics_duplicate(c, l)))
        .collect()
}

fn diagnostics_duplicate(a: &Diagnostic, b: &Diagnostic) -> bool {
    if a.start_line != b.start_line || a.start_col.abs_diff(b.start_col) > 1 {
        return false;
    }
    if let (Some(ca), Some(cb)) = (a.code.as_deref(), b.code.as_deref())
        && ca.eq_ignore_ascii_case(cb)
    {
        return true;
    }
    a.message.trim().eq_ignore_ascii_case(b.message.trim())
}

/// True when a CLI linter tool is redundant with an already-`Ready` LSP server
/// (when `code_editor.lsp.suppress_redundant_cli_linters` is enabled).
pub fn should_suppress_cli_tool(tool: &str, ts_lsp_ready: bool, rust_lsp_ready: bool) -> bool {
    match tool {
        "tsc" => ts_lsp_ready,
        "cargo" => rust_lsp_ready,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::lsp::protocol::{LspPosition, LspRange};

    #[test]
    fn converts_utf16_diagnostics_and_enforces_200_cap() {
        let line = "const 🚀 = 123;";
        let raw: Vec<LspDiagnostic> = (0..250)
            .map(|i| LspDiagnostic {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 8, // after "const 🚀" (6 + 2 UTF-16 units)
                    },
                    end: LspPosition {
                        line: 0,
                        character: 11,
                    },
                },
                severity: Some(if i % 2 == 0 { 1 } else { 2 }),
                code: Some(json!(2322)),
                source: Some("ts".to_owned()),
                message: format!("Type error {i}"),
            })
            .collect();

        let diags = convert_lsp_diagnostics(&raw, "ts", |_| line);
        assert_eq!(diags.len(), SPEC26_MAX_DIAGNOSTICS_PER_DOC);
        // "const 🚀" is 7 chars (6 ASCII + 1 emoji).
        assert_eq!(diags[0].start_col, 7);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].code.as_deref(), Some("2322"));
        assert_eq!(diags[0].source, DiagnosticSource::Lsp("ts".to_owned()));
        assert_eq!(diags[1].severity, Severity::Warning);
    }

    #[test]
    fn suppresses_redundant_cli_linters_and_deduplicates_complementary_ones() {
        assert!(should_suppress_cli_tool("tsc", true, false));
        assert!(!should_suppress_cli_tool("tsc", false, true));
        assert!(should_suppress_cli_tool("cargo", false, true));
        assert!(!should_suppress_cli_tool("biome", true, true));
        assert!(!should_suppress_cli_tool("eslint", true, true));
        assert!(!should_suppress_cli_tool("ruff", true, true));

        let lsp = vec![Diagnostic {
            severity: Severity::Warning,
            start_line: 4,
            start_col: 6,
            end_line: 4,
            end_col: 10,
            message: "Unused variable".to_owned(),
            code: Some("no-unused-vars".to_owned()),
            source: DiagnosticSource::Lsp("ts".to_owned()),
        }];
        let cli = vec![
            Diagnostic {
                severity: Severity::Warning,
                start_line: 4,
                start_col: 6,
                end_line: 4,
                end_col: 10,
                message: "Variable is unused".to_owned(),
                code: Some("no-unused-vars".to_owned()),
                source: DiagnosticSource::Cli("biome".to_owned()),
            },
            Diagnostic {
                severity: Severity::Warning,
                start_line: 9,
                start_col: 0,
                end_line: 9,
                end_col: 5,
                message: "Prefer const".to_owned(),
                code: Some("prefer-const".to_owned()),
                source: DiagnosticSource::Cli("biome".to_owned()),
            },
        ];
        let deduped = deduplicate_cli_against_lsp(cli, &lsp);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].code.as_deref(), Some("prefer-const"));
    }
}
