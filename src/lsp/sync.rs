//! Incremental LSP document synchronization helpers (`TextDocumentSyncKind::Incremental`,
//! SPEC 26).

use super::protocol::{LspPosition, LspRange, TextDocumentContentChangeEvent};
use super::utf16::byte_col_to_utf16;

/// Converts a line-range splice in [`crate::files::code_buffer::CodeBuffer`]
/// (`old_lines` starting at `start_line`, when the buffer previously had
/// `old_total_lines` lines, replaced by `new_lines`) into an exact LSP
/// incremental [`TextDocumentContentChangeEvent`].
pub fn delta_from_line_splice(
    start_line: usize,
    old_lines: &[String],
    old_total_lines: usize,
    new_lines: &[String],
) -> TextDocumentContentChangeEvent {
    let old_len = old_lines.len();
    let had_following_line = start_line + old_len < old_total_lines;

    if had_following_line {
        let range = LspRange {
            start: LspPosition {
                line: start_line as u32,
                character: 0,
            },
            end: LspPosition {
                line: (start_line + old_len) as u32,
                character: 0,
            },
        };
        let text = if new_lines.is_empty() {
            String::new()
        } else {
            let mut joined = new_lines.join("\n");
            joined.push('\n');
            joined
        };
        TextDocumentContentChangeEvent {
            range: Some(range),
            text,
        }
    } else {
        let last_old_line = if old_len == 0 {
            start_line
        } else {
            start_line + old_len - 1
        };
        let last_old_utf16 = old_lines
            .last()
            .map_or(0, |l| byte_col_to_utf16(l, l.len()));
        let range = LspRange {
            start: LspPosition {
                line: start_line as u32,
                character: 0,
            },
            end: LspPosition {
                line: last_old_line as u32,
                character: last_old_utf16,
            },
        };
        TextDocumentContentChangeEvent {
            range: Some(range),
            text: new_lines.join("\n"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::files::code_buffer::{CodeBuffer, CursorPos, EditOptions};
    use crate::lsp::utf16::utf16_to_byte_col;

    use super::*;

    /// Applies an LSP incremental change to a `\n`-delimited shadow string.
    fn apply_lsp_change(doc: &str, change: &TextDocumentContentChangeEvent) -> String {
        let Some(range) = change.range else {
            return change.text.clone();
        };
        let lines: Vec<&str> = doc.split('\n').collect();
        let pos_to_offset = |pos: LspPosition| -> usize {
            let mut offset = 0usize;
            for (idx, line) in lines.iter().enumerate() {
                if idx == pos.line as usize {
                    return offset + utf16_to_byte_col(line, pos.character);
                }
                offset += line.len() + 1;
            }
            doc.len()
        };
        let start = pos_to_offset(range.start);
        let end = pos_to_offset(range.end);
        let mut out = String::with_capacity(doc.len() + change.text.len());
        out.push_str(&doc[..start]);
        out.push_str(&change.text);
        out.push_str(&doc[end..]);
        out
    }

    #[test]
    fn incremental_deltas_match_code_buffer_across_typing_emoji_newlines_and_undo() {
        let initial = "const x = 1;\n// 🚀 comment\nconst y = 2;";
        let mut buf = CodeBuffer::from_str_with_meta(initial, None);
        let mut shadow = initial.to_owned();
        let opts = EditOptions::default();

        // 1. Insert text on line 0.
        buf.cursor = CursorPos::new(0, 12);
        buf.insert_text(" // ok");
        // 2. Insert newline on line 1 after emoji.
        buf.cursor = CursorPos::new(1, 7);
        buf.insert_newline(opts);
        // 3. Edit last line.
        let last = buf.line_count() - 1;
        buf.cursor = CursorPos::new(last, buf.line(last).len());
        buf.insert_text(" + 3");
        // 4. Undo once.
        buf.undo();
        // 5. Redo once.
        buf.redo();

        for delta in buf.take_lsp_deltas() {
            shadow = apply_lsp_change(&shadow, &delta);
        }
        assert_eq!(shadow, buf.lines.join("\n"));
    }
}
