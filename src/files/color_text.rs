//! Writes a color back the way it was written (SPEC 40): the case and length
//! of a hexadecimal, commas or spaces, percentages and units.

use super::colors::{ColorFormat, rgb_to_hsl, rgb_to_oklch};

/// What the color popup can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notation {
    Hex,
    Rgb,
    Hsl,
    Hwb,
    Oklch,
}

impl Notation {
    /// The one that continues a color found as `format`.
    pub fn of(format: ColorFormat) -> Self {
        match format {
            ColorFormat::Rgb => Self::Rgb,
            ColorFormat::Hsl => Self::Hsl,
            ColorFormat::Hwb => Self::Hwb,
            ColorFormat::Lab
            | ColorFormat::Lch
            | ColorFormat::Oklab
            | ColorFormat::Oklch
            | ColorFormat::Function => Self::Oklch,
            ColorFormat::Hex | ColorFormat::Named | ColorFormat::Variable | ColorFormat::Server => {
                Self::Hex
            }
        }
    }

    /// The next one a click on the text gives; OKLCH only where CSS reads it.
    pub fn next(self, css: bool) -> Self {
        match self {
            Self::Hex => Self::Rgb,
            Self::Rgb => Self::Hsl,
            Self::Hsl if css => Self::Oklch,
            Self::Hsl | Self::Hwb | Self::Oklch => Self::Hex,
        }
    }
}

/// How a color was written.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub notation: Notation,
    /// The function, as written.
    name: String,
    upper: bool,
    short: bool,
    commas: bool,
    /// The channels of `rgb()`, the last two of `hsl()` or the lightness of
    /// `oklch()` are percentages.
    percent: bool,
    alpha_percent: bool,
    degrees: bool,
}

impl Written {
    /// The usual way of `notation`.
    pub fn usual(notation: Notation) -> Self {
        let name = match notation {
            Notation::Hex => "",
            Notation::Rgb => "rgb",
            Notation::Hsl => "hsl",
            Notation::Hwb => "hwb",
            Notation::Oklch => "oklch",
        };
        Self {
            notation,
            name: name.to_owned(),
            upper: false,
            short: false,
            commas: matches!(notation, Notation::Rgb | Notation::Hsl),
            percent: notation != Notation::Rgb,
            alpha_percent: false,
            degrees: false,
        }
    }

    pub fn read(text: &str, format: ColorFormat) -> Self {
        let mut written = Self::usual(Notation::of(format));
        if format == ColorFormat::Hex {
            let has = |f: fn(&u8) -> bool| text.as_bytes().iter().any(f);
            written.upper = has(u8::is_ascii_uppercase) && !has(u8::is_ascii_lowercase);
            written.short = text.len() <= 5;
            return written;
        }
        let kept = matches!(
            format,
            ColorFormat::Rgb | ColorFormat::Hsl | ColorFormat::Hwb | ColorFormat::Oklch
        );
        let Some((name, inside)) = text.split_once('(').filter(|_| kept) else {
            return written;
        };
        let parts: Vec<&str> = inside
            .trim_end_matches(')')
            .split([',', '/', ' ', '\t'])
            .filter(|part| !part.is_empty())
            .collect();
        let is_percent = |i: usize| parts.get(i).is_some_and(|part| part.ends_with('%'));
        written.name = name.trim().to_owned();
        written.commas = inside.contains(',');
        written.percent = match written.notation {
            Notation::Hsl | Notation::Hwb => is_percent(1),
            _ => is_percent(0),
        };
        written.alpha_percent = is_percent(3);
        written.degrees = parts.iter().any(|part| part.ends_with("deg"));
        written
    }

    pub fn write(&self, rgba: [f32; 4]) -> String {
        let rgb = [rgba[0], rgba[1], rgba[2]].map(|c| f64::from(c.clamp(0.0, 1.0)));
        let alpha = f64::from(rgba[3].clamp(0.0, 1.0));
        let unit = |on: bool| if on { "%" } else { "" };
        let hue = |h: f64| {
            let hue = number(h, 1);
            // 359.96 rounds to the start of the circle.
            let hue = if hue == "360" { "0" } else { &hue };
            format!("{hue}{}", if self.degrees { "deg" } else { "" })
        };
        let channels = match self.notation {
            Notation::Hex => return self.write_hex(rgb, alpha),
            Notation::Rgb if self.percent => rgb.map(|c| format!("{}%", number(c * 100.0, 1))),
            Notation::Rgb => rgb.map(|c| number(c * 255.0, 0)),
            Notation::Hsl => {
                let [h, s, l] = rgb_to_hsl(rgb);
                let part = |c: f64| format!("{}{}", number(c * 100.0, 1), unit(self.percent));
                [hue(h), part(s), part(l)]
            }
            Notation::Hwb => {
                let white = rgb[0].min(rgb[1]).min(rgb[2]);
                let black = 1.0 - rgb[0].max(rgb[1]).max(rgb[2]);
                let part = |c: f64| format!("{}{}", number(c * 100.0, 1), unit(self.percent));
                [hue(rgb_to_hsl(rgb)[0]), part(white), part(black)]
            }
            Notation::Oklch => {
                let [l, c, h] = rgb_to_oklch(rgb);
                let light = if self.percent {
                    format!("{}%", number(l * 100.0, 2))
                } else {
                    number(l, 4)
                };
                [light, number(c, 4), hue(h)]
            }
        };
        let opacity = if self.alpha_percent {
            format!("{}%", number(alpha * 100.0, 0))
        } else {
            number(alpha, 2)
        };
        let has_alpha = opacity != "1" && opacity != "100%";
        let name = &self.name;
        if !self.commas {
            let channels = channels.join(" ");
            return if has_alpha {
                format!("{name}({channels} / {opacity})")
            } else {
                format!("{name}({channels})")
            };
        }
        let channels = channels.join(", ");
        let four = name.ends_with(['a', 'A']);
        match (has_alpha, four) {
            (true, false) => format!("{name}a({channels}, {opacity})"),
            (false, false) => format!("{name}({channels})"),
            (_, true) => format!("{name}({channels}, {opacity})"),
        }
    }

    fn write_hex(&self, rgb: [f64; 3], alpha: f64) -> String {
        // An `f32` 0.9 is a little less than 229.5 of 255.
        let byte = |c: f64| (c * 255.0 + 1e-4).round() as u8;
        let mut bytes = rgb.map(byte).to_vec();
        if byte(alpha) < 255 {
            bytes.push(byte(alpha));
        }
        let is_short = self.short && bytes.iter().all(|b| b >> 4 == b & 15);
        let digits: String = bytes
            .iter()
            .map(|b| {
                if is_short {
                    format!("{:x}", b & 15)
                } else {
                    format!("{b:02x}")
                }
            })
            .collect();
        if self.upper {
            format!("#{}", digits.to_ascii_uppercase())
        } else {
            format!("#{digits}")
        }
    }
}

/// `value` with at most `decimals`, without zeros at the end.
fn number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    if text == "-0" { "0" } else { text }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::colors::{ColorSpan, find};

    fn read(text: &str) -> ColorSpan {
        let found = find(&format!("color: {text};"), true, None, &|_| None);
        assert_eq!(found.len(), 1, "{text}");
        found[0]
    }

    /// `from` rewritten as `rgba`.
    fn rewrite(from: &str, rgba: [f32; 4]) -> String {
        Written::read(from, read(from).format).write(rgba)
    }

    #[test]
    fn the_style_of_the_color_is_kept() {
        let orange = [1.0, 0.6, 0.0, 1.0];
        let half = [1.0, 0.6, 0.0, 0.5];
        for (from, solid, faded) in [
            ("#fff", "#f90", "#ff990080"),
            ("#FFFFFF", "#FF9900", "#FF990080"),
            ("#ffffff", "#ff9900", "#ff990080"),
            ("red", "#ff9900", "#ff990080"),
            ("rgb(1, 2, 3)", "rgb(255, 153, 0)", "rgba(255, 153, 0, 0.5)"),
            (
                "rgba(1, 2, 3, 0.2)",
                "rgba(255, 153, 0, 1)",
                "rgba(255, 153, 0, 0.5)",
            ),
            ("rgb(1 2 3)", "rgb(255 153 0)", "rgb(255 153 0 / 0.5)"),
            ("rgb(1 2 3 / 10%)", "rgb(255 153 0)", "rgb(255 153 0 / 50%)"),
            (
                "rgb(1% 2% 3%)",
                "rgb(100% 60% 0%)",
                "rgb(100% 60% 0% / 0.5)",
            ),
            (
                "hsl(1, 2%, 3%)",
                "hsl(36, 100%, 50%)",
                "hsla(36, 100%, 50%, 0.5)",
            ),
            (
                "hsl(1deg 2% 3%)",
                "hsl(36deg 100% 50%)",
                "hsl(36deg 100% 50% / 0.5)",
            ),
            ("hwb(1 2% 3%)", "hwb(36 0% 0%)", "hwb(36 0% 0% / 0.5)"),
        ] {
            assert_eq!(rewrite(from, orange), solid, "{from}");
            assert_eq!(rewrite(from, half), faded, "{from}");
        }
        assert_eq!(rewrite("#fff", [1.0, 0.5, 0.0, 1.0]), "#ff8000");
        assert_eq!(rewrite("#ffff", [1.0, 1.0, 1.0, 0.0]), "#fff0");
    }

    #[test]
    fn what_is_written_reads_as_the_same_color() {
        let mut texts = vec!["#000000", "rgb(0 0 0)", "hsl(0 0% 0%)", "hwb(0 0% 100%)"];
        texts.extend(["oklch(50% 0.1 20)", "oklch(0.5 0.1 20deg)", "lab(50 0 0)"]);
        for from in texts {
            for rgb in [
                [0, 0, 0],
                [255; 3],
                [128; 3],
                [18, 200, 99],
                [255, 0, 0],
                [0, 0, 255],
            ] {
                let rgba = rgb.map(|c| f32::from(c as u8) / 255.0);
                let text = rewrite(from, [rgba[0], rgba[1], rgba[2], 0.25]);
                let back = read(&text).rgba;
                for i in 0..3 {
                    assert!((back[i] - rgba[i]).abs() < 0.004, "{text} for {rgb:?}");
                }
                assert!((back[3] - 0.25).abs() < 0.003, "{text}");
            }
        }
    }

    #[test]
    fn a_click_goes_through_the_notations() {
        let round = |css: bool| {
            let mut at = Notation::Hex;
            (0..4)
                .map(|_| {
                    at = at.next(css);
                    at
                })
                .collect::<Vec<_>>()
        };
        use Notation::{Hex, Hsl, Oklch, Rgb};
        assert_eq!(round(true), [Rgb, Hsl, Oklch, Hex]);
        assert_eq!(round(false), [Rgb, Hsl, Hex, Rgb]);
        let red = Written::usual(Rgb).write([1.0, 0.0, 0.0, 1.0]);
        assert_eq!(red, "rgb(255, 0, 0)");
    }
}
