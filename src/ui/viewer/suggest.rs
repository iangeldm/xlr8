//! What the completion popup of the code editor offers at the cursor: the
//! server's symbols, snippets and the words of the file (SPEC 19, 26 and 40).

use crate::bench::SPEC26_MAX_COMPLETION_ITEMS;
use crate::files::complete::{
    AUTO_TRIGGER_MIN_PREFIX, EditorCompletionPopup, WordCandidate, complete_relative_import_paths,
    complete_with_snippets, complete_words, prefix_before_cursor, snippet_candidates, word_span,
};
use crate::files::snippets::{SnippetIndex, language_id_for_path};
use crate::lsp::completion::{filter_and_rank_local, merge_completion_candidates};

use super::FileView;

pub struct SuggestOptions<'a> {
    pub snippets: &'a SnippetIndex,
    /// Offer the words of the file.
    pub words: bool,
    /// Asked with `Ctrl+Space`: the whole word under the cursor counts.
    pub asked: bool,
}

/// What is being completed: `start..end` of `line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionSpot {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

impl FileView {
    /// The text a popup completes: what is typed before the cursor, or the
    /// whole word around it.
    pub fn completion_spot(&self, whole_word: bool) -> Option<CompletionSpot> {
        let buf = self.buffer.as_ref()?;
        let line = buf.cursor.line;
        let text = buf.line(line);
        let col = buf.cursor.byte_col.min(text.len());
        let lang = language_id_for_path(&self.path);
        let (start, end) = if whole_word {
            word_span(text, col, lang)
        } else {
            prefix_before_cursor(text, col, lang).map(|(start, _)| (start, col))
        }
        .unwrap_or((col, col));
        Some(CompletionSpot { line, start, end })
    }

    /// Offers what xlr8 knows by itself, at once: import paths, snippets and
    /// words.
    pub fn suggest_local(&mut self, opts: &SuggestOptions) {
        let popup = self.local_popup(opts);
        self.show_completion(popup, true);
    }

    fn local_popup(&self, opts: &SuggestOptions) -> Option<EditorCompletionPopup> {
        let buf = self.buffer.as_ref()?;
        let spot = self.completion_spot(opts.asked)?;
        let text = buf.line(spot.line);
        let (start, candidates) = complete_relative_import_paths(text, spot.end, &self.path)
            .or_else(|| {
                // Never noise right after a member access.
                if text[..spot.end].ends_with('.') {
                    return None;
                }
                complete_with_snippets(
                    buf,
                    spot.line,
                    spot.end,
                    !opts.asked,
                    language_id_for_path(&self.path),
                    opts.snippets,
                    opts.words || opts.asked,
                )
            })?;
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
        let line = buf.cursor.line;
        let text = buf.line(line);
        let end = sess.whole_word_end.unwrap_or(buf.cursor.byte_col);
        let prefix = text.get(sess.prefix_start_byte..end)?;
        let lang = language_id_for_path(&self.path);

        let server = filter_and_rank_local(&sess.items, prefix, SPEC26_MAX_COMPLETION_ITEMS);
        let after_dot = text[..end].trim_end().ends_with('.');
        let words = if (opts.words || opts.asked) && !after_dot {
            complete_words(buf, line, end, false, lang).map_or_else(Vec::new, |(_, words)| words)
        } else {
            Vec::new()
        };
        let snippets: Vec<WordCandidate> = snippet_candidates(opts.snippets, lang, prefix);
        let candidates =
            merge_completion_candidates(snippets, server, words, SPEC26_MAX_COMPLETION_ITEMS);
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

    /// Whether enough is typed to ask the server without a key.
    pub fn asks_server_while_typing(&self) -> bool {
        self.completion_spot(false).is_some_and(|spot| {
            self.line_str(spot.line)[spot.start..spot.end]
                .chars()
                .count()
                >= AUTO_TRIGGER_MIN_PREFIX
        })
    }
}
