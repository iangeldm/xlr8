//! How far a deletion or a cursor key goes in xlr8's own text fields
//! (SPEC 40): a character, a word or up to the edge of the line. The keys
//! follow macOS: there `Option` is for words and `Cmd` for lines; on Windows
//! and Linux, `Ctrl` and `Alt`.

use super::Mods;
use crate::editor::{
    next_char_boundary, next_word_boundary, prev_char_boundary, prev_word_boundary,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Char,
    Word,
    Line,
}

impl Reach {
    /// The reach `mods` ask for with `Backspace` or `Delete`. `Shift` does
    /// not matter, and `Ctrl+Alt` is AltGr.
    pub fn of(mods: Mods) -> Self {
        Self::on(mods, cfg!(target_os = "macos"))
    }

    fn on(mods: Mods, mac: bool) -> Self {
        match (mods.ctrl(), mods.alt(), mods.super_key()) {
            (true, false, false) if !mac => Self::Word,
            (false, true, false) if mac => Self::Word,
            (false, true, false) => Self::Line,
            (false, false, true) if mac => Self::Line,
            _ => Self::Char,
        }
    }

    /// The reach with `←` or `→`. `Alt` alone does not move to the edge of
    /// the line on Windows and Linux: with `Shift` it selects up to it.
    pub fn of_arrow(mods: Mods) -> Self {
        match Self::of(mods) {
            Self::Line if !mods.shift() && !cfg!(target_os = "macos") => Self::Char,
            reach => reach,
        }
    }

    /// Where a deletion backwards from `cursor` starts. From the start of a
    /// line, the whole line joins the one before.
    pub fn back(self, text: &str, cursor: usize) -> usize {
        match self {
            Self::Char => prev_char_boundary(text, cursor),
            Self::Word => prev_word_boundary(text, cursor),
            Self::Line => {
                let start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
                if start == cursor {
                    cursor.saturating_sub(1)
                } else {
                    start
                }
            }
        }
    }

    /// Where a deletion forwards from `cursor` ends.
    pub fn forward(self, text: &str, cursor: usize) -> usize {
        match self {
            Self::Char => next_char_boundary(text, cursor),
            Self::Word => next_word_boundary(text, cursor),
            Self::Line => text[cursor..].find('\n').map_or(text.len(), |i| cursor + i),
        }
    }

    /// `Backspace` in a field whose cursor is always at the end. Whether
    /// there was something to delete.
    pub fn pop(self, text: &mut String) -> bool {
        let start = self.back(text, text.len());
        let any = start < text.len();
        text.truncate(start);
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, alt: bool, cmd: bool) -> Mods {
        Mods {
            lctrl: ctrl,
            lalt: alt,
            lsuper: cmd,
            ..Mods::default()
        }
    }

    #[test]
    fn each_platform_has_its_keys() {
        let cases = [
            (mods(false, false, false), Reach::Char, Reach::Char),
            (mods(true, false, false), Reach::Word, Reach::Char),
            (mods(false, true, false), Reach::Line, Reach::Word),
            (mods(false, false, true), Reach::Char, Reach::Line),
            // AltGr.
            (mods(true, true, false), Reach::Char, Reach::Char),
        ];
        for (mods, other, mac) in cases {
            assert_eq!(Reach::on(mods, false), other, "{mods:?}");
            assert_eq!(Reach::on(mods, true), mac, "{mods:?}");
        }
    }

    #[test]
    fn a_line_goes_to_its_edges_and_no_further() {
        let text = "uno dos\ntres añil\n\nfin";
        let inside = text.find("añil").unwrap();
        assert_eq!(Reach::Line.back(text, inside), 8);
        assert_eq!(Reach::Line.forward(text, inside), 18);
        // At the start it joins the line before; at the end, nothing.
        assert_eq!(Reach::Line.back(text, 8), 7);
        assert_eq!(Reach::Line.forward(text, 18), 18);
        assert_eq!(Reach::Line.back(text, 0), 0);
        assert_eq!(Reach::Line.forward(text, text.len()), text.len());
    }

    #[test]
    fn a_field_loses_its_end() {
        let mut text = "cargo test añ".to_owned();
        assert!(Reach::Char.pop(&mut text));
        assert_eq!(text, "cargo test a");
        assert!(Reach::Word.pop(&mut text));
        assert_eq!(text, "cargo test ");
        assert!(Reach::Line.pop(&mut text));
        assert_eq!(text, "");
        assert!(!Reach::Line.pop(&mut text) && !Reach::Char.pop(&mut text));
    }
}
