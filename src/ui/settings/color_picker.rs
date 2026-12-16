//! Color picker of the theme editor (SPEC 10): a `#rrggbb` field, a swatch
//! and three sliders (hue, saturation, value). Plus the list of every
//! color of a theme, addressable by index.

use winit::window::CursorIcon;

use crate::config::theme::{
    ANSI_NAMES, Rgb, SYNTAX_KEYS, SyntaxTokens, Theme, UI_OPTIONAL_KEYS, resolve_ui,
};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState};

use super::Painter;
use super::controls::{ControlPart, part};
#[allow(unused_imports)]
use crate::ui::design::*;

/// `"#rrggbb"` in lower case, as theme files are written.
pub fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

/// Strict `#rrggbb` (either case, surrounding blanks allowed).
pub fn parse_hex(s: &str) -> Option<Rgb> {
    Rgb::parse(s.trim())
}

/// Hue in degrees (0..360), saturation and value in 0..=1.
pub fn rgb_to_hsv(c: Rgb) -> [f32; 3] {
    let [r, g, b] = [c.0, c.1, c.2].map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    [h.rem_euclid(360.0), s, max]
}

pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> Rgb {
    let h = h.rem_euclid(360.0);
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(to(r), to(g), to(b))
}

/// Range of each HSV channel (hue in degrees, the others in percent of 1).
pub const CHANNEL_MAX: [f32; 3] = [360.0, 1.0, 1.0];
pub const CHANNEL_NAMES: [&str; 3] = ["H", "S", "V"];

/// Number of editable colors of a theme.
pub const COLOR_COUNT: usize = 64;
/// Index of the first optional `ui` token (SPEC 12).
const FIRST_OPTIONAL_UI: usize = 36;
/// Index of the first SPEC 13 diff token (`ui.diff_added_bg`).
const FIRST_DIFF: usize = 48;
/// Index of the first `ui.syntax` color (SPEC 13).
const FIRST_SYNTAX: usize = 52;

/// JSON key of color `i` (`ansi.red`, `ui.accent`…).
pub fn color_key(i: usize) -> String {
    match i {
        0 => "foreground".into(),
        1 => "background".into(),
        2 => "cursor".into(),
        3 => "cursor_text".into(),
        4 => "selection_background".into(),
        5 => "selection_foreground".into(),
        6 => "search_match".into(),
        7 => "search_match_text".into(),
        8 => "search_current".into(),
        9 => "search_current_text".into(),
        10..26 => format!("ansi.{}", ANSI_NAMES[i - 10]),
        26..FIRST_OPTIONAL_UI => format!("ui.{}", UI_NAMES.get(i - 26).copied().unwrap_or("?")),
        FIRST_SYNTAX.. => format!(
            "ui.syntax.{}",
            SYNTAX_KEYS.get(i - FIRST_SYNTAX).copied().unwrap_or("?")
        ),
        _ => format!(
            "ui.{}",
            UI_OPTIONAL_KEYS
                .get(i - FIRST_OPTIONAL_UI)
                .copied()
                .unwrap_or("?")
        ),
    }
}

const UI_NAMES: [&str; 10] = [
    "surface",
    "surface_elevated",
    "border",
    "accent",
    "text_muted",
    "success",
    "error",
    "warning",
    "git_added",
    "git_deleted",
];

/// Section of color `i` in the editor.
pub fn color_section(i: usize) -> &'static str {
    match i {
        0..6 => "Terminal",
        6..10 => "Search",
        10..26 => "ANSI colors",
        FIRST_DIFF..FIRST_SYNTAX => "Diff",
        FIRST_SYNTAX.. => "Syntax",
        _ => "Interface",
    }
}

/// `selection_foreground` may be `none`, and the SPEC 12 and SPEC 13 `ui`
/// tokens may be left out (derived).
pub fn optional(i: usize) -> bool {
    i == 5 || (FIRST_OPTIONAL_UI..COLOR_COUNT).contains(&i)
}

/// What an unset optional color `i` shows and starts from when set: the
/// text color for `selection_foreground`, the derived value for a `ui`
/// token (`None` for a color that is never unset).
pub fn fallback(t: &Theme, i: usize) -> Option<Rgb> {
    let r = resolve_ui(t);
    Some(match i {
        5 => t.foreground,
        36 => r.surface_overlay,
        37 => r.scrim,
        38 => r.shadow,
        39 => r.focus,
        40 => r.accent_soft,
        41 => r.on_accent,
        42 => r.chip_background,
        43 => r.chip_text,
        44 => r.chip_branch,
        45 => r.chrome,
        46 => r.fill,
        47 => r.switch_off,
        48 => r.diff_added_bg,
        49 => r.diff_deleted_bg,
        50 => r.diff_added_word,
        51 => r.diff_deleted_word,
        52 => r.syntax.comment,
        53 => r.syntax.string,
        54 => r.syntax.number,
        55 => r.syntax.keyword,
        56 => r.syntax.function,
        57 => r.syntax.r#type,
        58 => r.syntax.parameter,
        59 => r.syntax.tag,
        60 => r.syntax.property,
        61 => r.syntax.operator,
        62 => r.syntax.punctuation,
        63 => r.syntax.heading,
        _ => return None,
    })
}

/// The `ui.syntax` color slot of index `i` (`FIRST_SYNTAX..COLOR_COUNT`).
fn syntax_slot(s: &mut SyntaxTokens, i: usize) -> Option<&mut Option<Rgb>> {
    Some(match i.checked_sub(FIRST_SYNTAX)? {
        0 => &mut s.comment,
        1 => &mut s.string,
        2 => &mut s.number,
        3 => &mut s.keyword,
        4 => &mut s.function,
        5 => &mut s.r#type,
        6 => &mut s.parameter,
        7 => &mut s.tag,
        8 => &mut s.property,
        9 => &mut s.operator,
        10 => &mut s.punctuation,
        11 => &mut s.heading,
        _ => return None,
    })
}

/// Placeholder of the hex field of an unset optional color.
pub fn unset_label(i: usize) -> &'static str {
    if i == 5 { "none" } else { "auto" }
}

/// Color `i` of `t` (`None` for an unset optional color).
pub fn get(t: &Theme, i: usize) -> Option<Rgb> {
    let a = &t.ansi;
    let u = &t.ui;
    Some(match i {
        0 => t.foreground,
        1 => t.background,
        2 => t.cursor,
        3 => t.cursor_text,
        4 => t.selection_background,
        5 => return t.selection_foreground,
        6 => t.search_match,
        7 => t.search_match_text,
        8 => t.search_current,
        9 => t.search_current_text,
        10..26 => a.to_array()[i - 10],
        26 => u.surface,
        27 => u.surface_elevated,
        28 => u.border,
        29 => u.accent,
        30 => u.text_muted,
        31 => u.success,
        32 => u.error,
        33 => u.warning,
        34 => u.git_added,
        35 => u.git_deleted,
        36 => return u.surface_overlay,
        37 => return u.scrim,
        38 => return u.shadow,
        39 => return u.focus,
        40 => return u.accent_soft,
        41 => return u.on_accent,
        42 => return u.chip_background,
        43 => return u.chip_text,
        44 => return u.chip_branch,
        45 => return u.chrome,
        46 => return u.fill,
        47 => return u.switch_off,
        48 => return u.diff_added_bg,
        49 => return u.diff_deleted_bg,
        50 => return u.diff_added_word,
        51 => return u.diff_deleted_word,
        FIRST_SYNTAX.. => {
            let mut s = u.syntax.unwrap_or_default();
            return syntax_slot(&mut s, i).and_then(|slot| *slot);
        }
    })
}

/// Sets color `i` of `t`. `None` is only accepted for the optional colors.
pub fn set(t: &mut Theme, i: usize, c: Option<Rgb>) {
    if i >= FIRST_SYNTAX {
        let mut s = t.ui.syntax.unwrap_or_default();
        if let Some(slot) = syntax_slot(&mut s, i) {
            *slot = c;
        }
        // No color set: the theme writes no `syntax` object.
        t.ui.syntax = (!s.is_empty()).then_some(s);
        return;
    }
    let u = &mut t.ui;
    let optional = match i {
        5 => Some(&mut t.selection_foreground),
        36 => Some(&mut u.surface_overlay),
        37 => Some(&mut u.scrim),
        38 => Some(&mut u.shadow),
        39 => Some(&mut u.focus),
        40 => Some(&mut u.accent_soft),
        41 => Some(&mut u.on_accent),
        42 => Some(&mut u.chip_background),
        43 => Some(&mut u.chip_text),
        44 => Some(&mut u.chip_branch),
        45 => Some(&mut u.chrome),
        46 => Some(&mut u.fill),
        47 => Some(&mut u.switch_off),
        48 => Some(&mut u.diff_added_bg),
        49 => Some(&mut u.diff_deleted_bg),
        50 => Some(&mut u.diff_added_word),
        51 => Some(&mut u.diff_deleted_word),
        _ => None,
    };
    if let Some(slot) = optional {
        *slot = c;
        return;
    }
    let Some(c) = c else {
        return;
    };
    let a = &mut t.ansi;
    let u = &mut t.ui;
    let slot = match i {
        0 => &mut t.foreground,
        1 => &mut t.background,
        2 => &mut t.cursor,
        3 => &mut t.cursor_text,
        4 => &mut t.selection_background,
        6 => &mut t.search_match,
        7 => &mut t.search_match_text,
        8 => &mut t.search_current,
        9 => &mut t.search_current_text,
        10 => &mut a.black,
        11 => &mut a.red,
        12 => &mut a.green,
        13 => &mut a.yellow,
        14 => &mut a.blue,
        15 => &mut a.magenta,
        16 => &mut a.cyan,
        17 => &mut a.white,
        18 => &mut a.bright_black,
        19 => &mut a.bright_red,
        20 => &mut a.bright_green,
        21 => &mut a.bright_yellow,
        22 => &mut a.bright_blue,
        23 => &mut a.bright_magenta,
        24 => &mut a.bright_cyan,
        25 => &mut a.bright_white,
        26 => &mut u.surface,
        27 => &mut u.surface_elevated,
        28 => &mut u.border,
        29 => &mut u.accent,
        30 => &mut u.text_muted,
        31 => &mut u.success,
        32 => &mut u.error,
        33 => &mut u.warning,
        34 => &mut u.git_added,
        35 => &mut u.git_deleted,
        _ => return,
    };
    *slot = c;
}

/// Draws the H/S/V sliders of an open color. Returns the track of each
/// channel (for drags) and the height used.
#[allow(clippy::too_many_arguments)]
pub fn draw_sliders(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    hsv: [f32; 3],
    id: u16,
    x: f32,
    y: f32,
    w: f32,
    clip: Rect,
) -> ([Rect; 3], f32) {
    let theme = p.theme;
    let row_h = p.s(metric_row_compact_h());
    let label_w = p.s(SPACE[6]);
    let value_w = p.s(SPACE[7] + SPACE[4]);
    let mut tracks = [Rect::default(); 3];
    for ch in 0..3 {
        let ry = y + ch as f32 * row_h;
        let l = p.styled(CHANNEL_NAMES[ch], LABEL_STRONG, None);
        p.emit(
            &l,
            x,
            ry + ((row_h - l.height) * 0.5).floor(),
            rgba(theme.ui.text_muted, 1.0),
            clip,
        );
        let hit = Rect::new(x + label_w, ry, (w - label_w - value_w).max(0.0), row_h);
        let knob = p.s(SPACE[4]);
        let track = Rect::new(
            hit.x + knob * 0.5,
            ry + ((row_h - p.s(SPACE[3])) * 0.5).floor(),
            (hit.w - knob).max(0.0),
            p.s(SPACE[3]),
        );
        // Gradient approximated by 24 steps of the channel.
        let steps = 24;
        let step_w = track.w / steps as f32;
        for k in 0..steps {
            let mut c = hsv;
            c[ch] = CHANNEL_MAX[ch] * (k as f32 + 0.5) / steps as f32;
            p.rect(
                Rect::new(track.x + k as f32 * step_w, track.y, step_w.ceil(), track.h),
                rgba(hsv_to_rgb(c), 1.0),
                None,
                0.0,
                clip,
            );
        }
        let frac = (hsv[ch] / CHANNEL_MAX[ch]).clamp(0.0, 1.0);
        let kx = track.x + track.w * frac - knob * 0.5;
        let kid = part(id, ControlPart::Channel(ch as u8));
        let edge = if ui.hovered == Some(kid) {
            rgba(theme.ui.accent, 1.0)
        } else {
            rgba(theme.foreground, 0.9)
        };
        p.rect(
            Rect::new(kx, ry + ((row_h - knob) * 0.5).floor(), knob, knob),
            rgba(hsv_to_rgb(hsv), 1.0),
            Some(edge),
            knob * 0.5,
            clip,
        );
        let value = if ch == 0 {
            format!("{:.0}°", hsv[0])
        } else {
            format!("{:.0}%", hsv[ch] * 100.0)
        };
        let v = p.styled(&value, CAPTION_MONO, None);
        p.emit(
            &v,
            x + w - v.width,
            ry + ((row_h - v.height) * 0.5).floor(),
            rgba(theme.foreground, 0.85),
            clip,
        );
        hits.push(HitRegion {
            id: kid,
            rect: hit,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        tracks[ch] = track;
    }
    (tracks, row_h * 3.0)
}

/// Channel value under the pointer at `x` on `track`.
pub fn channel_at(x: f32, track: Rect, ch: usize) -> f32 {
    let t = if track.w > 0.0 {
        ((x - track.x) / track.w).clamp(0.0, 1.0)
    } else {
        0.0
    };
    t * CHANNEL_MAX[ch.min(2)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::theme::Variant;

    #[test]
    fn hex_round_trips_and_rejects_garbage() {
        assert_eq!(parse_hex("#1A2b3C"), Some(Rgb(0x1a, 0x2b, 0x3c)));
        assert_eq!(to_hex(Rgb(0x1a, 0x2b, 0x3c)), "#1a2b3c");
        for bad in ["1a2b3c", "#12345", "#1234567", "#gg0000", "", "#"] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn hsv_round_trips_every_sampled_color() {
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(51) {
                    let c = Rgb(r as u8, g as u8, b as u8);
                    assert_eq!(hsv_to_rgb(rgb_to_hsv(c)), c, "{c:?}");
                }
            }
        }
        assert_eq!(rgb_to_hsv(Rgb(255, 0, 0)), [0.0, 1.0, 1.0]);
        let [h, s, v] = rgb_to_hsv(Rgb(0, 0, 255));
        assert_eq!((h.round(), s, v), (240.0, 1.0, 1.0));
        assert_eq!(hsv_to_rgb([120.0, 1.0, 1.0]), Rgb(0, 255, 0));
        assert_eq!(hsv_to_rgb([0.0, 0.0, 0.5]), Rgb(128, 128, 128));
    }

    #[test]
    fn every_theme_color_is_addressable() {
        let mut t = Theme::base(Variant::Dark);
        for i in 0..COLOR_COUNT {
            let c = Rgb(i as u8, 1, 2);
            set(&mut t, i, Some(c));
            assert_eq!(get(&t, i), Some(c), "{}", color_key(i));
        }
        for i in (0..COLOR_COUNT).filter(|&i| optional(i)) {
            set(&mut t, i, None);
            assert_eq!(get(&t, i), None, "{}", color_key(i));
            assert!(fallback(&t, i).is_some(), "{}", color_key(i));
        }
        // `None` is ignored for any other color.
        set(&mut t, 0, None);
        assert_eq!(get(&t, 0), Some(Rgb(0, 1, 2)));
        assert_eq!(fallback(&t, 0), None);
        assert_eq!(color_key(10), "ansi.black");
        assert_eq!(color_key(35), "ui.git_deleted");
        assert_eq!(color_key(36), "ui.surface_overlay");
        assert_eq!(color_key(41), "ui.on_accent");
        assert_eq!(color_section(41), "Interface");
        assert_eq!(color_key(48), "ui.diff_added_bg");
        assert_eq!(color_section(51), "Diff");
        assert_eq!(color_key(52), "ui.syntax.comment");
        assert_eq!(color_key(57), "ui.syntax.type");
        assert_eq!(color_key(59), "ui.syntax.tag");
        assert_eq!(color_key(60), "ui.syntax.property");
        assert_eq!(color_key(61), "ui.syntax.operator");
        assert_eq!(color_key(63), "ui.syntax.heading");
        assert_eq!(color_section(63), "Syntax");
    }

    #[test]
    fn syntax_colors_unset_leave_no_syntax_object() {
        let mut t = Theme::base(Variant::Dark);
        t.ui.syntax = None;
        set(&mut t, 55, Some(Rgb(1, 2, 3)));
        assert_eq!(t.ui.syntax.and_then(|s| s.keyword), Some(Rgb(1, 2, 3)));
        assert_eq!(fallback(&t, 55), Some(Rgb(1, 2, 3)));
        set(&mut t, 55, None);
        assert_eq!(t.ui.syntax, None);
        assert_eq!(fallback(&t, 55), Some(t.ansi.magenta));
    }

    #[test]
    fn optional_colors_are_selection_foreground_and_the_new_ui_tokens() {
        let optional: Vec<_> = (0..COLOR_COUNT)
            .filter(|&i| optional(i))
            .map(color_key)
            .collect();
        assert_eq!(
            optional,
            [
                "selection_foreground",
                "ui.surface_overlay",
                "ui.scrim",
                "ui.shadow",
                "ui.focus",
                "ui.accent_soft",
                "ui.on_accent",
                "ui.chip_background",
                "ui.chip_text",
                "ui.chip_branch",
                "ui.chrome",
                "ui.fill",
                "ui.switch_off",
                "ui.diff_added_bg",
                "ui.diff_deleted_bg",
                "ui.diff_added_word",
                "ui.diff_deleted_word",
                "ui.syntax.comment",
                "ui.syntax.string",
                "ui.syntax.number",
                "ui.syntax.keyword",
                "ui.syntax.function",
                "ui.syntax.type",
                "ui.syntax.parameter",
                "ui.syntax.tag",
                "ui.syntax.property",
                "ui.syntax.operator",
                "ui.syntax.punctuation",
                "ui.syntax.heading",
            ]
        );
        assert_eq!(unset_label(5), "none");
        assert_eq!(unset_label(40), "auto");
    }
}
