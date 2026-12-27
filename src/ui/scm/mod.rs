//! The Source Control panel (SPEC 17), the tools panel tab that replaced
//! Changes: the repo of the focused terminal with its staged and unstaged
//! files in collapsible sections, multi-selection and keyboard navigation.
//!
//! This module holds the panel state and its row/selection model; [`view`]
//! draws it.

pub mod branch_picker;
pub mod graph;
pub mod message;
pub mod view;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::git::{FileChange, RepoChanges};
use crate::ui::layout::Rect;

/// A collapsible section of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScmSection {
    /// Conflicted files of a merge or rebase in progress.
    Merge,
    /// Index vs HEAD.
    Staged,
    /// Working tree vs index, untracked and conflicts included.
    Changes,
    /// The repo's stash entries.
    Stashes,
}

impl ScmSection {
    pub fn title(self) -> &'static str {
        match self {
            Self::Merge => "Merge Changes",
            Self::Staged => "Staged Changes",
            Self::Changes => "Changes",
            Self::Stashes => "Stashes",
        }
    }

    /// Whether file rows of this section show the staged side.
    pub fn staged(self) -> bool {
        self == Self::Staged
    }
}

/// A button shown on a hovered file row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScmRowAction {
    OpenFile,
    Discard,
    Stage,
    Unstage,
    AcceptOurs,
    AcceptTheirs,
    MarkResolved,
}

/// A button shown on a hovered section header: on all of its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScmSectionAction {
    Stage,
    Unstage,
    Discard,
}

/// What a running operation was started from: that button shows a spinner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScmTarget {
    /// A file row's button (or the keyboard or menu on it).
    Row(RowKey, ScmRowAction),
    /// A section header's button.
    Section(ScmSection, ScmSectionAction),
    /// The panel as a whole (context menu, palette).
    Panel,
    /// The Commit button (any commit kind, Undo Last Commit).
    Commit,
    /// The sync button (Publish Branch, Sync, Pull, Push, Fetch).
    Sync,
    /// The merge/rebase banner (Continue, Abort, Merge, Rebase).
    Operation,
    /// A stash row's button.
    Stash(u32, StashAction),
}

/// What the panel knows about the repository.
#[derive(Debug, Clone, Copy)]
pub enum ScmView<'a> {
    /// No answer from git yet.
    Unknown,
    NotRepo,
    Repo(&'a RepoChanges),
}

/// One row of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScmRow {
    Header {
        section: ScmSection,
        count: usize,
        collapsed: bool,
    },
    /// `index` into `RepoChanges::files`; `staged` says which side.
    File { index: usize, staged: bool },
    /// Stash entry `stash@{index}`.
    Stash { index: u32 },
    /// File `file` of the expanded stash `stash`.
    StashFile { stash: u32, file: u32 },
}

/// A button of a hovered stash row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StashAction {
    Apply,
    Pop,
    Drop,
}

/// The Stashes section's rows (after the changes): its header and each
/// entry, with the files of the expanded ones (when listed already).
pub fn stash_rows(
    stashes: &[crate::git::StashInfo],
    collapsed: &HashSet<ScmSection>,
    expanded: &HashSet<u32>,
    files: &HashMap<u32, Vec<String>>,
) -> Vec<ScmRow> {
    if stashes.is_empty() {
        return Vec::new();
    }
    let is_collapsed = collapsed.contains(&ScmSection::Stashes);
    let mut out = vec![ScmRow::Header {
        section: ScmSection::Stashes,
        count: stashes.len(),
        collapsed: is_collapsed,
    }];
    if is_collapsed {
        return out;
    }
    for s in stashes {
        out.push(ScmRow::Stash { index: s.index });
        if expanded.contains(&s.index)
            && let Some(list) = files.get(&s.index)
        {
            out.extend((0..list.len()).map(|f| ScmRow::StashFile {
                stash: s.index,
                file: u32::try_from(f).unwrap_or(u32::MAX),
            }));
        }
    }
    out
}

/// A file row that survives refreshes: its path and side.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowKey {
    pub path: String,
    pub staged: bool,
}

/// How a click changes the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickMode {
    /// Only this row.
    Single,
    /// `Ctrl+click` (`Cmd+click`): toggles this row.
    Toggle,
    /// `Shift+click`: the rows between the anchor and this one.
    Range,
}

/// Identifier of a file row in `WidgetId::ScmFile`.
pub fn row_id(index: usize, staged: bool) -> u32 {
    u32::try_from(index * 2 + usize::from(staged)).unwrap_or(u32::MAX)
}

/// `(index, staged)` of a [`row_id`].
pub fn row_of_id(id: u32) -> (usize, bool) {
    ((id / 2) as usize, id % 2 == 1)
}

/// The rows to show: «Staged Changes» (only when something is staged) then
/// «Changes» (always), each with the files whose path contains `filter`
/// (case ignored). A file changed on both sides shows in both. A collapsed
/// section keeps its header only.
pub fn rows(files: &[FileChange], filter: &str, collapsed: &HashSet<ScmSection>) -> Vec<ScmRow> {
    let needle = filter.trim().to_lowercase();
    let keep = |f: &FileChange| needle.is_empty() || f.path.to_lowercase().contains(&needle);
    let mut out = Vec::new();
    let conflict = |f: &FileChange| f.unstaged == Some(crate::git::ChangeKind::Conflict);
    for section in [ScmSection::Merge, ScmSection::Staged, ScmSection::Changes] {
        let staged = section.staged();
        let members: Vec<usize> = files
            .iter()
            .enumerate()
            .filter(|(_, f)| keep(f))
            .filter(|(_, f)| match section {
                ScmSection::Merge => conflict(f),
                ScmSection::Staged => f.staged.is_some(),
                ScmSection::Changes => f.unstaged.is_some() && !conflict(f),
                ScmSection::Stashes => false,
            })
            .map(|(i, _)| i)
            .collect();
        if section != ScmSection::Changes && members.is_empty() {
            continue;
        }
        let is_collapsed = collapsed.contains(&section);
        out.push(ScmRow::Header {
            section,
            count: members.len(),
            collapsed: is_collapsed,
        });
        if !is_collapsed {
            out.extend(
                members
                    .into_iter()
                    .map(|index| ScmRow::File { index, staged }),
            );
        }
    }
    out
}

/// The file rows of `rows` as keys, top to bottom: the order `Shift+click`
/// and the arrow keys follow.
pub fn file_keys(rows: &[ScmRow], files: &[FileChange]) -> Vec<RowKey> {
    rows.iter()
        .filter_map(|row| match *row {
            ScmRow::File { index, staged } => files.get(index).map(|f| RowKey {
                path: f.path.clone(),
                staged,
            }),
            ScmRow::Header { .. } | ScmRow::Stash { .. } | ScmRow::StashFile { .. } => None,
        })
        .collect()
}

/// `+N −M` of one side; zero parts are left out (`+3` for a new file).
pub fn stat_label(stat: Option<(u32, u32)>) -> (Option<String>, Option<String>) {
    match stat {
        Some((a, d)) => (
            (a > 0).then(|| format!("+{a}")),
            (d > 0).then(|| format!("\u{2212}{d}")),
        ),
        None => (None, None),
    }
}

/// Panel state between frames (in memory only).
#[derive(Debug, Default)]
pub struct ScmPanel {
    pub scroll_y: f32,
    pub max_scroll: f32,
    pub list_rect: Rect,
    pub row_h: f32,
    pub collapsed: HashSet<ScmSection>,
    /// Selected file rows.
    pub selection: Vec<RowKey>,
    /// Where `Shift` ranges start.
    pub anchor: Option<RowKey>,
    /// The keyboard row.
    pub cursor: Option<RowKey>,
    /// Commit message drafts per repo root (in memory only).
    pub drafts: HashMap<PathBuf, message::MessageBox>,
    /// Stash entries opened to show their files.
    pub stash_expanded: HashSet<u32>,
    /// Files of the stash entries listed so far.
    pub stash_files: HashMap<u32, Vec<String>>,
    /// The Graph section.
    pub graph: graph::GraphState,
}

impl ScmPanel {
    pub fn scroll_by(&mut self, delta_px: f32) -> bool {
        let next = (self.scroll_y + delta_px).clamp(0.0, self.max_scroll);
        if (next - self.scroll_y).abs() < 0.5 {
            return false;
        }
        self.scroll_y = next;
        true
    }

    pub fn is_selected(&self, key: &RowKey) -> bool {
        self.selection.contains(key)
    }

    /// Opens or closes `section`.
    pub fn toggle_section(&mut self, section: ScmSection) {
        if !self.collapsed.remove(&section) {
            self.collapsed.insert(section);
        }
    }

    /// A click on `key`; `order` is [`file_keys`] of the shown rows.
    pub fn click(&mut self, key: RowKey, mode: ClickMode, order: &[RowKey]) {
        match mode {
            ClickMode::Single => {
                self.selection = vec![key.clone()];
                self.anchor = Some(key.clone());
            }
            ClickMode::Toggle => {
                if let Some(i) = self.selection.iter().position(|k| *k == key) {
                    self.selection.remove(i);
                } else {
                    self.selection.push(key.clone());
                }
                self.anchor = Some(key.clone());
            }
            ClickMode::Range => {
                let anchor = self.anchor.clone().unwrap_or_else(|| key.clone());
                self.selection = range(order, &anchor, &key);
                self.anchor = Some(anchor);
            }
        }
        self.cursor = Some(key);
    }

    /// `↑`/`↓`: moves the cursor by `delta` rows and selects it (`extend`:
    /// the range from the anchor, like `Shift+↓`). From no cursor, `↓`
    /// starts at the top and `↑` at the bottom.
    pub fn move_cursor(&mut self, delta: isize, extend: bool, order: &[RowKey]) {
        if order.is_empty() {
            return;
        }
        let last = order.len() as isize - 1;
        let at = self
            .cursor
            .as_ref()
            .and_then(|c| order.iter().position(|k| k == c));
        let next = match at {
            Some(i) => (i as isize + delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        } as usize;
        let key = order[next].clone();
        let mode = if extend {
            ClickMode::Range
        } else {
            ClickMode::Single
        };
        self.click(key, mode, order);
    }

    /// After a refresh: the selected rows, the anchor and the cursor follow
    /// their file to its other section, and are dropped if it left.
    pub fn retain_existing(&mut self, order: &[RowKey]) {
        let listed: HashSet<&RowKey> = order.iter().collect();
        let now = |key: RowKey| {
            if listed.contains(&key) {
                return Some(key);
            }
            let other = RowKey {
                staged: !key.staged,
                ..key
            };
            listed.contains(&other).then_some(other)
        };
        let mut seen = HashSet::new();
        let selection = std::mem::take(&mut self.selection).into_iter();
        self.selection = selection
            .filter_map(now)
            .filter(|key| seen.insert(key.clone()))
            .collect();
        self.anchor = self.anchor.take().and_then(now);
        self.cursor = self.cursor.take().and_then(now);
    }

    /// Scrolls so the cursor row is on screen.
    pub fn ensure_cursor_visible(&mut self, rows: &[ScmRow], files: &[FileChange]) {
        let Some(cursor) = &self.cursor else {
            return;
        };
        let Some(i) = rows.iter().position(|row| match *row {
            ScmRow::File { index, staged } => {
                staged == cursor.staged && files.get(index).is_some_and(|f| f.path == cursor.path)
            }
            _ => false,
        }) else {
            return;
        };
        if self.row_h <= 0.0 || self.list_rect.h <= 0.0 {
            return;
        }
        let top = i as f32 * self.row_h;
        let bottom = top + self.row_h;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + self.list_rect.h {
            self.scroll_y = bottom - self.list_rect.h;
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll.max(0.0));
    }
}

/// The keys of `order` between `a` and `b` (both included, any order); just
/// `b` when either is not listed.
fn range(order: &[RowKey], a: &RowKey, b: &RowKey) -> Vec<RowKey> {
    match (
        order.iter().position(|k| k == a),
        order.iter().position(|k| k == b),
    ) {
        (Some(i), Some(j)) => order[i.min(j)..=i.max(j)].to_vec(),
        _ => vec![b.clone()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::ChangeKind;

    fn change(path: &str, staged: Option<ChangeKind>, unstaged: Option<ChangeKind>) -> FileChange {
        FileChange {
            path: path.to_owned(),
            old_path: None,
            staged,
            unstaged,
            staged_stat: staged.map(|_| (2, 1)),
            unstaged_stat: unstaged.map(|_| (5, 0)),
        }
    }

    fn key(path: &str, staged: bool) -> RowKey {
        RowKey {
            path: path.to_owned(),
            staged,
        }
    }

    fn sample() -> Vec<FileChange> {
        use ChangeKind::*;
        vec![
            change("src/a.rs", Some(Modified), Some(Modified)),
            change("b.rs", None, Some(Untracked)),
            change("c.rs", Some(Added), None),
            change("d.rs", None, Some(Deleted)),
        ]
    }

    #[test]
    fn rows_group_staged_then_changes() {
        let files = sample();
        let none = HashSet::new();
        assert_eq!(
            rows(&files, "", &none),
            [
                ScmRow::Header {
                    section: ScmSection::Staged,
                    count: 2,
                    collapsed: false
                },
                ScmRow::File {
                    index: 0,
                    staged: true
                },
                ScmRow::File {
                    index: 2,
                    staged: true
                },
                ScmRow::Header {
                    section: ScmSection::Changes,
                    count: 3,
                    collapsed: false
                },
                ScmRow::File {
                    index: 0,
                    staged: false
                },
                ScmRow::File {
                    index: 1,
                    staged: false
                },
                ScmRow::File {
                    index: 3,
                    staged: false
                },
            ]
        );
    }

    #[test]
    fn empty_staged_is_hidden_and_changes_always_shows() {
        let files = vec![change("x", Some(ChangeKind::Added), None)];
        let r = rows(&files, "", &HashSet::new());
        assert_eq!(
            r.last(),
            Some(&ScmRow::Header {
                section: ScmSection::Changes,
                count: 0,
                collapsed: false
            })
        );
        let r = rows(
            &[change("y", None, Some(ChangeKind::Modified))],
            "",
            &HashSet::new(),
        );
        assert!(matches!(
            r[0],
            ScmRow::Header {
                section: ScmSection::Changes,
                ..
            }
        ));
    }

    #[test]
    fn collapsed_sections_keep_only_their_header_and_filter_applies() {
        let files = sample();
        let collapsed = HashSet::from([ScmSection::Staged]);
        let r = rows(&files, "", &collapsed);
        assert_eq!(
            r[0],
            ScmRow::Header {
                section: ScmSection::Staged,
                count: 2,
                collapsed: true
            }
        );
        assert!(matches!(r[1], ScmRow::Header { .. }));
        assert_eq!(r.len(), 5);

        let r = rows(&files, "SRC/", &HashSet::new());
        assert_eq!(
            file_keys(&r, &files),
            [key("src/a.rs", true), key("src/a.rs", false)]
        );
    }

    #[test]
    fn click_toggle_and_range_select() {
        let files = sample();
        let order = file_keys(&rows(&files, "", &HashSet::new()), &files);
        let mut panel = ScmPanel::default();

        panel.click(key("b.rs", false), ClickMode::Single, &order);
        assert_eq!(panel.selection, [key("b.rs", false)]);

        panel.click(key("src/a.rs", true), ClickMode::Toggle, &order);
        assert_eq!(panel.selection, [key("b.rs", false), key("src/a.rs", true)]);
        panel.click(key("b.rs", false), ClickMode::Toggle, &order);
        assert_eq!(panel.selection, [key("src/a.rs", true)]);

        // Shift from the anchor (the last toggled row) to d.rs.
        panel.click(key("src/a.rs", true), ClickMode::Single, &order);
        panel.click(key("src/a.rs", false), ClickMode::Range, &order);
        assert_eq!(
            panel.selection,
            [
                key("src/a.rs", true),
                key("c.rs", true),
                key("src/a.rs", false)
            ]
        );
        // Ranges go upwards too, and keep the anchor.
        panel.click(key("d.rs", false), ClickMode::Single, &order);
        panel.click(key("c.rs", true), ClickMode::Range, &order);
        assert_eq!(panel.selection.len(), 4);
        assert_eq!(panel.anchor, Some(key("d.rs", false)));
        assert_eq!(panel.cursor, Some(key("c.rs", true)));
    }

    #[test]
    fn arrows_move_and_extend() {
        let files = sample();
        let order = file_keys(&rows(&files, "", &HashSet::new()), &files);
        let mut panel = ScmPanel::default();
        panel.move_cursor(1, false, &order);
        assert_eq!(panel.selection, [key("src/a.rs", true)]);
        panel.move_cursor(1, true, &order);
        panel.move_cursor(1, true, &order);
        assert_eq!(panel.selection.len(), 3);
        panel.move_cursor(10, false, &order);
        assert_eq!(panel.selection, [key("d.rs", false)]);

        let mut fresh = ScmPanel::default();
        fresh.move_cursor(-1, false, &order);
        assert_eq!(fresh.cursor, Some(key("d.rs", false)));
    }

    #[test]
    fn refresh_drops_rows_that_left() {
        let files = sample();
        let order = file_keys(&rows(&files, "", &HashSet::new()), &files);
        let mut panel = ScmPanel::default();
        panel.click(key("c.rs", true), ClickMode::Single, &order);
        panel.click(key("b.rs", false), ClickMode::Toggle, &order);
        let after: Vec<RowKey> = order.iter().filter(|k| k.path != "c.rs").cloned().collect();
        panel.retain_existing(&after);
        assert_eq!(panel.selection, [key("b.rs", false)]);
        assert_eq!(panel.cursor, Some(key("b.rs", false)));
        assert_eq!(panel.anchor, Some(key("b.rs", false)));
    }

    #[test]
    fn the_selection_follows_a_file_to_its_other_section() {
        let mut panel = ScmPanel::default();
        let order = [key("a", false), key("b", true), key("b", false)];
        panel.click(key("a", false), ClickMode::Single, &order);
        panel.click(key("b", true), ClickMode::Toggle, &order);
        panel.click(key("b", false), ClickMode::Toggle, &order);
        panel.retain_existing(&[key("a", true), key("b", true)]);
        assert_eq!(panel.selection, [key("a", true), key("b", true)]);
        assert_eq!(panel.cursor, Some(key("b", true)));
    }

    #[test]
    fn conflicts_go_to_merge_changes_first() {
        let mut files = sample();
        files.push(change("x.rs", None, Some(ChangeKind::Conflict)));
        let r = rows(&files, "", &HashSet::new());
        assert_eq!(
            r[0],
            ScmRow::Header {
                section: ScmSection::Merge,
                count: 1,
                collapsed: false
            }
        );
        assert_eq!(
            r[1],
            ScmRow::File {
                index: 4,
                staged: false
            }
        );
        let changes_count = r.iter().find_map(|row| match row {
            ScmRow::Header {
                section: ScmSection::Changes,
                count,
                ..
            } => Some(*count),
            _ => None,
        });
        assert_eq!(changes_count, Some(3), "the conflict is not repeated");
    }

    #[test]
    fn stash_rows_expand_with_their_files() {
        let stash = |index| crate::git::StashInfo {
            index,
            message: format!("s{index}"),
            time: 0,
        };
        let stashes = [stash(0), stash(1)];
        let mut expanded = HashSet::new();
        let mut files = HashMap::new();
        assert_eq!(stash_rows(&[], &HashSet::new(), &expanded, &files), []);
        assert_eq!(
            stash_rows(&stashes, &HashSet::new(), &expanded, &files).len(),
            3
        );
        expanded.insert(1);
        files.insert(1, vec!["a".to_owned(), "b".to_owned()]);
        let r = stash_rows(&stashes, &HashSet::new(), &expanded, &files);
        assert_eq!(r[3], ScmRow::StashFile { stash: 1, file: 0 });
        assert_eq!(r.len(), 5);
        let collapsed = HashSet::from([ScmSection::Stashes]);
        assert_eq!(stash_rows(&stashes, &collapsed, &expanded, &files).len(), 1);
    }

    #[test]
    fn stat_labels_and_row_ids() {
        assert_eq!(
            stat_label(Some((3, 2))),
            (Some("+3".to_owned()), Some("\u{2212}2".to_owned()))
        );
        assert_eq!(stat_label(Some((4, 0))), (Some("+4".to_owned()), None));
        assert_eq!(stat_label(None), (None, None));
        for (index, staged) in [(0, false), (0, true), (41, true), (7, false)] {
            assert_eq!(row_of_id(row_id(index, staged)), (index, staged));
        }
    }
}
