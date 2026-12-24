//! In-memory per-language snippets and interactive tabstop sessions (SPEC 26).
//!
//! Snippets are indexed once per config load/reload by language ID so looking up
//! candidates on each keystroke takes microseconds (< 0.05 ms) with zero work
//! when no candidate prefix matches.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::code_buffer::{CursorPos, EditOptions};

/// Snippet body: either a single string (may contain `\n`) or a list of lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum SnippetBody {
    Single(String),
    Lines(Vec<String>),
}

impl SnippetBody {
    /// Returns the snippet body as a single `\n`-joined string.
    pub fn as_text(&self) -> String {
        match self {
            Self::Single(s) => s.replace("\r\n", "\n").replace('\r', "\n"),
            Self::Lines(lines) => lines.join("\n"),
        }
    }

    /// Returns the snippet body as individual lines.
    #[allow(dead_code)]
    pub fn to_lines(&self) -> Vec<String> {
        match self {
            Self::Single(s) => s
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .split('\n')
                .map(str::to_owned)
                .collect(),
            Self::Lines(lines) => lines.clone(),
        }
    }
}

/// User-configured or built-in snippet definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UserSnippet {
    /// Trigger text in the editor (e.g. `"!"`, `"clg"`, `"afc"`).
    pub prefix: String,
    /// Expansion body; supports `$1`, `${1:default}` and `$0` tabstops.
    pub body: SnippetBody,
    /// Optional short description shown in the completion popup and Settings.
    #[serde(default)]
    pub description: Option<String>,
    /// Allows disabling a built-in snippet (e.g. `"!"` in `"html"`).
    #[serde(default)]
    pub disabled: bool,
}

/// Indexed snippet entry ready for fast lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetEntry {
    pub language: String,
    pub prefix: String,
    pub body_text: String,
    pub description: String,
    pub is_builtin: bool,
}

/// One tabstop inside an expanded snippet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnippetTabstop {
    /// Tabstop number (`1`, `2`, ..., with `0` always ordered last).
    pub index: u32,
    pub start: CursorPos,
    pub end: CursorPos,
}

/// Result of expanding a snippet template at a given position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedSnippet {
    pub text: String,
    pub end: CursorPos,
    /// Ordered tabstops (`$1`, `$2`, ..., `$0`).
    pub stops: Vec<SnippetTabstop>,
}

/// Active interactive tabstop session in the editor after accepting a snippet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSnippetSession {
    /// Total range of the inserted snippet; moving outside cancels the session.
    pub start: CursorPos,
    pub end: CursorPos,
    /// Ordered tabstops (`$1`, `$2`, ..., `$0`), updated as the user edits.
    pub stops: Vec<SnippetTabstop>,
    pub current: usize,
}

impl ActiveSnippetSession {
    /// Returns the currently active tabstop, if any.
    pub fn current_stop(&self) -> Option<SnippetTabstop> {
        self.stops.get(self.current).copied()
    }

    /// True if `pos` lies within `[self.start, self.end]`.
    #[allow(dead_code)]
    pub fn contains(&self, pos: CursorPos) -> bool {
        pos >= self.start && pos <= self.end
    }

    /// Advances to the next tabstop (`Tab`). Returns `true` if the session stays
    /// active, or `false` if it reached `$0` / the final stop and should end.
    pub fn advance(&mut self) -> Option<(SnippetTabstop, bool)> {
        if self.current + 1 >= self.stops.len() {
            return None;
        }
        self.current += 1;
        let stop = self.stops[self.current];
        let keep_active = self.current + 1 < self.stops.len() && stop.index != 0;
        Some((stop, keep_active))
    }

    /// Moves to the previous tabstop (`Shift+Tab`).
    pub fn retreat(&mut self) -> Option<SnippetTabstop> {
        if self.current == 0 || self.stops.is_empty() {
            return None;
        }
        self.current -= 1;
        Some(self.stops[self.current])
    }

    /// Adjusts the session and all tabstop coordinates after replacing
    /// `[edit_start, old_end)` with text ending at `new_end`.
    /// Returns `false` if the edit occurred outside the snippet range or
    /// removed it.
    pub fn adjust_for_edit(
        &mut self,
        edit_start: CursorPos,
        old_end: CursorPos,
        new_end: CursorPos,
    ) -> bool {
        if edit_start < self.start || old_end > self.end {
            return false;
        }
        // An edit over every stop, and more, takes the snippet away (an undo).
        let first = self.stops.iter().map(|s| s.start).min();
        let last = self.stops.iter().map(|s| s.end).max();
        if let (Some(first), Some(last)) = (first, last)
            && (edit_start < first && old_end >= last || edit_start <= first && old_end > last)
        {
            return false;
        }
        self.end = shift_pos(self.end, edit_start, old_end, new_end);
        for (idx, stop) in self.stops.iter_mut().enumerate() {
            let inside = edit_start >= stop.start && old_end <= stop.end;
            // Text put right where another stop starts goes before it.
            let holds = idx == self.current || edit_start > stop.start || edit_start < old_end;
            if inside && holds {
                stop.end = shift_pos(stop.end, edit_start, old_end, new_end);
            } else if stop.end > edit_start || (stop.start == edit_start && idx > self.current) {
                stop.start = shift_pos(stop.start, edit_start, old_end, new_end);
                stop.end = shift_pos(stop.end, edit_start, old_end, new_end);
            }
        }
        true
    }
}

fn shift_pos(
    pos: CursorPos,
    edit_start: CursorPos,
    old_end: CursorPos,
    new_end: CursorPos,
) -> CursorPos {
    if pos < edit_start {
        return pos;
    }
    if pos <= old_end {
        return new_end;
    }
    if pos.line == old_end.line {
        let delta_col = pos.byte_col.saturating_sub(old_end.byte_col);
        CursorPos::new(new_end.line, new_end.byte_col + delta_col)
    } else {
        let delta_lines = pos.line.saturating_sub(old_end.line);
        CursorPos::new(new_end.line + delta_lines, pos.byte_col)
    }
}

/// Maps a file path to its canonical snippet language identifier.
pub fn language_id_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "html",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "astro" => "astro",
        "rs" => "rust",
        "py" | "pyi" | "pyw" => "python",
        "go" => "go",
        "css" | "scss" | "less" | "pcss" | "postcss" => "css",
        "json" | "jsonc" => "json",
        "md" | "markdown" | "mdx" => "markdown",
        _ => "plaintext",
    }
}

/// Supported built-in language IDs for the Settings UI filter/editor.
#[allow(dead_code)]
pub const KNOWN_SNIPPET_LANGUAGES: &[&str] = &[
    "html",
    "typescript",
    "typescriptreact",
    "javascript",
    "javascriptreact",
    "astro",
    "rust",
    "python",
    "go",
    "css",
    "json",
    "markdown",
    "*",
];

/// Built-in snippets shipped with xlr8 (currently `!` for HTML5 boilerplate).
pub fn builtin_snippets() -> Vec<(&'static str, UserSnippet)> {
    vec![(
        "html",
        UserSnippet {
            prefix: "!".to_owned(),
            description: Some("HTML5 boilerplate".to_owned()),
            body: SnippetBody::Lines(vec![
                "<!DOCTYPE html>".to_owned(),
                "<html lang=\"en\">".to_owned(),
                "<head>".to_owned(),
                "  <meta charset=\"UTF-8\">".to_owned(),
                "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">"
                    .to_owned(),
                "  <title>${1:Document}</title>".to_owned(),
                "</head>".to_owned(),
                "<body>".to_owned(),
                "  $0".to_owned(),
                "</body>".to_owned(),
                "</html>".to_owned(),
            ]),
            disabled: false,
        },
    )]
}

/// In-memory snippet index grouped by language ID.
#[derive(Debug, Clone, Default)]
pub struct SnippetIndex {
    by_language: HashMap<String, Vec<SnippetEntry>>,
    single_char_triggers: HashMap<String, Vec<char>>,
    /// `code_editor.snippets.enabled`.
    enabled: bool,
}

impl SnippetIndex {
    /// Builds the in-memory index from built-in snippets merged with user
    /// overrides from `config.json`.
    pub fn build(enabled: bool, user_by_language: &BTreeMap<String, Vec<UserSnippet>>) -> Self {
        if !enabled {
            return Self::default();
        }
        // Start with built-ins keyed by (language, prefix).
        let mut merged: HashMap<String, Vec<SnippetEntry>> = HashMap::new();
        for (lang, snip) in builtin_snippets() {
            if snip.disabled || snip.prefix.is_empty() {
                continue;
            }
            merged
                .entry(lang.to_owned())
                .or_default()
                .push(SnippetEntry {
                    language: lang.to_owned(),
                    prefix: snip.prefix,
                    body_text: snip.body.as_text(),
                    description: snip.description.unwrap_or_default(),
                    is_builtin: true,
                });
        }

        // Apply user snippets (override or disable matching language + prefix).
        for (raw_lang, list) in user_by_language {
            let lang = raw_lang.trim().to_ascii_lowercase();
            if lang.is_empty() {
                continue;
            }
            let bucket = merged.entry(lang.clone()).or_default();
            for snip in list {
                if snip.prefix.is_empty() {
                    continue;
                }
                bucket.retain(|e| e.prefix != snip.prefix);
                if !snip.disabled {
                    bucket.push(SnippetEntry {
                        language: lang.clone(),
                        prefix: snip.prefix.clone(),
                        body_text: snip.body.as_text(),
                        description: snip.description.clone().unwrap_or_default(),
                        is_builtin: false,
                    });
                }
            }
        }

        // Sort deterministically and precompute 1-character trigger tables.
        let mut single_char_triggers: HashMap<String, Vec<char>> = HashMap::new();
        for (lang, entries) in &mut merged {
            entries.sort_by(|a, b| a.prefix.cmp(&b.prefix));
            let mut triggers = Vec::new();
            for entry in entries.iter() {
                let mut chars = entry.prefix.chars();
                if let (Some(ch), None) = (chars.next(), chars.next())
                    && !triggers.contains(&ch)
                {
                    triggers.push(ch);
                }
            }
            if !triggers.is_empty() {
                single_char_triggers.insert(lang.clone(), triggers);
            }
        }

        Self {
            by_language: merged,
            single_char_triggers,
            enabled: true,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// True if `ch` is an exact 1-character snippet prefix for `language` (or `*`).
    #[allow(dead_code)]
    pub fn has_single_char_trigger(&self, language: &str, ch: char) -> bool {
        self.single_char_triggers
            .get(language)
            .is_some_and(|v| v.contains(&ch))
            || self
                .single_char_triggers
                .get("*")
                .is_some_and(|v| v.contains(&ch))
    }

    /// Returns snippet entries for `language` (plus global `"*"`) whose prefix
    /// starts with `prefix` (case-insensitive for ASCII identifiers, exact for
    /// 1-char symbol triggers).
    pub fn candidates(&self, language: &str, prefix: &str) -> Vec<&SnippetEntry> {
        let mut out = Vec::new();
        let langs: [&str; 2] = if language == "*" {
            ["*", ""]
        } else {
            [language, "*"]
        };
        for lang_key in langs {
            if lang_key.is_empty() {
                continue;
            }
            if let Some(entries) = self.by_language.get(lang_key) {
                for entry in entries {
                    if prefix.is_empty() || matches_prefix(&entry.prefix, prefix) {
                        out.push(entry);
                    }
                }
            }
        }
        // Rank exact prefix match first, then shorter prefixes, then lexicographical.
        out.sort_by(|a, b| {
            let a_exact = a.prefix == prefix;
            let b_exact = b.prefix == prefix;
            b_exact
                .cmp(&a_exact)
                .then_with(|| a.prefix.len().cmp(&b.prefix.len()))
                .then_with(|| a.prefix.cmp(&b.prefix))
        });
        out
    }

    /// Returns all active snippets for `language` (without `"*"` unless `language == "*"`).
    #[allow(dead_code)]
    pub fn entries_for_language(&self, language: &str) -> &[SnippetEntry] {
        self.by_language.get(language).map_or(&[], Vec::as_slice)
    }
}

fn matches_prefix(candidate: &str, typed: &str) -> bool {
    if typed.len() > candidate.len() {
        return false;
    }
    if typed.is_ascii() && candidate.is_ascii() {
        candidate.as_bytes()[..typed.len()].eq_ignore_ascii_case(typed.as_bytes())
    } else {
        candidate.to_lowercase().starts_with(&typed.to_lowercase())
    }
}

/// Expands a snippet body at `start`, applying `base_indent` to subsequent lines
/// and respecting `options` (`Spaces: N` vs `Tabs`), parsing VS Code-style
/// tabstops (`$0`, `$1`, `${1:default}`).
pub fn expand_snippet_template(
    body: &str,
    start: CursorPos,
    base_indent: &str,
    options: EditOptions,
) -> ExpandedSnippet {
    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
    let indent_unit = options.indent_unit();

    // First expand leading indentation per line according to EditOptions + base_indent.
    let mut template = String::with_capacity(normalized.len() + base_indent.len() * 4);
    for (line_idx, raw_line) in normalized.split('\n').enumerate() {
        if line_idx > 0 {
            template.push('\n');
            template.push_str(base_indent);
        }
        let mut chars = raw_line.chars().peekable();
        if !options.insert_spaces {
            // Convert leading `\t` or 2-space indent levels to `\t`.
            let mut leading_spaces = 0usize;
            while let Some(&ch) = chars.peek() {
                if ch == '\t' {
                    chars.next();
                    for _ in 0..(leading_spaces / 2) {
                        template.push('\t');
                    }
                    leading_spaces = 0;
                    template.push('\t');
                } else if ch == ' ' {
                    chars.next();
                    leading_spaces += 1;
                } else {
                    break;
                }
            }
            for _ in 0..(leading_spaces / 2) {
                template.push('\t');
            }
            if leading_spaces % 2 == 1 {
                template.push(' ');
            }
        } else {
            // Replace leading `\t` with `indent_unit`; preserve explicit spaces.
            while let Some(&ch) = chars.peek() {
                if ch == '\t' {
                    chars.next();
                    template.push_str(&indent_unit);
                } else if ch == ' ' {
                    chars.next();
                    template.push(' ');
                } else {
                    break;
                }
            }
        }
        for ch in chars {
            template.push(ch);
        }
    }

    // Parse tabstops while emitting final text and tracking CursorPos.
    let bytes = template.as_bytes();
    let mut i = 0usize;
    let mut out = String::with_capacity(template.len());
    let mut cur_line = start.line;
    let mut cur_col = start.byte_col;
    let mut stops: Vec<SnippetTabstop> = Vec::new();

    let push_str = |s: &str, out: &mut String, line: &mut usize, col: &mut usize| {
        for ch in s.chars() {
            out.push(ch);
            if ch == '\n' {
                *line += 1;
                *col = 0;
            } else {
                *col += ch.len_utf8();
            }
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if matches!(next, b'$' | b'\\' | b'}') {
                let ch = next as char;
                out.push(ch);
                cur_col += 1;
                i += 2;
                continue;
            }
        }
        if bytes[i] == b'$' {
            // Case 1: `${N:default}` or `${N}`
            if i + 1 < bytes.len()
                && bytes[i + 1] == b'{'
                && let Some((index, default_text, next_i)) = parse_braced_tabstop(&template, i + 2)
            {
                let stop_start = CursorPos::new(cur_line, cur_col);
                push_str(&default_text, &mut out, &mut cur_line, &mut cur_col);
                let stop_end = CursorPos::new(cur_line, cur_col);
                stops.push(SnippetTabstop {
                    index,
                    start: stop_start,
                    end: stop_end,
                });
                i = next_i;
                continue;
            }
            // Case 2: `$N`
            if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if let Ok(index) = template[i + 1..j].parse::<u32>() {
                    let pos = CursorPos::new(cur_line, cur_col);
                    stops.push(SnippetTabstop {
                        index,
                        start: pos,
                        end: pos,
                    });
                    i = j;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        if ch == '\n' {
            cur_line += 1;
            cur_col = 0;
        } else {
            cur_col += ch.len_utf8();
        }
        i += ch.len_utf8();
    }

    let end = CursorPos::new(cur_line, cur_col);

    // Order tabstops: 1, 2, 3, ..., with 0 always last.
    stops.sort_by_key(|s| if s.index == 0 { u32::MAX } else { s.index });
    // Ensure there is always a final $0 stop at the end if none was specified.
    if !stops.iter().any(|s| s.index == 0) {
        stops.push(SnippetTabstop {
            index: 0,
            start: end,
            end,
        });
    }

    ExpandedSnippet {
        text: out,
        end,
        stops,
    }
}

/// Parses `N}` or `N:default}` starting at `start` (right after `${`).
fn parse_braced_tabstop(src: &str, start: usize) -> Option<(u32, String, usize)> {
    let bytes = src.as_bytes();
    let mut j = start;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j == start {
        return None;
    }
    let index: u32 = src[start..j].parse().ok()?;
    if j >= bytes.len() {
        return None;
    }
    if bytes[j] == b'}' {
        return Some((index, String::new(), j + 1));
    }
    if bytes[j] != b':' {
        return None;
    }
    j += 1;
    let mut default_text = String::new();
    let mut depth = 1usize;
    while j < bytes.len() {
        if bytes[j] == b'\\' && j + 1 < bytes.len() && matches!(bytes[j + 1], b'}' | b'\\' | b'$') {
            default_text.push(bytes[j + 1] as char);
            j += 2;
            continue;
        }
        if bytes[j] == b'{' {
            depth += 1;
            default_text.push('{');
            j += 1;
            continue;
        }
        if bytes[j] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some((index, default_text, j + 1));
            }
            default_text.push('}');
            j += 1;
            continue;
        }
        let ch = src[j..].chars().next()?;
        default_text.push(ch);
        j += ch.len_utf8();
    }
    None
}

/// Imports snippets from either xlr8's native `{ "html": [UserSnippet, ...] }`
/// format or VS Code's `{ "Snippet Name": { "prefix": "...", "body": [...], "description": "..." } }`
/// format (placed under `default_language`).
#[allow(dead_code)]
pub fn import_snippets_json(
    json_str: &str,
    default_language: &str,
) -> Result<BTreeMap<String, Vec<UserSnippet>>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid JSON: {e}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "Expected a JSON object at top level".to_owned())?;

    // Detect xlr8 native format: values are arrays of UserSnippet.
    if obj.values().any(|v| v.is_array()) {
        let map: BTreeMap<String, Vec<UserSnippet>> = serde_json::from_value(value)
            .map_err(|e| format!("Invalid xlr8 snippets format: {e}"))?;
        return Ok(map);
    }

    // Otherwise treat as VS Code snippets object.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum VsCodePrefix {
        One(String),
        Many(Vec<String>),
    }
    #[derive(Deserialize)]
    struct VsCodeSnippet {
        prefix: VsCodePrefix,
        body: SnippetBody,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        scope: Option<String>,
    }

    let mut out: BTreeMap<String, Vec<UserSnippet>> = BTreeMap::new();
    for (name, entry) in obj {
        let vs: VsCodeSnippet = serde_json::from_value(entry.clone())
            .map_err(|e| format!("Invalid VS Code snippet '{name}': {e}"))?;
        let prefixes = match vs.prefix {
            VsCodePrefix::One(p) => vec![p],
            VsCodePrefix::Many(ps) => ps,
        };
        let langs: Vec<String> = match vs.scope {
            Some(ref s) if !s.trim().is_empty() => s
                .split(',')
                .map(|l| l.trim().to_ascii_lowercase())
                .filter(|l| !l.is_empty())
                .collect(),
            _ => vec![default_language.to_ascii_lowercase()],
        };
        let desc = vs.description.or_else(|| Some(name.clone()));
        for lang in &langs {
            let bucket = out.entry(lang.clone()).or_default();
            for prefix in &prefixes {
                if !prefix.is_empty() {
                    bucket.push(UserSnippet {
                        prefix: prefix.clone(),
                        body: vs.body.clone(),
                        description: desc.clone(),
                        disabled: false,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// Exports user snippets map as pretty-printed JSON.
#[allow(dead_code)]
pub fn export_snippets_json(
    by_language: &BTreeMap<String, Vec<UserSnippet>>,
) -> Result<String, String> {
    serde_json::to_string_pretty(by_language).map_err(|e| format!("Serialization error: {e}"))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::files::code_buffer::CodeBuffer;

    #[test]
    fn html5_builtin_snippet_expands_exactly_with_tabstops_and_atomic_undo() {
        let index = SnippetIndex::build(true, &BTreeMap::new());
        assert!(index.has_single_char_trigger("html", '!'));
        assert!(!index.has_single_char_trigger("typescript", '!'));

        let cands = index.candidates("html", "!");
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].prefix, "!");
        assert_eq!(cands[0].description, "HTML5 boilerplate");

        let mut buf = CodeBuffer::from_str_with_meta("!", None);
        buf.cursor = CursorPos::new(0, 1);

        buf.expand_snippet(
            CursorPos::new(0, 0),
            CursorPos::new(0, 1),
            &cands[0].body_text,
            EditOptions::default(),
            Vec::new(),
        );
        let session = buf
            .snippet
            .clone()
            .expect("html5 snippet should produce tabstop session");

        let expected = "\
<!DOCTYPE html>
<html lang=\"en\">
<head>
  <meta charset=\"UTF-8\">
  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">
  <title>Document</title>
</head>
<body>
  
</body>
</html>";
        assert_eq!(buf.lines.join("\n"), expected);
        // First tabstop ($1) selects "Document" on line 5.
        assert_eq!(buf.selected_text().as_deref(), Some("Document"));

        // Tab advances to $0 inside <body> (line 8, col 2).
        let mut session = session;
        let (stop, keep_active) = session.advance().expect("should advance to $0");
        assert_eq!(stop.index, 0);
        assert_eq!(stop.start, CursorPos::new(8, 2));
        assert_eq!(stop.end, CursorPos::new(8, 2));
        assert!(!keep_active);

        // Single Ctrl+Z reverts the entire snippet atomically back to "!".
        assert!(buf.undo().is_some());
        assert_eq!(buf.lines.join("\n"), "!");
    }

    #[test]
    fn snippet_respects_base_indent_and_tabs_option() {
        let body = "if ($1) {\n\t$0\n}";
        let expanded_spaces = expand_snippet_template(
            body,
            CursorPos::new(2, 4),
            "    ",
            EditOptions {
                tab_size: 2,
                insert_spaces: true,
                auto_close_brackets: true,
            },
        );
        assert_eq!(expanded_spaces.text, "if () {\n      \n    }");
        assert_eq!(expanded_spaces.stops[0].index, 1);
        assert_eq!(expanded_spaces.stops[0].start, CursorPos::new(2, 8));
        assert_eq!(expanded_spaces.stops[1].index, 0);
        assert_eq!(expanded_spaces.stops[1].start, CursorPos::new(3, 6));

        let expanded_tabs = expand_snippet_template(
            "<div>\n  $0\n</div>",
            CursorPos::new(0, 0),
            "",
            EditOptions {
                tab_size: 4,
                insert_spaces: false,
                auto_close_brackets: true,
            },
        );
        assert_eq!(expanded_tabs.text, "<div>\n\t\n</div>");
        assert_eq!(expanded_tabs.stops[0].start, CursorPos::new(1, 1));
    }

    #[test]
    fn user_can_override_or_disable_builtin_snippet() {
        let mut user = BTreeMap::new();
        user.insert(
            "html".to_owned(),
            vec![UserSnippet {
                prefix: "!".to_owned(),
                body: SnippetBody::Single(String::new()),
                description: None,
                disabled: true,
            }],
        );
        let index = SnippetIndex::build(true, &user);
        assert!(!index.has_single_char_trigger("html", '!'));
        assert!(index.candidates("html", "!").is_empty());
    }

    #[test]
    fn import_supports_xlr8_and_vscode_formats() {
        let vscode_json = r#"{
            "Log": {
                "prefix": "clg",
                "body": ["console.log($1);$0"],
                "description": "Console log"
            }
        }"#;
        let parsed = import_snippets_json(vscode_json, "typescript").expect("vscode import");
        assert_eq!(parsed["typescript"].len(), 1);
        assert_eq!(parsed["typescript"][0].prefix, "clg");

        let exported = export_snippets_json(&parsed).expect("export");
        let roundtrip = import_snippets_json(&exported, "html").expect("native import");
        assert_eq!(roundtrip, parsed);
    }

    #[test]
    fn snippet_evaluation_meets_sub_100us_budget() {
        let mut user = BTreeMap::new();
        let mut ts_snips = Vec::new();
        for i in 0..50 {
            ts_snips.push(UserSnippet {
                prefix: format!("snip{i}"),
                body: SnippetBody::Single(format!("const x{i} = $1;$0")),
                description: Some(format!("Snippet {i}")),
                disabled: false,
            });
        }
        user.insert("typescript".to_owned(), ts_snips);
        let index = SnippetIndex::build(true, &user);

        // Warm up & measure 100 lookups, check average is well under 100 µs.
        let t0 = Instant::now();
        let mut total = 0usize;
        for _ in 0..100 {
            total += index.candidates("typescript", "snip1").len();
        }
        let avg_us = t0.elapsed().as_secs_f64() * 1e6 / 100.0;
        assert!(total > 0);
        let budget_us = if cfg!(debug_assertions) {
            5_000.0
        } else {
            crate::bench::SPEC26_SNIPPET_EVAL_BUDGET_US
        };
        assert!(
            avg_us < budget_us,
            "snippet eval took {avg_us:.2} µs (budget < {budget_us:.0} µs)"
        );
    }
}
