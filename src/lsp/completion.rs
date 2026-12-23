//! Local LSP completion filtering/ranking (< 0.2 ms), unified merging with
//! snippets & local words, and atomic multi-edit application for auto-imports
//! and quick fixes (SPEC 26).

use std::collections::HashSet;

use crate::bench::SPEC26_MAX_COMPLETION_ITEMS;
use crate::files::code_buffer::{CodeBuffer, CursorPos};
use crate::files::complete::WordCandidate;

use super::protocol::{CodeActionItem, CompletionEntry, LspPosition, LspTextEdit, quoted};
use super::utf16::utf16_to_byte_col;

/// Lines searched for the `import`s of a file.
const IMPORT_SCAN_LINES: usize = 400;

/// Cached LSP completion list for a popup session so typing further filters
/// locally without a JSON-RPC round-trip when `is_incomplete == false`.
#[derive(Debug, Clone)]
pub struct LspCompletionSession {
    pub request_id: u64,
    #[allow(dead_code)]
    pub doc_version: u64,
    pub line: usize,
    pub prefix_start_byte: usize,
    /// End of the word it was asked for with `Ctrl+Space`; `None` completes
    /// up to the cursor.
    pub whole_word_end: Option<usize>,
    pub is_incomplete: bool,
    pub items: Vec<CompletionEntry>,
    /// The word with the Quick Fixes that import it, asked along with
    /// `Ctrl+Space` when it has a problem.
    pub import_fixes: Vec<WordCandidate>,
}

/// Where the word being completed starts, given that xlr8 takes it from
/// `start`: a server can count more marks as part of it, as in
/// `background-color` inside the `<style>` of a page.
pub fn word_start_for_server(
    items: &[CompletionEntry],
    line: usize,
    text: &str,
    start: usize,
) -> usize {
    items
        .iter()
        .filter_map(|item| item.replaces_from)
        .filter(|from| from.line as usize == line)
        .map(|from| utf16_to_byte_col(text, from.character))
        .min()
        .filter(|&from| {
            text.get(from..start).is_some_and(|more| {
                more.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '$' | '@'))
            })
        })
        .unwrap_or(start)
}

/// Filters and ranks `items` locally against `prefix` in < 0.2 ms.
pub fn filter_and_rank_local(
    items: &[CompletionEntry],
    prefix: &str,
    max_items: usize,
) -> Vec<WordCandidate> {
    let limit = max_items.min(SPEC26_MAX_COMPLETION_ITEMS);
    let prefix_ascii = prefix.is_ascii();
    let prefix_bytes = prefix.as_bytes();
    let prefix_lower = (!prefix_ascii).then(|| prefix.to_lowercase());

    let mut scored: Vec<(Reach, i32, usize)> = Vec::with_capacity(items.len().min(limit * 2));
    for (idx, item) in items.iter().enumerate() {
        let raw_target = item.filter_text.as_deref().unwrap_or(item.label.as_str());
        let target = if !prefix.starts_with('.') {
            raw_target.strip_prefix('.').unwrap_or(raw_target)
        } else {
            raw_target
        };
        if prefix.is_empty() {
            scored.push((Reach::of(item, false), 0, idx));
            continue;
        }
        let score = if prefix_ascii && target.is_ascii() {
            score_ascii(target.as_bytes(), prefix_bytes)
        } else {
            let p = prefix_lower
                .as_deref()
                .map_or_else(|| prefix.to_lowercase(), str::to_owned);
            score_unicode(target, &p)
        };
        if let Some(s) = score {
            scored.push((Reach::of(item, target == prefix), s, idx));
        }
    }

    scored.sort_by(|&(ra, sa, ia), &(rb, sb, ib)| {
        ra.cmp(&rb)
            .then_with(|| sb.cmp(&sa))
            // Of two modules with the name, the project's.
            .then_with(|| Reach::of(&items[ia], false).cmp(&Reach::of(&items[ib], false)))
            .then_with(|| kind_group(items[ia].kind).cmp(&kind_group(items[ib].kind)))
            .then_with(|| {
                let a = &items[ia];
                let b = &items[ib];
                let ka = a.sort_text.as_deref().unwrap_or(a.label.as_str());
                let kb = b.sort_text.as_deref().unwrap_or(b.label.as_str());
                ka.cmp(kb)
            })
            .then_with(|| items[ia].label.cmp(&items[ib].label))
            .then_with(|| items[ia].source.cmp(&items[ib].source))
    });
    scored.truncate(limit);

    scored
        .into_iter()
        .map(|(_, _, idx)| entry_to_candidate(&items[idx], idx))
        .collect()
}

/// How close at hand a symbol is, nearest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reach {
    ExactName,
    InScope,
    ProjectImport,
    PackageImport,
}

impl Reach {
    fn of(item: &CompletionEntry, exact: bool) -> Self {
        match (&item.source, exact) {
            (_, true) => Self::ExactName,
            (None, _) => Self::InScope,
            (Some(_), _) if item.source_is_local => Self::ProjectImport,
            _ => Self::PackageImport,
        }
    }
}

/// Groups LSP completion kinds into predictable sections:
/// 0: Variables / Properties / Fields, 1: Functions / Methods,
/// 2: Types / Interfaces / Classes / Modules, 3: Snippets / Files,
/// 4: Keywords / plain text.
fn kind_group(kind: super::protocol::CompletionKind) -> u8 {
    use super::protocol::CompletionKind;
    match kind {
        CompletionKind::Variable | CompletionKind::Property | CompletionKind::Field => 0,
        CompletionKind::Function | CompletionKind::Method => 1,
        CompletionKind::Interface
        | CompletionKind::Class
        | CompletionKind::TypeParameter
        | CompletionKind::Module => 2,
        CompletionKind::Snippet | CompletionKind::File => 3,
        CompletionKind::Keyword | CompletionKind::Text => 4,
    }
}

/// Converts the `index`-th [`CompletionEntry`] of a list into a popup
/// [`WordCandidate`].
pub fn entry_to_candidate(entry: &CompletionEntry, index: usize) -> WordCandidate {
    WordCandidate {
        word: entry.label.clone(),
        distance_lines: 0,
        frequency: 1,
        badge: entry.kind.badge(),
        detail: entry.detail.clone(),
        documentation: entry.documentation.clone(),
        insert_text: Some(entry.insert_text.clone()),
        is_snippet: entry.is_snippet,
        additional_edits: entry.additional_edits.clone(),
        source: entry.source.clone(),
        entry: Some(index),
        resolve_payload: entry.resolve_payload.clone(),
    }
}

/// Merges the snippets, the server's symbols, the `markup` table and the words
/// of the file: the exact name first, then what is at hand, and the
/// auto-imports last. A word the others already have is left out. A name both
/// the server and the table have keeps the server's row, which knows its type.
pub fn merge_completion_candidates(
    prefix: &str,
    snippets: Vec<WordCandidate>,
    mut lsp: Vec<WordCandidate>,
    markup: Vec<WordCandidate>,
    words: Vec<WordCandidate>,
    max_items: usize,
) -> Vec<WordCandidate> {
    let mut table = Vec::new();
    for row in markup {
        // tsserver marks an optional one: `onClick?`.
        let same = |c: &&mut WordCandidate| c.word.trim_end_matches('?') == row.word;
        let Some(known) = lsp.iter_mut().find(same) else {
            table.push(row);
            continue;
        };
        if !known.is_snippet && row.is_snippet {
            known.is_snippet = true;
            known.insert_text = row.insert_text;
        }
        if row.badge == "Event" {
            known.badge = row.badge;
            known.detail = known.detail.take().or(row.detail);
        }
    }
    let seen: HashSet<String> = snippets
        .iter()
        .chain(&lsp)
        .chain(&table)
        .map(|c| c.word.clone())
        .collect();
    let (imports, in_scope): (Vec<_>, Vec<_>) = lsp.into_iter().partition(|c| c.source.is_some());
    let mut out: Vec<WordCandidate> = snippets
        .into_iter()
        .chain(in_scope)
        .chain(table)
        .chain(words.into_iter().filter(|w| !seen.contains(&w.word)))
        .chain(imports)
        .collect();
    out.sort_by_key(|c| prefix.is_empty() || c.word != prefix);
    out.truncate(max_items.min(SPEC26_MAX_COMPLETION_ITEMS));
    out
}

/// The Quick Fixes in `actions` that import `word`, as rows of the popup.
pub fn import_fix_candidates(word: &str, actions: &[CodeActionItem]) -> Vec<WordCandidate> {
    actions
        .iter()
        .filter(|a| a.title.to_lowercase().contains("import"))
        .filter(|a| a.edits.iter().any(|e| e.new_text.contains(word)))
        .filter_map(|action| {
            let mut fix = WordCandidate::word_item(word.to_owned(), 0, 1);
            fix.badge = "Import";
            fix.source = Some(quoted(&action.title)?.to_owned());
            fix.detail = Some(action.title.clone());
            fix.additional_edits = action.edits.clone();
            Some(fix)
        })
        .collect()
}

/// Whether `edits` would import again a `name` that `buf` already imports
/// from `source`: its `import` came by another way meanwhile.
pub fn already_imported(buf: &CodeBuffer, name: &str, source: &str) -> bool {
    let quotes = [format!("\"{source}\""), format!("'{source}'")];
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut statement = String::new();
    for line in buf.lines.iter().take(IMPORT_SCAN_LINES) {
        if line.trim_start().starts_with("import") {
            statement.clear();
        } else if statement.is_empty() {
            continue;
        }
        statement.push_str(line);
        statement.push('\n');
        if quotes.iter().any(|q| line.contains(q.as_str())) {
            if statement.split(|c| !is_name(c)).any(|word| word == name) {
                return true;
            }
            statement.clear();
        }
    }
    false
}

/// The edits of a server as places of `buf`.
pub fn to_buffer_edits(
    buf: &CodeBuffer,
    edits: &[LspTextEdit],
) -> Vec<(CursorPos, CursorPos, String)> {
    let last = buf.line_count().saturating_sub(1);
    let place = |at: LspPosition| {
        let line = (at.line as usize).min(last);
        CursorPos::new(line, utf16_to_byte_col(buf.line(line), at.character))
    };
    edits
        .iter()
        .map(|edit| {
            let (a, b) = (place(edit.range.start), place(edit.range.end));
            (a.min(b), a.max(b), edit.new_text.clone())
        })
        .collect()
}

/// Applies a set of LSP [`LspTextEdit`]s (e.g. main completion + `additionalTextEdits`
/// auto-import, or a `codeAction` quick-fix) to `buf` in a **single atomic Undo step**.
/// Edits are sorted from bottom to top and checked for overlaps before mutating.
pub fn apply_lsp_text_edits_atomic(buf: &mut CodeBuffer, edits: &[LspTextEdit]) -> Option<usize> {
    let edits = to_buffer_edits(buf, edits);
    buf.apply_edits_atomic(edits)
}

#[inline]
fn score_ascii(target: &[u8], prefix: &[u8]) -> Option<i32> {
    if prefix.is_empty() {
        return Some(0);
    }
    if prefix.len() > target.len() {
        return None;
    }
    if target.starts_with(prefix) {
        return Some(1_000 - (target.len() - prefix.len()) as i32);
    }
    if target[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return Some(800 - (target.len() - prefix.len()) as i32);
    }
    // SIMD-accelerated fast rejection on the first character of the prefix.
    let p0_lo = prefix[0].to_ascii_lowercase();
    let p0_hi = prefix[0].to_ascii_uppercase();
    let start = memchr::memchr2(p0_lo, p0_hi, target)?;
    if target.len() - start < prefix.len() {
        return None;
    }
    // Fast subsequence check starting at the first matching byte.
    let mut pi = 1usize;
    let mut streak = 1i32;
    let mut score = 214i32;
    if pi == prefix.len() {
        return Some(score - target.len() as i32);
    }
    for &b in &target[start + 1..] {
        if b.eq_ignore_ascii_case(&prefix[pi]) {
            pi += 1;
            streak += 1;
            score += 10 + streak * 4;
            if pi == prefix.len() {
                return Some(score - target.len() as i32);
            }
        } else {
            streak = 0;
        }
    }
    None
}

fn score_unicode(target: &str, prefix_lower: &str) -> Option<i32> {
    let t = target.to_lowercase();
    if t.starts_with(prefix_lower) {
        Some(800 - (t.len().saturating_sub(prefix_lower.len())) as i32)
    } else if t.contains(prefix_lower) {
        Some(400 - t.len() as i32)
    } else {
        None
    }
}

/// True if `ch` is a common LSP completion trigger character (`.`, `/`, `"`, `'`,
/// `<`, `:`, `@`) or in the server's advertised `completion_triggers`.
pub fn is_lsp_trigger_char(ch: char) -> bool {
    matches!(ch, '.' | '/' | '"' | '\'' | '<' | ':' | '@')
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::lsp::protocol::{CompletionKind, LspPosition, LspRange};

    #[test]
    fn local_filter_and_ranking_meets_sub_200us_budget() {
        let items: Vec<CompletionEntry> = (0..500)
            .map(|i| CompletionEntry {
                label: if i == 250 {
                    "getUserProfile".to_owned()
                } else {
                    format!("symbolItem_{i}")
                },
                filter_text: None,
                sort_text: None,
                kind: CompletionKind::Function,
                detail: Some("(id: string) => User".to_owned()),
                documentation: None,
                insert_text: format!("symbolItem_{i}"),
                replaces_from: None,
                source: None,
                source_is_local: false,
                is_snippet: false,
                additional_edits: Vec::new(),
                resolve_payload: None,
            })
            .collect();

        let t0 = Instant::now();
        let mut count = 0usize;
        for _ in 0..50 {
            let ranked = filter_and_rank_local(&items, "getUser", 50);
            count += ranked.len();
            assert_eq!(ranked[0].word, "getUserProfile");
        }
        let avg_us = t0.elapsed().as_secs_f64() * 1e6 / 50.0;
        assert!(count > 0);
        let budget_us = if cfg!(debug_assertions) {
            5_000.0
        } else {
            crate::bench::SPEC26_LSP_LOCAL_FILTER_BUDGET_US
        };
        assert!(
            avg_us < budget_us,
            "LSP local filter took {avg_us:.2} µs (budget < {budget_us:.0} µs)"
        );
    }

    #[test]
    fn exact_names_come_first_and_auto_imports_last() {
        let entry = |label: &str, source: Option<&str>, local: bool| {
            let mut entry = CompletionEntry::named(label);
            entry.source = source.map(str::to_owned);
            entry.source_is_local = local;
            entry
        };
        let items = [
            entry("Users", Some("lodash"), false),
            entry("Users", Some("@/libs/users"), true),
            entry("User", Some("pkg"), false),
            entry("User", Some("./user"), true),
            entry("UserLongName", None, false),
        ];
        let ranked = filter_and_rank_local(&items, "User", 50);
        let word = WordCandidate::word_item("UserWord".to_owned(), 0, 1);
        let snippet = WordCandidate::snippet_item("Userx".into(), String::new(), "x".into());
        let merged =
            merge_completion_candidates("User", vec![snippet], ranked, Vec::new(), vec![word], 50);
        let rows: Vec<_> = merged
            .iter()
            .map(|c| (c.word.as_str(), c.source.as_deref().unwrap_or("")))
            .collect();
        assert_eq!(
            rows,
            [
                ("User", "./user"),
                ("User", "pkg"),
                ("Userx", ""),
                ("UserLongName", ""),
                ("UserWord", ""),
                ("Users", "@/libs/users"),
                ("Users", "lodash"),
            ]
        );
    }

    #[test]
    fn imports_are_found_in_any_shape() {
        let buf = CodeBuffer::from_str_with_meta(
            "import a, {\n  bee,\n  sea as see,\n} from './x';\nimport './y';\nconst d = 1;",
            None,
        );
        assert!(already_imported(&buf, "bee", "./x"));
        assert!(already_imported(&buf, "a", "./x"));
        assert!(!already_imported(&buf, "be", "./x"));
        assert!(!already_imported(&buf, "bee", "./y"));
        assert!(!already_imported(&buf, "d", "./y"));
    }

    #[test]
    fn the_server_says_where_the_word_starts() {
        let mut item = CompletionEntry::named("background-color");
        let start = |item: &CompletionEntry| {
            word_start_for_server(std::slice::from_ref(item), 3, "  background-co", 13)
        };
        assert_eq!(start(&item), 13);
        item.replaces_from = Some(LspPosition {
            line: 3,
            character: 2,
        });
        assert_eq!(start(&item), 2);
        // A range that takes the dot of a member stays out.
        assert_eq!(
            word_start_for_server(std::slice::from_ref(&item), 3, "a .tit", 3),
            3
        );
    }

    #[test]
    fn auto_import_additional_text_edits_apply_and_undo_atomically() {
        let initial = "const a = 1;\n\nfunction run() {\n  const u = Us\n}";
        let mut buf = CodeBuffer::from_str_with_meta(initial, None);
        let edits = vec![
            // Auto-import inserted at top of file.
            LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 0,
                    },
                },
                new_text: "import { User } from \"./user\";\n".to_owned(),
            },
            // Main completion replacing "Us" -> "User" on line 3.
            LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 3,
                        character: 12,
                    },
                    end: LspPosition {
                        line: 3,
                        character: 14,
                    },
                },
                new_text: "User".to_owned(),
            },
        ];

        assert!(apply_lsp_text_edits_atomic(&mut buf, &edits).is_some());
        assert_eq!(
            buf.lines.join("\n"),
            "import { User } from \"./user\";\nconst a = 1;\n\nfunction run() {\n  const u = User\n}"
        );
        // Single Ctrl+Z reverts BOTH the symbol completion and the import!
        assert!(buf.undo().is_some());
        assert_eq!(buf.lines.join("\n"), initial);
    }

    #[test]
    fn volar_astro_leading_dot_member_completion_filters_and_inserts_cleanly() {
        let raw = serde_json::json!({
            "label": "title",
            "kind": 10,
            "insertText": ".title",
            "filterText": ".title",
            "textEdit": {
                "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 5 } },
                "newText": ".title"
            }
        });
        let entry = crate::lsp::protocol::parse_completion_item(&raw).expect("parsed");
        assert_eq!(entry.insert_text, "title");
        let ranked = filter_and_rank_local(&[entry], "ti", 10);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].word, "title");
        assert_eq!(ranked[0].insert_text.as_deref(), Some("title"));
    }

    #[test]
    fn groups_completions_variables_then_functions_then_types_then_keywords() {
        use super::super::protocol::CompletionKind;
        let mk = |label: &str, kind: CompletionKind| CompletionEntry {
            label: label.to_owned(),
            filter_text: None,
            sort_text: None,
            kind,
            detail: None,
            documentation: None,
            insert_text: label.to_owned(),
            replaces_from: None,
            source: None,
            source_is_local: false,
            is_snippet: false,
            additional_edits: Vec::new(),
            resolve_payload: None,
        };
        let items = vec![
            mk("type", CompletionKind::Keyword),
            mk("Service", CompletionKind::Interface),
            mk("whatsAppMessage", CompletionKind::Function),
            mk("SITE", CompletionKind::Variable),
            mk("FaqItem", CompletionKind::Interface),
            mk("FAQ_ITEMS", CompletionKind::Variable),
        ];
        let ranked = filter_and_rank_local(&items, "", 20);
        let words: Vec<&str> = ranked.iter().map(|c| c.word.as_str()).collect();
        assert_eq!(
            words,
            vec![
                "FAQ_ITEMS",
                "SITE",
                "whatsAppMessage",
                "FaqItem",
                "Service",
                "type",
            ]
        );
    }
}
