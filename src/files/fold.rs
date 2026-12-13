//! Foldable ranges of the editor (SPEC 22). Computed by `lint-worker`, never
//! on the UI thread.

use std::path::Path;

use crate::lint::local::scan_delimiters;

/// A foldable range: `start_line` stays visible, `start_line + 1..=end_line`
/// hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FoldRange {
    /// 0-based.
    pub start_line: u32,
    /// 0-based, inclusive, greater than `start_line`.
    pub end_line: u32,
}

/// How the ranges of a file are found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldStrategy {
    /// Brace languages: `lint::local`'s delimiter scanner.
    Brackets,
    /// Python, YAML, TOML, plain text.
    Indentation,
    /// Markdown, MDX.
    Headings,
}

pub fn strategy_for(path: &Path) -> FoldStrategy {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "mdx" => FoldStrategy::Headings,
        "py" | "pyi" | "yaml" | "yml" | "toml" => FoldStrategy::Indentation,
        _ => FoldStrategy::Brackets,
    }
}

/// The ranges of `text`, sorted by start line, one per start line. A brace
/// file without any multi line pair folds by indentation.
pub fn compute(path: &Path, text: &str, tab_size: u8) -> Vec<FoldRange> {
    let ranges = match strategy_for(path) {
        FoldStrategy::Brackets => {
            let ranges = brackets(path, text);
            if ranges.is_empty() {
                indentation(text, tab_size)
            } else {
                ranges
            }
        }
        FoldStrategy::Indentation => indentation(text, tab_size),
        FoldStrategy::Headings => headings(text),
    };
    one_per_start(ranges)
}

/// Sorted by start line, keeping the widest range of each.
fn one_per_start(mut ranges: Vec<FoldRange>) -> Vec<FoldRange> {
    ranges.sort_unstable_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(b.end_line.cmp(&a.end_line))
    });
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}

/// Pairs that open on one line and close further down. The closing line stays
/// visible, so `} else {` keeps its own fold.
fn brackets(path: &Path, text: &str) -> Vec<FoldRange> {
    let mut open: Vec<(char, u32)> = Vec::new();
    let mut ranges = Vec::new();
    scan_delimiters(path, text, |c, line, _| match c {
        '(' | '[' | '{' => open.push((c, line)),
        _ => {
            let partner = match c {
                ')' => '(',
                ']' => '[',
                _ => '{',
            };
            // Unclosed openers above the partner are dropped with it.
            let Some(at) = open.iter().rposition(|&(o, _)| o == partner) else {
                return;
            };
            let (_, start_line) = open[at];
            open.truncate(at);
            if line > start_line + 1 {
                ranges.push(FoldRange {
                    start_line,
                    end_line: line - 1,
                });
            }
        }
    });
    ranges
}

/// A line folds the deeper indented lines below it; blank lines inside are
/// part of the block, trailing ones are not.
fn indentation(text: &str, tab_size: u8) -> Vec<FoldRange> {
    let tab = usize::from(tab_size.max(1));
    let mut ranges = Vec::new();
    // Open blocks: indentation column and line.
    let mut open: Vec<(usize, u32)> = Vec::new();
    let mut last = 0u32;
    let mut close = |open: &mut Vec<(usize, u32)>, column: usize, last: u32| {
        while let Some(&(indent, start_line)) = open.last() {
            if indent < column {
                break;
            }
            open.pop();
            if last > start_line {
                ranges.push(FoldRange {
                    start_line,
                    end_line: last,
                });
            }
        }
    };
    for (i, line) in text.lines().enumerate() {
        let mut column = 0;
        let mut blank = true;
        for c in line.chars() {
            match c {
                ' ' => column += 1,
                '\t' => column = (column / tab + 1) * tab,
                c if c.is_whitespace() => column += 1,
                _ => {
                    blank = false;
                    break;
                }
            }
        }
        if blank {
            continue;
        }
        close(&mut open, column, last);
        open.push((column, i as u32));
        last = i as u32;
    }
    close(&mut open, 0, last);
    ranges
}

/// A heading folds up to the next one of the same or a higher level. `#`
/// inside fenced code is not a heading.
fn headings(text: &str) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let mut open: Vec<(usize, u32)> = Vec::new();
    let mut fence: Option<&str> = None;
    let mut last = 0u32;
    let mut close = |open: &mut Vec<(usize, u32)>, level: usize, last: u32| {
        while let Some(&(above, start_line)) = open.last() {
            if above < level {
                break;
            }
            open.pop();
            if last > start_line {
                ranges.push(FoldRange {
                    start_line,
                    end_line: last,
                });
            }
        }
    };
    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some(mark) = fence {
            if trimmed.starts_with(mark) {
                fence = None;
            }
        } else if let Some(mark) = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m)) {
            fence = Some(mark);
        } else {
            let level = trimmed.len() - trimmed.trim_start_matches('#').len();
            let rest = &trimmed[level..];
            if (1..=6).contains(&level) && (rest.is_empty() || rest.starts_with([' ', '\t'])) {
                close(&mut open, level, last);
                open.push((level, i as u32));
            }
        }
        if !trimmed.is_empty() {
            last = i as u32;
        }
    }
    close(&mut open, 0, last);
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folds(name: &str, text: &str) -> Vec<(u32, u32)> {
        compute(Path::new(name), text, 4)
            .iter()
            .map(|r| (r.start_line, r.end_line))
            .collect()
    }

    #[test]
    fn brackets_fold_the_inner_lines_and_skip_strings_and_comments() {
        let code = "fn f(\n    a: u8,\n) {\n    if a > 0 {\n        g(\"{\");\n    } else {\n        // {\n    }\n}\n";
        assert_eq!(folds("a.rs", code), [(0, 1), (2, 7), (3, 4), (5, 6)]);
        // Nothing to fold: opened and closed on neighbor lines.
        assert_eq!(folds("a.rs", "let a = {\n};\n"), []);
        assert_eq!(
            folds("a.json", "{\n  \"a\": [\n    1\n  ]\n}\n"),
            [(0, 3), (1, 2)]
        );
    }

    #[test]
    fn indentation_folds_deeper_lines_without_trailing_blanks() {
        let code = "def f():\n    if x:\n\n        y()\n\n\nz = 1\n";
        assert_eq!(folds("a.py", code), [(0, 3), (1, 3)]);
        assert_eq!(
            folds("a.yaml", "a:\n  b:\n    c: 1\nd: 2\n"),
            [(0, 2), (1, 2)]
        );
        // A brace file without pairs falls back to indentation.
        assert_eq!(folds("a.rb", "def f\n  1\nend\n"), [(0, 1)]);
    }

    #[test]
    fn headings_fold_their_section_and_ignore_fenced_code() {
        let text = "# A\n\n## B\n```sh\n# not a heading\n```\n\n## C\ntext\n# D\n";
        assert_eq!(folds("a.md", text), [(0, 8), (2, 5), (7, 8)]);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "timed in release builds")]
    fn ten_thousand_lines_fold_in_under_5_ms() {
        let code = "fn f(a: u8) {\n    let s = \"{ text }\"; // {\n    g(a);\n    h([1, 2]);\n}\n"
            .repeat(2_000);
        let started = std::time::Instant::now();
        let ranges = compute(Path::new("big.rs"), &code, 4);
        let took = started.elapsed();
        assert_eq!(ranges.len(), 2_000);
        assert!(took.as_millis() < 5, "{took:?}");
    }
}
