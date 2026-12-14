//! Indentation levels for the editor's guides (SPEC 22). Pure and bounded:
//! the painter only asks for the lines on screen and the block around the
//! cursor.

/// Lines searched above and below for the neighbors of a blank line or the
/// ends of the cursor's block.
const SCAN_LIMIT: usize = 5_000;

/// The active guide: its level (0 is the column of unindented code) and the
/// lines (inclusive) of the block it marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveGuide {
    pub level: usize,
    pub first: usize,
    pub last: usize,
}

/// Indentation level of `line` for tab stops of `tab_size` columns; `None`
/// when the line is blank.
fn own_level(line: &str, tab_size: usize) -> Option<usize> {
    let tab = tab_size.max(1);
    let mut col = 0;
    for c in line.chars() {
        match c {
            ' ' => col += 1,
            '\t' => col = (col / tab + 1) * tab,
            c if c.is_whitespace() => col += 1,
            // A partly indented line still belongs to the level it starts.
            _ => return Some(col.div_ceil(tab)),
        }
    }
    None
}

/// Levels of the lines of a document, read through `line`.
pub struct Indents<'a, F: Fn(usize) -> &'a str> {
    line: F,
    count: usize,
    tab_size: usize,
}

impl<'a, F: Fn(usize) -> &'a str> Indents<'a, F> {
    pub fn new(line: F, count: usize, tab_size: usize) -> Self {
        Self {
            line,
            count,
            tab_size,
        }
    }

    fn own(&self, i: usize) -> Option<usize> {
        own_level((self.line)(i), self.tab_size)
    }

    /// Number of guides of line `i`. A blank line takes the deeper of its
    /// nearest non blank neighbors.
    pub fn level(&self, i: usize) -> usize {
        if i >= self.count {
            return 0;
        }
        if let Some(level) = self.own(i) {
            return level;
        }
        let above = (i.saturating_sub(SCAN_LIMIT)..i)
            .rev()
            .find_map(|j| self.own(j));
        let below = (i + 1..self.count.min(i + SCAN_LIMIT)).find_map(|j| self.own(j));
        above.max(below).unwrap_or(0)
    }

    /// The guide of the block holding the cursor's line: the block it opens,
    /// or else the one it is inside. `None` at the top level.
    pub fn active(&self, cursor: usize) -> Option<ActiveGuide> {
        if cursor >= self.count {
            return None;
        }
        let own = self.level(cursor);
        let opens = (cursor + 1..self.count.min(cursor + SCAN_LIMIT))
            .find(|&j| self.own(j).is_some())
            .filter(|&j| self.level(j) > own);
        let (level, anchor) = match opens {
            Some(next) => (own, next),
            None => (own.checked_sub(1)?, cursor),
        };
        let inside = |i: usize| self.level(i) > level;
        let mut first = anchor;
        while first > 0 && anchor - first < SCAN_LIMIT && inside(first - 1) {
            first -= 1;
        }
        let mut last = anchor;
        while last + 1 < self.count && last - anchor < SCAN_LIMIT && inside(last + 1) {
            last += 1;
        }
        Some(ActiveGuide { level, first, last })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: [&str; 6] = [
        "fn main() {",
        "    if x {",
        "",
        "        y();",
        "    }",
        "}",
    ];

    fn indents() -> Indents<'static, impl Fn(usize) -> &'static str> {
        Indents::new(|i| CODE[i], CODE.len(), 4)
    }

    #[test]
    fn levels_count_tab_stops_and_blank_lines_take_the_deeper_neighbor() {
        let levels: Vec<_> = (0..CODE.len()).map(|i| indents().level(i)).collect();
        assert_eq!(levels, [0, 1, 2, 2, 1, 0]);
        assert_eq!(own_level("  x", 4), Some(1));
        assert_eq!(own_level("\t\tx", 4), Some(2));
        assert_eq!(own_level("   ", 4), None);
    }

    #[test]
    fn the_active_guide_is_the_block_the_cursor_opens_or_is_in() {
        let active = |line| indents().active(line);
        let guide = |level, first, last| Some(ActiveGuide { level, first, last });
        // On `fn main() {`: the body it opens.
        assert_eq!(active(0), guide(0, 1, 4));
        // On `if x {`: the inner block.
        assert_eq!(active(1), guide(1, 2, 3));
        assert_eq!(active(3), guide(1, 2, 3));
        // On the closing brace of the `if`: the function's body.
        assert_eq!(active(4), guide(0, 1, 4));
        assert_eq!(active(5), None);
    }
}

// ---------------------------------------------------------------------------
// Per-file indentation detection (.editorconfig -> content -> config fallback, SPEC 24)
// ---------------------------------------------------------------------------

/// Effective indentation settings for one open editor tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIndent {
    pub tab_size: u8,
    pub insert_spaces: bool,
}

impl FileIndent {
    /// Label shown in the editor footer («Spaces: 2», «Spaces: 4», «Tabs»).
    pub fn footer_label(self) -> String {
        if self.insert_spaces {
            format!("Spaces: {}", self.tab_size.clamp(1, 8))
        } else {
            "Tabs".to_owned()
        }
    }

    /// Cycles through Spaces: 2 -> Spaces: 4 -> Spaces: 8 -> Tabs -> Spaces: 2
    /// when the user clicks the footer indicator (in memory only).
    pub fn cycle(self) -> Self {
        if self.insert_spaces {
            match self.tab_size {
                0..=2 => Self {
                    tab_size: 4,
                    insert_spaces: true,
                },
                3..=4 => Self {
                    tab_size: 8,
                    insert_spaces: true,
                },
                _ => Self {
                    tab_size: 4,
                    insert_spaces: false,
                },
            }
        } else {
            Self {
                tab_size: 2,
                insert_spaces: true,
            }
        }
    }
}

/// Detects indentation for `path` with `text`, falling back to `fallback`.
pub fn detect(path: &std::path::Path, text: &str, fallback: FileIndent) -> FileIndent {
    let content = detect_from_content(text, fallback);
    if let Some(ec) = detect_from_editorconfig(path, content) {
        return ec;
    }
    content
}

/// Scans up to the first 500 lines to detect tabs vs 2/4/8 spaces.
pub fn detect_from_content(text: &str, fallback: FileIndent) -> FileIndent {
    let mut tab_lines = 0usize;
    let mut space_lines = 0usize;
    let mut delta_counts = [0usize; 9];
    let mut prev_spaces: Option<usize> = None;

    for line in text.lines().take(500) {
        if line.trim().is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        if bytes[0] == b'\t' {
            tab_lines += 1;
            prev_spaces = None;
            continue;
        }
        let leading_spaces = bytes.iter().take_while(|&&b| b == b' ').count();
        if leading_spaces >= 2 {
            space_lines += 1;
            if let Some(prev) = prev_spaces {
                let diff = leading_spaces.abs_diff(prev);
                if (2..=8).contains(&diff) {
                    delta_counts[diff] += 1;
                }
            }
            if leading_spaces <= 8 {
                delta_counts[leading_spaces] += 1;
            }
            prev_spaces = Some(leading_spaces);
        } else {
            prev_spaces = Some(0);
        }
    }

    if tab_lines == 0 && space_lines == 0 {
        return fallback;
    }
    if tab_lines > space_lines {
        return FileIndent {
            tab_size: fallback.tab_size.clamp(1, 8),
            insert_spaces: false,
        };
    }

    let best = [2usize, 4, 8]
        .into_iter()
        .max_by_key(|&w| delta_counts[w])
        .filter(|&w| delta_counts[w] > 0)
        .unwrap_or(fallback.tab_size.clamp(1, 8) as usize);

    FileIndent {
        tab_size: best as u8,
        insert_spaces: true,
    }
}

fn detect_from_editorconfig(path: &std::path::Path, base: FileIndent) -> Option<FileIndent> {
    let mut configs = Vec::new();
    let mut dir = path.parent()?;
    for _ in 0..32 {
        let candidate = dir.join(".editorconfig");
        if candidate.is_file()
            && let Ok(text) = std::fs::read_to_string(&candidate)
        {
            let is_root = editorconfig_is_root(&text);
            configs.push(text);
            if is_root {
                break;
            }
        }
        match dir.parent() {
            Some(p) if p != dir => dir = p,
            _ => break,
        }
    }
    if configs.is_empty() {
        return None;
    }

    let file_name = path.file_name()?.to_string_lossy();
    let mut style: Option<bool> = None;
    let mut size: Option<u8> = None;
    let mut tab_width: Option<u8> = None;

    for text in configs.into_iter().rev() {
        let mut active = false;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                active = matches_editorconfig_glob(section.trim(), &file_name);
                continue;
            }
            if !active {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_ascii_lowercase();
            match key.as_str() {
                "indent_style" => match val.as_str() {
                    "space" => style = Some(true),
                    "tab" => style = Some(false),
                    _ => {}
                },
                "indent_size" => {
                    if val == "tab" {
                        if let Some(tw) = tab_width {
                            size = Some(tw);
                        }
                    } else if let Ok(n) = val.parse::<u8>()
                        && (1..=8).contains(&n)
                    {
                        size = Some(n);
                    }
                }
                "tab_width" => {
                    if let Ok(n) = val.parse::<u8>()
                        && (1..=8).contains(&n)
                    {
                        tab_width = Some(n);
                    }
                }
                _ => {}
            }
        }
    }

    if style.is_none() && size.is_none() && tab_width.is_none() {
        return None;
    }
    Some(FileIndent {
        insert_spaces: style.unwrap_or(base.insert_spaces),
        tab_size: size.or(tab_width).unwrap_or(base.tab_size).clamp(1, 8),
    })
}

fn editorconfig_is_root(text: &str) -> bool {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            break;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("root")
            && v.trim().eq_ignore_ascii_case("true")
        {
            return true;
        }
    }
    false
}

fn matches_editorconfig_glob(pattern: &str, file_name: &str) -> bool {
    if let (Some(open), Some(close)) = (pattern.find('{'), pattern.find('}'))
        && open < close
    {
        let prefix = &pattern[..open];
        let suffix = &pattern[close + 1..];
        return pattern[open + 1..close]
            .split(',')
            .any(|alt| matches_simple_glob(&format!("{prefix}{}{suffix}", alt.trim()), file_name));
    }
    matches_simple_glob(pattern, file_name)
}

fn matches_simple_glob(pat: &str, name: &str) -> bool {
    let pat = pat.rsplit('/').next().unwrap_or(pat);
    if pat == "*" {
        return true;
    }
    if let Some(ext) = pat.strip_prefix("*.") {
        return name
            .rsplit_once('.')
            .is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext));
    }
    pat.eq_ignore_ascii_case(name)
}

#[cfg(test)]
mod file_indent_tests {
    use super::*;

    const FALLBACK: FileIndent = FileIndent {
        tab_size: 4,
        insert_spaces: true,
    };

    #[test]
    fn detects_two_spaces_four_spaces_tabs_and_empty() {
        let two = "function a() {\n  const x = 1;\n  if (x) {\n    return x;\n  }\n}\n";
        assert_eq!(
            detect_from_content(two, FALLBACK),
            FileIndent {
                tab_size: 2,
                insert_spaces: true
            }
        );
        assert_eq!(
            detect_from_content(two, FALLBACK).footer_label(),
            "Spaces: 2"
        );

        let four =
            "fn main() {\n    let x = 1;\n    if x > 0 {\n        println!(\"{x}\");\n    }\n}\n";
        assert_eq!(
            detect_from_content(four, FALLBACK),
            FileIndent {
                tab_size: 4,
                insert_spaces: true
            }
        );
        assert_eq!(
            detect_from_content(four, FALLBACK).footer_label(),
            "Spaces: 4"
        );

        let tabs = "func main() {\n\tfmt.Println(\"hi\")\n\tif true {\n\t\treturn\n\t}\n}\n";
        assert_eq!(
            detect_from_content(tabs, FALLBACK),
            FileIndent {
                tab_size: 4,
                insert_spaces: false
            }
        );
        assert_eq!(detect_from_content(tabs, FALLBACK).footer_label(), "Tabs");

        assert_eq!(detect_from_content("", FALLBACK), FALLBACK);
    }

    #[test]
    fn editorconfig_overrides_content() {
        let dir = std::env::temp_dir().join(format!("xlr8_ec_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ec = dir.join(".editorconfig");
        std::fs::write(
            &ec,
            "root = true\n\n[*.{ts,tsx}]\nindent_style = space\nindent_size = 2\n",
        )
        .unwrap();
        let tsx = dir.join("App.tsx");
        let got = detect(&tsx, "function A() {\n    return 1;\n}\n", FALLBACK);
        assert_eq!(
            got,
            FileIndent {
                tab_size: 2,
                insert_spaces: true
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cycle_rotates_through_standard_indents() {
        let s2 = FileIndent {
            tab_size: 2,
            insert_spaces: true,
        };
        let s4 = s2.cycle();
        assert_eq!(s4.footer_label(), "Spaces: 4");
        let s8 = s4.cycle();
        assert_eq!(s8.footer_label(), "Spaces: 8");
        let tabs = s8.cycle();
        assert_eq!(tabs.footer_label(), "Tabs");
        assert_eq!(tabs.cycle(), s2);
    }
}
