//! Quotes that close themselves in the input editor (SPEC 39). Everything
//! is worked out from the text of the cursor's line: nothing remembers which
//! quotes xlr8 inserted, so undo and paste cannot leave it out of step.

use crate::shell::profiles::ShellKind;

use super::InputEditor;

/// How the input editor treats quotes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuoteOptions {
    pub enabled: bool,
    pub shell: ShellKind,
}

impl QuoteOptions {
    fn powershell(self) -> bool {
        matches!(self.shell, ShellKind::Pwsh | ShellKind::PowerShell)
    }

    /// Character that escapes a quote.
    fn escape(self) -> char {
        if self.powershell() { '`' } else { '\\' }
    }
}

/// Where a line scan ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct LineState {
    /// Quote of the string left open.
    open: Option<char>,
    /// The last character escapes the next one.
    escaped: bool,
    /// The empty string that touches `at` (its two quotes), if any.
    empty: Option<usize>,
}

/// Scans `line`, looking for an empty string whose quotes start at one of
/// `starts`.
fn scan(line: &str, opts: QuoteOptions, starts: &[usize]) -> LineState {
    let mut state = LineState::default();
    let mut opened_at = 0;
    for (i, c) in line.char_indices() {
        if std::mem::take(&mut state.escaped) {
            continue;
        }
        match state.open {
            // Single quotes take everything literally.
            _ if c == opts.escape() && state.open != Some('\'') => state.escaped = true,
            Some(q) if c == q => {
                if i == opened_at + 1 && starts.contains(&opened_at) {
                    state.empty = Some(opened_at);
                }
                state.open = None;
            }
            None if c == '"' || c == '\'' => {
                state.open = Some(c);
                opened_at = i;
            }
            _ => {}
        }
    }
    state
}

impl InputEditor {
    /// Text of the cursor's line and where it starts.
    fn cursor_line(&self) -> (&str, usize) {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i);
        (&self.text[start..end], start)
    }

    /// Text typed on the keyboard: a quote closes itself, steps over the
    /// closing one or wraps the selection. Everything else is inserted.
    pub fn type_text(&mut self, text: &str, opts: QuoteOptions) {
        // Where the quotes are dead keys (US International), a quote and the
        // letter after it arrive together.
        let mut chars = text.chars();
        if let (Some('"' | '\''), Some(_)) = (chars.next(), chars.next()) {
            for c in text.chars() {
                self.type_text(c.encode_utf8(&mut [0; 4]), opts);
            }
            return;
        }
        let quote = match text {
            "\"" => '"',
            "'" => '\'',
            _ => return self.insert_str(text),
        };
        if !opts.enabled {
            return self.insert_str(text);
        }
        if let Some((start, end)) = self.selection_range() {
            self.push_undo();
            self.text.insert(end, quote);
            self.text.insert(start, quote);
            self.cursor += 1;
            self.anchor = self.anchor.map(|a| a + 1);
            self.edited();
            return;
        }
        let (line, start) = self.cursor_line();
        let (before, after) = line.split_at(self.cursor - start);
        let state = scan(before, opts, &[]);
        if state.open == Some(quote) && !state.escaped && after.starts_with(quote) {
            self.move_right(false);
        } else if state.open.is_none() && closes_itself(before, after, opts) {
            self.push_undo();
            self.text
                .insert_str(self.cursor, &format!("{quote}{quote}"));
            self.cursor += 1;
            self.edited();
        } else {
            self.insert_str(text);
        }
    }

    /// Backspace: an empty string next to the cursor goes with both quotes.
    pub fn backspace_with(&mut self, opts: QuoteOptions) -> bool {
        self.delete_empty_string(opts, [1, 2]) || self.backspace()
    }

    /// Delete: an empty string next to the cursor goes with both quotes.
    pub fn delete_forward_with(&mut self, opts: QuoteOptions) -> bool {
        self.delete_empty_string(opts, [1, 0]) || self.delete_forward()
    }

    /// Deletes the empty string that starts one of `back` bytes before the
    /// cursor.
    fn delete_empty_string(&mut self, opts: QuoteOptions, back: [usize; 2]) -> bool {
        if !opts.enabled || self.has_selection() {
            return false;
        }
        let (line, start) = self.cursor_line();
        let at = self.cursor - start;
        let starts = back.map(|b| at.checked_sub(b).unwrap_or(usize::MAX));
        let Some(empty) = scan(line, opts, &starts).empty.map(|i| start + i) else {
            return false;
        };
        self.push_undo();
        self.text.replace_range(empty..empty + 2, "");
        self.cursor = empty;
        self.anchor = None;
        self.edited();
        true
    }

    /// Cursor right before the closing quote of an open string, with nothing
    /// else after it: a suggestion for the text before it may replace it.
    pub fn closing_quote_ahead(&self) -> Option<char> {
        closing_quote_ahead(&self.text, self.cursor)
    }

    /// Accepts `accept`, a part or all of the suggestion `ghost`. The quote
    /// after the cursor goes when the suggestion brings its own.
    pub fn accept_ghost(&mut self, accept: &str, ghost: &str) {
        match self.closing_quote_ahead() {
            Some(q) if accept.len() == ghost.len() || accept.contains(q) => {
                self.replace_range(self.cursor..self.text.len(), accept);
            }
            _ => self.insert_str(accept),
        }
    }
}

/// See [`InputEditor::closing_quote_ahead`]. The shell does not matter: one
/// quote after the cursor and an odd number of them before.
pub fn closing_quote_ahead(text: &str, cursor: usize) -> Option<char> {
    let q = match text.get(cursor..)? {
        "\"" => '"',
        "'" => '\'',
        _ => return None,
    };
    let opts = QuoteOptions {
        enabled: true,
        shell: ShellKind::Other,
    };
    (scan(&text[..cursor], opts, &[]).open == Some(q)).then_some(q)
}

/// Whether a quote typed between `before` and `after`, outside a string,
/// brings its pair.
fn closes_itself(before: &str, after: &str, opts: QuoteOptions) -> bool {
    let joined = before.chars().next_back().is_some_and(|c| {
        c.is_alphanumeric() || c == '_' || c == '\\' || (c == '`' && opts.powershell())
    });
    let room = after.chars().next().is_none_or(|c| {
        c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | '|' | '&' | '>')
    });
    !joined && room
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [ShellKind; 6] = [
        ShellKind::Pwsh,
        ShellKind::PowerShell,
        ShellKind::Bash,
        ShellKind::Zsh,
        ShellKind::Fish,
        ShellKind::Other,
    ];

    fn on(shell: ShellKind) -> QuoteOptions {
        QuoteOptions {
            enabled: true,
            shell,
        }
    }

    const BASH: QuoteOptions = QuoteOptions {
        enabled: true,
        shell: ShellKind::Bash,
    };

    /// An editor with the cursor at the `|` of `marked`.
    fn at(marked: &str) -> InputEditor {
        let cursor = marked.find('|').expect("a cursor");
        let mut ed = InputEditor::new();
        ed.insert_str(&marked.replacen('|', "", 1));
        let (line, col) = ed.byte_to_line_col(cursor);
        ed.set_cursor_at_line_col(line, col, false);
        ed
    }

    /// Its text with a `|` at the cursor.
    fn marked(ed: &InputEditor) -> String {
        let mut text = ed.text().to_owned();
        text.insert(ed.cursor(), '|');
        text
    }

    fn typed(from: &str, keys: &str, opts: QuoteOptions) -> String {
        let mut ed = at(from);
        for c in keys.chars() {
            ed.type_text(c.encode_utf8(&mut [0; 4]), opts);
        }
        marked(&ed)
    }

    #[test]
    fn a_quote_closes_itself_and_the_same_one_steps_over() {
        for shell in ALL {
            assert_eq!(typed("|", "\"", on(shell)), "\"|\"");
            assert_eq!(typed("|", "'", on(shell)), "'|'");
            assert_eq!(typed("|", "\"\"", on(shell)), "\"\"|");
            assert_eq!(typed("|", "''", on(shell)), "''|");
            assert_eq!(typed("|", "\"a b\"", on(shell)), "\"a b\"|");
        }
        assert_eq!(typed("f(|)", "\"", BASH), "f(\"|\")");
        assert_eq!(typed("a=|", "'x' ", BASH), "a='x' |");
        // The other quote inside a string is text.
        assert_eq!(typed("|", "\"it's", BASH), "\"it's|\"");
        // Only the cursor's line counts.
        assert_eq!(typed("echo \"a\n|", "'", BASH), "echo \"a\n'|'");
    }

    #[test]
    fn a_quote_from_a_dead_key_closes_itself() {
        let mut ed = at("echo |");
        ed.type_text("\"h", BASH);
        assert_eq!(marked(&ed), "echo \"h|\"");
        ed.type_text("\"", BASH);
        assert_eq!(marked(&ed), "echo \"h\"|");
        ed.type_text("'s", BASH);
        assert_eq!(marked(&ed), "echo \"h\"'s|'");
    }

    #[test]
    fn a_quote_that_is_not_a_string_stays_alone() {
        for shell in ALL {
            assert_eq!(typed("|", "don't", on(shell)), "don't|");
            assert_eq!(typed("|", "\\\"", on(shell)), "\\\"|");
            // Closing by hand a string typed before.
            assert_eq!(typed("echo \"hello |", "\"", on(shell)), "echo \"hello \"|");
        }
        for shell in [ShellKind::Pwsh, ShellKind::PowerShell] {
            assert_eq!(typed("|", "`\"", on(shell)), "`\"|");
        }
        assert_eq!(typed("echo |", "`\"", BASH), "echo `\"|\"");
        // Right before a word.
        assert_eq!(typed("|word", "\"", BASH), "\"|word");
        // After an escape inside a string it is inserted.
        assert_eq!(typed("\"a\\|\"", "\"", BASH), "\"a\\\"|\"");
        // `\` ends a Windows path in PowerShell: the quote closes it.
        let pwsh = on(ShellKind::Pwsh);
        assert_eq!(typed("\"C:\\|\"", "\"", pwsh), "\"C:\\\"|");
    }

    #[test]
    fn a_quote_wraps_the_selection_and_keeps_it() {
        for backwards in [false, true] {
            let mut ed = InputEditor::new();
            ed.insert_str("echo hi there");
            let (from, to) = if backwards { (13, 5) } else { (5, 13) };
            ed.set_cursor_at_line_col(0, from, false);
            ed.set_cursor_at_line_col(0, to, true);
            ed.type_text("\"", BASH);
            assert_eq!(ed.text(), "echo \"hi there\"");
            assert_eq!(ed.selected_text(), Some("hi there"));
            assert_eq!(ed.cursor() < ed.anchor().expect("selection"), backwards);
            ed.type_text("'", BASH);
            assert_eq!(ed.text(), "echo \"'hi there'\"");
            assert!(ed.undo() && ed.undo());
            assert_eq!(ed.text(), "echo hi there");
            assert_eq!(ed.selected_text(), Some("hi there"));
        }
    }

    #[test]
    fn an_empty_string_goes_with_both_quotes() {
        for (from, back) in [
            ("a \"|\" b", true),
            ("a \"|\" b", false),
            ("a |\"\" b", false),
            ("a \"\"| b", true),
            ("a '|' b", true),
            ("a ''| b", true),
        ] {
            let mut ed = at(from);
            let done = if back {
                ed.backspace_with(BASH)
            } else {
                ed.delete_forward_with(BASH)
            };
            assert!(done);
            assert_eq!(marked(&ed), "a | b", "{from} {back}");
            assert!(ed.undo());
            assert_eq!(ed.text(), from.replacen('|', "", 1));
        }
    }

    #[test]
    fn only_the_chosen_quote_goes_when_there_is_text() {
        let back = |from: &str| {
            let mut ed = at(from);
            ed.backspace_with(BASH);
            marked(&ed)
        };
        let delete = |from: &str| {
            let mut ed = at(from);
            ed.delete_forward_with(BASH);
            marked(&ed)
        };
        assert_eq!(back("\"a\"|"), "\"a|");
        assert_eq!(back("\"|a\""), "|a\"");
        assert_eq!(delete("|\"a\""), "|a\"");
        assert_eq!(delete("\"a|\""), "\"a|");
        // The two in the middle belong to different strings.
        assert_eq!(back("\"a\"|\"b\""), "\"a|\"b\"");
        assert_eq!(delete("\"a\"|\"b\""), "\"a\"|b\"");
        // Escaped, they are text.
        assert_eq!(back("\\\"\"|"), "\\\"|");
        // With a selection only the selection goes.
        let mut ed = at("|\"\"x");
        ed.set_cursor_at_line_col(0, 1, true);
        ed.backspace_with(BASH);
        assert_eq!(ed.text(), "\"x");
    }

    #[test]
    fn each_action_is_one_undo_step() {
        let mut ed = at("echo |");
        ed.type_text("\"", BASH);
        assert!(ed.undo());
        assert_eq!(marked(&ed), "echo |");
        assert!(ed.redo());
        assert_eq!(ed.text(), "echo \"\"");
    }

    #[test]
    fn paste_and_the_option_off_never_add_or_remove_quotes() {
        let mut ed = InputEditor::new();
        ed.paste("\"");
        assert_eq!(ed.text(), "\"");
        let off = QuoteOptions {
            enabled: false,
            ..BASH
        };
        assert_eq!(typed("|", "\"", off), "\"|");
        assert_eq!(typed("\"|\"", "\"", off), "\"\"|\"");
        let mut ed = at("\"|\"");
        assert!(ed.backspace_with(off));
        assert_eq!(ed.text(), "\"");
        let mut ed = at("|\"\"");
        assert!(ed.delete_forward_with(off));
        assert_eq!(ed.text(), "\"");
        let mut ed = at("|word");
        ed.move_end(true);
        ed.type_text("\"", off);
        assert_eq!(ed.text(), "\"");
    }

    #[test]
    fn a_suggestion_replaces_the_closing_quote() {
        let mut ed = at("git commit -m \"|\"");
        assert_eq!(ed.closing_quote_ahead(), Some('"'));
        ed.accept_ghost("fix it\"", "fix it\"");
        assert_eq!(marked(&ed), "git commit -m \"fix it\"|");
        // By words: the quote stays until the suggestion brings it.
        let mut ed = at("git commit -m \"|\"");
        ed.accept_ghost("fix", "fix it\"");
        assert_eq!(marked(&ed), "git commit -m \"fix|\"");
        ed.accept_ghost(" it\"", " it\" --amend");
        assert_eq!(marked(&ed), "git commit -m \"fix it\"|");
        // More text after the quote, or one that opens a string.
        assert_eq!(at("a \"|\" b").closing_quote_ahead(), None);
        assert_eq!(at("a |\"").closing_quote_ahead(), None);
    }
}
