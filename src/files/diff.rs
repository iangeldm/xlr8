//! The diff of one changed file (SPEC 13): both sides read with `git show`
//! (and the working tree from disk), lines diffed with `similar` (Patience,
//! 3 lines of context), changed words marked inside paired lines, and the
//! rows of the inline and side-by-side views.
//!
//! - **All**: working tree against `HEAD`; **Unstaged**: working tree
//!   against the index; **Staged**: index against `HEAD`. A side git does
//!   not have (no commits, untracked, deleted) is empty.
//! - A rename compares with its old path on the `HEAD` side.
//! - Unchanged stretches between hunks fold into one row.
//! - Binary and large files get the viewer's errors (same limits). Images,
//!   SVG and PDF also hand over both versions, to be shown (SPEC 39).
//! - Lines are compared without their `\n`: a missing newline at the end
//!   of the file is not a change.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use similar::{Algorithm, ChangeTag, DiffTag, TextDiff, capture_diff_slices, group_diff_ops};

use super::document::{
    BINARY_SNIFF, HARD_CAP, LARGE_BYTES, LARGE_LINES, OpenError, decode, is_binary,
    normalize_newlines,
};
use crate::media::{MediaKind, MediaSource, SNIFF_BYTES};

/// Byte ranges inside a line.
pub type ByteRanges = Vec<(u32, u32)>;

/// Lines of context around each change.
pub const CONTEXT: usize = 3;
/// A pair of changed lines longer than this (both together, in
/// characters) gets no intra-line marks.
pub const MAX_WORD_DIFF_CHARS: usize = 4_000;
/// `git show` gives up after this.
const GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// What the two sides of a diff are. Saved in `session.json` (SPEC 14) as
/// `"all"`, `"unstaged"` or `"staged"`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DiffMode {
    /// Working tree against `HEAD`.
    #[default]
    All,
    /// Working tree against the index.
    Unstaged,
    /// Index against `HEAD`.
    Staged,
    /// What stash `index` changed: its base against the stash (untracked
    /// files from its third parent) (SPEC 17).
    Stash { index: u32 },
    /// What commit `hash` changed against its first parent (the empty tree
    /// for a root commit) (SPEC 17).
    Commit { hash: CommitId },
}

/// A commit hash kept inline (SHA-1 or SHA-256, hex), so [`DiffMode`] stays
/// `Copy`. Saved as its text.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommitId {
    bytes: [u8; 64],
    len: u8,
}

impl CommitId {
    /// `None` unless `hex` is 4 to 64 hex digits.
    pub fn new(hex: &str) -> Option<Self> {
        let hex = hex.trim();
        if !(4..=64).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [0u8; 64];
        bytes[..hex.len()].copy_from_slice(hex.as_bytes());
        Some(Self {
            bytes,
            len: hex.len() as u8,
        })
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }

    /// The first 7 digits.
    pub fn short(&self) -> &str {
        &self.as_str()[..usize::from(self.len).min(7)]
    }
}

impl std::fmt::Debug for CommitId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl serde::Serialize for CommitId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for CommitId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        CommitId::new(&text).ok_or_else(|| serde::de::Error::custom("not a commit hash"))
    }
}

impl DiffMode {
    pub const ALL: [DiffMode; 3] = [DiffMode::All, DiffMode::Unstaged, DiffMode::Staged];

    pub fn label(self) -> &'static str {
        match self {
            DiffMode::All => "All",
            DiffMode::Unstaged => "Unstaged",
            DiffMode::Staged => "Staged",
            DiffMode::Stash { .. } => "Stash",
            DiffMode::Commit { .. } => "Commit",
        }
    }

    /// Whether the view offers the All / Unstaged / Staged switch.
    pub fn selectable(self) -> bool {
        !matches!(self, DiffMode::Stash { .. } | DiffMode::Commit { .. })
    }
}

/// A row of the inline view (or one side of a side-by-side row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRowKind {
    Context,
    Added,
    Deleted,
    /// `lines` unchanged lines, folded; `old_line`/`new_line` are the
    /// first of them.
    Folded {
        lines: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    /// 1-based line numbers on each side.
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    /// Changed byte ranges inside the line (its own side).
    pub words: Vec<(u32, u32)>,
}

/// A row of the side-by-side view.
pub type SplitRow = (Option<DiffRow>, Option<DiffRow>);

impl DiffRow {
    fn added(new_line: u32) -> Self {
        Self {
            kind: DiffRowKind::Added,
            old_line: None,
            new_line: Some(new_line),
            words: Vec::new(),
        }
    }

    fn context(old: usize, new: usize) -> Self {
        Self {
            kind: DiffRowKind::Context,
            old_line: Some(old as u32 + 1),
            new_line: Some(new as u32 + 1),
            words: Vec::new(),
        }
    }
}

/// A hunk as `git diff` prints it (`@@ -old_start,old_len +new_start,new_len @@`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    /// Its first row in `rows_inline`.
    pub first_row: u32,
}

/// The diff of one file.
#[derive(Debug, Clone)]
pub struct DiffModel {
    pub mode: DiffMode,
    pub old_text: Arc<str>,
    pub new_text: Arc<str>,
    /// Byte offset of each line of each side (see [`split_starts`]).
    pub old_starts: Arc<[u32]>,
    pub new_starts: Arc<[u32]>,
    pub hunks: Vec<Hunk>,
    pub rows_inline: Vec<DiffRow>,
    pub rows_split: Vec<SplitRow>,
    /// The file is on disk: it can be opened, and edited where it shows.
    pub on_disk: bool,
}

impl Hunk {
    /// Its header numbers, as git prints them.
    pub fn range(&self) -> crate::scm::patch::HunkRange {
        crate::scm::patch::HunkRange {
            old_start: self.old_start,
            old_len: self.old_len,
            new_start: self.new_start,
            new_len: self.new_len,
        }
    }
}

impl DiffModel {
    /// Line `n` (1-based) of the old side.
    pub fn old_line(&self, n: u32) -> &str {
        line_text(&self.old_text, &self.old_starts, n)
    }

    /// Line `n` (1-based) of the new side.
    pub fn new_line(&self, n: u32) -> &str {
        line_text(&self.new_text, &self.new_starts, n)
    }

    /// Whether the two sides are the same.
    pub fn unchanged(&self) -> bool {
        self.hunks.is_empty()
    }

    /// What takes `hunk` back to the old side: the lines of the new one it
    /// replaces (the first, from 0, and how many) and the text they had.
    pub fn undo_of(&self, hunk: &Hunk) -> (usize, usize, Vec<String>) {
        // Without lines, a hunk counts from the line before it.
        let first = |start: u32, len: u32| (if len == 0 { start } else { start - 1 }) as usize;
        let start = first(hunk.new_start, hunk.new_len);
        let old = first(hunk.old_start, hunk.old_len);
        let (mut removed, mut added) = (hunk.new_len as usize, hunk.old_len as usize);
        // The end of both: the final line break is part of it.
        if start + removed >= self.new_starts.len() && old + added >= self.old_starts.len() {
            removed += usize::from(self.new_text.is_empty() || self.new_text.ends_with('\n'));
            added += usize::from(self.old_text.is_empty() || self.old_text.ends_with('\n'));
        }
        let lines = self.old_text.split('\n').skip(old).take(added);
        (start, removed, lines.map(str::to_owned).collect())
    }

    /// Adds the empty line after the final line break. A diff counts none,
    /// but an editor has it, and the cursor can be there.
    pub fn add_last_line(&mut self) {
        if !self.new_text.is_empty() && !self.new_text.ends_with('\n') {
            return;
        }
        let new = self.new_starts.len() as u32 + 1;
        let ends = self.old_text.ends_with('\n');
        let old = ends.then(|| self.old_starts.len() as u32 + 1);
        // At the end of a folded stretch, it is one line more of it.
        if let (Some(row), Some(_)) = (self.rows_inline.last_mut(), old)
            && let DiffRowKind::Folded { lines } = &mut row.kind
        {
            *lines += 1;
            let folded = Some(row.clone());
            if let Some(last) = self.rows_split.last_mut() {
                *last = (folded.clone(), folded);
            }
            return;
        }
        let row = DiffRow {
            kind: DiffRowKind::Context,
            old_line: old,
            new_line: Some(new),
            words: Vec::new(),
        };
        self.rows_inline.push(row.clone());
        self.rows_split
            .push((old.is_some().then(|| row.clone()), Some(row)));
    }

    /// The lines `start..start + removed` (from 0) of the new side are now
    /// `added` lines: moves the rows, until the diff is computed again.
    pub fn splice_new(&mut self, start: usize, removed: usize, added: usize) {
        let to_line = |at: usize| u32::try_from(at).unwrap_or(u32::MAX - 1) + 1;
        let kept = start + removed.min(added);
        let splice = RowSplice {
            touched: to_line(start)..to_line(start + removed),
            kept: to_line(kept),
            next: to_line(start + removed),
            moved: added as i64 - removed as i64,
        };
        let mut new_lines = to_line(kept)..to_line(start + added);
        let mut out = Vec::with_capacity(self.rows_inline.len() + new_lines.len());
        // Where each row went, for the hunks.
        let mut moved = Vec::with_capacity(self.rows_inline.len());
        for row in self.rows_inline.drain(..) {
            moved.push(out.len() as u32);
            for row in unfold_part(row, &splice.touched) {
                if row.new_line.is_some_and(|n| n >= splice.kept) {
                    out.extend((&mut new_lines).map(DiffRow::added));
                }
                out.extend(splice.inline(row));
            }
        }
        out.extend((&mut new_lines).map(DiffRow::added));
        self.rows_inline = out;
        for hunk in &mut self.hunks {
            if let Some(&row) = moved.get(hunk.first_row as usize) {
                hunk.first_row = row;
            }
        }

        let mut new_lines = to_line(kept)..to_line(start + added);
        let add = |n: u32| (None, Some(DiffRow::added(n)));
        let mut out = Vec::with_capacity(self.rows_split.len() + new_lines.len());
        for (left, right) in self.rows_split.drain(..) {
            let folded = |row: &DiffRow| matches!(row.kind, DiffRowKind::Folded { .. });
            let pairs = match right {
                Some(row) if folded(&row) => unfold_part(row, &splice.touched)
                    .into_iter()
                    .map(|row| (Some(row.clone()), Some(row)))
                    .collect(),
                right => vec![(left, right)],
            };
            for (left, right) in pairs {
                let line = right.as_ref().and_then(|row| row.new_line);
                if line.is_some_and(|n| n >= splice.kept) {
                    out.extend((&mut new_lines).map(add));
                }
                out.extend(splice.split(left, right));
            }
        }
        out.extend((&mut new_lines).map(add));
        self.rows_split = out;
    }
}

/// What an edit of the new side does to the rows. Lines count from 1.
struct RowSplice {
    /// The lines it replaced.
    touched: std::ops::Range<u32>,
    /// Those before this one are still a line, with another text.
    kept: u32,
    /// The first line after them.
    next: u32,
    /// How far the lines after them moved.
    moved: i64,
}

impl RowSplice {
    fn shift(&self, line: u32) -> u32 {
        u32::try_from(i64::from(line) + self.moved).unwrap_or(1)
    }

    fn inline(&self, mut row: DiffRow) -> Option<DiffRow> {
        let Some(line) = row.new_line else {
            return Some(row);
        };
        if line >= self.next {
            row.new_line = Some(self.shift(line));
        } else if line >= self.kept {
            // The line is gone. The other side still has the unchanged ones.
            row.old_line?;
            row.kind = DiffRowKind::Deleted;
            row.new_line = None;
        } else if line >= self.touched.start {
            row.words.clear();
        }
        Some(row)
    }

    fn split(&self, left: Option<DiffRow>, right: Option<DiffRow>) -> Option<SplitRow> {
        let Some(row) = right else {
            return Some((left, None));
        };
        let changed = row.kind == DiffRowKind::Added;
        let right = match self.inline(row) {
            Some(row) if row.new_line.is_some() => Some(row),
            _ => None,
        };
        // An unchanged line is the same row on both sides.
        let left = match &right {
            Some(row) if !changed => left.map(|_| row.clone()),
            None if !changed => left.map(|row| DiffRow {
                kind: DiffRowKind::Deleted,
                new_line: None,
                ..row
            }),
            _ => left,
        };
        (left.is_some() || right.is_some()).then_some((left, right))
    }
}

/// `row`, with the lines `touched` of the new side out of the fold. Nothing
/// in `touched`: folded in two there.
fn unfold_part(row: DiffRow, touched: &std::ops::Range<u32>) -> Vec<DiffRow> {
    let (DiffRowKind::Folded { lines }, Some(new)) = (row.kind, row.new_line) else {
        return vec![row];
    };
    let end = new + lines;
    let from = touched.start.clamp(new, end);
    let to = touched.end.clamp(from, end);
    if from == to && (from == new || from == end) {
        return vec![row];
    }
    let mut out = Vec::new();
    out.extend(fold_part(&row, 0, from - new));
    out.extend(
        fold_part(&row, from - new, to - from)
            .iter()
            .flat_map(unfold),
    );
    out.extend(fold_part(&row, to - new, end - to));
    out
}

/// `lines` lines of the folded `row`, after the first `skip`.
pub fn fold_part(row: &DiffRow, skip: u32, lines: u32) -> Option<DiffRow> {
    (lines > 0).then(|| DiffRow {
        kind: DiffRowKind::Folded { lines },
        old_line: row.old_line.map(|n| n + skip),
        new_line: row.new_line.map(|n| n + skip),
        words: Vec::new(),
    })
}

/// Line `n` (1-based) of `text` split at `starts` (see [`split_starts`]).
pub fn line_text<'a>(text: &'a str, starts: &[u32], n: u32) -> &'a str {
    let Some(i) = (n as usize).checked_sub(1) else {
        return "";
    };
    let Some(&start) = starts.get(i) else {
        return "";
    };
    // The last line stops before a final `\n`.
    let body = text.strip_suffix('\n').map_or(text.len(), str::len);
    let end = starts
        .get(i + 1)
        .map_or(body, |&next| (next as usize).saturating_sub(1));
    text.get(start as usize..end.max(start as usize))
        .unwrap_or("")
}

/// Line starts of `text` as a diff counts lines: an empty text has none,
/// and a final `\n` does not start another line.
pub fn split_starts(text: &str) -> Vec<u32> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut starts = vec![0u32];
    starts.extend(
        body.bytes()
            .enumerate()
            .filter(|&(_, b)| b == b'\n')
            .map(|(i, _)| i as u32 + 1),
    );
    starts
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect()
}

/// Changed byte ranges of a paired old and new line (empty past
/// [`MAX_WORD_DIFF_CHARS`]).
pub fn word_ranges(old: &str, new: &str) -> (ByteRanges, ByteRanges) {
    if old.chars().count() + new.chars().count() > MAX_WORD_DIFF_CHARS {
        return (Vec::new(), Vec::new());
    }
    let push = |ranges: &mut Vec<(u32, u32)>, a: usize, b: usize| {
        if a == b {
            return;
        }
        match ranges.last_mut() {
            Some(last) if last.1 as usize == a => last.1 = b as u32,
            _ => ranges.push((a as u32, b as u32)),
        }
    };
    let (mut olds, mut news) = (Vec::new(), Vec::new());
    let (mut a, mut b) = (0usize, 0usize);
    let diff = TextDiff::from_words(old, new);
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                a += len;
                b += len;
            }
            ChangeTag::Delete => {
                push(&mut olds, a, a + len);
                a += len;
            }
            ChangeTag::Insert => {
                push(&mut news, b, b + len);
                b += len;
            }
        }
    }
    (olds, news)
}

/// The diff of `old` and `new` (texts with `\n` line ends).
pub fn compute(mode: DiffMode, old: &str, new: &str) -> DiffModel {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let ops = capture_diff_slices(Algorithm::Patience, &old_lines, &new_lines);
    let groups = group_diff_ops(ops, CONTEXT);

    let mut rows: Vec<DiffRow> = Vec::new();
    let mut split: Vec<(Option<DiffRow>, Option<DiffRow>)> = Vec::new();
    let mut hunks = Vec::new();
    let (mut old_pos, mut new_pos) = (0usize, 0usize);
    let fold = |rows: &mut Vec<DiffRow>,
                split: &mut Vec<(Option<DiffRow>, Option<DiffRow>)>,
                old_at: usize,
                new_at: usize,
                lines: usize| {
        let row = DiffRow {
            kind: DiffRowKind::Folded {
                lines: lines as u32,
            },
            old_line: Some(old_at as u32 + 1),
            new_line: Some(new_at as u32 + 1),
            words: Vec::new(),
        };
        split.push((Some(row.clone()), Some(row.clone())));
        rows.push(row);
    };
    for group in &groups {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let (o0, n0) = (first.old_range().start, first.new_range().start);
        if o0 > old_pos {
            fold(&mut rows, &mut split, old_pos, new_pos, o0 - old_pos);
        }
        let (o1, n1) = (last.old_range().end, last.new_range().end);
        let (old_len, new_len) = ((o1 - o0) as u32, (n1 - n0) as u32);
        hunks.push(Hunk {
            // git prints the line before an empty side.
            old_start: if old_len == 0 {
                o0 as u32
            } else {
                o0 as u32 + 1
            },
            old_len,
            new_start: if new_len == 0 {
                n0 as u32
            } else {
                n0 as u32 + 1
            },
            new_len,
            first_row: rows.len() as u32,
        });
        let (mut dels, mut ins): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        let flush = |rows: &mut Vec<DiffRow>,
                     split: &mut Vec<(Option<DiffRow>, Option<DiffRow>)>,
                     dels: &mut Vec<usize>,
                     ins: &mut Vec<usize>| {
            let mut del_rows: Vec<DiffRow> = dels
                .iter()
                .map(|&o| DiffRow {
                    kind: DiffRowKind::Deleted,
                    old_line: Some(o as u32 + 1),
                    new_line: None,
                    words: Vec::new(),
                })
                .collect();
            let mut ins_rows: Vec<DiffRow> = ins
                .iter()
                .map(|&n| DiffRow {
                    kind: DiffRowKind::Added,
                    old_line: None,
                    new_line: Some(n as u32 + 1),
                    words: Vec::new(),
                })
                .collect();
            for (k, (&o, &n)) in dels.iter().zip(ins.iter()).enumerate() {
                let (a, b) = word_ranges(old_lines[o], new_lines[n]);
                del_rows[k].words = a;
                ins_rows[k].words = b;
            }
            for k in 0..del_rows.len().max(ins_rows.len()) {
                split.push((del_rows.get(k).cloned(), ins_rows.get(k).cloned()));
            }
            rows.extend(del_rows);
            rows.extend(ins_rows);
            dels.clear();
            ins.clear();
        };
        for op in group {
            match op.tag() {
                DiffTag::Equal => {
                    flush(&mut rows, &mut split, &mut dels, &mut ins);
                    for (o, n) in op.old_range().zip(op.new_range()) {
                        let row = DiffRow::context(o, n);
                        split.push((Some(row.clone()), Some(row.clone())));
                        rows.push(row);
                    }
                }
                DiffTag::Delete | DiffTag::Insert | DiffTag::Replace => {
                    dels.extend(op.old_range());
                    ins.extend(op.new_range());
                }
            }
        }
        flush(&mut rows, &mut split, &mut dels, &mut ins);
        old_pos = o1;
        new_pos = n1;
    }
    if old_pos < old_lines.len() {
        fold(
            &mut rows,
            &mut split,
            old_pos,
            new_pos,
            old_lines.len() - old_pos,
        );
    }
    let old_text: Arc<str> = Arc::from(old);
    let new_text: Arc<str> = Arc::from(new);
    DiffModel {
        mode,
        old_starts: Arc::from(split_starts(old)),
        new_starts: Arc::from(split_starts(new)),
        old_text,
        new_text,
        hunks,
        rows_inline: rows,
        rows_split: split,
        on_disk: true,
    }
}

impl DiffModel {
    /// Tells what `hunk` changes, wherever it is.
    pub fn digest_of(&self, hunk: &Hunk) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let from = hunk.first_row as usize;
        let mut starts = self.hunks.iter().map(|h| h.first_row as usize);
        let to = starts.find(|&row| row > from);
        let rows = self
            .rows_inline
            .get(from..to.unwrap_or(self.rows_inline.len()));
        let mut hasher = DefaultHasher::new();
        for row in rows.unwrap_or_default() {
            let line = match row.kind {
                DiffRowKind::Added => (true, row.new_line.map(|n| self.new_line(n))),
                DiffRowKind::Deleted => (false, row.old_line.map(|n| self.old_line(n))),
                _ => continue,
            };
            line.hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// The rows a folded row stands for, as context (to unfold it).
pub fn unfold(row: &DiffRow) -> Vec<DiffRow> {
    let DiffRowKind::Folded { lines } = row.kind else {
        return vec![row.clone()];
    };
    let (o, n) = (row.old_line.unwrap_or(1), row.new_line.unwrap_or(1));
    (0..lines)
        .map(|k| DiffRow::context((o + k - 1) as usize, (n + k - 1) as usize))
        .collect()
}

/// A version of an image, SVG or PDF.
#[derive(Debug, Clone)]
pub struct MediaVersion {
    pub kind: MediaKind,
    pub source: MediaSource,
    /// Hash of its bytes: the same picture is not decoded again.
    pub digest: u64,
    /// The code of an SVG, which is what gets drawn.
    pub text: Option<Arc<str>>,
    /// Git LFS keeps the file elsewhere: these bytes only point to it.
    pub lfs: bool,
}

/// Both versions of an image, SVG or PDF; `None`: that side does not have
/// the file.
#[derive(Debug, Clone)]
pub struct MediaVersions {
    pub old: Option<MediaVersion>,
    pub new: Option<MediaVersion>,
    /// Only its name changed: the picture is in `new`.
    pub renamed: bool,
}

/// What `diff-worker` answers: the line diff and, for media, what to show.
#[derive(Debug)]
pub struct Loaded {
    pub diff: Result<DiffModel, OpenError>,
    pub media: Option<MediaVersions>,
}

/// How a Git LFS pointer starts.
const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/";

fn media_version(path: &str, bytes: &[u8]) -> Option<MediaVersion> {
    use std::hash::{DefaultHasher, Hasher};
    let path = std::path::PathBuf::from(path);
    let kind = MediaKind::detect(&path, &bytes[..bytes.len().min(SNIFF_BYTES)])?;
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    Some(MediaVersion {
        kind,
        digest: hasher.finish(),
        text: (kind == MediaKind::Svg).then(|| svg_text(bytes)).flatten(),
        lfs: bytes.starts_with(LFS_POINTER),
        source: MediaSource::Memory {
            path,
            bytes: Arc::from(bytes),
        },
    })
}

/// The code of an SVG, unpacked when it is an `.svgz`.
fn svg_text(bytes: &[u8]) -> Option<Arc<str>> {
    use std::io::Read;
    if !bytes.starts_with(&[0x1F, 0x8B]) {
        return Some(Arc::from(normalize_newlines(decode(bytes))));
    }
    // Bounded: a small file may unpack to any size.
    let mut unpacked = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(HARD_CAP)
        .read_to_end(&mut unpacked)
        .ok()?;
    Some(Arc::from(normalize_newlines(decode(&unpacked))))
}

/// One side of a diff as bytes; `None`: the side does not have the file.
type Side = Option<Vec<u8>>;

fn git_side(repo_root: &Path, spec: &str) -> Result<Side, OpenError> {
    crate::git::git_output(repo_root, &["show", "--no-textconv", spec], GIT_TIMEOUT)
        .map_err(|()| OpenError::Io(format!("git show {spec} failed or timed out")))
}

fn work_side(repo_root: &Path, path: &str) -> Result<Side, OpenError> {
    let full = repo_root.join(path);
    match std::fs::metadata(&full) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(OpenError::Io(err.to_string())),
        Ok(meta) if meta.len() > size_limit(path) => Err(OpenError::TooLarge {
            size: meta.len(),
            lines: None,
        }),
        Ok(_) => std::fs::read(&full)
            .map(Some)
            .map_err(|err| OpenError::Io(err.to_string())),
    }
}

/// Bytes a side may have, by its name.
fn size_limit(path: &str) -> u64 {
    if MediaKind::detect(Path::new(path), &[]).is_some() {
        HARD_CAP
    } else {
        LARGE_BYTES
    }
}

/// Both sides of `job`: from git and the disk, but for the texts it brings.
fn job_sides(job: &DiffJob) -> Result<(Side, Side), OpenError> {
    let (root, path) = (&job.repo_root, &job.path);
    let old_path = job.old_path.as_deref();
    let Some((new, _)) = &job.new_text else {
        // Empty, it may be a side that is not text.
        let old = job.old_text.as_ref().filter(|old| !old.is_empty());
        let new = old.and_then(|_| new_side(root, path, job.mode));
        return match old.zip(new) {
            Some((old, new)) => Ok((Some(old.as_bytes().to_vec()), new?)),
            None => sides(root, path, old_path, job.mode),
        };
    };
    let old = match &job.old_text {
        // A side without the file has no text.
        Some(old) => (!old.is_empty()).then(|| old.as_bytes().to_vec()),
        None => old_side(root, path, old_path, job.mode)?,
    };
    Ok((old, Some(new.as_bytes().to_vec())))
}

/// Reads both sides of `job` and diffs them.
pub fn load(job: &DiffJob) -> Loaded {
    let (path, old_path, mode) = (&*job.path, job.old_path.as_deref(), job.mode);
    let (old, new) = match job_sides(job) {
        Ok(sides) => sides,
        Err(err) => {
            return Loaded {
                diff: Err(err),
                media: None,
            };
        }
    };
    let same = old == new;
    // The sides that go by the old name (see `sides`).
    let named = matches!(
        mode,
        DiffMode::All | DiffMode::Staged | DiffMode::Commit { .. }
    );
    let renamed = same && named && old_path.is_some_and(|old| old != path);
    let mut media = versions(&old, &new, old_path.unwrap_or(path), path);
    if renamed && let Some(media) = &mut media {
        media.old = None;
        media.renamed = true;
    } else if same {
        media = None;
    }
    let drawings = media.as_ref().is_none_or(|m| {
        [&m.old, &m.new]
            .into_iter()
            .flatten()
            .all(|v| v.kind == MediaKind::Svg)
    });
    let mut diff = if same && binary(&new) {
        Ok(compute(mode, "", ""))
    } else if drawings {
        diff_sides(old, new, mode)
    } else {
        let size = side_size(&old).max(side_size(&new));
        Err(OpenError::Binary { size })
    };
    if let Ok(model) = &mut diff {
        model.on_disk = job.new_text.is_some() || job.repo_root.join(path).is_file();
    }
    // Only its line ends changed.
    if !renamed && diff.as_ref().is_ok_and(DiffModel::unchanged) {
        media = None;
    }
    Loaded { diff, media }
}

/// Both sides as media, when every one there is.
fn versions(old: &Side, new: &Side, old_path: &str, path: &str) -> Option<MediaVersions> {
    let version = |side: &Side, path: &str| match side {
        Some(bytes) if bytes.len() as u64 > HARD_CAP => None,
        Some(bytes) => media_version(path, bytes).map(Some),
        None => Some(None),
    };
    let (old, new) = (version(old, old_path)?, version(new, path)?);
    (old.is_some() || new.is_some()).then_some(MediaVersions {
        old,
        new,
        renamed: false,
    })
}

fn side_size(side: &Side) -> u64 {
    side.as_ref().map_or(0, |b| b.len() as u64)
}

fn binary(side: &Side) -> bool {
    side.as_ref()
        .is_some_and(|b| is_binary(&b[..b.len().min(BINARY_SNIFF)]))
}

/// The old side of the modes whose new one is the file on disk.
fn old_side(
    repo_root: &Path,
    path: &str,
    old_path: Option<&str>,
    mode: DiffMode,
) -> Result<Side, OpenError> {
    let spec = match mode {
        DiffMode::Unstaged => format!(":{path}"),
        _ => format!("HEAD:{}", old_path.unwrap_or(path)),
    };
    git_side(repo_root, &spec)
}

/// The new side of the modes whose old one may be known already.
fn new_side(repo_root: &Path, path: &str, mode: DiffMode) -> Option<Result<Side, OpenError>> {
    match mode {
        DiffMode::All | DiffMode::Unstaged => Some(work_side(repo_root, path)),
        DiffMode::Staged => Some(git_side(repo_root, &format!(":{path}"))),
        DiffMode::Commit { .. } | DiffMode::Stash { .. } => None,
    }
}

fn sides(
    repo_root: &Path,
    path: &str,
    old_path: Option<&str>,
    mode: DiffMode,
) -> Result<(Side, Side), OpenError> {
    let head_path = old_path.unwrap_or(path);
    Ok(match mode {
        DiffMode::All | DiffMode::Unstaged => (
            old_side(repo_root, path, old_path, mode)?,
            work_side(repo_root, path)?,
        ),
        DiffMode::Staged => (
            git_side(repo_root, &format!("HEAD:{head_path}"))?,
            git_side(repo_root, &format!(":{path}"))?,
        ),
        DiffMode::Commit { hash } => {
            // The first parent (none for a root commit: an empty side).
            let hash = hash.as_str();
            (
                git_side(repo_root, &format!("{hash}^:{head_path}"))?,
                git_side(repo_root, &format!("{hash}:{path}"))?,
            )
        }
        DiffMode::Stash { index } => {
            let stash = format!("stash@{{{index}}}");
            let new = match git_side(repo_root, &format!("{stash}:{path}"))? {
                Some(bytes) => Some(bytes),
                // An untracked file of the stash: its third parent.
                None => git_side(repo_root, &format!("{stash}^3:{path}"))?,
            };
            (git_side(repo_root, &format!("{stash}^1:{path}"))?, new)
        }
    })
}

fn diff_sides(old: Side, new: Side, mode: DiffMode) -> Result<DiffModel, OpenError> {
    let largest = side_size(&old).max(side_size(&new));
    if largest > LARGE_BYTES {
        return Err(OpenError::TooLarge {
            size: largest,
            lines: None,
        });
    }
    if binary(&old) || binary(&new) {
        return Err(OpenError::Binary { size: largest });
    }
    let text = |s: Side| s.map_or_else(String::new, |b| normalize_newlines(decode(&b)));
    let (old, new) = (text(old), text(new));
    let lines = split_starts(&old).len().max(split_starts(&new).len());
    if lines > LARGE_LINES {
        return Err(OpenError::TooLarge {
            size: largest,
            lines: Some(lines as u32),
        });
    }
    Ok(compute(mode, &old, &new))
}

/// A diff to compute in `diff-worker`.
#[derive(Debug, Clone)]
pub struct DiffJob {
    pub request: u64,
    /// The view (tab) asking: a newer job of the same view replaces a
    /// pending one.
    pub view: u64,
    pub repo_root: std::path::PathBuf,
    pub path: String,
    pub old_path: Option<String>,
    pub mode: DiffMode,
    /// The text of the editor instead of the file on disk, and its version.
    pub new_text: Option<(Arc<str>, u64)>,
    /// The old side already read: git is not asked again.
    pub old_text: Option<Arc<str>>,
}

impl DiffJob {
    /// The diff of a file as git and the disk have it.
    #[cfg(test)]
    pub fn of(repo: &Path, path: &str, old_path: Option<&str>, mode: DiffMode) -> Self {
        Self {
            request: 1,
            view: 1,
            repo_root: repo.to_owned(),
            path: path.to_owned(),
            old_path: old_path.map(str::to_owned),
            mode,
            new_text: None,
            old_text: None,
        }
    }

    /// Takes the place of `pending`, an older job of the same view. If that
    /// one was to read the old side from git, this one does.
    fn replace(mut self, pending: &mut DiffJob) {
        if pending.old_text.is_none() {
            self.old_text = None;
        }
        *pending = self;
    }
}

/// Handle of the `diff-worker` thread.
pub struct DiffWorker {
    tx: std::sync::mpsc::Sender<DiffJob>,
}

impl DiffWorker {
    pub fn spawn(proxy: winit::event_loop::EventLoopProxy<crate::event::UserEvent>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<DiffJob>();
        let spawned = std::thread::Builder::new()
            .name("diff-worker".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    // One pending job per view: the newest wins.
                    let mut jobs = vec![first];
                    while let Ok(next) = rx.try_recv() {
                        match jobs.iter_mut().find(|j| j.view == next.view) {
                            Some(slot) => next.replace(slot),
                            None => jobs.push(next),
                        }
                    }
                    for job in jobs {
                        let started = std::time::Instant::now();
                        let loaded = load(&job);
                        log::debug!(
                            "diff: {} ({:?}) in {} ms",
                            job.path,
                            job.mode,
                            started.elapsed().as_millis()
                        );
                        let event = crate::event::UserEvent::DiffReady {
                            request: job.request,
                            version: job.new_text.map(|(_, version)| version),
                            result: loaded.diff,
                            media: loaded.media.map(Box::new),
                        };
                        if proxy.send_event(event).is_err() {
                            return;
                        }
                    }
                }
            });
        if let Err(err) = spawned {
            log::warn!("diff-worker thread failed to start: {err}");
        }
        Self { tx }
    }

    pub fn request(&self, job: DiffJob) {
        let _ = self.tx.send(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The new side of both layouts, from the lines of `text`.
    fn check_rows(model: &DiffModel, text: &str, what: &str) {
        let lines = text.split('\n').count() as u32;
        let count = |rows: Vec<&DiffRow>| {
            let mut next = 1;
            for row in rows {
                let Some(line) = row.new_line else { continue };
                assert_eq!(line, next, "{what}: {row:?}");
                next += match row.kind {
                    DiffRowKind::Folded { lines } => lines,
                    _ => 1,
                };
            }
            assert_eq!(next, lines + 1, "{what}");
        };
        count(model.rows_inline.iter().collect());
        let right = model.rows_split.iter().filter_map(|(_, r)| r.as_ref());
        count(right.collect());
        // Both keep every line of the old side.
        let old = |rows: Vec<&DiffRow>| -> u32 {
            let lines = |row: &DiffRow| match (row.old_line, row.kind) {
                (None, _) => 0,
                (_, DiffRowKind::Folded { lines }) => lines,
                _ => 1,
            };
            rows.into_iter().map(lines).sum()
        };
        let left = model.rows_split.iter().filter_map(|(l, _)| l.as_ref());
        let left = old(left.collect());
        assert_eq!(old(model.rows_inline.iter().collect()), left, "{what}");
        assert!(left >= model.old_starts.len() as u32, "{what}");
    }

    #[test]
    fn rows_move_with_the_lines_typed() {
        let old = numbered(40);
        let new = old
            .replace("line 10\n", "line ten\nextra\n")
            .replace("line 20\n", "")
            .replace("line 30\n", "line thirty\n");
        let model = |old: &str, new: &str| {
            let mut model = compute(DiffMode::All, old, new);
            model.add_last_line();
            model
        };
        check_rows(&model(&old, &new), &new, "as computed");
        check_rows(&model("", "a\nb\n"), "a\nb\n", "a new file");
        check_rows(&model("", ""), "", "an empty file");
        check_rows(&model("a\nb", "a\nb\n"), "a\nb\n", "a line break more");
        check_rows(&model("a\nb\n", "a\nb"), "a\nb", "a line break less");
        // Every edit of up to three lines by up to three, everywhere: inside
        // the folds, across the hunks and at both ends.
        let lines: Vec<&str> = new.split('\n').collect();
        let base = model(&old, &new);
        for start in 0..=lines.len() {
            for removed in 0..=3.min(lines.len() - start) {
                for added in 0..=3 {
                    if removed == lines.len() && added == 0 {
                        continue;
                    }
                    let mut edited = lines.clone();
                    edited.splice(start..start + removed, vec!["typed"; added]);
                    let mut moved = base.clone();
                    moved.splice_new(start, removed, added);
                    let what = format!("{removed} by {added} at {start}");
                    check_rows(&moved, &edited.join("\n"), &what);
                    for hunk in &moved.hunks {
                        assert!(
                            (hunk.first_row as usize) < moved.rows_inline.len(),
                            "{what}"
                        );
                    }
                }
            }
        }
        // `Enter` on a folded line opens just that line.
        let mut moved = base.clone();
        moved.splice_new(1, 1, 2);
        assert_eq!(kinds(&moved)[..5], *"~ +~ ");
        let mut moved = base;
        moved.splice_new(0, 0, 1);
        assert_eq!(moved.rows_split[0].0, None);
    }

    #[test]
    fn a_hunk_goes_back_to_the_old_side() {
        use crate::files::code_buffer::CodeBuffer;
        let old = numbered(40);
        let ends = [
            ("a\nb\n", "a\nb"),
            ("a\nb", "a\nb\n"),
            ("", "a\nb\n"),
            ("a\n", ""),
            ("a\nb\n", "b\n"),
            ("a\nb\n", "a\nb\nc\n"),
            ("a\nb\nc", "a\n"),
        ];
        let changed = old
            .replace("line 5\n", "line five\nmore\n")
            .replace("line 20\n", "")
            .replace("line 40\n", "the end");
        let cases = ends.into_iter().chain([(old.as_str(), changed.as_str())]);
        for (old, new) in cases {
            let model = compute(DiffMode::Unstaged, old, new);
            let mut buffer = CodeBuffer::from_str_with_meta(new, None);
            // From the last one: the lines of the others do not move.
            for hunk in model.hunks.iter().rev() {
                let (start, removed, added) = model.undo_of(hunk);
                assert!(buffer.replace_lines(start, removed, &added).is_some());
            }
            // A final line break alone is not a hunk.
            let back = buffer.lines.join("\n");
            if model.hunks.is_empty() {
                assert_eq!(back, new);
            } else {
                assert_eq!(back, old, "{new:?}");
            }
        }
    }

    /// A newer job takes the pending one's place, and reads the old side if
    /// that one was going to.
    #[test]
    fn a_newer_job_replaces_a_pending_one() {
        let job = |request: u64, old: Option<&str>| DiffJob {
            request,
            old_text: old.map(Arc::from),
            ..DiffJob::of(Path::new("r"), "f", None, DiffMode::All)
        };
        let left = |pending: Option<&str>, next: Option<&str>| {
            let mut slot = job(1, pending);
            job(2, next).replace(&mut slot);
            assert_eq!(slot.request, 2);
            slot.old_text
        };
        assert_eq!(left(Some("a"), Some("a")).as_deref(), Some("a"));
        assert_eq!(left(None, Some("a")), None);
        assert_eq!(left(Some("a"), None), None);
    }

    fn load(
        repo: &Path,
        path: &str,
        old_path: Option<&str>,
        mode: DiffMode,
    ) -> Result<DiffModel, OpenError> {
        super::load(&DiffJob::of(repo, path, old_path, mode)).diff
    }

    use std::process::{Command, Stdio};

    fn kinds(m: &DiffModel) -> String {
        m.rows_inline
            .iter()
            .map(|r| match r.kind {
                DiffRowKind::Context => ' ',
                DiffRowKind::Added => '+',
                DiffRowKind::Deleted => '-',
                DiffRowKind::Folded { .. } => '~',
            })
            .collect()
    }

    fn numbered(n: usize) -> String {
        (1..=n).map(|i| format!("line {i}\n")).collect()
    }

    #[test]
    fn hunks_context_and_folds() {
        let old = numbered(30);
        let new = old
            .replace("line 5\n", "line five\n")
            .replace("line 25\n", "");
        let m = compute(DiffMode::All, &old, &new);
        assert_eq!(m.hunks.len(), 2);
        assert_eq!(
            (m.hunks[0].old_start, m.hunks[0].old_len),
            (2, 7),
            "{:?}",
            m.hunks
        );
        assert_eq!((m.hunks[0].new_start, m.hunks[0].new_len), (2, 7));
        assert_eq!((m.hunks[1].old_start, m.hunks[1].old_len), (22, 7));
        assert_eq!((m.hunks[1].new_start, m.hunks[1].new_len), (22, 6));
        // fold(1) ctx(3) -+ ctx(3) fold(13) ctx(3) - ctx(3) fold(2)
        assert_eq!(kinds(&m), "~   -+   ~   -   ~");
        assert_eq!(m.rows_inline[0].kind, DiffRowKind::Folded { lines: 1 });
        assert_eq!(m.rows_inline[9].kind, DiffRowKind::Folded { lines: 13 });
        assert_eq!(m.rows_inline[9].old_line, Some(9));
        assert_eq!(m.hunks[1].first_row, 10);
        assert_eq!(
            m.rows_inline.last().map(|r| r.kind),
            Some(DiffRowKind::Folded { lines: 2 })
        );
        // Unfolding gives the context rows back.
        let rows = unfold(&m.rows_inline[9]);
        assert_eq!(rows.len(), 13);
        assert_eq!(rows[0].old_line, Some(9));
        assert_eq!(m.old_line(9), "line 9");
        assert_eq!(m.new_line(29), "line 30");
        // Side by side: the deleted line has no partner.
        assert!(m.rows_split.iter().any(|(l, r)| {
            l.as_ref().is_some_and(|l| l.kind == DiffRowKind::Deleted) && r.is_none()
        }));
        assert_eq!(m.rows_split.len(), m.rows_inline.len() - 1);
    }

    #[test]
    fn changed_words_are_marked() {
        let m = compute(DiffMode::All, "let total = a + b;\n", "let sum = a + b;\n");
        let del = &m.rows_inline[0];
        let add = &m.rows_inline[1];
        assert_eq!(del.kind, DiffRowKind::Deleted);
        assert_eq!(del.words, vec![(4, 9)]);
        assert_eq!(add.words, vec![(4, 7)]);
        assert_eq!(m.rows_split.len(), 1);
        // Too long: no marks.
        let long_a = "x".repeat(2_500);
        let long_b = "y".repeat(2_500);
        assert_eq!(word_ranges(&long_a, &long_b), (Vec::new(), Vec::new()));
        // Multibyte.
        let (a, b) = word_ranges("año viejo", "año nuevo");
        assert_eq!(a, vec![(5, 10)]);
        assert_eq!(b, vec![(5, 10)]);
    }

    #[test]
    fn whole_file_added_deleted_and_unchanged() {
        let added = compute(DiffMode::All, "", "a\nb\n");
        assert_eq!(kinds(&added), "++");
        assert_eq!(
            added.hunks[0],
            Hunk {
                old_start: 0,
                old_len: 0,
                new_start: 1,
                new_len: 2,
                first_row: 0
            }
        );
        let deleted = compute(DiffMode::All, "a\nb\n", "");
        assert_eq!(kinds(&deleted), "--");
        assert_eq!(
            (deleted.hunks[0].new_start, deleted.hunks[0].new_len),
            (0, 0)
        );
        let same = compute(DiffMode::All, "a\nb\n", "a\nb\n");
        assert!(same.unchanged());
        assert_eq!(kinds(&same), "~");
        let empty = compute(DiffMode::All, "", "");
        assert!(empty.rows_inline.is_empty());
        // A missing final newline is not a change.
        assert!(compute(DiffMode::All, "a\n", "a").unchanged());
    }

    /// `@@ -a,b +c,d @@` headers of `git diff` output.
    fn git_hunks(out: &str) -> Vec<(u32, u32, u32, u32)> {
        let side = |s: &str| {
            let mut it = s[1..].split(',');
            let start = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let len = it.next().map_or(1, |v| v.parse().unwrap_or(0));
            (start, len)
        };
        out.lines()
            .filter(|l| l.starts_with("@@ "))
            .map(|l| {
                let mut parts = l.split(' ');
                let (a, b) = side(parts.nth(1).unwrap_or("-0"));
                let (c, d) = side(parts.next().unwrap_or("+0"));
                (a, b, c, d)
            })
            .collect()
    }

    fn hunks(m: &DiffModel) -> Vec<(u32, u32, u32, u32)> {
        m.hunks
            .iter()
            .map(|h| (h.old_start, h.old_len, h.new_start, h.new_len))
            .collect()
    }

    #[test]
    fn modes_match_git_in_a_real_repo() {
        let git_ok = Command::new("git")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !git_ok {
            eprintln!("skipping live git test: git not in PATH");
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let repo = std::env::temp_dir().join(format!("xlr8-diff-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| -> String {
            let out = Command::new("git")
                .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .stderr(Stdio::null())
                .output()
                .expect("git");
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let write = |name: &str, text: &str| std::fs::write(repo.join(name), text).unwrap();
        git(&["init", "-b", "main"]);

        // No commits yet: All and Staged compare with nothing.
        write("f.txt", &numbered(40));
        git(&["add", "f.txt"]);
        let all = load(&repo, "f.txt", None, DiffMode::All).expect("diff");
        assert_eq!(hunks(&all), vec![(0, 0, 1, 40)]);
        let staged = load(&repo, "f.txt", None, DiffMode::Staged).expect("diff");
        assert_eq!(hunks(&staged), vec![(0, 0, 1, 40)]);
        assert!(
            load(&repo, "f.txt", None, DiffMode::Unstaged)
                .expect("diff")
                .unchanged()
        );

        git(&["commit", "-q", "-m", "one"]);
        write("old.txt", &numbered(10));
        git(&["add", "old.txt"]);
        git(&["commit", "-q", "-m", "two"]);
        // Staged: line 3; unstaged: lines 20 and 35; a rename with an edit.
        let staged_text = numbered(40).replace("line 3\n", "line three\n");
        write("f.txt", &staged_text);
        git(&["add", "f.txt"]);
        write(
            "f.txt",
            &staged_text
                .replace("line 20\n", "line twenty\nextra\n")
                .replace("line 35\n", ""),
        );
        git(&["mv", "old.txt", "new.txt"]);
        write("new.txt", &numbered(10).replace("line 9\n", "line nine\n"));
        git(&["add", "new.txt"]);
        write("u.txt", "untracked\nfile\n");

        let check = |mode: DiffMode, args: &[&str]| {
            let model = load(&repo, "f.txt", None, mode).expect("diff");
            let mut full = vec!["diff", "--no-color", "-U3", "--diff-algorithm=patience"];
            full.extend_from_slice(args);
            full.extend_from_slice(&["--", "f.txt"]);
            assert_eq!(hunks(&model), git_hunks(&git(&full)), "{mode:?}");
            assert!(!model.hunks.is_empty());
        };
        check(DiffMode::All, &["HEAD"]);
        check(DiffMode::Unstaged, &[]);
        check(DiffMode::Staged, &["--cached"]);

        // From memory: the editor's text, and an old side already read, which
        // need not be what git has.
        let edited = |old: Option<&str>, new: &str| {
            let mut job = DiffJob::of(&repo, "f.txt", None, DiffMode::Unstaged);
            job.new_text = Some((Arc::from(new), 7));
            job.old_text = old.map(Arc::from);
            super::load(&job).diff.expect("diff")
        };
        assert!(edited(None, &staged_text).unchanged());
        let added = format!("{staged_text}one more\n");
        assert_eq!(hunks(&edited(None, &added)), vec![(38, 3, 38, 4)]);
        assert_eq!(kinds(&edited(Some("a\n"), "b\n")), "-+");
        assert_eq!(kinds(&edited(Some(""), "b\n")), "+");
        assert_eq!(kinds(&edited(Some("a\n"), "")), "-");

        // Without the editor, the new side is read all the same.
        let known = |mode, old: &str| {
            let mut job = DiffJob::of(&repo, "f.txt", None, mode);
            job.old_text = Some(Arc::from(old));
            super::load(&job).diff.expect("diff")
        };
        let staged = known(DiffMode::Staged, "a\n");
        assert_eq!(
            (&*staged.old_text, &*staged.new_text),
            ("a\n", &*staged_text)
        );
        assert!(
            known(DiffMode::Unstaged, "a\n")
                .new_text
                .contains("line twenty")
        );
        assert_eq!(&*known(DiffMode::Staged, "").old_text, numbered(40));

        // The rename compares with the old path.
        let renamed = load(&repo, "new.txt", Some("old.txt"), DiffMode::All).expect("diff");
        assert_eq!(hunks(&renamed), vec![(6, 5, 6, 5)]);
        // Untracked: all added; deleted: all removed.
        let untracked = load(&repo, "u.txt", None, DiffMode::All).expect("diff");
        assert_eq!(kinds(&untracked), "++");
        std::fs::remove_file(repo.join("f.txt")).unwrap();
        let deleted = load(&repo, "f.txt", None, DiffMode::All).expect("diff");
        assert!(
            deleted
                .rows_inline
                .iter()
                .all(|r| r.kind == DiffRowKind::Deleted)
        );
        assert_eq!(deleted.rows_inline.len(), 40);
        // Binary.
        std::fs::write(repo.join("b.bin"), [0u8, 1, 2]).unwrap();
        assert!(matches!(
            load(&repo, "b.bin", None, DiffMode::All),
            Err(OpenError::Binary { .. })
        ));
        assert!(
            super::load(&DiffJob::of(&repo, "b.bin", None, DiffMode::All))
                .media
                .is_none()
        );

        // Images: both versions, whatever happened to them.
        let sample = |name: &str| {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/media");
            std::fs::read(dir.join(name)).unwrap()
        };
        let (png, gif) = (sample("sample.png"), sample("sample.gif"));
        let put = |name: &str, bytes: &[u8]| std::fs::write(repo.join(name), bytes).unwrap();
        let bytes = |v: &Option<MediaVersion>| {
            v.as_ref().map(|v| match &v.source {
                MediaSource::Memory { bytes, .. } => bytes.to_vec(),
                MediaSource::File(_) => panic!("read from disk"),
            })
        };
        let shown = |path: &str, old: Option<&str>, mode| {
            let loaded = super::load(&DiffJob::of(&repo, path, old, mode));
            loaded.media.map(|m| (bytes(&m.old), bytes(&m.new)))
        };
        for name in ["changed.png", "gone.png", "before.png"] {
            put(name, &png);
        }
        put("drawing.svg", b"<svg width=\"1\"/>\n");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "images"]);
        let hash = CommitId::new(&git(&["rev-parse", "HEAD"])).unwrap();
        put("changed.png", &gif);
        put("added.png", &gif);
        std::fs::remove_file(repo.join("gone.png")).unwrap();
        git(&["mv", "before.png", "after.png"]);
        let moved = super::load(&DiffJob::of(
            &repo,
            "after.png",
            Some("before.png"),
            DiffMode::All,
        ));
        assert!(moved.diff.expect("diff").unchanged());
        let moved = moved.media.expect("the picture");
        assert!(moved.renamed && moved.old.is_none());
        assert_eq!(bytes(&moved.new), Some(png.clone()));
        put("after.png", &gif);
        put("drawing.svg", b"<svg width=\"2\"/>\n");
        let (old, new) = (Some(png), Some(gif));
        let both = Some((old.clone(), new.clone()));
        let all = DiffMode::All;
        assert_eq!(shown("changed.png", None, all), both);
        assert_eq!(shown("added.png", None, all), Some((None, new.clone())));
        assert_eq!(shown("gone.png", None, all), Some((old.clone(), None)));
        assert_eq!(shown("after.png", Some("before.png"), all), both);
        let commit = DiffMode::Commit { hash };
        assert_eq!(shown("changed.png", None, commit), Some((None, old)));
        // Nothing staged: no picture, «No changes».
        assert_eq!(shown("changed.png", None, DiffMode::Staged), None);
        assert!(
            load(&repo, "changed.png", None, DiffMode::Staged)
                .expect("diff")
                .unchanged()
        );
        git(&["add", "changed.png"]);
        assert_eq!(shown("changed.png", None, DiffMode::Staged), both);
        // An SVG has its pictures and its lines.
        let drawing = super::load(&DiffJob::of(&repo, "drawing.svg", None, all));
        assert_eq!(kinds(&drawing.diff.expect("diff")), "-+");
        let new = drawing.media.and_then(|m| m.new).expect("a drawing");
        assert_eq!(new.text.as_deref(), Some("<svg width=\"2\"/>\n"));
        // Only its line ends changed.
        put("drawing.svg", b"<svg width=\"1\"/>\r\n");
        assert_eq!(shown("drawing.svg", None, all), None);
        let _ = std::fs::remove_dir_all(&repo);
    }
}
