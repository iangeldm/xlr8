//! Foldable ranges of the editor (SPEC 22). Computed by `lint-worker`, never
//! on the UI thread.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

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

/// The fold state of one editor tab, kept in memory only. Scroll positions
/// count visible rows; [`Folds::row_of`] and [`Folds::line_of`] convert
/// them to buffer lines.
#[derive(Debug, Default)]
pub struct Folds {
    /// Sorted by start line, one per start line.
    ranges: Arc<[FoldRange]>,
    /// Folded start lines, each with the text of its line to follow it
    /// through edits.
    folded: BTreeMap<u32, String>,
    /// The hidden stretches, sorted and disjoint: first and last line, and
    /// how many lines are hidden before the first.
    hidden: Vec<(u32, u32, u32)>,
    /// Line count of the text `ranges` and `folded` refer to.
    lines: usize,
    /// Bumps when the hidden lines change.
    pub revision: u64,
}

impl Folds {
    pub fn ranges(&self) -> &[FoldRange] {
        &self.ranges
    }

    /// The range that starts at `line`.
    pub fn range_at(&self, line: u32) -> Option<FoldRange> {
        let at = self.ranges.binary_search_by_key(&line, |r| r.start_line);
        at.ok().map(|i| self.ranges[i])
    }

    pub fn is_folded(&self, line: u32) -> bool {
        self.folded.contains_key(&line)
    }

    /// Takes a new computation over a text of `lines` lines: what was folded
    /// and no longer starts a range unfolds.
    pub fn set_ranges(&mut self, ranges: Arc<[FoldRange]>, lines: usize) {
        self.ranges = ranges;
        self.lines = lines;
        let starts = &self.ranges;
        self.folded
            .retain(|line, _| starts.binary_search_by_key(line, |r| r.start_line).is_ok());
        self.rebuild();
    }

    pub fn clear(&mut self) {
        *self = Self {
            revision: self.revision + 1,
            ..Self::default()
        };
    }

    /// Folds the range starting at `line`, whose text is `header`.
    pub fn fold(&mut self, line: u32, header: &str) -> bool {
        if self.range_at(line).is_none() || self.is_folded(line) {
            return false;
        }
        self.folded.insert(line, header.to_owned());
        self.rebuild();
        true
    }

    pub fn unfold(&mut self, line: u32) -> bool {
        let done = self.folded.remove(&line).is_some();
        if done {
            self.rebuild();
        }
        done
    }

    /// The innermost unfolded range holding `line`.
    pub fn innermost_open(&self, line: u32) -> Option<FoldRange> {
        self.ranges
            .iter()
            .rev()
            .find(|r| (r.start_line..=r.end_line).contains(&line) && !self.is_folded(r.start_line))
            .copied()
    }

    /// The innermost folded range holding `line`.
    pub fn innermost_folded(&self, line: u32) -> Option<u32> {
        self.ranges
            .iter()
            .rev()
            .find(|r| (r.start_line..=r.end_line).contains(&line) && self.is_folded(r.start_line))
            .map(|r| r.start_line)
    }

    #[cfg(test)]
    pub fn fold_all<'a>(&mut self, header: impl Fn(u32) -> &'a str) {
        for r in self.ranges.iter() {
            self.folded
                .entry(r.start_line)
                .or_insert_with(|| header(r.start_line).to_owned());
        }
        self.rebuild();
    }

    pub fn unfold_all(&mut self) {
        self.folded.clear();
        self.rebuild();
    }

    /// Unfolds whatever hides `line`: the cursor went there.
    pub fn reveal(&mut self, line: u32) -> bool {
        if !self.is_hidden(line) {
            return false;
        }
        let ranges = &self.ranges;
        self.folded.retain(|&start, _| {
            ranges
                .binary_search_by_key(&start, |r| r.start_line)
                .is_ok_and(|i| !(start < line && line <= ranges[i].end_line))
        });
        self.rebuild();
        true
    }

    /// The hidden stretch holding `line`.
    fn stretch(&self, line: u32) -> Option<(u32, u32, u32)> {
        let after = self.hidden.partition_point(|&(first, ..)| first <= line);
        let &stretch = self.hidden.get(after.checked_sub(1)?)?;
        (line <= stretch.1).then_some(stretch)
    }

    pub fn is_hidden(&self, line: u32) -> bool {
        self.stretch(line).is_some()
    }

    /// Visible rows of a text of `lines` lines.
    pub fn visible_count(&self, lines: usize) -> usize {
        let hidden: usize = self
            .hidden
            .iter()
            .map(|&(first, last, _)| {
                (last as usize + 1)
                    .min(lines)
                    .saturating_sub(first as usize)
            })
            .sum();
        lines - hidden.min(lines)
    }

    /// Visible row of `line`; a hidden line answers with its header's.
    pub fn row_of(&self, line: usize) -> usize {
        let at = u32::try_from(line).unwrap_or(u32::MAX);
        let after = self.hidden.partition_point(|&(first, ..)| first <= at);
        let Some(&(first, last, before)) = after.checked_sub(1).and_then(|i| self.hidden.get(i))
        else {
            return line;
        };
        if at <= last {
            (first - before).saturating_sub(1) as usize
        } else {
            line - (before + last - first + 1) as usize
        }
    }

    /// Buffer line of visible row `row`.
    pub fn line_of(&self, row: usize) -> usize {
        let at = u32::try_from(row).unwrap_or(u32::MAX);
        // Stretches whose first hidden line comes at or before this row.
        let after = self
            .hidden
            .partition_point(|&(first, _, before)| first - before <= at);
        match after.checked_sub(1).and_then(|i| self.hidden.get(i)) {
            Some(&(first, last, before)) => row + (before + last - first + 1) as usize,
            None => row,
        }
    }

    /// Follows an edit starting at line `from` that left `count` lines: what
    /// is below moves with the added or removed lines.
    pub fn shift<'a>(&mut self, from: usize, count: usize, line: impl Fn(u32) -> &'a str) {
        let delta = count as i64 - self.lines as i64;
        self.lines = count;
        if delta == 0 || (self.ranges.is_empty() && self.folded.is_empty()) {
            return;
        }
        let from = u32::try_from(from).unwrap_or(u32::MAX);
        let moved = |l: u32| u32::try_from(i64::from(l) + delta).ok();
        // A line inserted above a folded header at its first column moves
        // the header itself.
        let pushed = self.folded.get(&from).is_some_and(|header| {
            line(from) != header && moved(from).is_some_and(|to| line(to) == header)
        });
        let new_start = |start: u32| -> Option<u32> {
            if start > from || (pushed && start == from) {
                // Lines removed with the edit take their folds along.
                moved(start).filter(|&to| to >= from)
            } else {
                Some(start)
            }
        };
        self.ranges = self
            .ranges
            .iter()
            .filter_map(|r| {
                let start_line = new_start(r.start_line)?;
                let end_line = if r.end_line >= from {
                    moved(r.end_line)?
                } else {
                    r.end_line
                };
                (end_line > start_line).then_some(FoldRange {
                    start_line,
                    end_line,
                })
            })
            .collect();
        self.folded = std::mem::take(&mut self.folded)
            .into_iter()
            .filter_map(|(start, header)| Some((new_start(start)?, header)))
            .filter(|(start, _)| self.range_at(*start).is_some())
            .collect();
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.revision += 1;
        self.hidden.clear();
        let mut before = 0;
        for &start in self.folded.keys() {
            let Some(range) = self.range_at(start) else {
                continue;
            };
            let (first, last) = (start + 1, range.end_line);
            match self.hidden.last_mut() {
                // Nested inside, or touching, the previous stretch.
                Some(prev) if first <= prev.1 + 1 => {
                    if last > prev.1 {
                        before += last - prev.1;
                        prev.1 = last;
                    }
                }
                _ => {
                    self.hidden.push((first, last, before));
                    before += last - first + 1;
                }
            }
        }
    }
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

    fn state(lines: usize, ranges: &[(u32, u32)]) -> Folds {
        let mut folds = Folds::default();
        folds.set_ranges(
            ranges
                .iter()
                .map(|&(start_line, end_line)| FoldRange {
                    start_line,
                    end_line,
                })
                .collect(),
            lines,
        );
        folds
    }

    fn visible(folds: &Folds, lines: usize) -> Vec<usize> {
        (0..folds.visible_count(lines))
            .map(|row| folds.line_of(row))
            .collect()
    }

    #[test]
    fn rows_and_lines_map_with_nested_and_touching_folds() {
        let mut folds = state(12, &[(1, 6), (2, 4), (7, 8)]);
        assert!(folds.fold(2, ""));
        assert_eq!(visible(&folds, 12), [0, 1, 2, 5, 6, 7, 8, 9, 10, 11]);
        assert!(folds.fold(1, ""));
        assert!(folds.fold(7, ""));
        assert_eq!(visible(&folds, 12), [0, 1, 7, 9, 10, 11]);
        for (row, line) in [(0, 0), (1, 1), (2, 7), (3, 9), (5, 11)] {
            assert_eq!(folds.row_of(line), row, "line {line}");
        }
        // Hidden lines answer with their header's row.
        assert_eq!((folds.row_of(4), folds.row_of(8)), (1, 2));
    }

    #[test]
    fn the_cursor_reveals_every_fold_around_it() {
        let mut folds = state(12, &[(1, 6), (2, 4), (7, 8)]);
        folds.fold_all(|_| "");
        assert!(!folds.reveal(1), "the header is visible");
        assert!(folds.reveal(3));
        assert_eq!(visible(&folds, 12), [0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11]);
        assert_eq!(folds.innermost_open(3).map(|r| r.start_line), Some(2));
        assert_eq!(folds.innermost_folded(8), Some(7));
    }

    #[test]
    fn edits_move_folds_and_a_new_computation_drops_the_gone_ones() {
        let text = ["a", "b {", "x", "}"];
        let mut folds = state(4, &[(1, 2)]);
        assert!(folds.fold(1, "b {"));
        // A line added above.
        let added = ["a", "new", "b {", "x", "}"];
        folds.shift(0, 5, |l| added[l as usize]);
        assert!(folds.is_folded(2));
        // Enter at the header's first column pushes it down too.
        let pushed = ["a", "new", "", "b {", "x", "}"];
        folds.shift(2, 6, |l| pushed[l as usize]);
        assert!(folds.is_folded(3));
        folds.shift(0, 4, |l| text[l as usize]);
        assert!(folds.is_folded(1));
        folds.set_ranges(Arc::from([]), 4);
        assert!(!folds.is_folded(1));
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
