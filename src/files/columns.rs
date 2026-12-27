//! The columns each character of a line takes in the code editor: two for an
//! emoji or an ideograph, as many as reach the next stop for a tab, one for
//! the rest. The drawing, the cursor, the clicks and the word wrap all count
//! with [`cells`].

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// A character as the reader sees it: `👩‍💻` is one, whatever it is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell<'a> {
    pub byte: usize,
    pub text: &'a str,
    /// Display column where it starts, and how many it takes.
    pub col: usize,
    pub width: usize,
}

impl Cell<'_> {
    pub fn end(&self) -> usize {
        self.col + self.width
    }

    /// Whether its glyph may not measure what its columns do, so what follows
    /// has to be placed on its own.
    pub fn is_loose(&self) -> bool {
        self.text != "\t"
            && (self.width > 1
                || self.text.chars().next().is_some_and(|c| {
                    matches!(c, '\u{2300}'..='\u{24FF}' | '\u{25A0}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}')
                }))
    }
}

/// The cells of `line`, with tab stops every `tab` columns.
pub fn cells(line: &str, tab: usize) -> impl Iterator<Item = Cell<'_>> {
    let tab = tab.max(1);
    let (mut byte, mut col) = (0, 0);
    std::iter::from_fn(move || {
        let len = next_len(line, byte)?;
        let text = &line[byte..byte + len];
        let mut chars = text.chars();
        let width = match (chars.next(), chars.next()) {
            (Some('\t'), _) => tab - col % tab,
            (Some(c), _) if c.is_ascii() && len == 1 => 1,
            (Some(c), None) => c.width().unwrap_or(1).max(1),
            _ => text.width().max(1),
        };
        let cell = Cell {
            byte,
            text,
            col,
            width,
        };
        byte += len;
        col += width;
        Some(cell)
    })
}

/// Bytes of the character at `byte`; `None` at the end.
fn next_len(line: &str, byte: usize) -> Option<usize> {
    // Nothing joins an ASCII character but what is not ASCII.
    if let [a, b, ..] = line.as_bytes().get(byte..)?
        && a.is_ascii()
        && b.is_ascii()
    {
        return Some(1);
    }
    let rest = &line[byte..];
    let mut chars = rest.chars();
    let first = chars.next()?;
    if stands_alone(first) && chars.next().is_none_or(stands_alone) {
        return Some(first.len_utf8());
    }
    rest.graphemes(true).next().map(str::len)
}

/// Whether `c` never joins another one like it: ASCII, Latin, signs, kana,
/// ideographs and emoji, without skin tones, flags or marks. Telling the rest
/// apart takes ten times longer.
fn stands_alone(c: char) -> bool {
    c.is_ascii()
        || matches!(c,
            '\u{A0}'..='\u{2FF}' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}'
            | '\u{2190}'..='\u{2BFF}' | '\u{3000}'..='\u{3029}' | '\u{3030}'..='\u{3096}'
            | '\u{309B}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}'
            | '\u{1F300}'..='\u{1F3FA}' | '\u{1F400}'..='\u{1FAFF}')
}

/// Where the character after `byte` starts.
pub fn next_char(line: &str, byte: usize) -> usize {
    let byte = byte.min(line.len());
    next_len(line, byte).map_or(line.len(), |len| byte + len)
}

/// Where the character before `byte` starts.
pub fn prev_char(line: &str, byte: usize) -> usize {
    let before = &line[..byte.min(line.len())];
    let last = before.graphemes(true).next_back();
    before.len() - last.map_or(0, str::len)
}

/// Whether each byte of `line` until `end`, also included, takes a column.
fn is_plain(line: &str, end: usize) -> bool {
    let until = end.saturating_add(1).min(line.len());
    let plain = |&b: &u8| b.is_ascii() && b != b'\t';
    line.as_bytes()[..until].iter().all(plain)
}

/// Display column of the character at `byte`.
pub fn column_of_byte(line: &str, byte: usize, tab: usize) -> usize {
    if is_plain(line, byte) {
        return byte.min(line.len());
    }
    let mut end = 0;
    for cell in cells(line, tab) {
        if byte < cell.byte + cell.text.len() {
            return cell.col;
        }
        end = cell.end();
    }
    end
}

/// The start of the character nearest to display column `col`.
pub fn byte_of_column(line: &str, col: usize, tab: usize) -> usize {
    if is_plain(line, col) {
        return col.min(line.len());
    }
    for cell in cells(line, tab) {
        if col < cell.end() {
            let into = col.saturating_sub(cell.col);
            // The middle of an emoji is still the emoji.
            let is_before = cell.text != "\t" || into < cell.width.div_ceil(2);
            return if is_before {
                cell.byte
            } else {
                cell.byte + cell.text.len()
            };
        }
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_character_takes_its_columns() {
        let widths = |line| -> Vec<usize> { cells(line, 4).map(|c| c.width).collect() };
        assert_eq!(widths("a\tñ─✓"), [1, 3, 1, 1, 1]);
        assert_eq!(widths("🚀✅日"), [2, 2, 2]);
        // One character each: skin tone, joined, flag, keycap, asked as emoji.
        assert_eq!(widths("👍🏽👩‍💻🇲🇽1️⃣⚠️"), [2; 5]);
        // An accent on its own code point.
        assert_eq!(widths("n\u{303}x"), [1, 1]);
        assert_eq!(widths(""), [0; 0]);
    }

    /// The short way tells the same characters apart as the long one.
    #[test]
    fn no_character_that_stands_alone_joins_another() {
        let alone: Vec<char> = ('\u{20}'..='\u{1FAFF}')
            .filter(|&c| stands_alone(c))
            .collect();
        let others = ['a', 'ñ', '─', '日', '🚀', '👩', '©'];
        for &c in &alone {
            for other in others {
                for pair in [[c, other], [other, c]] {
                    let text: String = pair.iter().collect();
                    assert_eq!(text.graphemes(true).count(), 2, "{text:?}");
                }
            }
            let text = c.to_string();
            assert_eq!(c.width().unwrap_or(1), text.width(), "{c:?}");
        }
        // Followed by what does join, the long way decides.
        for text in ["a\u{301}", "👍🏽", "👩‍💻", "©\u{FE0F}", "日\u{FE00}"] {
            assert_eq!(cells(text, 4).count(), 1, "{text:?}");
        }
    }

    /// The short way says the same as going through the cells.
    #[test]
    fn plain_lines_count_as_the_rest() {
        for line in [
            "",
            "let x = 1;",
            "a\tb",
            "abn\u{303}x",
            "ab日c",
            "x\u{1}y\r",
        ] {
            for at in 0..=line.len() + 2 {
                let cell = cells(line, 4).find(|c| at < c.byte + c.text.len());
                let end = cells(line, 4).last().map_or(0, |c| c.end());
                let col = cell.map_or(end, |c| c.col);
                assert_eq!(column_of_byte(line, at, 4), col, "{line:?} byte {at}");
                if is_plain(line, at) {
                    let cell = cells(line, 4).find(|c| at < c.end());
                    let byte = cell.map_or(line.len(), |c| c.byte);
                    assert_eq!(byte_of_column(line, at, 4), byte, "{line:?} col {at}");
                }
            }
        }
    }

    #[test]
    fn bytes_and_columns_agree() {
        let line = "\"👩‍💻\"\tx";
        for cell in cells(line, 4) {
            assert_eq!(column_of_byte(line, cell.byte, 4), cell.col);
            assert_eq!(byte_of_column(line, cell.col, 4), cell.byte);
        }
        // Inside of it, and past the end.
        assert_eq!(column_of_byte(line, 5, 4), 1);
        assert_eq!(byte_of_column(line, 2, 4), 1);
        assert_eq!(column_of_byte(line, line.len(), 4), 9);
        assert_eq!(byte_of_column(line, 99, 4), line.len());
    }

    #[test]
    fn steps_go_over_whole_characters() {
        let line = "a👩‍💻🇲🇽b";
        let mut forward = vec![0];
        while let Some(&at) = forward.last().filter(|&&at| at < line.len()) {
            forward.push(next_char(line, at));
        }
        assert_eq!(forward, [0, 1, 12, 20, 21]);
        let mut back = vec![line.len()];
        while let Some(&at) = back.last().filter(|&&at| at > 0) {
            back.push(prev_char(line, at));
        }
        back.reverse();
        assert_eq!(back, forward);
    }
}
