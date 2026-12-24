//! In-process syntax validators (JSON/JSONC, TOML, YAML, and unclosed delimiters).
//!
//! Runs on `lint-worker` without spawning external processes.

use std::path::Path;

use crate::lint::{Diagnostic, DiagnosticSource, Severity};

/// Maximum number of local diagnostics returned for a single buffer.
const MAX_LOCAL_DIAGNOSTICS: usize = 64;

/// Runs the appropriate local syntax validator(s) for `path` and `text`.
pub fn validate_local(path: &Path, text: &str) -> Vec<Diagnostic> {
    match classify_file(path) {
        LocalKind::Json => validate_json(text, false),
        LocalKind::Jsonc => validate_json(text, true),
        LocalKind::Toml => validate_toml(text),
        LocalKind::Yaml => validate_yaml(text),
        LocalKind::Code(style) => validate_brackets(text, style),
        LocalKind::Skip => Vec::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalKind {
    Json,
    Jsonc,
    Toml,
    Yaml,
    Code(CommentStyle),
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommentStyle {
    slash: bool,
    hash: bool,
    dash: bool,
    rust_like: bool,
    python_like: bool,
    backtick_strings: bool,
    single_quoted_strings: bool,
}

fn classify_file(path: &Path) -> LocalKind {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if ext == "jsonc" {
        return LocalKind::Jsonc;
    }
    if ext == "json" {
        let is_tsconfig = file_name.starts_with("tsconfig") || file_name.starts_with("jsconfig");
        let in_vscode_dir = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(".vscode"));
        if is_tsconfig || in_vscode_dir {
            return LocalKind::Jsonc;
        }
        return LocalKind::Json;
    }
    if ext == "toml" {
        return LocalKind::Toml;
    }
    if ext == "yaml" || ext == "yml" {
        return LocalKind::Yaml;
    }

    // Plain text, prose, markup, and formats where unmatched delimiters are normal.
    if matches!(
        ext.as_str(),
        "" | "md"
            | "markdown"
            | "mdx"
            | "txt"
            | "log"
            | "csv"
            | "tsv"
            | "rst"
            | "adoc"
            | "org"
            | "tex"
            | "xml"
            | "html"
            | "htm"
            | "xhtml"
            | "svg"
            | "diff"
            | "patch"
            | "env"
            | "ini"
            | "cfg"
            | "conf"
            | "lock"
            | "gitignore"
            | "dockerignore"
    ) && !matches!(file_name.as_str(), "makefile" | "dockerfile" | "justfile")
    {
        return LocalKind::Skip;
    }

    let style = match ext.as_str() {
        "rs" => CommentStyle {
            slash: true,
            hash: false,
            dash: false,
            rust_like: true,
            python_like: false,
            backtick_strings: false,
            single_quoted_strings: false,
        },
        "py" | "pyi" => CommentStyle {
            slash: false,
            hash: true,
            dash: false,
            rust_like: false,
            python_like: true,
            backtick_strings: false,
            single_quoted_strings: true,
        },
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "go" => CommentStyle {
            slash: true,
            hash: false,
            dash: false,
            rust_like: false,
            python_like: false,
            backtick_strings: true,
            single_quoted_strings: ext != "go",
        },
        "sql" | "lua" | "hs" | "elm" => CommentStyle {
            slash: false,
            hash: false,
            dash: true,
            rust_like: false,
            python_like: false,
            backtick_strings: false,
            single_quoted_strings: true,
        },
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "psd1" | "rb" | "pl" | "r" | "nix"
        | "tf" | "hcl" | "cmake" | "mk" => CommentStyle {
            slash: false,
            hash: true,
            dash: false,
            rust_like: false,
            python_like: false,
            backtick_strings: true,
            single_quoted_strings: true,
        },
        _ if matches!(file_name.as_str(), "makefile" | "dockerfile" | "justfile") => CommentStyle {
            slash: false,
            hash: true,
            dash: false,
            rust_like: false,
            python_like: false,
            backtick_strings: false,
            single_quoted_strings: true,
        },
        // C, C++, Java, Kotlin, Swift, C#, CSS, SCSS, Dart, Zig, PHP, etc.
        _ => CommentStyle {
            slash: true,
            hash: false,
            dash: false,
            rust_like: false,
            python_like: false,
            backtick_strings: false,
            single_quoted_strings: true,
        },
    };
    LocalKind::Code(style)
}

// ---------------------------------------------------------------------------
// JSON & JSONC
// ---------------------------------------------------------------------------

fn validate_json(text: &str, allow_jsonc: bool) -> Vec<Diagnostic> {
    let cleaned_owned;
    let source = if allow_jsonc {
        match strip_jsonc_preserving_layout(text) {
            Ok(stripped) => {
                cleaned_owned = stripped;
                cleaned_owned.as_str()
            }
            Err(diag) => return vec![diag],
        }
    } else {
        text
    };

    if source.trim().is_empty() {
        return Vec::new();
    }

    match serde_json::from_str::<serde_json::Value>(source) {
        Ok(_) => Vec::new(),
        Err(err) => {
            let line = err.line().saturating_sub(1) as u32;
            // `serde_json::Error::column()` is 1-based; convert to 0-based char col.
            let col = err.column().saturating_sub(1) as u32;
            let (start_col, end_col) = span_on_line(text, line, col);
            vec![Diagnostic {
                severity: Severity::Error,
                start_line: line,
                start_col,
                end_line: line,
                end_col,
                message: err.to_string(),
                code: None,
                source: DiagnosticSource::LocalSyntax(if allow_jsonc { "jsonc" } else { "json" }),
            }]
        }
    }
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas
/// before `}` or `]`, replacing removed characters with ASCII spaces so every
/// line and column offset in the resulting string matches the original input.
fn strip_jsonc_preserving_layout(input: &str) -> Result<String, Diagnostic> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    let mut line: u32 = 0;
    let mut col: u32 = 0;

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            // Copy string literal verbatim (handling escapes).
            out.push(b);
            i += 1;
            col += 1;
            while i < len {
                let c = bytes[i];
                out.push(c);
                i += 1;
                if c == b'\n' {
                    line += 1;
                    col = 0;
                } else {
                    col += 1;
                }
                if c == b'\\' && i < len {
                    let esc = bytes[i];
                    out.push(esc);
                    i += 1;
                    if esc == b'\n' {
                        line += 1;
                        col = 0;
                    } else {
                        col += 1;
                    }
                    continue;
                }
                if c == b'"' {
                    break;
                }
            }
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            // Line comment: replace with spaces until newline.
            while i < len && bytes[i] != b'\n' {
                if bytes[i] == b'\r' {
                    out.push(b'\r');
                } else {
                    out.push(b' ');
                }
                i += 1;
                col += 1;
            }
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start_line = line;
            let start_col = col;
            out.push(b' ');
            out.push(b' ');
            i += 2;
            col += 2;
            let mut closed = false;
            while i < len {
                if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    out.push(b' ');
                    out.push(b' ');
                    i += 2;
                    col += 2;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push(b'\n');
                    line += 1;
                    col = 0;
                } else if bytes[i] == b'\r' {
                    out.push(b'\r');
                    col += 1;
                } else {
                    out.push(b' ');
                    col += 1;
                }
                i += 1;
            }
            if !closed {
                return Err(Diagnostic {
                    severity: Severity::Error,
                    start_line,
                    start_col,
                    end_line: start_line,
                    end_col: start_col + 2,
                    message: "unterminated block comment".to_string(),
                    code: None,
                    source: DiagnosticSource::LocalSyntax("jsonc"),
                });
            }
            continue;
        }

        // Preserve UTF-8 multi-byte characters intact.
        if b < 0x80 {
            out.push(b);
            i += 1;
            if b == b'\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        } else {
            let Some(ch) = input[i..].chars().next() else {
                break;
            };
            let ch_len = ch.len_utf8();
            out.extend_from_slice(&bytes[i..i + ch_len]);
            i += ch_len;
            col += 1;
        }
    }

    // Second pass: replace trailing commas (`,` followed only by ASCII whitespace
    // before `]` or `}`) outside strings with spaces.
    let mut in_string = false;
    let mut escaped = false;
    let mut j = 0;
    while j < out.len() {
        let b = out[j];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            j += 1;
            continue;
        }
        if b == b',' {
            let mut k = j + 1;
            while k < out.len() && out[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < out.len() && (out[k] == b'}' || out[k] == b']') {
                out[j] = b' ';
            }
        }
        j += 1;
    }

    // Safe because we only replaced ASCII bytes with ASCII spaces.
    Ok(String::from_utf8(out)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned()))
}

// ---------------------------------------------------------------------------
// TOML
// ---------------------------------------------------------------------------

fn validate_toml(text: &str) -> Vec<Diagnostic> {
    match toml::from_str::<toml::Value>(text) {
        Ok(_) => Vec::new(),
        Err(err) => {
            let (start_line, start_col, end_line, end_col) = if let Some(span) = err.span() {
                byte_span_to_line_col(text, span.start, span.end)
            } else {
                (0, 0, 0, 1)
            };
            vec![Diagnostic {
                severity: Severity::Error,
                start_line,
                start_col,
                end_line,
                end_col,
                message: err.message().to_string(),
                code: None,
                source: DiagnosticSource::LocalSyntax("toml"),
            }]
        }
    }
}

// ---------------------------------------------------------------------------
// YAML
// ---------------------------------------------------------------------------

fn validate_yaml(text: &str) -> Vec<Diagnostic> {
    let Some(read) = crate::yaml::load(text) else {
        return Vec::new();
    };
    match read {
        Ok(_) => Vec::new(),
        Err(err) => {
            let marker = err.marker();
            // `Marker::line()` is 1-based; `Marker::col()` is 0-based char column.
            let line = marker.line().saturating_sub(1) as u32;
            let col = marker.col() as u32;
            let (start_col, end_col) = span_on_line(text, line, col);
            vec![Diagnostic {
                severity: Severity::Error,
                start_line: line,
                start_col,
                end_line: line,
                end_col,
                message: err.info().to_string(),
                code: None,
                source: DiagnosticSource::LocalSyntax("yaml"),
            }]
        }
    }
}

// ---------------------------------------------------------------------------
// Unclosed / unmatched delimiters
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct OpenBracket {
    ch: char,
    line: u32,
    col: u32,
}

fn closing_for(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        other => other,
    }
}

fn opening_for(close: char) -> char {
    match close {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        other => other,
    }
}

/// Calls `on(delimiter, line, column)` for every `()[]{}` of `text` outside
/// strings and comments, in order. Files without a delimiter syntax (prose,
/// markup) have none. Also used by the editor's folding (SPEC 22).
pub fn scan_delimiters(path: &Path, text: &str, on: impl FnMut(char, u32, u32)) {
    let plain = CommentStyle {
        slash: false,
        hash: false,
        dash: false,
        rust_like: false,
        python_like: false,
        backtick_strings: false,
        single_quoted_strings: false,
    };
    let style = match classify_file(path) {
        LocalKind::Code(style) => style,
        LocalKind::Json => plain,
        LocalKind::Jsonc => CommentStyle {
            slash: true,
            ..plain
        },
        LocalKind::Toml | LocalKind::Yaml | LocalKind::Skip => return,
    };
    scan(text, style, on);
}

fn scan(text: &str, style: CommentStyle, mut on: impl FnMut(char, u32, u32)) {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut line: u32 = 0;
    let mut col: u32 = 0;

    let advance = |i: &mut usize, line: &mut u32, col: &mut u32| {
        if chars[*i] == '\n' {
            *line += 1;
            *col = 0;
        } else {
            *col += 1;
        }
        *i += 1;
    };

    while i < len {
        let ch = chars[i];

        // Slash line & block comments.
        if style.slash && ch == '/' && i + 1 < len {
            if chars[i + 1] == '/' {
                while i < len && chars[i] != '\n' {
                    advance(&mut i, &mut line, &mut col);
                }
                continue;
            }
            if chars[i + 1] == '*' {
                advance(&mut i, &mut line, &mut col);
                advance(&mut i, &mut line, &mut col);
                let mut depth = 1usize;
                while i < len && depth > 0 {
                    if style.rust_like && chars[i] == '/' && i + 1 < len && chars[i + 1] == '*' {
                        depth += 1;
                        advance(&mut i, &mut line, &mut col);
                        advance(&mut i, &mut line, &mut col);
                    } else if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                        depth -= 1;
                        advance(&mut i, &mut line, &mut col);
                        advance(&mut i, &mut line, &mut col);
                    } else {
                        advance(&mut i, &mut line, &mut col);
                    }
                }
                continue;
            }
        }

        // Hash line comments.
        if style.hash && ch == '#' {
            while i < len && chars[i] != '\n' {
                advance(&mut i, &mut line, &mut col);
            }
            continue;
        }

        // Double-dash line comments (SQL, Lua, Haskell).
        if style.dash && ch == '-' && i + 1 < len && chars[i + 1] == '-' {
            while i < len && chars[i] != '\n' {
                advance(&mut i, &mut line, &mut col);
            }
            continue;
        }

        // Rust raw string literals: r"...", r#"..."#, br#"..."#.
        if style.rust_like && ch == 'r' {
            let mut k = i + 1;
            let mut hashes = 0usize;
            while k < len && chars[k] == '#' {
                hashes += 1;
                k += 1;
            }
            if k < len && chars[k] == '"' {
                // Consume prefix `r###"`
                while i <= k {
                    advance(&mut i, &mut line, &mut col);
                }
                // Consume until `"###`
                while i < len {
                    if chars[i] == '"' {
                        advance(&mut i, &mut line, &mut col);
                        let mut matched = 0usize;
                        while matched < hashes && i < len && chars[i] == '#' {
                            advance(&mut i, &mut line, &mut col);
                            matched += 1;
                        }
                        if matched == hashes {
                            break;
                        }
                    } else {
                        advance(&mut i, &mut line, &mut col);
                    }
                }
                continue;
            }
        }

        // Python triple-quoted strings (`"""..."""` and `'''...'''`).
        if style.python_like
            && (ch == '"' || ch == '\'')
            && i + 2 < len
            && chars[i + 1] == ch
            && chars[i + 2] == ch
        {
            let quote = ch;
            advance(&mut i, &mut line, &mut col);
            advance(&mut i, &mut line, &mut col);
            advance(&mut i, &mut line, &mut col);
            while i < len {
                if chars[i] == '\\' && i + 1 < len {
                    advance(&mut i, &mut line, &mut col);
                    advance(&mut i, &mut line, &mut col);
                } else if chars[i] == quote
                    && i + 2 < len
                    && chars[i + 1] == quote
                    && chars[i + 2] == quote
                {
                    advance(&mut i, &mut line, &mut col);
                    advance(&mut i, &mut line, &mut col);
                    advance(&mut i, &mut line, &mut col);
                    break;
                } else {
                    advance(&mut i, &mut line, &mut col);
                }
            }
            continue;
        }

        // Double-quoted strings.
        if ch == '"' {
            advance(&mut i, &mut line, &mut col);
            while i < len {
                if chars[i] == '\\' && i + 1 < len {
                    advance(&mut i, &mut line, &mut col);
                    advance(&mut i, &mut line, &mut col);
                } else if chars[i] == '"' {
                    advance(&mut i, &mut line, &mut col);
                    break;
                } else if chars[i] == '\n' && !style.rust_like {
                    // Unterminated single-line string; stop so we don't swallow the file.
                    break;
                } else {
                    advance(&mut i, &mut line, &mut col);
                }
            }
            continue;
        }

        // Rust char literals vs lifetimes (`'a`, `'static`).
        if style.rust_like && ch == '\'' {
            if let Some(end_idx) = match_rust_char_literal(&chars, i) {
                while i <= end_idx {
                    advance(&mut i, &mut line, &mut col);
                }
                continue;
            }
            advance(&mut i, &mut line, &mut col);
            continue;
        }

        // Single-quoted strings in languages that use them.
        if style.single_quoted_strings && ch == '\'' {
            advance(&mut i, &mut line, &mut col);
            while i < len {
                if chars[i] == '\\' && i + 1 < len {
                    advance(&mut i, &mut line, &mut col);
                    advance(&mut i, &mut line, &mut col);
                } else if chars[i] == '\'' {
                    advance(&mut i, &mut line, &mut col);
                    break;
                } else if chars[i] == '\n' {
                    break;
                } else {
                    advance(&mut i, &mut line, &mut col);
                }
            }
            continue;
        }

        // Backtick strings (JS/TS template literals, Go raw strings, shell).
        if style.backtick_strings && ch == '`' {
            advance(&mut i, &mut line, &mut col);
            while i < len {
                if chars[i] == '\\' && i + 1 < len {
                    advance(&mut i, &mut line, &mut col);
                    advance(&mut i, &mut line, &mut col);
                } else if chars[i] == '`' {
                    advance(&mut i, &mut line, &mut col);
                    break;
                } else {
                    advance(&mut i, &mut line, &mut col);
                }
            }
            continue;
        }

        if matches!(ch, '(' | '[' | '{' | ')' | ']' | '}') {
            on(ch, line, col);
        }

        advance(&mut i, &mut line, &mut col);
    }
}

fn validate_brackets(text: &str, style: CommentStyle) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut stack: Vec<OpenBracket> = Vec::new();

    scan(text, style, |ch, line, col| {
        match ch {
            '(' | '[' | '{' => {
                stack.push(OpenBracket { ch, line, col });
            }
            ')' | ']' | '}' => {
                let expected_open = opening_for(ch);
                if let Some(top) = stack.last() {
                    if top.ch == expected_open {
                        stack.pop();
                    } else if let Some(pos) = stack.iter().rposition(|b| b.ch == expected_open) {
                        // Report any inner unclosed openers above the matching one.
                        for unclosed in stack.drain(pos + 1..) {
                            if diagnostics.len() < MAX_LOCAL_DIAGNOSTICS {
                                diagnostics.push(Diagnostic {
                                    severity: Severity::Warning,
                                    start_line: unclosed.line,
                                    start_col: unclosed.col,
                                    end_line: unclosed.line,
                                    end_col: unclosed.col + 1,
                                    message: format!(
                                        "Unclosed '{}' (expected '{}')",
                                        unclosed.ch,
                                        closing_for(unclosed.ch)
                                    ),
                                    code: None,
                                    source: DiagnosticSource::LocalSyntax("brackets"),
                                });
                            }
                        }
                        stack.pop();
                    } else if diagnostics.len() < MAX_LOCAL_DIAGNOSTICS {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Warning,
                            start_line: line,
                            start_col: col,
                            end_line: line,
                            end_col: col + 1,
                            message: format!("Unmatched closing '{ch}'"),
                            code: None,
                            source: DiagnosticSource::LocalSyntax("brackets"),
                        });
                    }
                } else if diagnostics.len() < MAX_LOCAL_DIAGNOSTICS {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Warning,
                        start_line: line,
                        start_col: col,
                        end_line: line,
                        end_col: col + 1,
                        message: format!("Unmatched closing '{ch}'"),
                        code: None,
                        source: DiagnosticSource::LocalSyntax("brackets"),
                    });
                }
            }
            _ => {}
        }
    });

    for unclosed in stack {
        if diagnostics.len() >= MAX_LOCAL_DIAGNOSTICS {
            break;
        }
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            start_line: unclosed.line,
            start_col: unclosed.col,
            end_line: unclosed.line,
            end_col: unclosed.col + 1,
            message: format!(
                "Unclosed '{}' (expected '{}')",
                unclosed.ch,
                closing_for(unclosed.ch)
            ),
            code: None,
            source: DiagnosticSource::LocalSyntax("brackets"),
        });
    }

    diagnostics
}

/// If `chars[start]` (`'`) begins a valid Rust character literal (e.g. `'a'`,
/// `'\n'`, `'\x7f'`, `'\u{1234}'`), returns the index of the closing `'`.
fn match_rust_char_literal(chars: &[char], start: usize) -> Option<usize> {
    let len = chars.len();
    if start + 2 >= len {
        return None;
    }
    if chars[start + 1] == '\\' {
        // Escaped char literal: search up to 10 chars ahead on the same line.
        let mut j = start + 2;
        let limit = (start + 12).min(len);
        while j < limit {
            if chars[j] == '\n' {
                return None;
            }
            if chars[j] == '\'' {
                return Some(j);
            }
            j += 1;
        }
        None
    } else if chars[start + 1] != '\n' && chars[start + 1] != '\'' && chars[start + 2] == '\'' {
        Some(start + 2)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Offset helpers
// ---------------------------------------------------------------------------

/// Converts a byte range `[start, end)` in `text` to 0-based `(start_line, start_col, end_line, end_col)`
/// using character columns, guaranteeing `end_col >= start_col + 1` on a single line.
pub(super) fn byte_span_to_line_col(text: &str, start: usize, end: usize) -> (u32, u32, u32, u32) {
    let clamped_start = start.min(text.len());
    let clamped_end = end.max(clamped_start).min(text.len());
    let (sl, sc) = byte_offset_to_line_col(text, clamped_start);
    let (el, mut ec) = byte_offset_to_line_col(text, clamped_end);
    if el == sl && ec <= sc {
        ec = sc + 1;
    }
    (sl, sc, el, ec)
}

fn byte_offset_to_line_col(text: &str, byte_offset: usize) -> (u32, u32) {
    let mut line: u32 = 0;
    let mut col: u32 = 0;
    for (idx, ch) in text.char_indices() {
        if idx >= byte_offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Computes a non-empty `[start_col, end_col)` char span on `line` starting at `col`.
fn span_on_line(text: &str, line: u32, col: u32) -> (u32, u32) {
    let line_str = text.lines().nth(line as usize).unwrap_or("");
    let line_chars = line_str.chars().count() as u32;
    let start = col.min(line_chars);
    (start, start + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn valid_json_produces_no_diagnostics() {
        let diags = validate_local(
            &PathBuf::from("package.json"),
            "{\n  \"name\": \"xlr8\",\n  \"version\": \"0.22.0\"\n}\n",
        );
        assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");
    }

    #[test]
    fn invalid_json_reports_exact_line_and_column() {
        let input = "{\n  \"a\": 1,\n  \"b\": ,\n}\n";
        let diags = validate_local(&PathBuf::from("data.json"), input);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].source, DiagnosticSource::LocalSyntax("json"));
        assert_eq!(diags[0].start_line, 2);
        assert_eq!(diags[0].start_col, 7);
    }

    #[test]
    fn valid_jsonc_with_comments_and_trailing_commas() {
        let input = r#"{
            // line comment
            "compilerOptions": {
                /* block
                   comment */
                "target": "ES2022",
                "url": "https://example.com/*not a comment*/",
            },
        }"#;
        for path in [
            "settings.jsonc",
            "tsconfig.json",
            "tsconfig.app.json",
            ".vscode/settings.json",
        ] {
            let diags = validate_local(&PathBuf::from(path), input);
            assert!(
                diags.is_empty(),
                "expected valid JSONC for {path}, got {diags:?}"
            );
        }
    }

    #[test]
    fn invalid_jsonc_preserves_line_and_column_after_comments() {
        let input = "{\n  // comment\n  /* multi\n     line */\n  \"bad\": trx\n}\n";
        let diags = validate_local(&PathBuf::from("tsconfig.json"), input);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].source, DiagnosticSource::LocalSyntax("jsonc"));
        assert_eq!(diags[0].start_line, 4);
        assert_eq!(diags[0].start_col, 11);
    }

    #[test]
    fn valid_toml_produces_no_diagnostics() {
        let input = "[package]\nname = \"xlr8\"\nversion = \"0.22.0\"\n";
        let diags = validate_local(&PathBuf::from("Cargo.toml"), input);
        assert!(diags.is_empty(), "got {diags:?}");
    }

    #[test]
    fn invalid_toml_reports_exact_line_and_column() {
        let input = "[package]\nname = \"xlr8\"\nbroken = [1, , 2]\n";
        let diags = validate_local(&PathBuf::from("Cargo.toml"), input);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].source, DiagnosticSource::LocalSyntax("toml"));
        assert_eq!(diags[0].start_line, 2);
        assert_eq!(diags[0].start_col, 13);
        assert!(diags[0].end_col > diags[0].start_col);
    }

    #[test]
    fn valid_yaml_produces_no_diagnostics() {
        let input = "name: xlr8\njobs:\n  - build\n  - test\n";
        let diags = validate_local(&PathBuf::from("ci.yml"), input);
        assert!(diags.is_empty(), "got {diags:?}");
    }

    #[test]
    fn invalid_yaml_reports_exact_line_and_column() {
        let input = "name: xlr8\nitems:\n  - [1, 2\n";
        let diags = validate_local(&PathBuf::from("ci.yaml"), input);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].source, DiagnosticSource::LocalSyntax("yaml"));
        assert!(diags[0].start_line >= 2);
    }

    #[test]
    fn brackets_detects_unclosed_and_clears_when_closed() {
        let broken = "fn main() {\n    let v = vec![1, 2;\n}\n";
        let diags = validate_local(&PathBuf::from("main.rs"), broken);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].source, DiagnosticSource::LocalSyntax("brackets"));
        assert_eq!(diags[0].start_line, 1);
        assert_eq!(diags[0].start_col, 16);

        let fixed = "fn main() {\n    let v = vec![1, 2];\n}\n";
        let diags = validate_local(&PathBuf::from("main.rs"), fixed);
        assert!(diags.is_empty(), "got {diags:?}");
    }

    #[test]
    fn brackets_ignores_strings_comments_and_rust_lifetimes() {
        let rust_code = r##"
// Unclosed ( in comment
/* Nested /* { */ comment */
fn parse<'a>(input: &'a str) -> char {
    let s = "unclosed { [ ( in string";
    let raw = r#"unclosed ( in raw string"#;
    let c = '(';
    c
}
"##;
        let diags = validate_local(&PathBuf::from("lib.rs"), rust_code);
        assert!(diags.is_empty(), "unexpected false positives: {diags:?}");

        let py_code = "# unclosed (\n\"\"\"unclosed { [ \"\"\"\ndef f(x):\n    return (x + 1)\n";
        let diags = validate_local(&PathBuf::from("app.py"), py_code);
        assert!(
            diags.is_empty(),
            "unexpected python false positives: {diags:?}"
        );
    }

    #[test]
    fn plain_text_and_markdown_skip_bracket_validation() {
        let md = "# Notes\n1) First item\n2) Second item with (unclosed paren\n";
        let diags = validate_local(&PathBuf::from("README.md"), md);
        assert!(diags.is_empty());
    }
}
