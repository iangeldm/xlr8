//! WCAG 2.x contrast between two sRGB colors (SPEC 12). The bundled themes'
//! interface text is checked against it (AA: at least 4.5:1).

use super::theme::Rgb;
#[cfg(test)]
use super::theme::{Theme, resolve_ui};

/// Minimum contrast of interface text (WCAG AA, normal text).
#[cfg(test)]
pub const AA_TEXT: f32 = 4.5;

/// Interface text pairs of `theme` that must reach [`AA_TEXT`]: name and
/// ratio of each, after resolving the optional tokens (SPEC 12).
#[cfg(test)]
pub fn ui_text_pairs(theme: &Theme) -> Vec<(&'static str, f32)> {
    let u = resolve_ui(theme);
    let fg = theme.foreground;
    vec![
        ("foreground on surface", contrast_ratio(fg, u.surface)),
        (
            "foreground on surface_elevated",
            contrast_ratio(fg, u.surface_elevated),
        ),
        (
            "foreground on surface_overlay",
            contrast_ratio(fg, u.surface_overlay),
        ),
        (
            "text_muted on surface",
            contrast_ratio(u.text_muted, u.surface),
        ),
        (
            "text_muted on surface_elevated",
            contrast_ratio(u.text_muted, u.surface_elevated),
        ),
        (
            "text_muted on surface_overlay",
            contrast_ratio(u.text_muted, u.surface_overlay),
        ),
        (
            "foreground on accent_soft",
            contrast_ratio(fg, u.accent_soft),
        ),
        ("on_accent on accent", contrast_ratio(u.on_accent, u.accent)),
        (
            "chip_text on chip_background",
            contrast_ratio(u.chip_text, u.chip_background),
        ),
        (
            "chip_branch on chip_background",
            contrast_ratio(u.chip_branch, u.chip_background),
        ),
        (
            "text_muted on chrome",
            contrast_ratio(u.text_muted, u.chrome),
        ),
        // SPEC 13: code in the diff view.
        (
            "foreground on diff_added_bg",
            contrast_ratio(fg, u.diff_added_bg),
        ),
        (
            "foreground on diff_deleted_bg",
            contrast_ratio(fg, u.diff_deleted_bg),
        ),
        (
            "foreground on diff_added_word",
            contrast_ratio(fg, u.diff_added_word),
        ),
        (
            "foreground on diff_deleted_word",
            contrast_ratio(fg, u.diff_deleted_word),
        ),
    ]
}

/// WCAG 2.x relative luminance of `c`, in `0.0..=1.0`.
pub fn relative_luminance(c: Rgb) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
}

/// `(L1 + 0.05) / (L2 + 0.05)`, with `L1` the lighter color: from 1 (same
/// luminance) to 21 (black and white).
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_and_white_is_21_and_a_color_with_itself_is_1() {
        let white = Rgb(0xff, 0xff, 0xff);
        let black = Rgb(0, 0, 0);
        assert!((contrast_ratio(white, black) - 21.0).abs() < 1e-4);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-4);
        for c in [white, black, Rgb(0x12, 0x34, 0x56), Rgb(0x80, 0x80, 0x80)] {
            assert!((contrast_ratio(c, c) - 1.0).abs() < 1e-6, "{c}");
        }
    }

    #[test]
    fn every_bundled_theme_passes_aa_for_interface_text() {
        let mut failures = Vec::new();
        for (name, json) in crate::config::theme::BUNDLED {
            let mut warnings = Vec::new();
            let theme = crate::config::theme::parse_theme(json, &mut warnings).expect("bundled");
            for (pair, ratio) in ui_text_pairs(&theme) {
                // SPEC 27: white on the project's blue (#61a4ff, about
                // 2.5:1) in xlr8 Dark and Light is a documented exception.
                if pair == "on_accent on accent" && matches!(*name, "xlr8 Dark" | "xlr8 Light") {
                    continue;
                }
                if ratio < AA_TEXT {
                    failures.push(format!("{name}: {pair} = {ratio:.2}"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "below 4.5:1:
{}",
            failures.join(
                "
"
            )
        );
    }

    #[test]
    fn vercel_docs_syntax_tokens_pass_aa_contrast() {
        for variant in [
            crate::config::theme::Variant::Dark,
            crate::config::theme::Variant::Light,
        ] {
            let theme = Theme::base(variant);
            let s = resolve_ui(&theme).syntax;
            let bg = theme.background;
            let tokens = [
                ("comment", s.comment),
                ("string", s.string),
                ("number", s.number),
                ("keyword", s.keyword),
                ("function", s.function),
                ("type", s.r#type),
                ("parameter", s.parameter),
                ("tag", s.tag),
                ("property", s.property),
                ("operator", s.operator),
                ("punctuation", s.punctuation),
                ("heading", s.heading),
            ];
            let mut failures = Vec::new();
            for (name, color) in tokens {
                let ratio = contrast_ratio(color, bg);
                if ratio < AA_TEXT {
                    failures.push(format!(
                        "{} syntax.{name} ({color} on {bg}) = {ratio:.2}",
                        theme.name
                    ));
                }
            }
            assert!(
                failures.is_empty(),
                "syntax tokens below {AA_TEXT}:1:\n{}",
                failures.join("\n")
            );
        }
    }

    #[test]
    fn luminance_matches_known_values() {
        assert_eq!(relative_luminance(Rgb(0, 0, 0)), 0.0);
        assert!((relative_luminance(Rgb(0xff, 0xff, 0xff)) - 1.0).abs() < 1e-6);
        // Mid gray #777777 is the classic 4.48:1 against white.
        let gray = contrast_ratio(Rgb(0x77, 0x77, 0x77), Rgb(0xff, 0xff, 0xff));
        assert!((gray - 4.48).abs() < 0.01, "{gray}");
        // Pure green is much lighter than pure blue.
        assert!(relative_luminance(Rgb(0, 0xff, 0)) > relative_luminance(Rgb(0, 0, 0xff)));
    }
}
