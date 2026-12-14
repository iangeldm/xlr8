//! The text of a PDF (SPEC 23): extracted page by page, selected by dragging
//! and searched. A run is one glyph, or the blank between two words or lines.

use std::collections::HashMap;
use std::sync::Arc;

use crate::files::document::MAX_MATCHES;
use crate::media::TextRun;

/// Pages whose text is being extracted at once: rendering keeps its turn.
const IN_FLIGHT: usize = 4;

/// The runs of one page.
#[derive(Debug, Default)]
pub struct PageText {
    pub runs: Arc<[TextRun]>,
}

impl PageText {
    /// The text to search, a line break read as a space, and where each run
    /// starts in it.
    fn haystack(&self, case_sensitive: bool) -> (String, Vec<usize>) {
        let mut text = String::new();
        let mut starts = Vec::with_capacity(self.runs.len());
        for run in self.runs.iter() {
            starts.push(text.len());
            if run.text == "\n" {
                text.push(' ');
            } else if case_sensitive {
                text.push_str(&run.text);
            } else {
                text.extend(run.text.chars().flat_map(char::to_lowercase));
            }
        }
        (text, starts)
    }

    /// The run at `[x, y]`, or the nearest: its line first, then along it.
    fn run_at(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let distance = |run: &TextRun| {
            let [left, top, w, h] = run.rect;
            let dx = (left - x).max(x - left - w).max(0.0);
            let dy = (top - y).max(y - top - h).max(0.0);
            (dy, dx)
        };
        self.runs
            .iter()
            .enumerate()
            .filter(|(_, run)| run.rect[2] > 0.0)
            .min_by(|(_, a), (_, b)| {
                let (a, b) = (distance(a), distance(b));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            })
            .map(|(i, _)| i)
    }

    /// One rectangle per line of the runs `first..=last`, in page points.
    pub fn rects(&self, first: usize, last: usize) -> Vec<[f32; 4]> {
        let mut rects: Vec<[f32; 4]> = Vec::new();
        let runs = self
            .runs
            .get(first..=last.min(self.runs.len().saturating_sub(1)));
        for run in runs.unwrap_or_default() {
            let [x, y, w, h] = run.rect;
            if w <= 0.0 {
                continue;
            }
            match rects.last_mut() {
                // Same line: one rectangle.
                Some(last) if (last[1] - y).abs() < h * 0.5 && x >= last[0] - h => {
                    let right = (last[0] + last[2]).max(x + w);
                    let bottom = (last[1] + last[3]).max(y + h);
                    last[0] = last[0].min(x);
                    last[1] = last[1].min(y);
                    (last[2], last[3]) = (right - last[0], bottom - last[1]);
                }
                _ => rects.push(run.rect),
            }
        }
        rects
    }
}

/// A place in the document: a page and a point of it, in points. It holds
/// before the page's text arrives.
pub type Spot = (u32, [f32; 2]);

/// The text asked for and received, and what is selected in it.
#[derive(Debug, Default)]
pub struct Text {
    /// `None` while it is being extracted.
    pages: HashMap<u32, Option<PageText>>,
    pub selection: Option<(Spot, Spot)>,
}

impl Text {
    pub fn page(&self, page: u32) -> Option<&PageText> {
        self.pages.get(&page)?.as_ref()
    }

    pub fn received(&mut self, page: u32, runs: Arc<[TextRun]>) {
        self.pages.insert(page, Some(PageText { runs }));
    }

    /// Which of `needed` to extract now.
    pub fn want(&mut self, needed: impl Iterator<Item = u32>) -> Vec<u32> {
        let mut in_flight = self.pages.values().filter(|p| p.is_none()).count();
        let mut asked = Vec::new();
        for page in needed {
            if in_flight >= IN_FLIGHT {
                break;
            }
            self.pages.entry(page).or_insert_with(|| {
                in_flight += 1;
                asked.push(page);
                None
            });
        }
        asked
    }

    /// Every one of the `total` pages arrived.
    pub fn complete(&self, total: usize) -> bool {
        self.pages.values().filter(|p| p.is_some()).count() >= total
    }

    /// No page of the whole document has text: it is scanned.
    pub fn empty(&self, total: usize) -> bool {
        self.complete(total) && self.pages.values().flatten().all(|p| p.runs.is_empty())
    }

    /// The selected runs of `page`, `(first, last)`.
    pub fn selected(&self, page: u32) -> Option<(usize, usize)> {
        let (a, b) = self.selection?;
        // A press without a drag selects nothing.
        if a == b || page < a.0.min(b.0) || page > a.0.max(b.0) {
            return None;
        }
        let text = self.page(page)?;
        let end = text.runs.len().checked_sub(1)?;
        let run = |spot: Spot| text.run_at(spot.1);
        let (from, to) = (
            if a.0 <= b.0 { a } else { b },
            if a.0 <= b.0 { b } else { a },
        );
        let first = if page == from.0 { run(from)? } else { 0 };
        let last = if page == to.0 { run(to)? } else { end };
        // Both ends on this page may have been dragged upwards.
        Some((first.min(last), first.max(last)))
    }

    /// The selected text, pages apart by a line break.
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let pages: Vec<String> = (a.0.min(b.0)..=a.0.max(b.0))
            .filter_map(|page| {
                let (first, last) = self.selected(page)?;
                let runs = self.page(page)?.runs.get(first..=last)?;
                Some(runs.iter().map(|r| r.text.as_str()).collect())
            })
            .collect();
        let text = pages.join("\n");
        (!text.is_empty()).then_some(text)
    }

    /// Matches of `needle` on a single `page` (O(page) incremental search).
    pub fn find_on_page(
        &self,
        page: u32,
        needle: &str,
        case_sensitive: bool,
    ) -> Vec<(u32, u32, u32)> {
        let needle = if case_sensitive {
            needle.to_owned()
        } else {
            needle.to_lowercase()
        };
        let mut matches = Vec::new();
        if needle.is_empty() {
            return matches;
        }
        let Some(text) = self.page(page) else {
            return matches;
        };
        let (haystack, starts) = text.haystack(case_sensitive);
        let run = |at: usize| {
            u32::try_from(starts.partition_point(|&s| s <= at).saturating_sub(1))
                .unwrap_or(u32::MAX)
        };
        for (at, found) in haystack.match_indices(&needle) {
            matches.push((page, run(at), run(at + found.len() - 1)));
            if matches.len() >= MAX_MATCHES {
                break;
            }
        }
        matches
    }

    /// Merges newly found matches for `page` into `existing` in page order,
    /// replacing any previous matches for `page` and respecting `MAX_MATCHES`.
    pub fn merge_page_matches(
        existing: &mut Vec<(u32, u32, u32)>,
        page: u32,
        page_matches: Vec<(u32, u32, u32)>,
    ) {
        existing.retain(|m| m.0 != page);
        if page_matches.is_empty() {
            return;
        }
        let pos = existing.partition_point(|m| m.0 < page);
        existing.splice(pos..pos, page_matches);
        existing.truncate(MAX_MATCHES);
    }

    /// Every match of `needle` in the pages received, in order:
    /// `(page, first run, last run)`.
    pub fn find(&self, needle: &str, case_sensitive: bool) -> Vec<(u32, u32, u32)> {
        if needle.is_empty() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        let mut pages: Vec<u32> = self.pages.keys().copied().collect();
        pages.sort_unstable();
        for page in pages {
            let remaining = MAX_MATCHES.saturating_sub(matches.len());
            if remaining == 0 {
                break;
            }
            let found = self.find_on_page(page, needle, case_sensitive);
            matches.extend(found.into_iter().take(remaining));
        }
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// «ab cd» on one line and «Ef» below: 10 points per glyph.
    fn runs() -> Arc<[TextRun]> {
        let run = |text: &str, x: f32, y: f32, w: f32| TextRun {
            text: text.to_owned(),
            rect: [x, y, w, 10.0],
        };
        vec![
            run("a", 0.0, 0.0, 10.0),
            run("b", 10.0, 0.0, 10.0),
            run(" ", 20.0, 0.0, 0.0),
            run("c", 30.0, 0.0, 10.0),
            run("d", 40.0, 0.0, 10.0),
            run("\n", 50.0, 0.0, 0.0),
            run("E", 0.0, 20.0, 10.0),
            run("f", 10.0, 20.0, 10.0),
        ]
        .into()
    }

    fn text() -> Text {
        let mut text = Text::default();
        text.received(0, runs());
        text.received(1, runs());
        text
    }

    #[test]
    fn a_drag_selects_from_one_glyph_to_another() {
        let mut t = text();
        t.selection = Some(((0, [11.0, 5.0]), (0, [45.0, 5.0])));
        assert_eq!(t.selected_text().as_deref(), Some("b cd"));
        // Upwards, across lines.
        t.selection = Some(((0, [15.0, 25.0]), (0, [35.0, 5.0])));
        assert_eq!(t.selected_text().as_deref(), Some("cd\nEf"));
        // Across pages.
        t.selection = Some(((1, [5.0, 5.0]), (0, [5.0, 25.0])));
        assert_eq!(t.selected_text().as_deref(), Some("Ef\na"));
        t.selection = Some(((0, [1.0, 1.0]), (0, [1.0, 1.0])));
        assert_eq!(t.selected_text(), None);
    }

    #[test]
    fn a_search_finds_words_across_lines_and_pages() {
        let t = text();
        assert_eq!(t.find("CD e", false), [(0, 3, 6), (1, 3, 6)]);
        assert_eq!(t.find("CD e", true), []);
        assert_eq!(t.find("ef", false).len(), 2);
        assert_eq!(t.find("", false), []);
    }

    #[test]
    fn incremental_page_search_matches_full_search_in_order() {
        let mut t = Text::default();
        let mut incremental = Vec::new();
        // Receive page 1 before page 0 to verify page-ordered merge.
        t.received(1, runs());
        let m1 = t.find_on_page(1, "cd e", false);
        Text::merge_page_matches(&mut incremental, 1, m1);
        t.received(0, runs());
        let m0 = t.find_on_page(0, "cd e", false);
        Text::merge_page_matches(&mut incremental, 0, m0);
        assert_eq!(incremental, t.find("cd e", false));
    }

    #[test]
    fn a_match_gets_one_rectangle_per_line() {
        let t = text();
        let page = t.page(0).unwrap();
        assert_eq!(
            page.rects(3, 7),
            [[30.0, 0.0, 20.0, 10.0], [0.0, 20.0, 20.0, 10.0]]
        );
    }

    #[test]
    fn pages_are_extracted_a_few_at_a_time() {
        let mut t = Text::default();
        assert_eq!(t.want(0..10), [0, 1, 2, 3]);
        assert_eq!(t.want(0..10), Vec::<u32>::new());
        t.received(0, Arc::from([]));
        assert_eq!(t.want(0..10), [4]);
        assert!(!t.complete(5));
        for page in 1..5 {
            t.received(page, Arc::from([]));
        }
        assert!(t.empty(5));
    }
}
