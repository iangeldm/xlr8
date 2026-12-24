//! Command block model and virtual scroll viewport (SPEC 08).
//!
//! Blocks are zero-copy views over `alacritty_terminal`'s grid and scrollback:
//! [`BlockViewport`] stores only cumulative Y offsets and [`AbsLine`] ranges
//! per block, locating visible blocks in O(log N) via binary search and
//! projecting only the ~40–80 rows currently intersecting the viewport.

pub mod render;

use std::collections::{HashMap, VecDeque};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};

use crate::shell::record::{AbsLine, CommandRecord};
use crate::ui::design::{BLOCK_BANNER_H, BLOCK_HEADER_H, SPACE};

/// Input routing mode for a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Integrated shell at prompt: own input editor active, block view shown.
    Editor,
    /// Command running on main screen (`C` without `D`): editor dimmed, keys go to PTY.
    DirectCommand,
    /// Alt screen, mouse reporting or kitty keyboard active: editor hidden, native grid.
    DirectTui,
    /// Non-integrated shell or blocks disabled: classic terminal mode.
    Classic,
}

/// Computes the active [`InputMode`] for a tab from shell integration state,
/// config, running command state, and terminal modes.
pub fn compute_input_mode(
    integrated: bool,
    blocks_enabled: bool,
    has_running_cmd: bool,
    term_mode: TermMode,
) -> InputMode {
    if !integrated || !blocks_enabled {
        return InputMode::Classic;
    }
    if term_mode
        .intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE | TermMode::KITTY_KEYBOARD_PROTOCOL)
    {
        return InputMode::DirectTui;
    }
    if has_running_cmd {
        return InputMode::DirectCommand;
    }
    InputMode::Editor
}

/// Identifier of a rendered block (`0` = pre-command banner, `>0` = [`CommandRecord::id`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockId(pub u64);

impl BlockId {
    pub const BANNER: BlockId = BlockId(0);
    /// The `Session restored · <date>` band between the restored blocks and
    /// the live ones (SPEC 14).
    pub const RESTORED_SEPARATOR: BlockId = BlockId(u64::MAX);

    /// A command block (not the banner nor the separator).
    pub fn is_command(self) -> bool {
        self != BlockId::BANNER && self != BlockId::RESTORED_SEPARATOR
    }
}

/// Per-block UI metadata not owned by the PTY reader thread.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockMeta {
    pub git_branch: Option<String>,
    pub collapsed: bool,
}

/// Scaled physical-pixel metrics used to lay out blocks in [`BlockViewport`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockMetrics {
    pub cell_height_px: f32,
    pub header_height_px: f32,
    pub block_gap_px: f32,
    pub padding_top_px: f32,
    pub padding_bottom_px: f32,
    pub truncation_banner_px: f32,
}

impl BlockMetrics {
    pub fn scaled(cell_height_px: f32, scale: f32) -> Self {
        Self {
            cell_height_px: cell_height_px.max(1.0),
            header_height_px: (BLOCK_HEADER_H * scale).round().max(1.0),
            // Blocks are set apart by space and surface, not lines (SPEC 12).
            block_gap_px: (SPACE[4] * scale).round().max(1.0),
            padding_top_px: (SPACE[2] * scale).round(),
            padding_bottom_px: (SPACE[3] * scale).round(),
            truncation_banner_px: (BLOCK_BANNER_H * scale).round().max(1.0),
        }
    }
}

/// Layout entry for one block inside the virtual scroll space (physical px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockLayoutEntry {
    pub id: BlockId,
    /// Top Y offset in virtual scroll coordinates (px).
    pub y_start: f32,
    /// Total height of this block (header + command + visible output or eviction banner).
    pub height: f32,
    /// Height of the header + command section (`0.0` for the banner block).
    pub header_height: f32,
    /// First non-evicted output [`AbsLine`] rendered in this block.
    pub first_visible_line: Option<AbsLine>,
    /// Number of output lines currently mapped (`0` if collapsed or empty).
    pub visible_line_count: u64,
    /// True if any output lines were evicted from `alacritty_terminal`'s scrollback.
    pub truncated: bool,
    /// Output lines of the command, shown or not (`N lines hidden` when
    /// collapsed).
    pub output_lines: u64,
}

impl BlockLayoutEntry {
    /// Bottom Y offset in virtual scroll coordinates.
    pub fn y_end(&self) -> f32 {
        self.y_start + self.height
    }

    /// Y offset where the first output row starts inside this block (virtual coords).
    pub fn output_y_start(&self, metrics: BlockMetrics) -> f32 {
        let mut y = self.y_start + self.header_height;
        if self.header_height > 0.0 {
            y += metrics.padding_top_px;
        }
        if self.truncated {
            y += metrics.truncation_banner_px;
        }
        y
    }
}

/// What stays at the top of an unpinned view while the entries change
/// (SPEC 39).
#[derive(Debug, Clone, Copy, PartialEq)]
struct ViewAnchor {
    block: BlockId,
    line: Option<AbsLine>,
    /// Pixels from the top of that line, or of the block.
    offset: f32,
    /// `scroll_y` this anchor stands for: another value means the view
    /// scrolled since.
    scroll_y: f32,
}

/// Virtual scroll viewport over command blocks (O(log N) lookup by Y offset).
#[derive(Debug, Clone)]
pub struct BlockViewport {
    pub entries: Vec<BlockLayoutEntry>,
    pub total_height: f32,
    /// Scroll offset from top (`0.0` = top, max = `total_height - viewport_height`).
    pub scroll_y: f32,
    /// Stick to bottom as new output arrives; broken when user scrolls up.
    pub pinned_to_bottom: bool,
    pub selected: Option<BlockId>,
    pub meta: HashMap<BlockId, BlockMeta>,
    /// `Ctrl+L` (SPEC 12): blocks up to this record id are scrolled out of
    /// sight, as after a `clear` command; `0` = none.
    pub clear_after: u64,
    /// `Clear Blocks` (SPEC 12): blocks up to this record id (and the
    /// banner) are not shown at all; `0` = none.
    pub hidden_through: u64,
    /// Last record id seen by [`BlockViewport::rebuild`].
    last_id: u64,
    /// The restored session's separator line (SPEC 14): the band goes
    /// before the first live block. Set before [`BlockViewport::rebuild`].
    pub restored_separator: Option<AbsLine>,
    /// Kept between rebuilds, so rounding never moves the view.
    anchor: Option<ViewAnchor>,
    /// Metrics `entries` were laid out with.
    metrics: Option<BlockMetrics>,
}

/// Whether a command line clears the screen: `clear`, `cls`, `Clear-Host`,
/// `reset` (SPEC 12).
pub fn is_clear_command(command: &str) -> bool {
    let cmd = command.trim();
    ["clear", "cls", "clear-host", "reset", "tput clear"]
        .iter()
        .any(|c| cmd.eq_ignore_ascii_case(c))
}

impl Default for BlockViewport {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockViewport {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            total_height: 0.0,
            scroll_y: 0.0,
            pinned_to_bottom: true,
            selected: None,
            meta: HashMap::new(),
            clear_after: 0,
            hidden_through: 0,
            last_id: 0,
            restored_separator: None,
            anchor: None,
            metrics: None,
        }
    }

    /// `Ctrl+L`: the blocks so far leave the view (scroll up to see them).
    pub fn clear_view(&mut self) {
        self.clear_after = self.last_id;
        self.selected = None;
        self.pinned_to_bottom = true;
    }

    /// `Clear Blocks`: the blocks up to `last_id` are dropped from the view.
    pub fn clear_all(&mut self, last_id: u64) {
        self.hidden_through = last_id.max(self.last_id);
        self.clear_after = 0;
        self.selected = None;
        self.pinned_to_bottom = true;
        self.scroll_y = 0.0;
    }

    /// Snapshots `git_branch` for `id` the first time this block is seen.
    pub fn ensure_git_branch_snapshot(&mut self, id: BlockId, branch: Option<&str>) {
        self.meta.entry(id).or_insert_with(|| BlockMeta {
            git_branch: branch.map(str::to_owned),
            collapsed: false,
        });
    }

    pub fn git_branch(&self, id: BlockId) -> Option<&str> {
        self.meta.get(&id)?.git_branch.as_deref()
    }

    pub fn is_collapsed(&self, id: BlockId) -> bool {
        self.meta.get(&id).is_some_and(|m| m.collapsed)
    }

    /// Toggles collapsed state for `id` and returns the new collapsed value.
    pub fn toggle_collapsed(&mut self, id: BlockId) -> bool {
        let meta = self.meta.entry(id).or_default();
        meta.collapsed = !meta.collapsed;
        meta.collapsed
    }

    pub fn select(&mut self, id: Option<BlockId>) {
        self.selected = id;
    }

    /// The command blocks, without the banner.
    fn command_ids(&self) -> Vec<BlockId> {
        let ids = self.entries.iter().map(|e| e.id);
        ids.filter(|id| id.is_command()).collect()
    }

    /// Selects the previous command block (skipping the banner) and scrolls it
    /// into view.
    pub fn select_prev(&mut self, viewport_height: f32) -> Option<BlockId> {
        let command_ids = self.command_ids();
        let target = match self.selected {
            Some(cur) => match command_ids.iter().position(|&id| id == cur) {
                Some(0) => command_ids[0],
                Some(idx) => command_ids[idx - 1],
                None => *command_ids.last()?,
            },
            None => *command_ids.last()?,
        };
        self.selected = Some(target);
        self.scroll_to_block(target, viewport_height);
        Some(target)
    }

    /// Selects the next command block (skipping the banner) and scrolls it into
    /// view.
    pub fn select_next(&mut self, viewport_height: f32) -> Option<BlockId> {
        let command_ids = self.command_ids();
        let target = match self.selected {
            Some(cur) => match command_ids.iter().position(|&id| id == cur) {
                Some(idx) if idx + 1 < command_ids.len() => command_ids[idx + 1],
                Some(_) => *command_ids.last()?,
                None => *command_ids.first()?,
            },
            None => *command_ids.first()?,
        };
        self.selected = Some(target);
        self.scroll_to_block(target, viewport_height);
        Some(target)
    }

    /// Scrolls the viewport so `id`'s header (and as much of the block as fits)
    /// is visible.
    pub fn scroll_to_block(&mut self, id: BlockId, viewport_height: f32) {
        let Some(entry) = self.entries.iter().find(|e| e.id == id).copied() else {
            return;
        };
        let vh = viewport_height.max(1.0);
        if entry.y_start < self.scroll_y {
            self.scroll_y = entry.y_start;
        } else if entry.y_end() > self.scroll_y + vh {
            if entry.height >= vh {
                self.scroll_y = entry.y_start;
            } else {
                self.scroll_y = entry.y_end() - vh;
            }
        }
        self.clamp_scroll(vh);
        let max_s = self.max_scroll(vh);
        self.pinned_to_bottom = (self.scroll_y - max_s).abs() <= 1.0;
    }

    pub fn max_scroll(&self, viewport_height: f32) -> f32 {
        (self.total_height - viewport_height.max(0.0)).max(0.0)
    }

    /// Adjusts `scroll_y` by `delta_y` (negative = up, positive = down).
    /// Scrolling up breaks `pinned_to_bottom`; reaching the bottom re-pins it.
    pub fn scroll_by(&mut self, delta_y: f32, viewport_height: f32) {
        let max_s = self.max_scroll(viewport_height);
        self.scroll_y = (self.scroll_y + delta_y).clamp(0.0, max_s);
        self.pin_for(delta_y, self.scroll_y, viewport_height);
    }

    /// Updates `pinned_to_bottom` for a scroll of `delta_y` that ends at `y`.
    pub fn pin_for(&mut self, delta_y: f32, y: f32, viewport_height: f32) {
        let max_s = self.max_scroll(viewport_height);
        if y >= max_s - 0.5 {
            self.pinned_to_bottom = true;
        } else if delta_y < 0.0 {
            self.pinned_to_bottom = false;
        }
    }

    /// Whether there is content below the view.
    pub fn is_scrolled_up(&self, viewport_height: f32) -> bool {
        !self.pinned_to_bottom && self.scroll_y < self.max_scroll(viewport_height) - 0.5
    }

    /// The block and line at the top of the view, with the last layout.
    /// O(log N).
    fn view_anchor(&self) -> Option<ViewAnchor> {
        if let Some(anchor) = self.anchor.filter(|a| a.scroll_y == self.scroll_y) {
            return Some(anchor);
        }
        let metrics = self.metrics?;
        let i = self
            .entries
            .partition_point(|e| e.y_end() <= self.scroll_y)
            .min(self.entries.len().checked_sub(1)?);
        let entry = &self.entries[i];
        let in_output = self.scroll_y >= entry.y_start + entry.header_height;
        let (line, top) = match entry.first_visible_line {
            Some(first) if in_output && metrics.cell_height_px > 0.0 => {
                let out_y = entry.output_y_start(metrics);
                let row = ((self.scroll_y - out_y) / metrics.cell_height_px)
                    .floor()
                    .clamp(0.0, entry.visible_line_count.saturating_sub(1) as f32);
                (
                    Some(AbsLine(first.0 + row as u64)),
                    out_y + row * metrics.cell_height_px,
                )
            }
            _ => (None, entry.y_start),
        };
        Some(ViewAnchor {
            block: entry.id,
            line,
            offset: self.scroll_y - top,
            scroll_y: self.scroll_y,
        })
    }

    /// Where `anchor` is in the new layout. A line that left the scrollback
    /// gives the oldest one available after it.
    fn anchored_scroll(
        &self,
        anchor: &ViewAnchor,
        oldest: AbsLine,
        metrics: BlockMetrics,
    ) -> Option<f32> {
        let oldest_line = |from: usize| {
            let entry = self.entries[from..]
                .iter()
                .find(|e| e.first_visible_line.is_some())?;
            Some(entry.output_y_start(metrics))
        };
        let Some(i) = self.entries.iter().position(|e| e.id == anchor.block) else {
            return oldest_line(0);
        };
        let entry = &self.entries[i];
        let Some(line) = anchor.line else {
            return Some(entry.y_start + anchor.offset);
        };
        if line < oldest {
            return oldest_line(i).or(Some(entry.y_start));
        }
        // Collapsed meanwhile: its header.
        let Some(first) = entry.first_visible_line else {
            return Some(entry.y_start);
        };
        let row = line
            .0
            .saturating_sub(first.0)
            .min(entry.visible_line_count.saturating_sub(1));
        Some(entry.output_y_start(metrics) + row as f32 * metrics.cell_height_px + anchor.offset)
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll_y = 0.0;
        self.pinned_to_bottom = false;
    }

    pub fn scroll_to_bottom(&mut self, viewport_height: f32) {
        self.scroll_y = self.max_scroll(viewport_height);
        self.pinned_to_bottom = true;
    }

    pub fn clamp_scroll(&mut self, viewport_height: f32) {
        let max_s = self.max_scroll(viewport_height);
        if self.pinned_to_bottom {
            self.scroll_y = max_s;
        } else {
            self.scroll_y = self.scroll_y.clamp(0.0, max_s);
        }
    }

    /// Rebuilds the virtual layout entries from `records` and optional
    /// pre-command banner lines `[banner_start..banner_start + banner_count)`.
    ///
    /// Runs in O(N_blocks) without copying any cell data from `alacritty_terminal`.
    ///
    /// An unpinned view keeps the line it had at the top (SPEC 39). Returns
    /// how far that line moved, for a scroll animation in progress.
    #[allow(clippy::too_many_arguments)]
    pub fn rebuild(
        &mut self,
        records: &VecDeque<CommandRecord>,
        current_abs_line: AbsLine,
        oldest_available: AbsLine,
        banner_lines: Option<(AbsLine, u64)>,
        current_git_branch: Option<&str>,
        metrics: BlockMetrics,
        viewport_height: f32,
    ) -> f32 {
        let anchor = (!self.pinned_to_bottom)
            .then(|| self.view_anchor())
            .flatten();
        self.metrics = Some(metrics);
        self.entries.clear();
        let mut y = metrics.block_gap_px;
        self.last_id = records.back().map_or(0, |r| r.id);
        // The records that were dropped never come back.
        if self.meta.len() > records.len() * 2 + 64 {
            let first = records.front().map_or(0, |r| r.id);
            self.meta.retain(|id, _| id.0 >= first);
        }
        // The last clear (a `clear` command or `Ctrl+L`): what came before
        // it sits one viewport above what came after (SPEC 12).
        let last_clear = records
            .iter()
            .filter(|r| r.command.as_deref().is_some_and(is_clear_command))
            .map(|r| r.id)
            .max()
            .unwrap_or(0)
            .max(self.clear_after);
        let mut split: Option<(usize, f32)> = None;

        // 1. Optional pre-command banner / MOTD block.
        if let Some((b_start, b_count)) = banner_lines
            && b_count > 0
            && self.hidden_through == 0
        {
            let b_end = AbsLine(b_start.0.saturating_add(b_count));
            let truncated = b_start < oldest_available;
            let first = b_start.max(oldest_available);
            let visible_count = b_end.0.saturating_sub(first.0);
            if visible_count > 0 || truncated {
                let mut h = metrics.padding_top_px + metrics.padding_bottom_px;
                if truncated {
                    h += metrics.truncation_banner_px;
                }
                h += visible_count as f32 * metrics.cell_height_px;
                self.entries.push(BlockLayoutEntry {
                    id: BlockId::BANNER,
                    y_start: y,
                    height: h,
                    header_height: 0.0,
                    first_visible_line: (visible_count > 0).then_some(first),
                    visible_line_count: visible_count,
                    truncated,
                    output_lines: b_count,
                });
                y += h + metrics.block_gap_px;
            }
        }

        // 2. Command blocks, with the restored session's band before the
        // first live one (SPEC 14).
        let mut separator_due = self.restored_separator.is_some()
            && records
                .iter()
                .filter(|r| r.origin.is_restored())
                .all(|r| r.id > self.hidden_through);
        let push_separator = |entries: &mut Vec<BlockLayoutEntry>, y: &mut f32| {
            let h = metrics.truncation_banner_px;
            entries.push(BlockLayoutEntry {
                id: BlockId::RESTORED_SEPARATOR,
                y_start: *y,
                height: h,
                header_height: 0.0,
                first_visible_line: None,
                visible_line_count: 0,
                truncated: false,
                output_lines: 0,
            });
            *y += h + metrics.block_gap_px;
        };
        for rec in records {
            if separator_due && !rec.origin.is_restored() {
                push_separator(&mut self.entries, &mut y);
                separator_due = false;
            }
            if rec.id <= self.hidden_through || rec.command.as_deref().is_some_and(is_clear_command)
            {
                continue;
            }
            if split.is_none() && last_clear > 0 && rec.id > last_clear {
                split = Some((self.entries.len(), y));
            }
            let id = BlockId(rec.id);
            self.ensure_git_branch_snapshot(id, current_git_branch);
            let collapsed = self.is_collapsed(id);

            let raw_start = rec.lines.output;
            let raw_end = rec
                .lines
                .end
                .unwrap_or_else(|| AbsLine(current_abs_line.0.saturating_add(1)));
            let raw_end = raw_end.max(raw_start);

            let truncated = raw_start < oldest_available && raw_end > raw_start;
            let clamped_start = raw_start.max(oldest_available);
            let non_evicted_lines = raw_end.0.saturating_sub(clamped_start.0);

            let (first_visible_line, visible_line_count) = if collapsed {
                (None, 0)
            } else {
                (
                    (non_evicted_lines > 0).then_some(clamped_start),
                    non_evicted_lines,
                )
            };

            let mut height = metrics.header_height_px;
            if !collapsed {
                let has_body = visible_line_count > 0 || truncated;
                if has_body {
                    height += metrics.padding_top_px + metrics.padding_bottom_px;
                }
                if truncated {
                    height += metrics.truncation_banner_px;
                }
                height += visible_line_count as f32 * metrics.cell_height_px;
            }

            self.entries.push(BlockLayoutEntry {
                id,
                y_start: y,
                height,
                header_height: metrics.header_height_px,
                first_visible_line,
                visible_line_count,
                truncated: truncated && !collapsed,
                output_lines: raw_end.0.saturating_sub(raw_start.0),
            });
            y += height + metrics.block_gap_px;
        }

        if separator_due {
            push_separator(&mut self.entries, &mut y);
        }

        if last_clear > 0 && split.is_none() {
            split = Some((self.entries.len(), y));
        }
        // Blank space below, so the content after the clear starts at the
        // top of the viewport and the content before it is just above.
        if let Some((idx, y0)) = split
            && idx > 0
        {
            let after = y - y0;
            y += (viewport_height - after).max(0.0);
        }

        self.total_height = if self.entries.is_empty() { 0.0 } else { y };
        let before = self.scroll_y;
        let mut moved = 0.0;
        self.anchor = None;
        if let Some(mut anchor) = anchor
            && let Some(at) = self.anchored_scroll(&anchor, oldest_available, metrics)
        {
            self.scroll_y = at;
            moved = at - before;
            if anchor.line.is_none_or(|l| l >= oldest_available) {
                anchor.scroll_y = at;
                self.anchor = Some(anchor);
            }
        }
        // Everything fits: there is nothing to be scrolled up from.
        if self.max_scroll(viewport_height) <= 0.0 {
            self.pinned_to_bottom = true;
        }
        self.clamp_scroll(viewport_height);
        moved
    }

    /// Returns the index range of blocks intersecting `[scroll_y, scroll_y + viewport_height)`
    /// in O(log N + K) using binary search.
    pub fn visible_range(&self, viewport_height: f32) -> std::ops::Range<usize> {
        if self.entries.is_empty() || viewport_height <= 0.0 {
            return 0..0;
        }
        let top = self.scroll_y;
        let bottom = top + viewport_height;
        // First block whose bottom edge is strictly below `top`.
        let start = self.entries.partition_point(|e| e.y_end() <= top);
        let mut end = start;
        while end < self.entries.len() && self.entries[end].y_start < bottom {
            end += 1;
        }
        start..end
    }

    /// The block at `y` pixels below the top of the viewport (`None` in a
    /// gap or past the last block). O(log N).
    pub fn block_at(&self, y: f32) -> Option<BlockId> {
        let v = self.scroll_y + y;
        let i = self.entries.partition_point(|e| e.y_end() <= v);
        self.entries
            .get(i)
            .filter(|e| e.y_start <= v && e.id != BlockId::RESTORED_SEPARATOR)
            .map(|e| e.id)
    }

    /// Returns the index of the block whose header should stick to the top of
    /// the viewport (a tall command block scrolled past its top edge).
    pub fn sticky_block(&self, viewport_height: f32) -> Option<usize> {
        let range = self.visible_range(viewport_height);
        for idx in range {
            let entry = &self.entries[idx];
            if !entry.id.is_command() || entry.header_height <= 0.0 {
                continue;
            }
            if entry.y_start < self.scroll_y && entry.y_end() > self.scroll_y + entry.header_height
            {
                return Some(idx);
            }
        }
        None
    }

    /// Projects only the output rows of `entry` that intersect the visible
    /// viewport `[viewport_top_px, viewport_top_px + viewport_height)` in
    /// O(visible rows), even when `entry.visible_line_count == 100_000`.
    pub fn visible_rows_for_block(
        &self,
        entry: &BlockLayoutEntry,
        viewport_top_px: f32,
        viewport_height: f32,
        metrics: BlockMetrics,
    ) -> Vec<(AbsLine, f32)> {
        let Some(first_line) = entry.first_visible_line else {
            return Vec::new();
        };
        if entry.visible_line_count == 0 || metrics.cell_height_px <= 0.0 {
            return Vec::new();
        }
        let output_y_virtual = entry.output_y_start(metrics);
        let vis_top_virtual = self.scroll_y;
        let vis_bot_virtual = self.scroll_y + viewport_height;

        let first_idx = if vis_top_virtual > output_y_virtual {
            ((vis_top_virtual - output_y_virtual) / metrics.cell_height_px).floor() as u64
        } else {
            0
        };
        if first_idx >= entry.visible_line_count {
            return Vec::new();
        }
        let last_idx_excl = if vis_bot_virtual > output_y_virtual {
            ((vis_bot_virtual - output_y_virtual) / metrics.cell_height_px).ceil() as u64
        } else {
            0
        }
        .min(entry.visible_line_count);

        let count = last_idx_excl.saturating_sub(first_idx) as usize;
        let mut rows = Vec::with_capacity(count);
        for offset in first_idx..last_idx_excl {
            let abs = AbsLine(first_line.0.saturating_add(offset));
            let screen_y = viewport_top_px
                + (output_y_virtual - self.scroll_y)
                + offset as f32 * metrics.cell_height_px;
            rows.push((abs, screen_y));
        }
        rows
    }

    /// Maps a screen-space Y coordinate inside the block viewport to the
    /// corresponding `(BlockId, AbsLine)` if it hits an output row.
    pub fn screen_y_to_abs_line(
        &self,
        screen_y: f32,
        viewport_top_px: f32,
        viewport_height: f32,
        metrics: BlockMetrics,
    ) -> Option<(BlockId, AbsLine)> {
        let virtual_y = self.scroll_y + (screen_y - viewport_top_px);
        let range = self.visible_range(viewport_height);
        for idx in range {
            let entry = &self.entries[idx];
            if virtual_y < entry.y_start || virtual_y >= entry.y_end() {
                continue;
            }
            let first_line = entry.first_visible_line?;
            let out_y = entry.output_y_start(metrics);
            if virtual_y < out_y || metrics.cell_height_px <= 0.0 {
                return None;
            }
            let row_off = ((virtual_y - out_y) / metrics.cell_height_px).floor() as u64;
            if row_off < entry.visible_line_count {
                return Some((entry.id, AbsLine(first_line.0.saturating_add(row_off))));
            }
        }
        None
    }
}

/// Converts an [`AbsLine`] into an `alacritty_terminal` grid [`Line`], returning
/// `None` if the line has been evicted from scrollback or is beyond the screen.
pub fn abs_line_to_grid_line(
    abs_line: AbsLine,
    lines_to_history: u64,
    history_size: usize,
    screen_lines: usize,
) -> Option<Line> {
    let rel = abs_line.0 as i64 - lines_to_history as i64;
    let min_line = -(history_size as i64);
    let max_line = screen_lines as i64;
    if rel < min_line || rel >= max_line {
        return None;
    }
    i32::try_from(rel).ok().map(Line)
}

/// Extracts the output text of a [`CommandRecord`] directly from `term`'s grid
/// and scrollback (zero duplicate storage), respecting wrapped lines.
pub fn extract_record_output<T>(
    term: &Term<T>,
    record: &CommandRecord,
    current_abs_line: AbsLine,
    lines_to_history: u64,
) -> String {
    let history_size = term.grid().history_size();
    let screen_lines = term.screen_lines();
    let cols = term.columns();
    let oldest = AbsLine(lines_to_history.saturating_sub(history_size as u64));

    let start = record.lines.output.max(oldest);
    let end = record
        .lines
        .end
        .unwrap_or_else(|| AbsLine(current_abs_line.0.saturating_add(1)))
        .max(start);

    let mut out = String::new();
    let mut first_row = true;
    let mut prev_wrapped = false;

    for raw in start.0..end.0 {
        let Some(grid_line) =
            abs_line_to_grid_line(AbsLine(raw), lines_to_history, history_size, screen_lines)
        else {
            continue;
        };
        if !first_row && !prev_wrapped {
            out.push('\n');
        }
        first_row = false;

        let row = &term.grid()[grid_line];
        let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
        let mut line_text = String::with_capacity(cols);
        for col in 0..cols {
            let cell = &row[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            line_text.push(cell.c);
        }
        if !wrapped {
            let trimmed = line_text.trim_end_matches(' ').len();
            line_text.truncate(trimmed);
        }
        out.push_str(&line_text);
        prev_wrapped = wrapped;
    }

    // Trim trailing empty lines produced by trailing prompt blank space.
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

/// Checks whether the pre-command region `[AbsLine(0)..first_prompt)` has any
/// non-whitespace cells in `term`. Returns `Some((AbsLine(0), count))` if so.
pub fn detect_banner_lines<T>(
    term: &Term<T>,
    first_prompt: Option<AbsLine>,
    lines_to_history: u64,
) -> Option<(AbsLine, u64)> {
    let end = first_prompt?;
    if end.0 == 0 {
        return None;
    }
    let history_size = term.grid().history_size();
    let screen_lines = term.screen_lines();
    let cols = term.columns();
    let mut has_content = false;
    for raw in 0..end.0 {
        let Some(grid_line) =
            abs_line_to_grid_line(AbsLine(raw), lines_to_history, history_size, screen_lines)
        else {
            continue;
        };
        let row = &term.grid()[grid_line];
        if (0..cols).any(|c| !row[Column(c)].c.is_whitespace() && row[Column(c)].c != '\0') {
            has_content = true;
            break;
        }
    }
    has_content.then_some((AbsLine(0), end.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::record::{CommandState, LineRange};
    use std::time::SystemTime;

    fn make_record(id: u64, prompt: u64, output: u64, end: Option<u64>) -> CommandRecord {
        CommandRecord {
            id,
            command: Some(format!("cmd {id}")),
            cwd: None,
            started_at: SystemTime::UNIX_EPOCH,
            finished_at: end.map(|_| SystemTime::UNIX_EPOCH),
            duration: None,
            exit_code: end.map(|_| 0),
            lines: LineRange {
                prompt: AbsLine(prompt),
                input: Some(AbsLine(prompt)),
                output: AbsLine(output),
                end: end.map(AbsLine),
            },
            state: if end.is_some() {
                CommandState::Succeeded
            } else {
                CommandState::Running
            },
            origin: crate::shell::record::RecordOrigin::Live,
        }
    }

    #[test]
    fn clear_moves_earlier_blocks_one_viewport_up_and_clear_blocks_hides_them() {
        let metrics = BlockMetrics::scaled(20.0, 1.0);
        let vh = 600.0;
        let mut records = VecDeque::new();
        records.push_back(make_record(1, 0, 1, Some(3)));
        let mut clear = make_record(2, 3, 4, Some(4));
        clear.command = Some("clear".to_owned());
        records.push_back(clear);
        records.push_back(make_record(3, 4, 5, Some(6)));
        let mut vp = BlockViewport::new();
        vp.rebuild(&records, AbsLine(6), AbsLine(0), None, None, metrics, vh);
        // The `clear` block itself is not shown.
        let ids: Vec<u64> = vp.entries.iter().map(|e| e.id.0).collect();
        assert_eq!(ids, [1, 3]);
        // Pinned to the bottom, the block after the clear is at the top of
        // the viewport and the one before it just above.
        let after = vp.entries[1];
        assert!((after.y_start - vp.scroll_y).abs() < 0.5);
        assert!(vp.entries[0].y_end() <= vp.scroll_y);

        // `Ctrl+L` works the same without a command.
        records.pop_back();
        records.pop_back();
        let mut vp = BlockViewport::new();
        vp.rebuild(&records, AbsLine(3), AbsLine(0), None, None, metrics, vh);
        vp.clear_view();
        vp.rebuild(&records, AbsLine(3), AbsLine(0), None, None, metrics, vh);
        assert!(vp.entries[0].y_end() <= vp.scroll_y);

        // `Clear Blocks` drops them.
        vp.clear_all(1);
        vp.rebuild(&records, AbsLine(3), AbsLine(0), None, None, metrics, vh);
        assert!(vp.entries.is_empty());
        assert!(is_clear_command(" Clear-Host "));
        assert!(!is_clear_command("clear-cache"));
    }

    #[test]
    fn input_mode_state_machine() {
        assert_eq!(
            compute_input_mode(false, true, false, TermMode::empty()),
            InputMode::Classic
        );
        assert_eq!(
            compute_input_mode(true, false, false, TermMode::empty()),
            InputMode::Classic
        );
        assert_eq!(
            compute_input_mode(true, true, false, TermMode::empty()),
            InputMode::Editor
        );
        assert_eq!(
            compute_input_mode(true, true, true, TermMode::empty()),
            InputMode::DirectCommand
        );
        for mode in [
            TermMode::ALT_SCREEN,
            TermMode::MOUSE_REPORT_CLICK,
            TermMode::KITTY_KEYBOARD_PROTOCOL,
        ] {
            assert_eq!(
                compute_input_mode(true, true, true, mode),
                InputMode::DirectTui
            );
            assert_eq!(
                compute_input_mode(true, true, false, mode),
                InputMode::DirectTui
            );
        }
    }

    #[test]
    fn what_is_known_of_dropped_blocks_is_dropped_too() {
        let mut vp = BlockViewport::new();
        for id in 1..=500 {
            // A log that keeps the last command only.
            let records = VecDeque::from([make_record(id, id, id, Some(id + 1))]);
            vp.rebuild(
                &records,
                AbsLine(id + 1),
                AbsLine(0),
                None,
                Some("main"),
                BlockMetrics::scaled(20.0, 1.0),
                800.0,
            );
        }
        assert!(vp.meta.len() < 100, "{}", vp.meta.len());
        assert_eq!(vp.git_branch(BlockId(500)), Some("main"));
    }

    #[test]
    fn viewport_handles_100k_line_block_in_o_visible_rows() {
        let mut records = VecDeque::new();
        records.push_back(make_record(1, 0, 1, Some(5)));
        records.push_back(make_record(2, 5, 6, Some(100_006)));
        records.push_back(make_record(3, 100_006, 100_007, Some(100_010)));

        let metrics = BlockMetrics::scaled(20.0, 1.0);
        let mut vp = BlockViewport::new();
        vp.rebuild(
            &records,
            AbsLine(100_010),
            AbsLine(0),
            None,
            Some("main"),
            metrics,
            800.0,
        );

        assert_eq!(vp.entries.len(), 3);
        assert_eq!(vp.entries[1].visible_line_count, 100_000);
        assert_eq!(vp.git_branch(BlockId(2)), Some("main"));

        // Scroll to the middle of the 100k-line block.
        vp.scroll_y = 1_000_000.0;
        vp.pinned_to_bottom = false;
        let vis = vp.visible_range(800.0);
        assert_eq!(vis, 1..2);
        assert_eq!(vp.sticky_block(800.0), Some(1));

        let rows = vp.visible_rows_for_block(&vp.entries[1], 0.0, 800.0, metrics);
        // Only ~40-41 visible rows projected, never 100,000!
        assert!(
            rows.len() <= 42 && rows.len() >= 39,
            "got {} rows",
            rows.len()
        );
    }

    #[test]
    fn eviction_sets_truncated_and_clamps_first_visible_line() {
        let mut records = VecDeque::new();
        records.push_back(make_record(1, 0, 1, Some(50)));
        records.push_back(make_record(2, 50, 51, Some(200)));

        let metrics = BlockMetrics::scaled(20.0, 1.0);
        let mut vp = BlockViewport::new();
        // Oldest line still in scrollback is AbsLine(100).
        vp.rebuild(
            &records,
            AbsLine(200),
            AbsLine(100),
            None,
            None,
            metrics,
            600.0,
        );

        // Block 1 completely evicted: truncated = true, 0 visible lines.
        assert!(vp.entries[0].truncated);
        assert_eq!(vp.entries[0].visible_line_count, 0);
        assert_eq!(vp.entries[0].first_visible_line, None);

        // Block 2 partially evicted: truncated = true, starts at AbsLine(100), 100 lines left.
        assert!(vp.entries[1].truncated);
        assert_eq!(vp.entries[1].first_visible_line, Some(AbsLine(100)));
        assert_eq!(vp.entries[1].visible_line_count, 100);
    }

    #[test]
    fn block_at_finds_blocks_and_skips_gaps() {
        let mut vp = BlockViewport::new();
        let records: VecDeque<CommandRecord> =
            [make_record(1, 0, 1, Some(3)), make_record(2, 3, 4, Some(6))]
                .into_iter()
                .collect();
        let metrics = BlockMetrics::scaled(18.0, 1.0);
        vp.rebuild(
            &records,
            AbsLine(6),
            AbsLine(0),
            None,
            None,
            metrics,
            1_000.0,
        );
        let first = vp.entries[0];
        let second = vp.entries[1];
        assert_eq!(vp.block_at(first.y_start + 1.0), Some(BlockId(1)));
        assert_eq!(vp.block_at(first.y_end() + 1.0), None);
        assert_eq!(vp.block_at(second.y_start + 1.0), Some(BlockId(2)));
        assert_eq!(vp.block_at(second.y_end() + 50.0), None);
        assert_eq!(first.output_lines, 2);
    }

    #[test]
    fn collapse_selection_and_navigation() {
        let mut records = VecDeque::new();
        records.push_back(make_record(1, 0, 1, Some(21)));
        records.push_back(make_record(2, 21, 22, Some(42)));

        let metrics = BlockMetrics::scaled(20.0, 1.0);
        let mut vp = BlockViewport::new();
        vp.rebuild(
            &records,
            AbsLine(42),
            AbsLine(0),
            Some((AbsLine(0), 2)),
            Some("feat/blocks"),
            metrics,
            400.0,
        );

        // Banner + 2 command blocks.
        assert_eq!(vp.entries.len(), 3);
        assert_eq!(vp.entries[0].id, BlockId::BANNER);

        // Collapse block 1.
        let before_h = vp.entries[1].height;
        assert!(vp.toggle_collapsed(BlockId(1)));
        vp.rebuild(
            &records,
            AbsLine(42),
            AbsLine(0),
            Some((AbsLine(0), 2)),
            Some("other-branch"),
            metrics,
            400.0,
        );
        assert_eq!(vp.entries[1].visible_line_count, 0);
        assert!(vp.entries[1].height < before_h);
        // Git branch snapshot is preserved per block, not overwritten.
        assert_eq!(vp.git_branch(BlockId(1)), Some("feat/blocks"));

        // Prev/Next skips the banner block.
        assert_eq!(vp.select_prev(400.0), Some(BlockId(2)));
        assert_eq!(vp.select_prev(400.0), Some(BlockId(1)));
        assert_eq!(vp.select_prev(400.0), Some(BlockId(1)));
        assert_eq!(vp.select_next(400.0), Some(BlockId(2)));
    }

    #[test]
    fn abs_line_to_grid_line_bounds() {
        // 50 lines scrolled to history, history_size = 20, screen_lines = 10.
        // Valid abs lines: 30..60.
        assert_eq!(abs_line_to_grid_line(AbsLine(29), 50, 20, 10), None);
        assert_eq!(
            abs_line_to_grid_line(AbsLine(30), 50, 20, 10),
            Some(Line(-20))
        );
        assert_eq!(
            abs_line_to_grid_line(AbsLine(49), 50, 20, 10),
            Some(Line(-1))
        );
        assert_eq!(
            abs_line_to_grid_line(AbsLine(50), 50, 20, 10),
            Some(Line(0))
        );
        assert_eq!(
            abs_line_to_grid_line(AbsLine(59), 50, 20, 10),
            Some(Line(9))
        );
        assert_eq!(abs_line_to_grid_line(AbsLine(60), 50, 20, 10), None);
    }

    #[test]
    fn extract_record_output_reads_directly_from_term() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::term::Config as TermConfig;
        use alacritty_terminal::term::test::TermSize as AlacSize;
        use alacritty_terminal::vte::ansi::Processor;

        let mut term = Term::new(TermConfig::default(), &AlacSize::new(40, 10), VoidListener);
        let mut proc: Processor = Processor::new();
        proc.advance(
            &mut term,
            b"prompt> echo hi\r\nhello world\r\nsecond line\r\n",
        );

        let rec = make_record(1, 0, 1, Some(3));
        let text = extract_record_output(&term, &rec, AbsLine(3), 0);
        assert_eq!(text, "hello world\nsecond line");
    }
}
