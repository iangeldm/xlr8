//! Lightweight in-memory word completion engine for the code editor (SPEC 19).
//!
//! Indexes unique identifiers (`>= 3` characters) from the currently open
//! [`CodeBuffer`], ranking candidates by prefix match (exact case first, then
//! case-insensitive), proximity in lines to the cursor, and frequency.

use std::collections::HashMap;

use super::code_buffer::CodeBuffer;

/// Maximum number of candidates returned by [`complete_words`].
pub const MAX_CANDIDATES: usize = 12;

/// Minimum identifier length indexed as a completion candidate.
pub const MIN_WORD_LEN: usize = 3;

/// Minimum prefix length required for automatic popup triggering while typing.
pub const AUTO_TRIGGER_MIN_PREFIX: usize = 2;

/// A ranked completion candidate (word, snippet, or LSP item) for the editor popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordCandidate {
    /// Displayed label (prefix for snippets, identifier for words, symbol label for LSP).
    pub word: String,
    pub distance_lines: usize,
    pub frequency: u32,
    /// Badge shown on the right (`"Snip"`, `"abc"`, `"Fn"`, `"Var"`, etc.).
    pub badge: &'static str,
    /// Optional short description or type detail shown alongside the label.
    pub detail: Option<String>,
    /// Optional documentation text shown in the side/bottom doc panel.
    pub documentation: Option<String>,
    /// Text to insert when accepted (if `None`, inserts `word`).
    pub insert_text: Option<String>,
    /// Whether `insert_text` should be expanded as a snippet with tabstops.
    pub is_snippet: bool,
    /// Additional edits applied atomically on acceptance (e.g. LSP auto-import, SPEC 26).
    pub additional_edits: Vec<crate::lsp::protocol::LspTextEdit>,
    /// Module it is imported from when accepted (SPEC 40).
    pub source: Option<String>,
    /// Its place in the server's list.
    pub entry: Option<usize>,
    /// Opaque payload for lazy `completionItem/resolve` on the focused item (SPEC 26).
    pub resolve_payload: Option<serde_json::Value>,
}

impl WordCandidate {
    /// Creates a plain local-word candidate.
    pub fn word_item(word: String, distance_lines: usize, frequency: u32) -> Self {
        Self {
            word,
            distance_lines,
            frequency,
            badge: "abc",
            detail: None,
            documentation: None,
            insert_text: None,
            is_snippet: false,
            additional_edits: Vec::new(),
            source: None,
            entry: None,
            resolve_payload: None,
        }
    }

    /// Creates a snippet completion candidate.
    pub fn snippet_item(prefix: String, description: String, body: String) -> Self {
        Self {
            word: prefix,
            distance_lines: 0,
            frequency: u32::MAX,
            badge: "Snip",
            detail: (!description.is_empty()).then_some(description),
            documentation: None,
            insert_text: Some(body),
            is_snippet: true,
            additional_edits: Vec::new(),
            source: None,
            entry: None,
            resolve_payload: None,
        }
    }

    /// Creates a relative or tsconfig-aliased file/directory import path candidate.
    pub fn file_item(label: String, insert_text: Option<String>, detail: Option<String>) -> Self {
        Self {
            word: label,
            distance_lines: 0,
            frequency: 1,
            badge: "File",
            detail,
            documentation: None,
            insert_text,
            is_snippet: false,
            additional_edits: Vec::new(),
            source: None,
            entry: None,
            resolve_payload: None,
        }
    }
}

#[derive(Clone)]
struct CachedTsConfigPaths {
    mtime: Option<std::time::SystemTime>,
    base_dir: std::path::PathBuf,
    rules: Vec<(String, String)>,
}

/// The `compilerOptions.paths` of the nearest `tsconfig.json` or
/// `jsconfig.json`, from an mtime-validated in-memory cache so typing inside
/// import strings does zero repeated disk reads or JSON parsing.
fn tsconfig_paths(current_file: &std::path::Path) -> Option<CachedTsConfigPaths> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, CachedTsConfigPaths>>> =
        OnceLock::new();

    let mut cur = current_file.parent();
    while let Some(dir) = cur {
        for cfg_name in ["tsconfig.json", "jsconfig.json"] {
            let cfg_path = dir.join(cfg_name);
            if !cfg_path.is_file() {
                continue;
            }
            let mtime = std::fs::metadata(&cfg_path)
                .ok()
                .and_then(|m| m.modified().ok());
            let cache_mutex = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(8)));
            let cached = cache_mutex
                .lock()
                .ok()
                .and_then(|map| map.get(&cfg_path).filter(|c| c.mtime == mtime).cloned());

            let entry = match cached {
                Some(hit) => hit,
                None => {
                    let raw = std::fs::read_to_string(&cfg_path).ok()?;
                    let cleaned = strip_jsonc(&raw);
                    let parsed: serde_json::Value = serde_json::from_str(&cleaned).ok()?;
                    let compiler_opts = parsed.get("compilerOptions");
                    let base_dir = compiler_opts
                        .and_then(|c| c.get("baseUrl"))
                        .and_then(serde_json::Value::as_str)
                        .map_or_else(|| dir.to_path_buf(), |b| dir.join(b));
                    let mut rules = Vec::new();
                    if let Some(paths) = compiler_opts
                        .and_then(|c| c.get("paths"))
                        .and_then(serde_json::Value::as_object)
                    {
                        for (pattern, targets) in paths {
                            let Some(prefix) = pattern.strip_suffix('*') else {
                                continue;
                            };
                            if prefix.is_empty() {
                                continue;
                            }
                            if let Some(target) = targets
                                .as_array()
                                .and_then(|arr| arr.first())
                                .and_then(serde_json::Value::as_str)
                            {
                                let target_prefix = target.strip_suffix('*').unwrap_or(target);
                                rules.push((prefix.to_owned(), target_prefix.to_owned()));
                            }
                        }
                    }
                    let built = CachedTsConfigPaths {
                        mtime,
                        base_dir,
                        rules,
                    };
                    if let Ok(mut map) = cache_mutex.lock() {
                        if map.len() >= 16 {
                            map.clear();
                        }
                        map.insert(cfg_path, built.clone());
                    }
                    built
                }
            };

            return Some(entry);
        }
        cur = dir.parent();
    }
    None
}

/// Resolves a path alias (such as `"@/"` -> `<project_root>/src/`) for
/// `inside`: its folder, and where the name to complete starts.
fn resolve_tsconfig_alias_dir(
    inside: &str,
    current_file: &std::path::Path,
) -> Option<(std::path::PathBuf, usize)> {
    let config = tsconfig_paths(current_file)?;
    let (prefix, target_prefix) = config
        .rules
        .iter()
        .find(|(prefix, _)| inside.starts_with(prefix.as_str()))?;
    let rest = &inside[prefix.len()..];
    let (sub_dir, replace_offset_in_inside) = match rest.rfind('/') {
        Some(slash) => (&rest[..=slash], prefix.len() + slash + 1),
        None => ("", prefix.len()),
    };
    let resolved_dir = config.base_dir.join(target_prefix).join(sub_dir);
    Some((resolved_dir, replace_offset_in_inside))
}

/// Notes which auto-imports come from the project itself: a relative path or
/// an alias of its `tsconfig.json`.
pub fn mark_local_sources(
    entries: &mut [crate::lsp::protocol::CompletionEntry],
    current_file: &std::path::Path,
) {
    if entries.iter().all(|e| e.source.is_none()) {
        return;
    }
    let aliases = tsconfig_paths(current_file).map_or_else(Vec::new, |c| c.rules);
    for entry in entries {
        entry.source_is_local = entry.source.as_deref().is_some_and(|source| {
            source.starts_with(['.', '/'])
                || source.starts_with("crate::")
                || aliases
                    .iter()
                    .any(|(prefix, _)| source.starts_with(prefix.as_str()))
        });
    }
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas
/// from JSONC (`tsconfig.json`) so `serde_json` can parse it reliably.
fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut in_str = false;
    while i < len {
        if in_str {
            let b = bytes[i];
            out.push(b as char);
            if b == b'\\' && i + 1 < len {
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    // Remove trailing commas before `}` or `]`.
    let ob = out.as_bytes();
    let mut final_out = String::with_capacity(ob.len());
    let mut j = 0;
    while j < ob.len() {
        if ob[j] == b',' {
            let mut k = j + 1;
            while k < ob.len() && ob[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < ob.len() && matches!(ob[k], b'}' | b']') {
                j += 1;
                continue;
            }
        }
        final_out.push(ob[j] as char);
        j += 1;
    }
    final_out
}

/// Detects if `byte_col` on `line` is inside a quoted relative (`"./..."`,
/// `'../...'`) or `tsconfig.json` path-aliased (`"@/..."`) import specifier and
/// lists matching files & folders (fast, bounded to 50 entries).
pub fn complete_relative_import_paths(
    line: &str,
    byte_col: usize,
    current_file: &std::path::Path,
) -> Option<(usize, Vec<WordCandidate>)> {
    let end = byte_col.min(line.len());
    if end == 0 || !line.is_char_boundary(end) {
        return None;
    }
    let before = &line[..end];
    // Find the nearest opening quote (`"` or `'`) on this line.
    let quote_idx = before.rfind(['"', '\''])?;
    let inside = &before[quote_idx + 1..];
    if inside.is_empty() || inside.chars().any(char::is_whitespace) {
        return None;
    }

    let (target_dir, replace_offset_in_inside, is_same_dir) =
        if inside.starts_with("./") || inside.starts_with("../") {
            let last_slash = inside.rfind('/')?;
            let dir_part = &inside[..=last_slash];
            let base_dir = current_file.parent()?;
            (base_dir.join(dir_part), last_slash + 1, dir_part == "./")
        } else {
            let (dir, offset) = resolve_tsconfig_alias_dir(inside, current_file)?;
            (dir, offset, false)
        };

    let typed_name = &inside[replace_offset_in_inside..];
    let replace_start = quote_idx + 1 + replace_offset_in_inside;
    let entries = std::fs::read_dir(&target_dir).ok()?;

    let current_name = current_file.file_name().and_then(|n| n.to_str());
    let mut out = Vec::new();
    for entry in entries.flatten().take(200) {
        let Ok(name_os) = entry.file_name().into_string() else {
            continue;
        };
        if name_os.starts_with('.') || name_os == "node_modules" {
            continue;
        }
        if is_same_dir && current_name == Some(name_os.as_str()) {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        let display = if is_dir {
            format!("{name_os}/")
        } else {
            name_os.clone()
        };
        if !typed_name.is_empty()
            && !display
                .to_ascii_lowercase()
                .starts_with(&typed_name.to_ascii_lowercase())
        {
            continue;
        }
        let insert_text = if is_dir {
            None
        } else {
            let stem = name_os
                .strip_suffix(".tsx")
                .or_else(|| name_os.strip_suffix(".ts"))
                .or_else(|| name_os.strip_suffix(".jsx"))
                .or_else(|| name_os.strip_suffix(".js"));
            stem.map(ToOwned::to_owned)
        };
        let detail = Some(if is_dir {
            "folder".to_owned()
        } else {
            "file".to_owned()
        });
        out.push(WordCandidate::file_item(display, insert_text, detail));
    }
    out.sort_by(|a, b| a.word.cmp(&b.word));
    out.truncate(crate::bench::SPEC26_MAX_COMPLETION_ITEMS);
    if out.is_empty() {
        None
    } else {
        Some((replace_start, out))
    }
}

/// Active completion popup state anchored to the editor cursor.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct EditorCompletionPopup {
    pub prefix_start_byte: usize,
    /// End of what accepting replaces: the cursor, or the end of its word.
    pub prefix_end_byte: usize,
    pub line: usize,
    pub candidates: Vec<WordCandidate>,
    pub selected: usize,
}

impl EditorCompletionPopup {
    #[allow(dead_code)]
    pub fn selected_word(&self) -> Option<&str> {
        self.candidates.get(self.selected).map(|c| c.word.as_str())
    }

    #[allow(dead_code)]
    pub fn move_selection(&mut self, delta: isize) {
        if self.candidates.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.candidates.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
    }
}

#[inline]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

#[inline]
fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

#[inline]
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

#[inline]
fn is_ident_start_char(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

/// Which marks join a word besides letters, digits, `_` and `$`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Joins {
    Nothing,
    /// CSS: `background-color`, `--accent`.
    Dashes,
    /// Inside a tag: `aria-label`, `class:list`.
    DashesAndColons,
}

impl Joins {
    fn at(before: &str, language: &str) -> Self {
        match language {
            "css" => Self::Dashes,
            "html" | "astro" | "typescriptreact" | "javascriptreact" | "markdown"
                if ends_in_a_tag(before) =>
            {
                Self::DashesAndColons
            }
            _ => Self::Nothing,
        }
    }

    fn holds(self, ch: char) -> bool {
        is_ident_char(ch)
            || (ch == '-' && self != Self::Nothing)
            || (ch == ':' && self == Self::DashesAndColons)
    }
}

/// Whether `before` ends inside a tag opened on the same line, out of its
/// strings and `{…}`.
fn ends_in_a_tag(before: &str) -> bool {
    let bytes = before.as_bytes();
    let mut in_tag = false;
    let mut depth = 0usize;
    let mut quote = None;
    for (i, &b) in bytes.iter().enumerate() {
        if !in_tag {
            in_tag = b == b'<'
                && bytes.get(i + 1).is_some_and(u8::is_ascii_alphabetic)
                // `Array<T` is code.
                && !(i > 0 && is_ident_byte(bytes[i - 1]));
            continue;
        }
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None => match b {
                b'"' | b'\'' | b'`' => quote = Some(b),
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => in_tag = false,
                _ => {}
            },
        }
    }
    in_tag && depth == 0 && quote.is_none()
}

/// Extracts the word typed immediately before `byte_col` on `line`, returning
/// `(prefix_start_byte, prefix_slice)`. `$` always belongs to it; `-` and `:`
/// do where `language` (as in [`super::snippets::language_id_for_path`]) and
/// the text before them say so.
pub fn prefix_before_cursor<'a>(
    line: &'a str,
    byte_col: usize,
    language: &str,
) -> Option<(usize, &'a str)> {
    let end = byte_col.min(line.len());
    let before = line.get(..end)?;
    let joins = Joins::at(before, language);
    let start = before
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| joins.holds(ch))
        .last()?
        .0;
    let prefix = &before[start..];
    // Not a number literal.
    prefix
        .chars()
        .find(|&c| c != '-')
        .is_none_or(is_ident_start_char)
        .then_some((start, prefix))
}

/// Returns the byte range `(start, end)` of the whole word the cursor is in or
/// touches on `line`, if any.
pub fn word_span(line: &str, byte_col: usize, language: &str) -> Option<(usize, usize)> {
    let col = byte_col.min(line.len());
    let joins = Joins::at(line.get(..col)?, language);
    let end = line[col..]
        .find(|ch| !joins.holds(ch))
        .map_or(line.len(), |rel| col + rel);
    prefix_before_cursor(line, end, language).map(|(start, _)| (start, end))
}

/// Computes up to [`MAX_CANDIDATES`] word completions from `buf` for the
/// identifier prefix ending at `(cursor_line, cursor_byte_col)`.
///
/// When `require_min_prefix` is `true`, returns empty unless the prefix is at
/// least [`AUTO_TRIGGER_MIN_PREFIX`] characters long.
pub fn complete_words(
    buf: &CodeBuffer,
    cursor_line: usize,
    cursor_byte_col: usize,
    require_min_prefix: bool,
    language: &str,
) -> Option<(usize, Vec<WordCandidate>)> {
    if cursor_line >= buf.line_count() {
        return None;
    }
    let cur_line_str = buf.line(cursor_line);
    let (prefix_start, prefix) = match prefix_before_cursor(cur_line_str, cursor_byte_col, language)
    {
        Some(pair) => pair,
        None if !require_min_prefix => (cursor_byte_col.min(cur_line_str.len()), ""),
        None => return None,
    };

    if require_min_prefix && prefix.chars().count() < AUTO_TRIGGER_MIN_PREFIX {
        return None;
    }

    let exclude_span = word_span(cur_line_str, cursor_byte_col, language);
    let prefix_is_ascii = prefix.is_ascii();
    let prefix_bytes = prefix.as_bytes();
    let prefix_first_lower = prefix_bytes.first().map(u8::to_ascii_lowercase);
    let prefix_lower_unicode = (!prefix_is_ascii).then(|| prefix.to_lowercase());

    // Zero-allocation scan: borrow `&str` slices directly from `buf.lines`.
    // Value: `(min_distance_lines, frequency, exact_case_match)`.
    let mut counts: HashMap<&str, (usize, u32, bool)> = HashMap::with_capacity(64);

    let line_count = buf.line_count();
    for line_idx in 0..line_count {
        let line = buf.line(line_idx);
        let dist = line_idx.abs_diff(cursor_line);
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0;

        while i < len {
            let b = bytes[i];
            if b < 0x80 {
                if !is_ident_start_byte(b) {
                    i += 1;
                    continue;
                }
                let start = i;
                // Fast-path filter on first ASCII byte when prefix is non-empty.
                let first_ok = match prefix_first_lower {
                    Some(pf) => b.to_ascii_lowercase() == pf,
                    None => true,
                };
                i += 1;
                while i < len && bytes[i] < 0x80 && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                // Handle rare Unicode continuation after ASCII start.
                if i < len && bytes[i] >= 0x80 {
                    while let Some(ch) = line[i..].chars().next() {
                        if is_ident_char(ch) {
                            i += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                if !first_ok {
                    continue;
                }
                let word_len = i - start;
                if word_len < MIN_WORD_LEN {
                    continue;
                }
                if line_idx == cursor_line
                    && exclude_span.is_some_and(|(es, ee)| start == es && i == ee)
                {
                    continue;
                }
                let word = &line[start..i];
                if !prefix.is_empty() {
                    if word == prefix {
                        continue;
                    }
                    if prefix_is_ascii {
                        if word.len() < prefix_bytes.len()
                            || !word.as_bytes()[..prefix_bytes.len()]
                                .eq_ignore_ascii_case(prefix_bytes)
                        {
                            continue;
                        }
                    } else if let Some(ref pl) = prefix_lower_unicode
                        && !word.to_lowercase().starts_with(pl.as_str())
                    {
                        continue;
                    }
                }
                let exact = prefix.is_empty() || word.starts_with(prefix);
                counts
                    .entry(word)
                    .and_modify(|(d, freq, ex)| {
                        if dist < *d {
                            *d = dist;
                        }
                        *freq = freq.saturating_add(1);
                        *ex |= exact;
                    })
                    .or_insert((dist, 1, exact));
            } else {
                // Non-ASCII UTF-8 character.
                let Some(ch) = line[i..].chars().next() else {
                    break;
                };
                if !is_ident_start_char(ch) {
                    i += ch.len_utf8();
                    continue;
                }
                let start = i;
                i += ch.len_utf8();
                let mut char_count = 1usize;
                while let Some(next_ch) = line[i..].chars().next() {
                    if is_ident_char(next_ch) {
                        i += next_ch.len_utf8();
                        char_count += 1;
                    } else {
                        break;
                    }
                }
                if char_count < MIN_WORD_LEN {
                    continue;
                }
                if line_idx == cursor_line
                    && exclude_span.is_some_and(|(es, ee)| start == es && i == ee)
                {
                    continue;
                }
                let word = &line[start..i];
                if !prefix.is_empty() {
                    if word == prefix {
                        continue;
                    }
                    if let Some(ref pl) = prefix_lower_unicode {
                        if !word.to_lowercase().starts_with(pl.as_str()) {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
                let exact = prefix.is_empty() || word.starts_with(prefix);
                counts
                    .entry(word)
                    .and_modify(|(d, freq, ex)| {
                        if dist < *d {
                            *d = dist;
                        }
                        *freq = freq.saturating_add(1);
                        *ex |= exact;
                    })
                    .or_insert((dist, 1, exact));
            }
        }
    }

    if counts.is_empty() {
        return None;
    }

    let mut ranked: Vec<(&str, usize, u32, bool)> = counts
        .into_iter()
        .map(|(w, (d, f, exact))| (w, d, f, exact))
        .collect();

    ranked.sort_by(|a, b| {
        // 1. Exact case prefix match first.
        b.3.cmp(&a.3)
            // 2. Closer line distance first.
            .then_with(|| a.1.cmp(&b.1))
            // 3. Higher frequency first.
            .then_with(|| b.2.cmp(&a.2))
            // 4. Deterministic alphabetical tie-breaker.
            .then_with(|| a.0.cmp(b.0))
    });

    ranked.truncate(MAX_CANDIDATES);
    let candidates = ranked
        .into_iter()
        .map(|(w, distance_lines, frequency, _)| {
            WordCandidate::word_item(w.to_string(), distance_lines, frequency)
        })
        .collect();

    Some((prefix_start, candidates))
}

/// Checks if the single character immediately before `byte_col` on `line` is a
/// registered 1-character snippet trigger (such as `!` in HTML), preceded by
/// start-of-line or whitespace.
pub fn single_char_snippet_trigger<'a>(
    line: &'a str,
    byte_col: usize,
    language: &str,
    snippets: &super::snippets::SnippetIndex,
) -> Option<(usize, &'a str)> {
    let end = byte_col.min(line.len());
    if end == 0 || !line.is_char_boundary(end) {
        return None;
    }
    let before = &line[..end];
    let (start, ch) = before.char_indices().next_back()?;
    if !snippets.has_single_char_trigger(language, ch) {
        return None;
    }
    // Only trigger at start of line or after whitespace so `!flag` or `a!b` never triggers.
    if start > 0 {
        let prev = before[..start].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    Some((start, &line[start..end]))
}

/// The snippets that complete `prefix`, `lorem` among them, as rows of the
/// popup.
pub fn snippet_candidates(
    snippets: &super::snippets::SnippetIndex,
    language: &str,
    prefix: &str,
) -> Vec<WordCandidate> {
    let mut rows: Vec<WordCandidate> = snippets
        .candidates(language, prefix)
        .into_iter()
        .map(|s| {
            WordCandidate::snippet_item(
                s.prefix.clone(),
                s.description.clone(),
                s.body_text.clone(),
            )
        })
        .collect();
    if snippets.is_enabled()
        && let Some((name, text)) = super::lorem::expand(prefix)
        // One of the user's with that name wins.
        && !rows.iter().any(|r| r.word == name)
    {
        let mut row = WordCandidate::snippet_item(name, String::new(), text.clone());
        row.documentation = Some(text);
        rows.push(row);
    }
    rows
}

/// Combines per-language snippets and local word completions into a single
/// ranked candidate list.
pub fn complete_with_snippets(
    buf: &CodeBuffer,
    cursor_line: usize,
    cursor_byte_col: usize,
    auto_trigger: bool,
    language: &str,
    snippets: &super::snippets::SnippetIndex,
    include_words: bool,
) -> Option<(usize, Vec<WordCandidate>)> {
    if cursor_line >= buf.line_count() {
        return None;
    }
    let cur_line_str = buf.line(cursor_line);

    // 1. Check 1-character snippet triggers (e.g. `!` in HTML).
    if let Some((trigger_start, trigger_str)) =
        single_char_snippet_trigger(cur_line_str, cursor_byte_col, language, snippets)
    {
        let snip_cands = snippet_candidates(snippets, language, trigger_str);
        if !snip_cands.is_empty() {
            return Some((trigger_start, snip_cands));
        }
    }

    // 2. Identifier prefix (or empty prefix on manual Ctrl+Space).
    let (prefix_start, prefix) = match prefix_before_cursor(cur_line_str, cursor_byte_col, language)
    {
        Some(pair) => pair,
        None if !auto_trigger => (cursor_byte_col.min(cur_line_str.len()), ""),
        None => return None,
    };

    if auto_trigger && prefix.chars().count() < AUTO_TRIGGER_MIN_PREFIX {
        return None;
    }

    let mut combined = snippet_candidates(snippets, language, prefix);

    if include_words
        && let Some((_, words)) =
            complete_words(buf, cursor_line, cursor_byte_col, auto_trigger, language)
    {
        for w in words {
            combined.push(w);
        }
    }

    if combined.is_empty() {
        None
    } else {
        combined.truncate(crate::bench::SPEC26_MAX_COMPLETION_ITEMS);
        Some((prefix_start, combined))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn ranks_exact_case_then_proximity_then_frequency_and_excludes_cursor_word() {
        let src = concat!(
            "fn RenderFrame() {}\n",  // line 0: case-insensitive match
            "let render_far = 1;\n",  // line 1: exact match, distance 4
            "let render_freq = 1;\n", // line 2: exact match, distance 3, freq 2
            "let render_freq = 2;\n", // line 3: exact match, distance 2, freq 2
            "let render_near = 3;\n", // line 4: exact match, distance 1
            "let ren\n",              // line 5: cursor typing `ren`
        );
        let buf = CodeBuffer::from_str_with_meta(src, None);
        let (start, cands) = complete_words(&buf, 5, 7, true, "rust").expect("candidates");
        assert_eq!(start, 4);
        let words: Vec<&str> = cands.iter().map(|c| c.word.as_str()).collect();
        assert_eq!(
            words,
            vec!["render_near", "render_freq", "render_far", "RenderFrame"]
        );
        assert!(!words.contains(&"ren"));
    }

    #[test]
    fn dollars_directives_and_dashes_belong_to_the_prefix() {
        let of = |line: &str, lang| prefix_before_cursor(line, line.len(), lang).map(|(s, _)| s);
        assert_eq!(of("const $opt", "typescript"), Some(6));
        for lang in ["astro", "html", "typescriptreact"] {
            assert_eq!(of("<div class:li", lang), Some(5));
            assert_eq!(of("<div aria-la", lang), Some(5));
            assert_eq!(of("<div a={b} data-", lang), Some(11));
            // Code, not attributes.
            assert_eq!(of("<div a={x-yz", lang), Some(10));
            assert_eq!(of("<p>a-bc", lang), Some(5));
            assert_eq!(of("new Map<K, a-bc", lang), Some(13));
        }
        assert_eq!(of("a-bc", "typescript"), Some(2));
        assert_eq!(of("  background-co", "css"), Some(2));
        assert_eq!(of("var(--acc", "css"), Some(4));
        assert_eq!(of("margin: -5", "css"), None);
        assert_eq!(of("a:hov", "css"), Some(2));
    }

    #[test]
    fn the_word_is_found_from_its_start_too() {
        for col in [0, 4, 15] {
            assert_eq!(
                word_span("copyToClipboard(x)", col, "typescript"),
                Some((0, 15))
            );
        }
        assert_eq!(word_span("a = b", 2, "typescript"), None);
        assert_eq!(word_span("<a aria-label", 5, "html"), Some((3, 13)));
    }

    #[test]
    fn requires_two_char_prefix_for_auto_trigger_but_allows_manual() {
        let buf = CodeBuffer::from_str_with_meta("let alpha = 1;\nlet a", None);
        assert!(complete_words(&buf, 1, 5, true, "rust").is_none());
        let (_, manual) = complete_words(&buf, 1, 5, false, "rust").expect("manual trigger");
        assert_eq!(manual[0].word, "alpha");
    }

    #[test]
    fn perf_10k_lines_completes_under_1ms() {
        let mut text = String::with_capacity(450_000);
        for i in 0..10_000 {
            text.push_str(&format!(
                "fn handler_{i}(input_value: usize) -> usize {{ compute_result_{} + input_value }}\n",
                i % 25
            ));
        }
        text.push_str("let com");
        let buf = CodeBuffer::from_str_with_meta(&text, None);
        let cursor_line = buf.line_count() - 1;

        // Warm-up + measure best of 5 runs (CI debug builds are ~10x slower than release;
        // enforce strict < 1 ms in release and generous budget in debug).
        let mut best = std::time::Duration::MAX;
        let mut result_len = 0;
        for _ in 0..5 {
            let t0 = Instant::now();
            let (_, cands) =
                complete_words(&buf, cursor_line, 7, true, "rust").expect("candidates");
            let dt = t0.elapsed();
            result_len = cands.len();
            if dt < best {
                best = dt;
            }
        }
        assert_eq!(result_len, MAX_CANDIDATES);
        let budget_ms: u128 = if cfg!(debug_assertions) { 100 } else { 1 };
        assert!(
            best.as_millis() <= budget_ms,
            "10k-line completion took {:?} (budget <= {budget_ms} ms)",
            best
        );
    }

    #[test]
    fn tsconfig_paths_alias_completes_files_and_strips_ts_extension() {
        let tmp = std::env::temp_dir().join(format!("xlr8-tsconfig-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let cfg_dir = tmp.join("src").join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            tmp.join("tsconfig.json"),
            r#"{
                // comment
                "compilerOptions": {
                    "paths": { "@/*": ["./src/*"], },
                }
            }"#,
        )
        .unwrap();
        std::fs::write(cfg_dir.join("site.ts"), "export const SITE = {};").unwrap();
        let file = tmp.join("src").join("test.ts");

        let line = r#"import { } from "@/config/si""#;
        let col = line.len() - 1;
        let (start, cands) = complete_relative_import_paths(line, col, &file).expect("candidates");
        assert_eq!(&line[start..col], "si");
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].word, "site.ts");
        assert_eq!(cands[0].insert_text.as_deref(), Some("site"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
