//! The colors written in a line of code (SPEC 40): the formats of CSS Color 4
//! in style sheets, and the ones inside strings and attributes anywhere else.
//!
//! It works line by line, so only what is on screen is read.

use super::highlight::{StyledSpan, SyntaxColor};

/// Links followed from a `var()` to the next.
const MAX_LINKS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorFormat {
    Hex,
    Rgb,
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    /// `color(display-p3 …)` and the like.
    Function,
    Named,
    /// `var(--x)`.
    Variable,
    /// Only the language server knows it.
    Server,
}

/// A color in a line, by its bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorSpan {
    pub start: u32,
    pub end: u32,
    /// sRGB, 0..=1, with alpha. The nearest one when it is out of sRGB.
    pub rgba: [f32; 4],
    pub format: ColorFormat,
}

/// Files that are style sheets from end to end.
pub fn is_style_sheet(ext: &str) -> bool {
    matches!(ext, "css" | "scss" | "less" | "pcss" | "postcss")
}

/// Files with style sheets inside `<style>`.
pub fn has_style_blocks(ext: &str) -> bool {
    matches!(ext, "html" | "htm" | "astro" | "svg" | "vue" | "svelte")
}

/// The colors of `line`. `css` when it is part of a style sheet; anywhere else
/// only strings and attributes count. `spans` is its highlighting, which
/// tells the comments, the prose and the strings of many lines; `None` while it
/// is not known.
pub fn find(
    line: &str,
    css: bool,
    spans: Option<&[StyledSpan]>,
    variable: &dyn Fn(&str) -> Option<[f32; 4]>,
) -> Vec<ColorSpan> {
    // Most lines have none: no color is written without one of these.
    if !line.contains(['#', '(']) && !has_name(line) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let spans = spans.unwrap_or_default();
    let commented = |at: usize| {
        spans.iter().any(|s| {
            s.color == SyntaxColor::Comment && (s.byte_start..s.byte_end).contains(&(at as u32))
        })
    };
    if css {
        scan(line, (0, line.len()), Zone::Css, variable, &mut out);
    } else {
        for (start, end) in strings(line, spans) {
            let key = key_before(line, start);
            // Quotes in prose are not a string.
            let is_prose = |s: &StyledSpan| {
                s.color == SyntaxColor::Plain
                    && s.byte_start as usize + 1 < start
                    && s.byte_end as usize > end
            };
            if key.is_none() && spans.iter().any(is_prose) {
                continue;
            }
            let zone = match key {
                Some((key, _)) if key.eq_ignore_ascii_case("style") => Zone::Css,
                Some((key, true)) if is_color_property(key) => Zone::ColorAttribute,
                Some((key, _)) if is_link(key) => Zone::Link,
                _ => Zone::String,
            };
            scan(line, (start, end), zone, variable, &mut out);
        }
    }
    out.retain(|c| !commented(c.start as usize));
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    Css,
    String,
    /// `fill="…"`: names of colors count.
    ColorAttribute,
    /// `href="…"`: a `#` starts an anchor.
    Link,
}

/// Whether a color name could be in `line`.
fn has_name(line: &str) -> bool {
    line.contains([':', '='])
}

fn scan(
    line: &str,
    (from, to): (usize, usize),
    zone: Zone,
    variable: &dyn Fn(&str) -> Option<[f32; 4]>,
    out: &mut Vec<ColorSpan>,
) {
    let bytes = line.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') || b >= 0x80;
    let mut push = |start: usize, end: usize, rgba, format| {
        out.push(ColorSpan {
            start: start as u32,
            end: end as u32,
            rgba,
            format,
        });
    };
    let mut i = from;
    while i < to {
        let b = bytes[i];
        let after_word = i > from && is_word(bytes[i - 1]);
        if zone == Zone::Css && bytes[i..to].starts_with(b"/*") {
            i = line[i..to].find("*/").map_or(to, |at| i + at + 2);
            continue;
        }
        if b == b'#' {
            let len = line[i + 1..to]
                .bytes()
                .take_while(|b| b.is_ascii_hexdigit())
                .count();
            let end = i + 1 + len;
            let cut = end < to && is_word(bytes[end]);
            // `&#123;`, `/page#add` and `url(#add)` are not colors.
            let anchored = after_word
                || (i > from && matches!(bytes[i - 1], b'&' | b'/' | b'#' | b'?'))
                || line[from..i].ends_with("url(");
            let is_value = zone != Zone::Link && (zone != Zone::Css || in_value(line, from, i, to));
            if !cut
                && !anchored
                && is_value
                && let Some(rgba) = parse_hex(&line[i + 1..end])
            {
                push(i, end, rgba, ColorFormat::Hex);
            }
            i = end.max(i + 1);
            continue;
        }
        let starts = b.is_ascii_alphabetic()
            && !after_word
            && !(i > from && matches!(bytes[i - 1], b'$' | b'@' | b'.'));
        if !starts {
            i += 1;
            continue;
        }
        let len = line[i..to].bytes().take_while(|b| is_word(*b)).count();
        let word = &line[i..i + len];
        let end = i + len;
        if end < to && bytes[end] == b'(' {
            if let Some(close) = closing_paren(&line[end..to]) {
                let inside = &line[end + 1..end + close];
                let found = if word.eq_ignore_ascii_case("var") {
                    resolve_var(inside, variable).map(|rgba| (rgba, ColorFormat::Variable))
                } else {
                    parse_function(word, inside)
                };
                if let Some((rgba, format)) = found {
                    push(i, end + close + 1, rgba, format);
                    i = end + close + 1;
                    continue;
                }
            }
            // The colors can be in its arguments.
            i = end + 1;
            continue;
        }
        let takes_name = match zone {
            Zone::Css => names_count(line, from, i, end, to),
            Zone::ColorAttribute => true,
            Zone::String | Zone::Link => false,
        };
        if takes_name && let Some(rgba) = named(word) {
            push(i, end, rgba, ColorFormat::Named);
        }
        i = end;
    }
}

/// Start of the declaration `at` is in.
fn declaration(line: &str, from: usize, at: usize) -> usize {
    line[from..at]
        .rfind(['{', ';', '}'])
        .map_or(from, |p| from + p + 1)
}

/// Whether `at` is in a value rather than in a selector.
fn in_value(line: &str, from: usize, at: usize, to: usize) -> bool {
    if line[at..to].find(['{', ';', '}']).map(|p| at + p) == line[at..to].find('{').map(|p| at + p)
        && line[at..to].contains('{')
    {
        return false;
    }
    let before = &line[declaration(line, from, at)..at];
    // A value that goes on from the line above is indented.
    before.contains([':', '(']) || from > 0 || line.starts_with([' ', '\t'])
}

/// Whether a color name counts in the declaration `start..end` is in.
fn names_count(line: &str, from: usize, start: usize, end: usize, to: usize) -> bool {
    if !in_value(line, from, start, to) {
        return false;
    }
    let declaration = &line[declaration(line, from, start)..start];
    let Some((property, before)) = declaration.split_once(':') else {
        return false;
    };
    let property = property.trim();
    if property.starts_with("--") || property.starts_with(['$', '@']) {
        // Any text can be a variable: only one that is all a color.
        let rest = line[end..to].split([';', '}']).next().unwrap_or("");
        return before.trim().is_empty() && rest.trim().is_empty();
    }
    is_color_property(property)
}

fn is_color_property(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let name = name
        .trim_start_matches("-webkit-")
        .trim_start_matches("-moz-");
    name.ends_with("color")
        || name.starts_with("border")
        || name.starts_with("background")
        || matches!(
            name,
            "fill"
                | "stroke"
                | "outline"
                | "box-shadow"
                | "text-shadow"
                | "text-decoration"
                | "text-emphasis"
                | "column-rule"
                | "filter"
                | "backdrop-filter"
                | "mask"
                | "mask-image"
                | "text-stroke"
        )
}

fn is_link(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "href" | "xlink:href" | "src" | "to" | "action" | "for" | "id" | "url" | "hash"
    )
}

/// The strings of `line`, without their quotes: the ones between quotes and
/// what the highlighter says is part of a longer one.
fn strings(line: &str, spans: &[StyledSpan]) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let quote = bytes[i];
        let opens = matches!(quote, b'"' | b'\'' | b'`')
            // An apostrophe: `don't`.
            && !(quote == b'\'' && i > 0 && bytes[i - 1].is_ascii_alphanumeric());
        if opens && let Some(len) = quoted_len(&bytes[i + 1..], quote) {
            out.push((i + 1, i + 1 + len));
            i += len + 2;
        } else {
            i += 1;
        }
    }
    for span in spans.iter().filter(|s| s.color == SyntaxColor::String) {
        let (start, end) = (span.byte_start as usize, span.byte_end as usize);
        let known = out.iter().any(|&(a, b)| start < b + 1 && a < end + 1);
        if !known && line.get(start..end).is_some() {
            out.push((start, end));
        }
    }
    out.sort_unstable();
    out
}

fn quoted_len(bytes: &[u8], quote: u8) -> Option<usize> {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == quote => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The name the string that starts at `start` is the value of, and whether it
/// is an attribute (`name="…"`, `name={"…"}`) rather than a key (`name: "…"`).
fn key_before(line: &str, start: usize) -> Option<(&str, bool)> {
    let before = line[..start.checked_sub(1)?].trim_end();
    let before = before.strip_suffix('{').unwrap_or(before).trim_end();
    let attribute = before.ends_with('=');
    let before = before.strip_suffix(['=', ':'])?.trim_end();
    let before = before.strip_suffix(['"', '\'']).unwrap_or(before);
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':');
    let from = before.rfind(|c| !is_name(c)).map_or(0, |p| {
        p + before[p..].chars().next().map_or(1, char::len_utf8)
    });
    Some((&before[from..], attribute))
}

/// Where the `(` that `text` starts with closes.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The inside of a `var()`: its variable, or else its fallback.
fn resolve_var(inside: &str, variable: &dyn Fn(&str) -> Option<[f32; 4]>) -> Option<[f32; 4]> {
    let (name, fallback) = match inside.split_once(',') {
        Some((name, fallback)) => (name.trim(), Some(fallback)),
        None => (inside.trim(), None),
    };
    if !name.starts_with("--") {
        return None;
    }
    variable(name).or_else(|| parse_value(fallback?, variable))
}

/// The color a whole value is.
fn parse_value(text: &str, variable: &dyn Fn(&str) -> Option<[f32; 4]>) -> Option<[f32; 4]> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex(hex);
    }
    let Some(open) = text.find('(') else {
        return named(text);
    };
    let inside = text[open + 1..].strip_suffix(')')?;
    match &text[..open] {
        var if var.eq_ignore_ascii_case("var") => resolve_var(inside, variable),
        name => parse_function(name, inside).map(|(rgba, _)| rgba),
    }
}

// ---------------------------------------------------------------------------
// Variables
// ---------------------------------------------------------------------------

/// The custom properties of a document that hold a color, or a link to one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CssVariables {
    /// Name, line and value, from top to bottom.
    defined: Vec<(String, u32, String)>,
}

impl CssVariables {
    /// Reads the `--name: value` of every line.
    pub fn read<'a>(lines: impl Iterator<Item = &'a str>) -> Self {
        let mut defined = Vec::new();
        let mut in_comment = false;
        for (n, line) in lines.enumerate() {
            let mut rest = line;
            loop {
                if in_comment {
                    let Some(end) = rest.find("*/") else { break };
                    rest = &rest[end + 2..];
                    in_comment = false;
                }
                let comment = rest.find("/*");
                read_definitions(&rest[..comment.unwrap_or(rest.len())], |name, value| {
                    defined.push((name.to_owned(), n as u32, value.to_owned()));
                });
                let Some(start) = comment else { break };
                rest = &rest[start + 2..];
                in_comment = true;
            }
        }
        Self { defined }
    }

    /// The definition of `name` for a use at `line`: the last one before it,
    /// or the first of all.
    fn lookup(&self, name: &str, line: u32) -> Option<&(String, u32, String)> {
        let mut all = self.defined.iter().filter(|(n, _, _)| n == name);
        let first = all.next()?;
        Some(
            all.take_while(|(_, at, _)| *at <= line)
                .last()
                .unwrap_or(first),
        )
    }

    /// The color of `name` for a use at `line`.
    pub fn color(&self, name: &str, line: u32) -> Option<[f32; 4]> {
        self.follow(name, line, MAX_LINKS)
    }

    /// Its value and its line, as defined.
    pub fn definition(&self, name: &str, line: u32) -> Option<(&str, usize)> {
        let (_, at, value) = self.lookup(name, line)?;
        Some((value, *at as usize))
    }

    fn follow(&self, name: &str, line: u32, links: usize) -> Option<[f32; 4]> {
        let links = links.checked_sub(1)?;
        let (_, at, value) = self.lookup(name, line)?;
        parse_value(value, &|next| self.follow(next, *at, links))
    }
}

fn read_definitions(text: &str, mut found: impl FnMut(&str, &str)) {
    let mut rest = text;
    while let Some(at) = rest.find("--") {
        let starts = !rest[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_'));
        let name = &rest[at..];
        let len = name
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_')))
            .unwrap_or(name.len());
        let after = name[len..].trim_start();
        if let Some(value) = after.strip_prefix(':').filter(|_| starts) {
            let end = value.find([';', '}', '"']).unwrap_or(value.len());
            found(&name[..len], value[..end].trim());
            rest = &value[end..];
        } else {
            rest = &name[len..];
        }
    }
}

// ---------------------------------------------------------------------------
// Formats
// ---------------------------------------------------------------------------

/// The digits of a hexadecimal color, without its `#`.
pub fn parse_hex(digits: &str) -> Option<[f32; 4]> {
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let short = |shift: u32| ((value >> shift) & 0xf) as f32 / 15.0;
    let long = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
    match digits.len() {
        3 => Some([short(8), short(4), short(0), 1.0]),
        4 => Some([short(12), short(8), short(4), short(0)]),
        6 => Some([long(16), long(8), long(0), 1.0]),
        8 => Some([long(24), long(16), long(8), long(0)]),
        _ => None,
    }
}

/// A component of a color function.
#[derive(Clone, Copy)]
enum Value {
    Number(f64),
    Percent(f64),
    /// In degrees.
    Angle(f64),
}

impl Value {
    fn parse(text: &str) -> Option<Self> {
        if text.eq_ignore_ascii_case("none") {
            return Some(Self::Number(0.0));
        }
        let split = text
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .unwrap_or(text.len());
        let number: f64 = text[..split].parse().ok()?;
        match text[split..].to_ascii_lowercase().as_str() {
            "" => Some(Self::Number(number)),
            "%" => Some(Self::Percent(number)),
            "deg" => Some(Self::Angle(number)),
            "grad" => Some(Self::Angle(number * 0.9)),
            "rad" => Some(Self::Angle(number.to_degrees())),
            "turn" => Some(Self::Angle(number * 360.0)),
            _ => None,
        }
    }

    /// As a number, a percentage being of `whole`.
    fn of(self, whole: f64) -> Option<f64> {
        match self {
            Self::Number(n) => Some(n),
            Self::Percent(p) => Some(p / 100.0 * whole),
            Self::Angle(_) => None,
        }
    }

    fn degrees(self) -> Option<f64> {
        match self {
            Self::Number(n) | Self::Angle(n) => Some(n),
            Self::Percent(_) => None,
        }
    }
}

/// The components of a function and its alpha: with commas, or with spaces
/// and `/`.
fn components(inside: &str) -> Option<([Value; 3], f64)> {
    let mut parts: Vec<&str> = Vec::with_capacity(4);
    let mut alpha = None;
    if inside.contains(',') {
        parts.extend(inside.split(',').map(str::trim));
        if parts.len() == 4 {
            alpha = parts.pop();
        }
    } else {
        let (values, after) = match inside.split_once('/') {
            Some((values, alpha)) => (values, Some(alpha.trim())),
            None => (inside, None),
        };
        parts.extend(values.split_whitespace());
        alpha = after;
    }
    let [a, b, c] = parts[..] else { return None };
    let alpha = match alpha {
        Some(alpha) => Value::parse(alpha)?.of(1.0)?.clamp(0.0, 1.0),
        None => 1.0,
    };
    Some((
        [Value::parse(a)?, Value::parse(b)?, Value::parse(c)?],
        alpha,
    ))
}

fn parse_function(name: &str, inside: &str) -> Option<([f32; 4], ColorFormat)> {
    let name = name.to_ascii_lowercase();
    if name == "color" {
        let inside = inside.trim();
        let (space, rest) = inside.split_once(char::is_whitespace)?;
        let ([a, b, c], alpha) = components(rest)?;
        let rgb = from_space(space, [a.of(1.0)?, b.of(1.0)?, c.of(1.0)?])?;
        return Some((clipped(rgb, alpha), ColorFormat::Function));
    }
    let format = match name.as_str() {
        "rgb" | "rgba" => ColorFormat::Rgb,
        "hsl" | "hsla" => ColorFormat::Hsl,
        "hwb" => ColorFormat::Hwb,
        "lab" => ColorFormat::Lab,
        "lch" => ColorFormat::Lch,
        "oklab" => ColorFormat::Oklab,
        "oklch" => ColorFormat::Oklch,
        _ => return None,
    };
    let ([a, b, c], alpha) = components(inside)?;
    let rgb = match format {
        ColorFormat::Rgb => [a, b, c].map(|v| v.of(255.0).map(|n| n / 255.0)),
        ColorFormat::Hsl => {
            let (s, l) = (b.of(100.0)? / 100.0, c.of(100.0)? / 100.0);
            hsl_to_rgb(a.degrees()?, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0)).map(Some)
        }
        ColorFormat::Hwb => {
            let (w, k) = (b.of(100.0)? / 100.0, c.of(100.0)? / 100.0);
            hwb_to_rgb(a.degrees()?, w.max(0.0), k.max(0.0)).map(Some)
        }
        ColorFormat::Lab => {
            let l = a.of(100.0)?.clamp(0.0, 100.0);
            lab_to_rgb([l, b.of(125.0)?, c.of(125.0)?]).map(Some)
        }
        ColorFormat::Lch => {
            let l = a.of(100.0)?.clamp(0.0, 100.0);
            lab_to_rgb(from_polar(l, b.of(150.0)?.max(0.0), c.degrees()?)).map(Some)
        }
        ColorFormat::Oklab => {
            let l = a.of(1.0)?.clamp(0.0, 1.0);
            oklab_to_rgb([l, b.of(0.4)?, c.of(0.4)?]).map(Some)
        }
        _ => {
            let l = a.of(1.0)?.clamp(0.0, 1.0);
            oklab_to_rgb(from_polar(l, b.of(0.4)?.max(0.0), c.degrees()?)).map(Some)
        }
    };
    let [Some(r), Some(g), Some(b)] = rgb else {
        return None;
    };
    Some((clipped([r, g, b], alpha), format))
}

fn clipped(rgb: [f64; 3], alpha: f64) -> [f32; 4] {
    let [r, g, b] = rgb.map(|c| c.clamp(0.0, 1.0) as f32);
    [r, g, b, alpha as f32]
}

fn hsl_to_rgb(hue: f64, s: f64, l: f64) -> [f64; 3] {
    let hue = hue.rem_euclid(360.0);
    let a = s * l.min(1.0 - l);
    [0.0, 8.0, 4.0].map(|n| {
        let k = (n + hue / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

/// Hue in degrees, saturation and lightness in 0..=1.
pub fn rgb_to_hsl([r, g, b]: [f64; 3]) -> [f64; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (light, chroma) = ((max + min) * 0.5, max - min);
    if chroma < 1e-9 {
        return [0.0, 0.0, light];
    }
    let sector = if max == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    let s = chroma / (1.0 - (2.0 * light - 1.0).abs());
    [sector * 60.0, s, light]
}

/// Lightness in 0..=1, chroma, and hue in degrees (0 for a gray).
pub fn rgb_to_oklch(rgb: [f64; 3]) -> [f64; 3] {
    const RGB_TO_LMS: Matrix = [
        [0.4122214708, 0.5363325363, 0.0514459929],
        [0.2119034982, 0.6806995451, 0.1073969566],
        [0.0883024619, 0.2817188376, 0.6299787005],
    ];
    const LMS_TO_OKLAB: Matrix = [
        [0.2104542553, 0.7936177850, -0.0040720468],
        [1.9779984951, -2.4285922050, 0.4505937099],
        [0.0259040371, 0.7827717662, -0.8086757660],
    ];
    let lms = apply(&RGB_TO_LMS, rgb.map(srgb_linear)).map(f64::cbrt);
    let [l, a, b] = apply(&LMS_TO_OKLAB, lms);
    let chroma = a.hypot(b);
    if chroma < 1e-4 {
        return [l, 0.0, 0.0];
    }
    [l, chroma, b.atan2(a).to_degrees().rem_euclid(360.0)]
}

fn hwb_to_rgb(hue: f64, white: f64, black: f64) -> [f64; 3] {
    if white + black >= 1.0 {
        return [white / (white + black); 3];
    }
    hsl_to_rgb(hue, 1.0, 0.5).map(|c| c * (1.0 - white - black) + white)
}

fn from_polar(l: f64, chroma: f64, hue: f64) -> [f64; 3] {
    let (sin, cos) = hue.to_radians().sin_cos();
    [l, chroma * cos, chroma * sin]
}

type Matrix = [[f64; 3]; 3];

fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

const D50_TO_D65: Matrix = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [
        -0.0283697093338637,
        1.0099953980813041,
        0.021041441191917323,
    ],
    [
        0.012314014864481998,
        -0.020507649298898964,
        1.330365926242124,
    ],
];
const XYZ_TO_SRGB: Matrix = [
    [12831.0 / 3959.0, -329.0 / 214.0, -1974.0 / 3959.0],
    [
        -851781.0 / 878810.0,
        1648619.0 / 878810.0,
        36519.0 / 878810.0,
    ],
    [705.0 / 12673.0, -2585.0 / 12673.0, 705.0 / 667.0],
];
const P3_TO_XYZ: Matrix = [
    [
        608311.0 / 1250200.0,
        189793.0 / 714400.0,
        198249.0 / 1000160.0,
    ],
    [
        35783.0 / 156275.0,
        247089.0 / 357200.0,
        198249.0 / 2500400.0,
    ],
    [0.0, 32229.0 / 714400.0, 5220557.0 / 5000800.0],
];
const A98_TO_XYZ: Matrix = [
    [
        573536.0 / 994567.0,
        263643.0 / 1420810.0,
        187206.0 / 994567.0,
    ],
    [
        591459.0 / 1989134.0,
        6239551.0 / 9945670.0,
        374412.0 / 4972835.0,
    ],
    [
        53769.0 / 1989134.0,
        351524.0 / 4972835.0,
        4929758.0 / 4972835.0,
    ],
];
const PROPHOTO_TO_XYZ_D50: Matrix = [
    [0.7977666449006423, 0.13518129740053308, 0.0313477341283922],
    [0.2880748288194013, 0.711835234241873, 0.00008993693872564],
    [0.0, 0.0, 0.8251046025104602],
];
const REC2020_TO_XYZ: Matrix = [
    [
        63426534.0 / 99577255.0,
        20160776.0 / 139408157.0,
        47086771.0 / 278816314.0,
    ],
    [
        26158966.0 / 99577255.0,
        472592308.0 / 697040785.0,
        8267143.0 / 139408157.0,
    ],
    [0.0, 19567812.0 / 697040785.0, 295819943.0 / 278816314.0],
];
const OKLAB_TO_LMS: Matrix = [
    [1.0, 0.3963377773761749, 0.2158037573099136],
    [1.0, -0.1055613458156586, -0.0638541728258133],
    [1.0, -0.0894841775298119, -1.2914855480194092],
];
const LMS_TO_XYZ: Matrix = [
    [1.2268798758459243, -0.5578149944602171, 0.2813910456659647],
    [-0.0405757452148008, 1.112286803280317, -0.0717110580655164],
    [-0.0763729366746601, -0.4214933324022432, 1.5869240198367816],
];

/// Undoes the gamma of sRGB, and of Display P3.
fn srgb_linear(c: f64) -> f64 {
    let v = c.abs();
    let linear = if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    };
    linear.copysign(c)
}

fn srgb_gamma(c: f64) -> f64 {
    let v = c.abs();
    let gamma = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    gamma.copysign(c)
}

fn xyz_to_rgb(xyz: [f64; 3]) -> [f64; 3] {
    apply(&XYZ_TO_SRGB, xyz).map(srgb_gamma)
}

fn lab_to_rgb([l, a, b]: [f64; 3]) -> [f64; 3] {
    const KAPPA: f64 = 24389.0 / 27.0;
    const EPSILON: f64 = 216.0 / 24389.0;
    const WHITE: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
    let y = (l + 16.0) / 116.0;
    let (x, z) = (a / 500.0 + y, y - b / 200.0);
    let cube = |f: f64| {
        if f.powi(3) > EPSILON {
            f.powi(3)
        } else {
            (116.0 * f - 16.0) / KAPPA
        }
    };
    let y = if l > KAPPA * EPSILON {
        y.powi(3)
    } else {
        l / KAPPA
    };
    let xyz = [cube(x) * WHITE[0], y * WHITE[1], cube(z) * WHITE[2]];
    xyz_to_rgb(apply(&D50_TO_D65, xyz))
}

fn oklab_to_rgb(lab: [f64; 3]) -> [f64; 3] {
    let lms = apply(&OKLAB_TO_LMS, lab).map(|c| c.powi(3));
    xyz_to_rgb(apply(&LMS_TO_XYZ, lms))
}

/// `color()` in one of the predefined spaces.
fn from_space(space: &str, c: [f64; 3]) -> Option<[f64; 3]> {
    let xyz = match space.to_ascii_lowercase().as_str() {
        "srgb" => return Some(c),
        "srgb-linear" => return Some(c.map(srgb_gamma)),
        "display-p3" => apply(&P3_TO_XYZ, c.map(srgb_linear)),
        "a98-rgb" => apply(
            &A98_TO_XYZ,
            c.map(|v| v.abs().powf(563.0 / 256.0).copysign(v)),
        ),
        "prophoto-rgb" => {
            let linear = c.map(|v| {
                if v.abs() <= 16.0 / 512.0 {
                    v / 16.0
                } else {
                    v.abs().powf(1.8).copysign(v)
                }
            });
            apply(&D50_TO_D65, apply(&PROPHOTO_TO_XYZ_D50, linear))
        }
        "rec2020" => {
            const ALPHA: f64 = 1.09929682680944;
            const BETA: f64 = 0.018053968510807;
            let linear = c.map(|v| {
                if v.abs() < BETA * 4.5 {
                    v / 4.5
                } else {
                    ((v.abs() + ALPHA - 1.0) / ALPHA)
                        .powf(1.0 / 0.45)
                        .copysign(v)
                }
            });
            apply(&REC2020_TO_XYZ, linear)
        }
        "xyz" | "xyz-d65" => c,
        "xyz-d50" => apply(&D50_TO_D65, c),
        _ => return None,
    };
    Some(xyz_to_rgb(xyz))
}

/// The CSS color called `name`.
fn named(name: &str) -> Option<[f32; 4]> {
    if name.eq_ignore_ascii_case("transparent") {
        return Some([0.0; 4]);
    }
    let name = name.to_ascii_lowercase();
    let at = NAMES
        .binary_search_by_key(&name.as_str(), |(n, _)| n)
        .ok()?;
    let rgb = NAMES[at].1;
    let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    Some([channel(16), channel(8), channel(0), 1.0])
}

const NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::highlight::{Checkpoint, detect, syntax_set};
    use super::*;

    fn no_variable(_: &str) -> Option<[f32; 4]> {
        None
    }

    fn css(line: &str) -> Vec<ColorSpan> {
        find(line, true, None, &no_variable)
    }

    /// The color texts of `text` as the file `name`, highlighted.
    fn in_file(name: &str, text: &str) -> Vec<String> {
        let set = syntax_set();
        // `.jsx` has no grammar: its lines come with no spans.
        let mut state = detect(set, Path::new(name), text).map(Checkpoint::new);
        text.lines()
            .flat_map(|line| {
                let spans = state.as_mut().map_or_else(Vec::new, |s| s.line(line, set));
                find(line, false, Some(&spans), &no_variable)
                    .into_iter()
                    .map(|c| line[c.start as usize..c.end as usize].to_owned())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn every_format_gives_its_color() {
        // Expected values: CSS Color 4 and its examples.
        for (text, format, rgba) in [
            ("#fff", ColorFormat::Hex, [255, 255, 255, 255]),
            ("#f008", ColorFormat::Hex, [255, 0, 0, 136]),
            ("#00ff00", ColorFormat::Hex, [0, 255, 0, 255]),
            ("#0000ffcc", ColorFormat::Hex, [0, 0, 255, 204]),
            ("rgb(255, 0, 51)", ColorFormat::Rgb, [255, 0, 51, 255]),
            ("rgba(255,0,51,.5)", ColorFormat::Rgb, [255, 0, 51, 128]),
            (
                "rgb(100% 0% 20% / 40%)",
                ColorFormat::Rgb,
                [255, 0, 51, 102],
            ),
            ("RGB(none 10 20)", ColorFormat::Rgb, [0, 10, 20, 255]),
            ("hsl(120, 100%, 25%)", ColorFormat::Hsl, [0, 128, 0, 255]),
            (
                "hsla(120deg 75% 75% / .5)",
                ColorFormat::Hsl,
                [143, 239, 143, 128],
            ),
            (
                "hsl(0.5turn 100% 50%)",
                ColorFormat::Hsl,
                [0, 255, 255, 255],
            ),
            (
                "hwb(120deg 0% 49.8039%)",
                ColorFormat::Hwb,
                [0, 128, 0, 255],
            ),
            ("hwb(0 60% 60%)", ColorFormat::Hwb, [128, 128, 128, 255]),
            (
                "lab(46.2775% -47.5621 48.5837)",
                ColorFormat::Lab,
                [0, 128, 0, 255],
            ),
            ("lab(0% 0 0)", ColorFormat::Lab, [0, 0, 0, 255]),
            ("lab(100 0 0)", ColorFormat::Lab, [255, 255, 255, 255]),
            ("lab(50% 50 0)", ColorFormat::Lab, [193, 78, 121, 255]),
            (
                "lch(46.2775% 67.9892 134.3912)",
                ColorFormat::Lch,
                [0, 128, 0, 255],
            ),
            ("lch(50% 50 0)", ColorFormat::Lch, [193, 78, 121, 255]),
            (
                "oklab(51.975% -0.1403 0.10768)",
                ColorFormat::Oklab,
                [0, 128, 0, 255],
            ),
            (
                "oklch(51.975% 0.17686 142.495)",
                ColorFormat::Oklch,
                [0, 128, 0, 255],
            ),
            (
                "oklch(0.627966 0.257704 29.2346)",
                ColorFormat::Oklch,
                [255, 0, 0, 255],
            ),
            (
                "color(srgb 0 .5 1 / 50%)",
                ColorFormat::Function,
                [0, 128, 255, 128],
            ),
            (
                "color(srgb-linear 0 0.21586 0)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            (
                "color(display-p3 0.21604 0.49418 0.13151)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            (
                "color(a98-rgb 0.281363 0.498012 0.116746)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            (
                "color(prophoto-rgb 0.230479 0.395789 0.129968)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            (
                "color(rec2020 0.235202 0.431704 0.085432)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            (
                "color(xyz 0.07719 0.15438 0.02573)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            (
                "color(xyz-d50 0.08312 0.154746 0.020961)",
                ColorFormat::Function,
                [0, 128, 0, 255],
            ),
            ("RebeccaPurple", ColorFormat::Named, [102, 51, 153, 255]),
            ("transparent", ColorFormat::Named, [0, 0, 0, 0]),
            // Out of sRGB: the nearest one.
            (
                "color(display-p3 0 1 0)",
                ColorFormat::Function,
                [0, 255, 0, 255],
            ),
        ] {
            let line = format!("  color: {text};");
            let found = css(&line);
            assert_eq!(found.len(), 1, "{text}");
            let c = found[0];
            assert_eq!(&line[c.start as usize..c.end as usize], text);
            assert_eq!(c.format, format, "{text}");
            for (got, want) in c.rgba.iter().zip(rgba) {
                let got = got * 255.0;
                assert!((got - want as f32).abs() <= 1.0, "{text}: {:?}", c.rgba);
            }
        }
    }

    #[test]
    fn what_is_not_a_color_in_css() {
        for line in [
            "#fff {",
            "a #add, b { color: x }",
            "#add,",
            "a:hover #fff { }",
            "  color: #ff;",
            "  color: #fffff;",
            "  color: #fffg;",
            "  color: #fff-a;",
            "  color: #fff_;",
            "  color: rgb(1 2);",
            "  color: rgb(var(--x));",
            "  /* color: #fff */",
            "  font-family: tan;",
            "  --font: tan sans;",
            ".red { margin: 0 }",
            "red { }",
            "  color: $red;",
            "  fill: url(#add);",
        ] {
            assert_eq!(css(line), [], "{line}");
        }
        let count = |line: &str| css(line).len();
        assert_eq!(count(".a { color: red; background: #fff }"), 2);
        assert_eq!(
            count("  background: linear-gradient(red, #fff 10%, rgb(0 0 0))"),
            3
        );
        assert_eq!(count("    #fff,"), 1, "a value that goes on");
        assert_eq!(count("--a: tan;"), 1);
        assert_eq!(count("$a: #fff;"), 1);
        assert_eq!(count("  border: 1px solid navy;"), 1);
        assert_eq!(count("  color: rgb(from red r g b);"), 1, "only the red");
    }

    #[test]
    fn strings_and_attributes_of_any_language() {
        for (file, text) in [
            ("a.js", "const a = '#fff';"),
            ("a.ts", "const a: string = \"#fff\";"),
            ("a.ts", "const a = `\n  color: #fff;\n`;"),
            ("a.jsx", "const a = <div className=\"bg-[#fff]\" />;"),
            ("a.tsx", "const a = <div style={{ color: \"#fff\" }} />;"),
            ("a.astro", "<div class=\"bg-[#fff]\"></div>"),
            ("a.json", "{ \"color\": \"#fff\" }"),
            ("a.html", "<p style=\"color: #fff\">a</p>"),
            ("a.svg", "<path fill=\"#fff\" />"),
            ("a.toml", "color = \"#fff\""),
            ("a.yaml", "color: \"#fff\""),
            ("a.rs", "let a = \"#fff\";"),
            ("a.py", "a = '#fff'"),
        ] {
            assert_eq!(in_file(file, text), ["#fff"], "{file}: {text}");
        }
        assert_eq!(in_file("a.svg", "<path fill=\"red\" d=\"red\"/>"), ["red"]);
        assert_eq!(
            in_file("a.html", "<p style=\"color: red; float: tan\">"),
            ["red"]
        );
        assert_eq!(
            in_file("a.ts", "const a = ['rgb(1 2 3)', \"oklch(50% 0.1 20)\"];"),
            ["rgb(1 2 3)", "oklch(50% 0.1 20)"]
        );
    }

    #[test]
    fn comments_text_and_anchors_have_none() {
        for (file, text) in [
            ("a.ts", "// #fff"),
            ("a.ts", "// \"#fff\""),
            ("a.ts", "/*\n '#fff'\n*/"),
            ("a.ts", "const a = red;"),
            ("a.ts", "const a = \"red\";"),
            ("a.ts", "class A { #add = 1 }"),
            ("a.yaml", "a: b # abc"),
            ("a.yaml", "# abc"),
            ("a.html", "<p>closes #123</p>"),
            ("a.html", "<a href=\"#add\">a</a>"),
            ("a.html", "<a href=\"/page#add\">a</a>"),
            ("a.html", "<p title=\"&#123;\">a</p>"),
            ("a.html", "<!-- <p style=\"color: #fff\"> -->"),
            ("a.tsx", "const a = <a href=\"#add\">a</a>;"),
            ("a.svg", "<use fill=\"url(#add)\"/>"),
        ] {
            assert!(in_file(file, text).is_empty(), "{file}: {text}");
        }
    }

    #[test]
    fn a_variable_takes_the_color_of_its_definition() {
        let text = "\
:root { --a: #fff; --b: var(--a); }
.x { --a: red; color: var(--a); }
.y { --a: blue; /* --a: lime; */ }
--loop: var(--pool);
--pool: var(--loop);";
        let vars = CssVariables::read(text.lines());
        let white = Some([1.0; 4]);
        let red = Some([1.0, 0.0, 0.0, 1.0]);
        let blue = Some([0.0, 0.0, 1.0, 1.0]);
        assert_eq!(vars.color("--a", 0), white);
        assert_eq!(vars.color("--a", 1), red, "the last one before");
        assert_eq!(vars.color("--a", 9), blue);
        assert_eq!(vars.color("--b", 9), white, "from where it is defined");
        assert_eq!(vars.color("--loop", 9), None);
        assert_eq!(vars.color("--none", 9), None);
        // Used before it is defined: the first one.
        let late = CssVariables::read("a\n--x: red;\n--x: blue;".lines());
        assert_eq!(late.color("--x", 0), red);

        let used = |line: &str| {
            let found = find(line, true, None, &|name| vars.color(name, 9));
            found.first().map(|c| (c.rgba, c.format))
        };
        let variable = |rgba: Option<[f32; 4]>| rgba.map(|c| (c, ColorFormat::Variable));
        assert_eq!(used("  color: var(--a);"), variable(blue));
        assert_eq!(used("  color: var(--none, red);"), variable(red));
        assert_eq!(used("  color: var(--none, var(--a));"), variable(blue));
        assert_eq!(used("  color: var(--none);"), None);
        assert_eq!(used("  color: var(--loop);"), None);

        // Eight links are followed, not nine.
        let chain = |links: usize| {
            let mut text = String::from("--v1: red;\n");
            for i in 2..=links {
                text += &format!("--v{i}: var(--v{});\n", i - 1);
            }
            CssVariables::read(text.lines()).color(&format!("--v{links}"), 99)
        };
        assert_eq!(chain(8), red);
        assert_eq!(chain(9), None);
    }

    #[test]
    fn the_names_are_sorted() {
        assert!(NAMES.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(NAMES.len(), 148);
    }
}
