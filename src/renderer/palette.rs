//! Color palette built from the active theme (SPEC 04): ANSI 16 from the
//! theme, the xterm 256-color table and truecolor, plus the dim, inverse and
//! hidden attributes. OSC 4/10/11 colors set by applications win over the
//! theme.
//!
//! Colors are sRGB `u8` values; the surface is non-sRGB, so they go to the
//! GPU unchanged.

use std::sync::RwLock;

use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use crate::config::theme::{Rgb, Theme, Variant};

/// Brightness factor applied by the dim attribute (SGR 2).
const DIM_FACTOR: f32 = 0.66;

/// Channel levels of the 6×6×6 color cube (indices 16..=231).
const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Alpha of the visual bell flash (10 %).
const BELL_ALPHA: u8 = 0x1a;

/// The palette the PTY readers answer color queries with (OSC 4/10/11), so a
/// program can tell a dark theme from a light one.
static ACTIVE: RwLock<Option<Palette>> = RwLock::new(None);

/// Makes `palette` the one the programs are told about.
pub fn set_active(palette: &Palette) {
    if let Ok(mut active) = ACTIVE.write() {
        *active = Some(palette.clone());
    }
}

/// The color of entry `index` of the active palette.
pub fn active_color(index: usize) -> Option<[u8; 3]> {
    let active = ACTIVE.read().ok()?;
    active.as_ref().map(|palette| palette.query(index))
}

/// Every color the renderer draws with, resolved from a [`Theme`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    /// ANSI 16 colors, indexed 0..=15.
    pub ansi: [[u8; 3]; 16],
    /// Default text of the programs.
    pub foreground: [u8; 3],
    /// Default text with the bold attribute: one step brighter, as Windows
    /// Terminal and most terminals draw it.
    pub bright_foreground: [u8; 3],
    pub background: [u8; 3],
    pub cursor: [u8; 4],
    /// Glyph under a block cursor.
    pub cursor_text: [u8; 4],
    pub selection_bg: [u8; 4],
    /// `None`: selected text keeps its color.
    pub selection_fg: Option<[u8; 4]>,
    /// Search matches in the viewport and the selected match.
    pub match_bg: [u8; 4],
    pub match_fg: [u8; 4],
    pub current_match_bg: [u8; 4],
    pub current_match_fg: [u8; 4],
    /// Overlay row (search bar, paste warning, notices).
    pub bar_bg: [u8; 4],
    pub bar_fg: [u8; 4],
    pub bar_error_fg: [u8; 4],
    /// Visual bell flash over the whole window (straight alpha).
    pub bell_flash: [u8; 4],
}

impl From<&Theme> for Palette {
    fn from(theme: &Theme) -> Self {
        let rgb = |c: Rgb| c.to_array();
        let rgba = |c: Rgb| opaque(c.to_array());
        let alpha = |c: Rgb, a: u8| {
            let [r, g, b] = c.to_array();
            [r, g, b, a]
        };
        Self {
            ansi: theme.ansi.to_array().map(rgb),
            foreground: rgb(theme.terminal_foreground.unwrap_or(theme.foreground)),
            bright_foreground: rgb(theme.foreground),
            background: rgb(theme.background),
            cursor: rgba(theme.cursor),
            cursor_text: rgba(theme.cursor_text),
            selection_bg: rgba(theme.selection_background),
            selection_fg: theme.selection_foreground.map(rgba),
            match_bg: rgba(theme.search_match),
            match_fg: rgba(theme.search_match_text),
            current_match_bg: rgba(theme.search_current),
            current_match_fg: rgba(theme.search_current_text),
            // Derived colors (no token of their own).
            bar_bg: rgba(theme.ui.surface_elevated),
            bar_fg: rgba(theme.foreground),
            bar_error_fg: rgba(theme.ui.error),
            bell_flash: alpha(theme.foreground, BELL_ALPHA),
        }
    }
}

impl Default for Palette {
    /// The palette of xlr8 Dark, the default theme.
    fn default() -> Self {
        Self::from(&Theme::base(Variant::Dark))
    }
}

impl Palette {
    /// Color of the 256-color table entry `i`: ANSI 16 from the theme, then
    /// the 6×6×6 cube, then 24 grays from 8 to 238.
    pub fn indexed(&self, i: u8) -> [u8; 3] {
        match i {
            0..=15 => self.ansi[usize::from(i)],
            16..=231 => {
                let i = usize::from(i - 16);
                [
                    CUBE_LEVELS[i / 36],
                    CUBE_LEVELS[(i / 6) % 6],
                    CUBE_LEVELS[i % 6],
                ]
            }
            232..=255 => {
                let gray = 8 + (i - 232) * 10;
                [gray, gray, gray]
            }
        }
    }

    /// Foreground color of `cell`, after dim, inverse and hidden. `colors`
    /// holds the OSC 4/10/11 overrides of the terminal.
    pub fn resolve_fg(&self, cell: &Cell, colors: &Colors) -> [u8; 4] {
        let mut fg = self.text_color(cell, colors);
        if cell.flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        let bg = self.color(cell.bg, colors);
        let (fg, bg) = if cell.flags.contains(Flags::INVERSE) {
            (bg, fg)
        } else {
            (fg, bg)
        };
        let rgb = if cell.flags.contains(Flags::HIDDEN) {
            bg
        } else {
            fg
        };
        opaque(rgb)
    }

    /// Background color of `cell`, after inverse.
    pub fn resolve_bg(&self, cell: &Cell, colors: &Colors) -> [u8; 4] {
        let rgb = if cell.flags.contains(Flags::INVERSE) {
            let fg = self.text_color(cell, colors);
            if cell.flags.contains(Flags::DIM) {
                dim(fg)
            } else {
                fg
            }
        } else {
            self.color(cell.bg, colors)
        };
        opaque(rgb)
    }

    /// Underline color of `cell`: the SGR 58 color if set (dimmed with the
    /// text), else the resolved foreground. Strikethrough always uses the
    /// foreground.
    pub fn resolve_underline(&self, cell: &Cell, colors: &Colors) -> [u8; 4] {
        match cell.underline_color() {
            Some(underline) => {
                let rgb = self.color(underline, colors);
                opaque(if cell.flags.contains(Flags::DIM) {
                    dim(rgb)
                } else {
                    rgb
                })
            }
            None => self.resolve_fg(cell, colors),
        }
    }

    /// The color of the text of `cell` before dim and inverse: the default
    /// foreground is brighter in bold, unless the program dimmed it or set
    /// its own (OSC 10).
    fn text_color(&self, cell: &Cell, colors: &Colors) -> [u8; 3] {
        let named = Color::Named(NamedColor::Foreground);
        let bold = cell.flags.contains(Flags::BOLD) && !cell.flags.contains(Flags::DIM);
        if bold && cell.fg == named && colors[NamedColor::Foreground].is_none() {
            return self.bright_foreground;
        }
        self.color(cell.fg, colors)
    }

    /// The color a program gets when it asks for entry `index` (OSC 4, 10,
    /// 11 and 12).
    pub fn query(&self, index: usize) -> [u8; 3] {
        match u8::try_from(index) {
            Ok(i) => self.indexed(i),
            Err(_) if index == NamedColor::Background as usize => self.background,
            Err(_) if index == NamedColor::Cursor as usize => {
                let [r, g, b, _] = self.cursor;
                [r, g, b]
            }
            Err(_) => self.foreground,
        }
    }

    /// Resolves a terminal color: application overrides first, then the
    /// theme.
    fn color(&self, color: Color, colors: &Colors) -> [u8; 3] {
        match color {
            Color::Spec(rgb) => [rgb.r, rgb.g, rgb.b],
            Color::Indexed(i) => match colors[usize::from(i)] {
                Some(rgb) => [rgb.r, rgb.g, rgb.b],
                None => self.indexed(i),
            },
            Color::Named(named) => match colors[named] {
                Some(rgb) => [rgb.r, rgb.g, rgb.b],
                None => self.named_color(named, colors),
            },
        }
    }

    fn named_color(&self, named: NamedColor, colors: &Colors) -> [u8; 3] {
        // An overridden foreground (OSC 10) also drives its dim and bright
        // variants.
        let foreground =
            colors[NamedColor::Foreground].map_or(self.foreground, |rgb| [rgb.r, rgb.g, rgb.b]);
        let ansi = |i: usize| match colors[i] {
            Some(rgb) => [rgb.r, rgb.g, rgb.b],
            None => self.ansi[i],
        };
        match named {
            NamedColor::Foreground | NamedColor::Cursor => foreground,
            NamedColor::BrightForeground => match colors[NamedColor::Foreground] {
                Some(_) => foreground,
                None => self.bright_foreground,
            },
            NamedColor::Background => self.background,
            NamedColor::DimForeground => dim(foreground),
            NamedColor::DimBlack => dim(ansi(0)),
            NamedColor::DimRed => dim(ansi(1)),
            NamedColor::DimGreen => dim(ansi(2)),
            NamedColor::DimYellow => dim(ansi(3)),
            NamedColor::DimBlue => dim(ansi(4)),
            NamedColor::DimMagenta => dim(ansi(5)),
            NamedColor::DimCyan => dim(ansi(6)),
            NamedColor::DimWhite => dim(ansi(7)),
            // The remaining variants are the 16 ANSI colors (discriminants 0..=15).
            other => self.ansi[(other as usize) & 0x0f],
        }
    }
}

fn dim(rgb: [u8; 3]) -> [u8; 3] {
    rgb.map(|c| (f32::from(c) * DIM_FACTOR).round() as u8)
}

pub fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 0xff]
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::vte::ansi::Rgb as TermRgb;

    fn cell(fg: Color, bg: Color, flags: Flags) -> Cell {
        Cell {
            fg,
            bg,
            flags,
            ..Cell::default()
        }
    }

    /// The default palette reproduces the v0.4.0 constants, except the bell
    /// flash (now the foreground at 10 %, an approved deviation).
    #[test]
    fn default_palette_matches_v0_4_0() {
        let p = Palette::default();
        // SPEC 27: black stage, #f5f5f5 text, selection from the accent.
        assert_eq!(p.foreground, [0xcc, 0xcc, 0xcc]);
        assert_eq!(p.bright_foreground, [0xf5, 0xf5, 0xf5]);
        assert_eq!(p.background, [0x00, 0x00, 0x00]);
        assert_eq!(p.ansi[0], [0x30, 0x30, 0x30]);
        assert_eq!(p.ansi[15], [0xff, 0xff, 0xff]);
        assert_eq!(p.cursor, [0xff, 0xff, 0xff, 0xff]);
        assert_eq!(p.cursor_text, [0x00, 0x00, 0x00, 0xff]);
        assert_eq!(p.selection_bg, [0x1d, 0x31, 0x4d, 0xff]);
        assert_eq!(p.selection_fg, None);
        assert_eq!(p.match_bg, [0x9e, 0x6a, 0x03, 0xff]);
        assert_eq!(p.match_fg, [0xff, 0xff, 0xff, 0xff]);
        assert_eq!(p.current_match_bg, [0xf0, 0x88, 0x3e, 0xff]);
        assert_eq!(p.current_match_fg, [0x00, 0x00, 0x00, 0xff]);
        // The elevated surface (the single surface grey of SPEC 27).
        assert_eq!(p.bar_bg, [0x0e, 0x0e, 0x0e, 0xff]);
        assert_eq!(p.bar_fg, [0xf5, 0xf5, 0xf5, 0xff]);
        assert_eq!(p.bar_error_fg, [0xf8, 0x51, 0x49, 0xff]);
        assert_eq!(p.bell_flash, [0xf5, 0xf5, 0xf5, 0x1a]);
    }

    #[test]
    fn indexed_covers_cube_and_grays() {
        let p = Palette::default();
        assert_eq!(p.indexed(1), p.ansi[1]);
        assert_eq!(p.indexed(16), [0, 0, 0]);
        assert_eq!(p.indexed(231), [255, 255, 255]);
        assert_eq!(p.indexed(196), [255, 0, 0]);
        assert_eq!(p.indexed(232), [8, 8, 8]);
        assert_eq!(p.indexed(255), [238, 238, 238]);
    }

    #[test]
    fn ansi_colors_follow_the_theme() {
        let mut theme = Theme::base(Variant::Dark);
        theme.ansi.red = Rgb(1, 2, 3);
        let p = Palette::from(&theme);
        assert_eq!(p.indexed(1), [1, 2, 3]);
        let red = cell(
            Color::Named(NamedColor::Red),
            Color::Named(NamedColor::Background),
            Flags::empty(),
        );
        assert_eq!(p.resolve_fg(&red, &Colors::default()), [1, 2, 3, 255]);
    }

    #[test]
    fn bold_default_text_is_brighter_and_colors_are_kept() {
        let p = Palette::default();
        let colors = Colors::default();
        let default = Color::Named(NamedColor::Foreground);
        let bg = Color::Named(NamedColor::Background);
        let fg = |color, flags| p.resolve_fg(&cell(color, bg, flags), &colors);
        assert_eq!(fg(default, Flags::empty()), opaque(p.foreground));
        assert_eq!(fg(default, Flags::BOLD), opaque(p.bright_foreground));
        assert_eq!(
            fg(default, Flags::BOLD | Flags::DIM),
            opaque(dim(p.foreground))
        );
        let grey = Color::Spec(TermRgb { r: 9, g: 9, b: 9 });
        assert_eq!(fg(grey, Flags::BOLD), [9, 9, 9, 255]);
        assert_eq!(
            fg(Color::Named(NamedColor::Red), Flags::BOLD),
            opaque(p.ansi[1])
        );
    }

    #[test]
    fn queries_answer_the_palette() {
        let p = Palette::default();
        assert_eq!(p.query(1), p.ansi[1]);
        assert_eq!(p.query(NamedColor::Foreground as usize), p.foreground);
        assert_eq!(p.query(NamedColor::Background as usize), p.background);
    }

    #[test]
    fn named_colors_map_to_palette() {
        let p = Palette::default();
        let colors = Colors::default();
        let red = cell(
            Color::Named(NamedColor::BrightRed),
            Color::Named(NamedColor::Background),
            Flags::empty(),
        );
        assert_eq!(p.resolve_fg(&red, &colors), opaque(p.ansi[9]));
        assert_eq!(p.resolve_bg(&red, &colors), opaque(p.background));
    }

    #[test]
    fn osc_overrides_win_over_the_theme() {
        let p = Palette::default();
        let mut colors = Colors::default();
        colors[NamedColor::Foreground] = Some(TermRgb { r: 1, g: 1, b: 1 });
        colors[4] = Some(TermRgb { r: 2, g: 2, b: 2 });
        let c = cell(
            Color::Named(NamedColor::Foreground),
            Color::Indexed(4),
            Flags::empty(),
        );
        assert_eq!(p.resolve_fg(&c, &colors), [1, 1, 1, 255]);
        assert_eq!(p.resolve_bg(&c, &colors), [2, 2, 2, 255]);
    }

    #[test]
    fn truecolor_is_passed_through() {
        let p = Palette::default();
        let colors = Colors::default();
        let c = cell(
            Color::Spec(TermRgb { r: 1, g: 2, b: 3 }),
            Color::Spec(TermRgb { r: 4, g: 5, b: 6 }),
            Flags::empty(),
        );
        assert_eq!(p.resolve_fg(&c, &colors), [1, 2, 3, 255]);
        assert_eq!(p.resolve_bg(&c, &colors), [4, 5, 6, 255]);
    }

    #[test]
    fn dim_darkens_foreground_only() {
        let p = Palette::default();
        let colors = Colors::default();
        let c = cell(
            Color::Spec(TermRgb {
                r: 200,
                g: 100,
                b: 0,
            }),
            Color::Spec(TermRgb {
                r: 10,
                g: 10,
                b: 10,
            }),
            Flags::DIM,
        );
        assert_eq!(p.resolve_fg(&c, &colors), [132, 66, 0, 255]);
        assert_eq!(p.resolve_bg(&c, &colors), [10, 10, 10, 255]);
    }

    #[test]
    fn inverse_swaps_foreground_and_background() {
        let p = Palette::default();
        let colors = Colors::default();
        let c = cell(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::INVERSE,
        );
        assert_eq!(p.resolve_fg(&c, &colors), opaque(p.background));
        assert_eq!(p.resolve_bg(&c, &colors), opaque(p.foreground));
    }

    #[test]
    fn underline_color_defaults_to_foreground() {
        let p = Palette::default();
        let colors = Colors::default();
        let mut c = cell(Color::Indexed(2), Color::Indexed(0), Flags::UNDERLINE);
        assert_eq!(p.resolve_underline(&c, &colors), opaque(p.ansi[2]));
        c.set_underline_color(Some(Color::Spec(TermRgb { r: 255, g: 0, b: 0 })));
        assert_eq!(p.resolve_underline(&c, &colors), [255, 0, 0, 255]);
    }

    #[test]
    fn hidden_uses_background_as_foreground() {
        let p = Palette::default();
        let colors = Colors::default();
        let c = cell(Color::Indexed(2), Color::Indexed(4), Flags::HIDDEN);
        assert_eq!(p.resolve_fg(&c, &colors), opaque(p.ansi[4]));
        assert_eq!(p.resolve_bg(&c, &colors), opaque(p.ansi[4]));
    }
}
