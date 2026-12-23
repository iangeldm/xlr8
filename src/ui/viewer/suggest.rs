//! What the completion popup of the code editor offers at the cursor: the
//! server's symbols, snippets and the words of the file (SPEC 19, 26 and 40).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use crate::bench::SPEC26_MAX_COMPLETION_ITEMS;
use crate::files::code_buffer::{CodeBuffer, CursorPos, EditOptions};
use crate::files::complete::{
    AUTO_TRIGGER_MIN_PREFIX, CompletionSpot, EditorCompletionPopup, Joins, WordCandidate,
    complete_relative_import_paths, complete_words, single_char_snippet_trigger,
    snippet_candidates, word_around, word_before,
};
use crate::files::markup::{MarkupContext, Window};
use crate::files::markup_data;
use crate::files::snippets::{SnippetIndex, language_id_for_path};
use crate::lsp::completion::{
    already_imported, filter_and_rank_local, import_fix_candidates, merge_completion_candidates,
    to_buffer_edits,
};
use crate::lsp::protocol::{CodeActionItem, CompletionEntry};

use super::FileView;

/// How long accepting waits for the `import` of a symbol.
const IMPORT_WAIT: Duration = Duration::from_millis(500);

pub struct SuggestOptions<'a> {
    pub snippets: &'a SnippetIndex,
    /// Offer the words of the file.
    pub words: bool,
    /// Asked with `Ctrl+Space`: the whole word under the cursor counts.
    pub asked: bool,
}

/// The text a popup completes, and what the markup table has for it.
struct Here {
    spot: CompletionSpot,
    markup: Vec<WordCandidate>,
    /// Letters typed before the popup opens by itself.
    min_typed: usize,
}

/// A row of the server's list whose details were asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Resolving {
    request_id: u64,
    list: u64,
    entry: usize,
}

/// A symbol accepted while its `import` is on its way.
#[derive(Debug)]
struct WaitingAccept {
    request_id: u64,
    candidate: WordCandidate,
    spot: CompletionSpot,
    until: Instant,
}

/// The `import` of a symbol that went in without it.
#[derive(Debug)]
struct LateImport {
    request_id: u64,
    name: String,
    source: String,
    /// The lines above the symbol and their hash: where the server puts it.
    lines_above: usize,
    above: u64,
}

/// What the popup waits for from the server.
#[derive(Debug, Default)]
pub struct CompletionWaits {
    resolving: Vec<Resolving>,
    accept: Option<WaitingAccept>,
    late: Option<LateImport>,
}

/// What accepting a row did.
#[derive(Debug, PartialEq)]
pub enum Accepted {
    /// The text changed from this line on.
    Edited(usize),
    /// Its `import` has to come first.
    Waits,
    Nothing,
}

impl FileView {
    /// The text a popup completes: what is typed before the cursor, or the
    /// whole word around it.
    pub fn completion_spot(&self, whole_word: bool) -> Option<CompletionSpot> {
        self.completion_here(whole_word).map(|here| here.spot)
    }

    fn completion_here(&self, whole_word: bool) -> Option<Here> {
        let buf = self.buffer.as_ref()?;
        let line = buf.cursor.line;
        let text = buf.line(line);
        let col = buf.cursor.byte_col.min(text.len());
        let before = text.get(..col)?;
        let window = Window::before(&buf.lines, buf.cursor, &self.path);
        let context = window
            .as_ref()
            .map_or(MarkupContext::Code, |w| w.place().context);
        let word = |joins| {
            let span = if whole_word {
                word_around(text, col, joins)
            } else {
                word_before(text, col, joins).map(|(start, _)| (start, col))
            };
            span.unwrap_or((col, col))
        };
        let is_edge = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | '>');
        let (start, end) = match context {
            MarkupContext::TagName { .. } | MarkupContext::AttrName { .. } => {
                word(Joins::DashesAndColons)
            }
            // Each of the words of the value.
            MarkupContext::AttrValue { .. } => {
                let start = before.rfind(is_edge).map_or(0, |at| {
                    at + before[at..].chars().next().map_or(1, char::len_utf8)
                });
                let more = text[col..].find(is_edge).unwrap_or(text.len() - col);
                (start, if whole_word { col + more } else { col })
            }
            _ => word(Joins::at(before, language_id_for_path(&self.path))),
        };
        let spot = CompletionSpot { line, start, end };

        // An element by its name goes where a tag would, not amid prose.
        let after_tag = text[..start].trim_end();
        let is_place = context != MarkupContext::Text
            || (start < end && (after_tag.is_empty() || after_tag.ends_with(['>', '}'])));
        let markup = window
            .as_ref()
            .filter(|_| is_place)
            .map_or_else(Vec::new, |w| {
                markup_data::candidates(
                    w.dialect(),
                    context,
                    &text[start..end],
                    text[end..].starts_with('='),
                )
            });
        let min_typed = match context {
            MarkupContext::AttrValue { .. } if !markup.is_empty() => 0,
            MarkupContext::TagName { closing: false } => 1,
            _ => AUTO_TRIGGER_MIN_PREFIX,
        };
        Some(Here {
            spot,
            markup,
            min_typed,
        })
    }

    /// Offers what xlr8 knows by itself, at once: import paths, snippets,
    /// markup and words. Returns what is completed and whether enough is typed
    /// to ask the server too.
    pub fn suggest_local(&mut self, opts: &SuggestOptions) -> Option<(CompletionSpot, bool)> {
        let Some(here) = self.completion_here(opts.asked) else {
            self.completion = None;
            return None;
        };
        let spot = here.spot;
        let text = &self.line_str(here.spot.line)[here.spot.start..here.spot.end];
        let enough = opts.asked || text.chars().count() >= here.min_typed;
        let popup = self.local_popup(here, enough, opts);
        self.show_completion(popup, true);
        Some((spot, enough))
    }

    fn local_popup(
        &self,
        here: Here,
        enough: bool,
        opts: &SuggestOptions,
    ) -> Option<EditorCompletionPopup> {
        let buf = self.buffer.as_ref()?;
        let spot = here.spot;
        let text = buf.line(spot.line);
        let lang = language_id_for_path(&self.path);
        let paths = complete_relative_import_paths(text, spot.end, &self.path);
        let (start, candidates) = if let Some(paths) = paths {
            paths
        } else if text[..spot.end].ends_with('.') {
            // Never noise right after a member access.
            return None;
        } else if let Some((start, trigger)) =
            single_char_snippet_trigger(text, spot.end, lang, opts.snippets)
        {
            (start, snippet_candidates(opts.snippets, lang, trigger))
        } else if enough {
            let prefix = &text[spot.start..spot.end];
            let words = if opts.words || opts.asked {
                complete_words(buf, spot)
            } else {
                Vec::new()
            };
            let snippets = snippet_candidates(opts.snippets, lang, prefix);
            let rows = merge_completion_candidates(
                prefix,
                snippets,
                Vec::new(),
                here.markup,
                words,
                SPEC26_MAX_COMPLETION_ITEMS,
            );
            (spot.start, rows)
        } else {
            return None;
        };
        Some(EditorCompletionPopup {
            prefix_start_byte: start,
            prefix_end_byte: spot.end,
            line: spot.line,
            candidates,
            selected: 0,
        })
    }

    /// Whether the server's last list still serves what is typed.
    pub fn completion_is_cached(&self) -> bool {
        let (Some(sess), Some(buf)) = (&self.lsp_completion, &self.buffer) else {
            return false;
        };
        !sess.is_incomplete
            && !sess.items.is_empty()
            && sess.line == buf.cursor.line
            && buf.cursor.byte_col >= sess.prefix_start_byte
    }

    /// Offers the server's last list with xlr8's own candidates.
    pub fn suggest_with_server(&mut self, opts: &SuggestOptions, keep_selected: bool) {
        let popup = self.server_popup(opts);
        self.show_completion(popup, keep_selected);
    }

    fn server_popup(&self, opts: &SuggestOptions) -> Option<EditorCompletionPopup> {
        let buf = self.buffer.as_ref()?;
        let sess = self.lsp_completion.as_ref()?;
        let here = self.completion_here(sess.whole_word_end.is_some());
        let line = buf.cursor.line;
        let text = buf.line(line);
        let end = sess.whole_word_end.unwrap_or(buf.cursor.byte_col);
        let prefix = text.get(sess.prefix_start_byte..end)?;
        let lang = language_id_for_path(&self.path);

        let fixes = &sess.import_fixes;
        let mut server = filter_and_rank_local(&sess.items, prefix, SPEC26_MAX_COMPLETION_ITEMS);
        server.retain(|c| {
            !fixes
                .iter()
                .any(|f| f.word == c.word && f.source == c.source)
        });
        let after_dot = text[..end].trim_end().ends_with('.');
        let words = if (opts.words || opts.asked) && !after_dot {
            let start = sess.prefix_start_byte;
            complete_words(buf, CompletionSpot { line, start, end })
        } else {
            Vec::new()
        };
        let snippets: Vec<WordCandidate> = snippet_candidates(opts.snippets, lang, prefix);
        let mut candidates = fixes.clone();
        candidates.extend(merge_completion_candidates(
            prefix,
            snippets,
            server,
            here.filter(|h| h.spot.start == sess.prefix_start_byte)
                .map_or_else(Vec::new, |h| h.markup),
            words,
            SPEC26_MAX_COMPLETION_ITEMS,
        ));
        candidates.truncate(SPEC26_MAX_COMPLETION_ITEMS);
        Some(EditorCompletionPopup {
            prefix_start_byte: sess.prefix_start_byte,
            prefix_end_byte: end,
            line,
            candidates,
            selected: 0,
        })
    }

    fn show_completion(&mut self, popup: Option<EditorCompletionPopup>, keep_selected: bool) {
        let before = self.completion.take().filter(|_| keep_selected);
        self.completion = popup.filter(|p| !p.candidates.is_empty()).map(|mut p| {
            p.selected = before
                .as_ref()
                .and_then(EditorCompletionPopup::selected_word)
                .and_then(|word| p.candidates.iter().position(|c| c.word == word))
                .unwrap_or(0);
            p
        });
    }

    /// Whether the word under the cursor has a problem the server told about.
    pub fn word_has_problem(&self) -> Option<CompletionSpot> {
        let spot = self.completion_spot(true).filter(|s| s.start < s.end)?;
        let text = self.line_str(spot.line);
        let column = |byte: usize| text[..byte].chars().count() as u32;
        let (start, end) = (column(spot.start), column(spot.end));
        let line = spot.line as u32;
        self.lsp_diagnostics
            .iter()
            .any(|d| {
                (d.start_line, d.start_col) < (line, end) && (line, start) < (d.end_line, d.end_col)
            })
            .then_some(spot)
    }

    /// The server's Quick Fixes for the word under the cursor: the ones that
    /// import it go first in the popup.
    pub fn add_import_fixes(&mut self, actions: &[CodeActionItem], opts: &SuggestOptions) {
        let Some(spot) = self.completion_spot(true) else {
            return;
        };
        let word = self.line_str(spot.line)[spot.start..spot.end].to_owned();
        let Some(sess) = self.lsp_completion.as_mut() else {
            return;
        };
        sess.import_fixes = import_fix_candidates(&word, actions);
        if !sess.import_fixes.is_empty() {
            self.suggest_with_server(opts, false);
        }
    }

    /// The selected row, if the server has more to say about it and was not
    /// asked yet.
    pub fn selected_to_resolve(&mut self, request_id: u64) -> Option<serde_json::Value> {
        let popup = self.completion.as_ref()?;
        let selected = popup.candidates.get(popup.selected)?;
        if selected.documentation.is_some() && selected.source.is_none() {
            return None;
        }
        let payload = selected.resolve_payload.clone()?;
        let entry = selected.entry?;
        self.start_resolving(request_id, entry).then_some(payload)
    }

    /// Notes that `entry` of the server's list is asked for with `request_id`;
    /// `false` if it already was.
    fn start_resolving(&mut self, request_id: u64, entry: usize) -> bool {
        let Some(list) = self.lsp_completion.as_ref().map(|s| s.request_id) else {
            return false;
        };
        let resolving = &mut self.completion_waits.resolving;
        resolving.retain(|r| r.list == list);
        let is_new = !resolving.iter().any(|r| r.entry == entry);
        if is_new {
            resolving.push(Resolving {
                request_id,
                list,
                entry,
            });
        }
        is_new
    }

    /// Accepts row `index`. `Accepted::Waits` comes with what to ask the
    /// server as `request_id`, unless it was asked already.
    pub fn accept_completion(
        &mut self,
        index: usize,
        opts: EditOptions,
        request_id: u64,
        now: Instant,
    ) -> (Accepted, Option<serde_json::Value>) {
        let Some(popup) = self.completion.take() else {
            return (Accepted::Nothing, None);
        };
        let Some(candidate) = popup.candidates.get(index).cloned() else {
            return (Accepted::Nothing, None);
        };
        let cursor = self.buffer.as_ref().map_or(0, |b| b.cursor.byte_col);
        let spot = CompletionSpot {
            line: popup.line,
            start: popup.prefix_start_byte,
            end: popup.prefix_end_byte.max(cursor),
        };
        if candidate.source.is_some()
            && candidate.additional_edits.is_empty()
            && let Some(entry) = candidate.entry
            && let Some(payload) = candidate.resolve_payload.clone()
        {
            let ask = self.start_resolving(request_id, entry).then_some(payload);
            let asked = self.completion_waits.resolving.iter();
            if let Some(asked) = asked.rev().find(|r| r.entry == entry) {
                self.completion_waits.accept = Some(WaitingAccept {
                    request_id: asked.request_id,
                    candidate,
                    spot,
                    until: now + IMPORT_WAIT,
                });
                return (Accepted::Waits, ask);
            }
        }
        (self.insert_candidate(&candidate, spot, opts), None)
    }

    /// When the accepted symbol goes in without its `import`.
    pub fn accept_deadline(&self) -> Option<Instant> {
        self.completion_waits.accept.as_ref().map(|a| a.until)
    }

    /// Puts in the symbol that was waiting for its `import`, which will come
    /// as a step of its own.
    pub fn accept_without_import(&mut self, opts: EditOptions) -> Accepted {
        let Some(waiting) = self.completion_waits.accept.take() else {
            return Accepted::Nothing;
        };
        let accepted = self.insert_candidate(&waiting.candidate, waiting.spot, opts);
        if let Some(buf) = &self.buffer {
            let lines_above = waiting.spot.line.min(buf.line_count());
            self.completion_waits.late = Some(LateImport {
                request_id: waiting.request_id,
                name: waiting.candidate.word,
                source: waiting.candidate.source.unwrap_or_default(),
                lines_above,
                above: hash_lines(buf, lines_above),
            });
        }
        accepted
    }

    /// The rest of a row of the list arrived.
    pub fn completion_resolved(
        &mut self,
        request_id: u64,
        entry: CompletionEntry,
        opts: EditOptions,
    ) -> Accepted {
        if let Some(late) = self
            .completion_waits
            .late
            .take_if(|l| l.request_id == request_id)
        {
            return self.add_late_import(&late, &entry);
        }
        let accepted = self
            .completion_waits
            .accept
            .take_if(|a| a.request_id == request_id)
            .map_or(Accepted::Nothing, |mut waiting| {
                waiting.candidate.additional_edits = entry.additional_edits.clone();
                self.insert_candidate(&waiting.candidate, waiting.spot, opts)
            });
        let resolving = &mut self.completion_waits.resolving;
        let Some(at) = resolving.iter().position(|r| r.request_id == request_id) else {
            return accepted;
        };
        let asked = resolving[at];
        if let Some(sess) = self
            .lsp_completion
            .as_mut()
            .filter(|s| s.request_id == asked.list)
            && let Some(item) = sess.items.get_mut(asked.entry)
        {
            item.detail = entry.detail.or(item.detail.take());
            item.documentation = entry.documentation.or(item.documentation.take());
            item.additional_edits = entry.additional_edits;
            item.resolve_payload = None;
            if let Some(row) = self
                .completion
                .iter_mut()
                .flat_map(|p| &mut p.candidates)
                .find(|c| c.entry == Some(asked.entry))
            {
                row.detail.clone_from(&item.detail);
                row.documentation.clone_from(&item.documentation);
                row.additional_edits.clone_from(&item.additional_edits);
                row.resolve_payload = None;
            }
        }
        accepted
    }

    fn insert_candidate(
        &mut self,
        candidate: &WordCandidate,
        spot: CompletionSpot,
        opts: EditOptions,
    ) -> Accepted {
        let Some(buf) = self.buffer.as_mut() else {
            return Accepted::Nothing;
        };
        self.lsp_completion = None;
        self.snippet_session = None;
        let start = buf.clamp_pos(CursorPos::new(spot.line, spot.start));
        let end = buf.clamp_pos(CursorPos::new(spot.line, spot.end));
        let source = candidate.source.as_deref().unwrap_or_default();
        let mut with = if already_imported(buf, &candidate.word, source) {
            Vec::new()
        } else {
            to_buffer_edits(buf, &candidate.additional_edits)
        };
        // An `import` goes elsewhere; anything over the name would break it.
        with.retain(|(a, b, _)| *b <= start || *a >= end);
        let from = with.iter().map(|(a, _, _)| a.line).min();
        let from = from.map_or(start.line, |line| line.min(start.line));
        let text = candidate.insert_text.as_deref().unwrap_or(&candidate.word);
        if candidate.is_snippet {
            self.snippet_session = buf.expand_snippet(start, end, text, opts, with);
            return Accepted::Edited(from);
        }
        if buf.cursor >= start && buf.cursor <= end {
            buf.cursor = end;
        }
        buf.anchor = None;
        with.push((start, end, text.to_owned()));
        match buf.apply_edits_atomic(with) {
            Some(_) => Accepted::Edited(from),
            None => Accepted::Nothing,
        }
    }

    fn add_late_import(&mut self, late: &LateImport, entry: &CompletionEntry) -> Accepted {
        let Some(buf) = self.buffer.as_mut() else {
            return Accepted::Nothing;
        };
        let edits = to_buffer_edits(buf, &entry.additional_edits);
        // Its place holds only while the text above is the one the server saw.
        let applies = late.lines_above <= buf.line_count()
            && hash_lines(buf, late.lines_above) == late.above
            && edits
                .iter()
                .all(|(_, end, _)| *end <= CursorPos::new(late.lines_above, 0));
        if !applies || already_imported(buf, &late.name, &late.source) {
            return Accepted::Nothing;
        }
        let from = edits.iter().map(|(a, _, _)| a.line).min().unwrap_or(0);
        self.snippet_session = None;
        match buf.apply_edits_atomic(edits) {
            Some(_) => Accepted::Edited(from),
            None => Accepted::Nothing,
        }
    }
}

fn hash_lines(buf: &CodeBuffer, count: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    buf.lines[..count].hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::lsp::completion::LspCompletionSession;
    use crate::lsp::protocol::parse_completion_item;

    const OPTS: EditOptions = EditOptions {
        tab_size: 2,
        insert_spaces: true,
        auto_close_brackets: true,
    };
    const FILE: &str = "import { a } from \"@/libs/a\";\n\nconst b = copyToClipboard;";

    /// A view of `text` with the cursor at `line` and `col`.
    fn view(text: &str, line: usize, col: usize) -> FileView {
        let mut view = FileView::new(PathBuf::from("/x/a.ts"), "a.ts".into(), 1);
        let mut buf = CodeBuffer::from_str_with_meta(text, None);
        buf.cursor = CursorPos::new(line, col);
        view.buffer = Some(buf);
        view
    }

    fn text(view: &FileView) -> String {
        view.buffer.as_ref().unwrap().lines.join("\n")
    }

    fn undo(view: &mut FileView) {
        view.buffer.as_mut().unwrap().undo().expect("a step");
    }

    fn item(source: &str) -> serde_json::Value {
        json!({
            "label": "copyToClipboard",
            "sortText": "\u{ffff}16",
            "labelDetails": { "description": source },
        })
    }

    /// The item once resolved: a line at the top of the file.
    fn resolved(source: &str) -> CompletionEntry {
        let mut item = item(source);
        item["additionalTextEdits"] = json!([{
            "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 0 } },
            "newText": format!("import {{ copyToClipboard }} from \"{source}\";\n"),
        }]);
        parse_completion_item(&item).unwrap()
    }

    /// Opens the popup as `Ctrl+Space` does, the server answering `items`.
    fn ask(view: &mut FileView, items: Vec<CompletionEntry>) {
        let spot = view.completion_spot(true).unwrap();
        view.lsp_completion = Some(LspCompletionSession {
            request_id: 1,
            doc_version: 0,
            line: spot.line,
            prefix_start_byte: spot.start,
            whole_word_end: Some(spot.end),
            is_incomplete: false,
            items,
            import_fixes: Vec::new(),
        });
        view.suggest_with_server(&options(&SnippetIndex::default()), false);
    }

    fn options(snippets: &SnippetIndex) -> SuggestOptions<'_> {
        SuggestOptions {
            snippets,
            words: true,
            asked: true,
        }
    }

    fn sources(view: &FileView) -> Vec<Option<&str>> {
        let popup = view.completion.as_ref().expect("a popup");
        popup
            .candidates
            .iter()
            .map(|c| c.source.as_deref())
            .collect()
    }

    fn two_modules() -> Vec<CompletionEntry> {
        ["@/libs/clipboard", "@/libs/legacy"]
            .iter()
            .map(|s| parse_completion_item(&item(s)).unwrap())
            .collect()
    }

    #[test]
    fn each_module_with_the_name_imports_from_its_own() {
        for (row, source) in ["@/libs/clipboard", "@/libs/legacy"].iter().enumerate() {
            // At the start, inside and at the end of the word.
            for col in [10, 14, 25] {
                let mut v = view(FILE, 2, col);
                ask(&mut v, two_modules());
                assert_eq!(
                    sources(&v),
                    [Some("@/libs/clipboard"), Some("@/libs/legacy")]
                );
                let now = Instant::now();
                let (accepted, payload) = v.accept_completion(row, OPTS, 7, now);
                assert!(accepted == Accepted::Waits && payload.is_some());
                assert_eq!(text(&v), FILE, "nothing yet");
                assert_eq!(
                    v.completion_resolved(7, resolved(source), OPTS),
                    Accepted::Edited(1)
                );
                assert_eq!(
                    text(&v),
                    FILE.replace(
                        "\n\n",
                        &format!("\nimport {{ copyToClipboard }} from \"{source}\";\n\n")
                    )
                );
                assert_eq!(v.buffer.as_ref().unwrap().cursor, CursorPos::new(3, 25));
                undo(&mut v);
                assert_eq!(text(&v), FILE, "one step");
            }
        }
    }

    #[test]
    fn a_name_joins_the_import_of_its_module() {
        let mut v = view(FILE, 2, 25);
        let mut entry = resolved("@/libs/a");
        entry.additional_edits[0].range.start.line = 0;
        entry.additional_edits[0].range.start.character = 9;
        entry.additional_edits[0].range.end = entry.additional_edits[0].range.start;
        entry.additional_edits[0].new_text = "copyToClipboard, ".to_owned();
        ask(&mut v, vec![entry]);
        assert_eq!(
            v.accept_completion(0, OPTS, 7, Instant::now()),
            (Accepted::Edited(0), None)
        );
        assert!(text(&v).starts_with("import { copyToClipboard, a } from \"@/libs/a\";\n"));
        assert!(text(&v).ends_with("= copyToClipboard;"));
    }

    #[test]
    fn a_late_import_is_a_step_of_its_own_and_leaves_the_cursor_in_its_text() {
        let mut v = view(FILE, 2, 25);
        ask(&mut v, two_modules());
        let now = Instant::now();
        v.accept_completion(0, OPTS, 7, now);
        assert_eq!(v.accept_deadline(), Some(now + Duration::from_millis(500)));
        assert_eq!(v.accept_without_import(OPTS), Accepted::Edited(2));
        assert_eq!(v.accept_deadline(), None);
        // Goes on typing.
        let buf = v.buffer.as_mut().unwrap();
        buf.type_char('(', OPTS);
        let typed = text(&v);
        assert_eq!(
            v.completion_resolved(7, resolved("@/libs/clipboard"), OPTS),
            Accepted::Edited(1)
        );
        assert_eq!(v.buffer.as_ref().unwrap().cursor, CursorPos::new(3, 26));
        assert_eq!(text(&v).matches("import ").count(), 2);
        undo(&mut v);
        assert_eq!(text(&v), typed);
    }

    #[test]
    fn a_late_import_is_dropped_once_the_text_above_changed() {
        let mut v = view(FILE, 2, 25);
        ask(&mut v, two_modules());
        v.accept_completion(0, OPTS, 7, Instant::now());
        v.accept_without_import(OPTS);
        let buf = v.buffer.as_mut().unwrap();
        buf.cursor = CursorPos::new(0, 0);
        buf.type_char(' ', OPTS);
        let typed = text(&v);
        let late = v.completion_resolved(7, resolved("@/libs/clipboard"), OPTS);
        assert_eq!((late, text(&v)), (Accepted::Nothing, typed));
    }

    #[test]
    fn lorem_is_one_step_and_the_users_own_wins() {
        let index = |enabled, user: &str| {
            let user = serde_json::from_str(user).expect("snippets");
            SnippetIndex::build(enabled, &user)
        };
        let popup = |v: &mut FileView, snippets: &SnippetIndex| {
            v.suggest_local(&SuggestOptions {
                snippets,
                words: true,
                asked: false,
            });
        };
        let mut v = view("<p>lorem10", 0, 10);
        popup(&mut v, &index(true, "{}"));
        let row = v.completion.as_ref().unwrap().candidates[0].clone();
        assert_eq!((row.word.as_str(), row.badge), ("lorem10", "Snip"));
        let words = row.documentation.expect("its text");
        assert_eq!(words.split(' ').count(), 10);
        v.accept_completion(0, OPTS, 7, Instant::now());
        assert_eq!(text(&v), format!("<p>{words}"));
        undo(&mut v);
        assert_eq!(text(&v), "<p>lorem10");

        for typed in ["lorem0", "lorem1001"] {
            let mut v = view(typed, 0, typed.len());
            popup(&mut v, &index(true, "{}"));
            assert!(v.completion.is_none(), "{typed}");
        }
        let mut v = view("lorem", 0, 5);
        popup(&mut v, &index(false, "{}"));
        assert!(v.completion.is_none());
        let own = r#"{ "*": [{ "prefix": "lorem", "body": "mine" }] }"#;
        popup(&mut v, &index(true, own));
        let rows = &v.completion.as_ref().unwrap().candidates;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].insert_text.as_deref(), Some("mine"));
    }

    /// The rows for the cursor at the `|` of `text`, with no server.
    fn rows(file: &str, source: &str) -> (FileView, Vec<String>) {
        let at = source.find('|').expect("a cursor");
        let line = source[..at].matches('\n').count();
        let col = source[..at].rsplit('\n').next().map_or(0, str::len);
        let mut v = view(&source.replacen('|', "", 1), line, col);
        v.path = PathBuf::from(file);
        v.suggest_local(&SuggestOptions {
            snippets: &SnippetIndex::default(),
            words: false,
            asked: false,
        });
        let rows = v.completion.iter().flat_map(|p| &p.candidates);
        let rows = rows.map(|c| c.word.clone()).collect();
        (v, rows)
    }

    #[test]
    fn markup_is_completed_without_a_server() {
        let of = |file: &str, text: &str| rows(file, text).1;
        assert_eq!(of("a.html", "<div\n  cla|"), ["class"]);
        assert_eq!(of("a.astro", "<div cla|>"), ["class", "class:list"]);
        assert_eq!(of("a.astro", "<div\n  class:l|"), ["class:list"]);
        assert_eq!(of("a.tsx", "return <div cla|>"), ["className"]);
        assert_eq!(of("a.jsx", "return <div oncl|>"), ["onClick", "onClose"]);
        assert_eq!(of("a.html", "<div oncl|>"), ["onclick", "onclose"]);
        assert_eq!(of("a.html", "<input type=\"|\">")[..2], ["text", "email"]);
        assert_eq!(of("a.html", "<a rel=\"noopener nor|\">"), ["noreferrer"]);
        // Code, prose and components have none.
        for (file, text) in [
            ("a.tsx", "const h1|"),
            ("a.ts", "<div cla|"),
            ("a.astro", "---\nh1|"),
            ("a.html", "<style>h1|"),
            ("a.html", "<p>the ma|"),
            ("a.tsx", "return <Card cla|"),
            ("a.html", "<div |"),
        ] {
            assert!(of(file, text).is_empty(), "{file}: {text}");
        }
    }

    #[test]
    fn an_element_by_its_name_leaves_the_cursor_inside() {
        for (file, before, after) in [
            ("a.html", "h1|", "<h1></h1>"),
            (
                "a.astro",
                "<main>\n  h1|\n</main>",
                "<main>\n  <h1></h1>\n</main>",
            ),
            ("a.tsx", "return <p>h1|</p>", "return <p><h1></h1></p>"),
            ("a.tsx", "return <p>br|</p>", "return <p><br /></p>"),
        ] {
            let (mut v, _) = rows(file, before);
            v.accept_completion(0, OPTS, 7, Instant::now());
            assert_eq!(text(&v), after);
            if after.contains("h1") {
                let cursor = v.buffer.as_ref().unwrap().cursor;
                assert!(v.line_str(cursor.line)[cursor.byte_col..].starts_with("</h1>"));
            }
            undo(&mut v);
            assert_eq!(text(&v), before.replace('|', ""));
        }
    }

    #[test]
    fn the_servers_row_wins_over_the_table() {
        let (mut v, _) = rows("a.tsx", "return <button oncl|>");
        let item = json!({
            "label": "onClick?", "insertText": "onClick", "filterText": "onClick", "kind": 5,
            "detail": "(property) React.DOMAttributes<HTMLButtonElement>.onClick?: \
                       React.MouseEventHandler<HTMLButtonElement> | undefined",
        });
        ask(&mut v, vec![parse_completion_item(&item).unwrap()]);
        let rows = &v.completion.as_ref().unwrap().candidates;
        let names: Vec<_> = rows.iter().map(|c| c.word.as_str()).collect();
        assert_eq!(names, ["onClick?", "onClose"]);
        assert_eq!(
            rows[0].aside(),
            Some("MouseEventHandler<HTMLButtonElement>")
        );
        assert_eq!(rows[1].aside(), Some("ReactEventHandler"));
        v.accept_completion(0, OPTS, 7, Instant::now());
        assert_eq!(text(&v), "return <button onClick={}>");
        assert_eq!(v.buffer.as_ref().unwrap().cursor.byte_col, 24);
    }

    #[test]
    fn what_is_imported_is_not_imported_again() {
        let file = "import { copyToClipboard } from '@/libs/clipboard';\n\ncopyTo";
        let mut v = view(file, 2, 6);
        ask(&mut v, vec![resolved("@/libs/clipboard")]);
        v.accept_completion(0, OPTS, 7, Instant::now());
        assert_eq!(text(&v), file.replace("\ncopyTo", "\ncopyToClipboard"));
    }

    #[test]
    fn a_snippet_brings_its_import_in_the_same_step() {
        let mut v = view(FILE, 2, 25);
        let mut entry = resolved("@/libs/clipboard");
        entry.is_snippet = true;
        entry.insert_text = "copyToClipboard(${1:text})$0".to_owned();
        ask(&mut v, vec![entry]);
        v.accept_completion(0, OPTS, 7, Instant::now());
        assert!(text(&v).ends_with("\nconst b = copyToClipboard(text);"));
        assert_eq!(text(&v).matches("import ").count(), 2);
        let buf = v.buffer.as_ref().unwrap();
        assert_eq!(
            buf.selection(),
            Some((CursorPos::new(3, 26), CursorPos::new(3, 30)))
        );
        undo(&mut v);
        assert_eq!(text(&v), FILE);
    }

    #[test]
    fn the_quick_fixes_that_import_go_first_and_only_once() {
        let mut v = view(FILE, 2, 12);
        assert_eq!(v.word_has_problem(), None);
        v.lsp_diagnostics = vec![crate::lint::Diagnostic {
            severity: crate::lint::Severity::Error,
            start_line: 2,
            start_col: 10,
            end_line: 2,
            end_col: 25,
            message: "Cannot find name 'copyToClipboard'.".to_owned(),
            code: None,
            source: crate::lint::DiagnosticSource::Lsp("ts".to_owned()),
        }];
        assert!(v.word_has_problem().is_some());
        ask(&mut v, two_modules());
        let fix = |title: &str, source: &str| CodeActionItem {
            title: title.to_owned(),
            edits: resolved(source).additional_edits,
        };
        let actions = [
            fix("Add import from \"@/libs/legacy\"", "@/libs/legacy"),
            fix("Add missing function declaration 'copyToClipboard'", ""),
        ];
        v.add_import_fixes(&actions, &options(&SnippetIndex::default()));
        assert_eq!(
            sources(&v),
            [Some("@/libs/legacy"), Some("@/libs/clipboard")]
        );
        assert_eq!(
            v.accept_completion(0, OPTS, 7, Instant::now()).0,
            Accepted::Edited(1)
        );
        assert!(text(&v).contains("import { copyToClipboard } from \"@/libs/legacy\";"));
    }

    #[test]
    fn a_row_is_asked_for_once_and_keeps_what_came() {
        let mut v = view(FILE, 2, 25);
        ask(&mut v, two_modules());
        assert!(v.selected_to_resolve(7).is_some());
        assert_eq!(v.selected_to_resolve(8), None);
        let entry = resolved("@/libs/clipboard");
        assert_eq!(v.completion_resolved(7, entry, OPTS), Accepted::Nothing);
        // Also after the list is filtered again.
        v.suggest_with_server(&options(&SnippetIndex::default()), true);
        let (accepted, _) = v.accept_completion(0, OPTS, 9, Instant::now());
        assert_eq!(accepted, Accepted::Edited(1));
    }
}
