//! Markdown preview state, virtualized block layout and renderer (SPEC 24).
//!
//! Layout (`md_layout`) is computed lazily per block and cached by
//! `(block_index, column_width_px)`. Only blocks inside the visible viewport
//! plus a one-screen margin are laid out; distant blocks use a fast height
//! estimate until scrolled near.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::MarkdownConfig;
use crate::config::code_theme::ResolvedCodeTheme;
use crate::files::highlight::{StyledSpan, SyntaxColor};
use crate::markdown::mermaid::MermaidThemeColors;
use crate::markdown::{
    ImageKey, ImageSrc, Inline, MdBlock, MdBlockKind, MdCell, MdDocument, MdImage,
};
use crate::media::{DecodedImage, ImageId};
use crate::ui::design::{BODY, CAPTION, radius_sm};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::Painter;

use super::md_layout::{
    Assets, BlockDecoration, BlockLayout, DecorColor, LayoutRun, Pill, RunColor, Setup,
    estimate_block_height, layout_block,
};
#[cfg(test)]
use super::md_layout::{LayoutLine, snippet_key};
#[cfg(test)]
use crate::ui::text::ShapedText;

/// Maximum logical width of the centered reading column (~860 px per SPEC 24).
pub const MAX_READING_WIDTH: f32 = 860.0;
/// Logical horizontal padding around the reading column.
const PAD_X: f32 = 24.0;
/// Logical vertical padding at the top and bottom of the document.
const PAD_Y: f32 = 20.0;
/// How much of a block is above the top of the view.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Above {
    Px(f32),
    /// Of its height, whatever it turns out to be.
    Part(f32),
}

/// Character position inside the laid-out Markdown preview for text selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MdPos {
    pub block: usize,
    pub line: usize,
    pub run: usize,
    pub char_idx: usize,
}

/// Lifecycle state of an image referenced by a Markdown preview.
#[derive(Debug, Clone)]
pub enum ImageSlot {
    /// Decoding or download is in flight.
    Pending,
    /// Decoded RGBA pixels waiting for GPU upload on the next paint.
    Decoded { id: ImageId, image: MdImage },
    /// Uploaded to the GPU renderer and ready to draw. Its own size, not the
    /// one of its pixels.
    Ready {
        id: ImageId,
        width: u32,
        height: u32,
    },
    /// Failed to load or decode.
    Failed(String),
}

impl ImageSlot {
    /// The size it has if the document does not say another.
    pub fn natural(&self) -> Option<(u32, u32)> {
        match self {
            Self::Decoded { image, .. } => Some(image.natural),
            Self::Ready { width, height, .. } => Some((*width, *height)),
            Self::Pending | Self::Failed(_) => None,
        }
    }
}

/// Lifecycle state of a Mermaid diagram rendered off the UI thread.
#[derive(Debug, Clone)]
pub enum DiagramSlot {
    Pending,
    Decoded {
        id: ImageId,
        image: DecodedImage,
    },
    Ready {
        id: ImageId,
        width: u32,
        height: u32,
    },
    Failed(String),
}

/// Per-tab Markdown preview state stored on [`super::FileView`].
#[derive(Debug, Default)]
pub struct MarkdownPreview {
    /// Whether this tab is currently showing the preview instead of code.
    pub active: bool,
    /// Latest parsed Markdown document.
    pub doc: Option<Arc<MdDocument>>,
    /// Buffer version requested or currently displayed.
    pub doc_version: u64,
    /// Vertical scroll offset in physical pixels.
    pub scroll_y: f32,
    /// Last rendered viewport rectangle (physical pixels).
    pub body: Rect,
    /// Last rendered reading column `(x, width)` in physical pixels.
    pub col_x: f32,
    pub col_w_px: u32,
    /// Total document height in physical pixels (measured + estimated).
    pub total_height: f32,
    /// Cached block layouts keyed by `(block_index, column_width_px)`.
    pub layout_cache: HashMap<(usize, u32), BlockLayout>,
    /// Theme + scale fingerprint; changing either drops `layout_cache`.
    pub layout_theme_key: u64,
    /// `<details>` opened or closed by hand, by source line.
    pub toggled_details: BTreeSet<u32>,
    /// Horizontal scroll offset (physical pixels) for wide tables keyed by block index.
    pub table_scroll: HashMap<usize, f32>,
    /// Active text selection `(anchor, head)` in preview coordinates.
    pub selection: Option<(MdPos, MdPos)>,
    /// Pending target 0-based source line to scroll to once `doc` arrives.
    pub pending_scroll_line: Option<u32>,
    /// Pending `#anchor` to jump to once `doc` arrives (e.g. from a relative `.md#heading` link).
    pub pending_anchor: Option<String>,
    /// Cached `(y_top, y_bottom)` of each top-level block from the last frame
    /// (in document-space physical pixels).
    block_spans: Vec<(f32, f32)>,
    /// Block to keep in its place on the next frame, and how far its top is
    /// above the one of the view. By default, the one at the top.
    target: Option<(usize, Above)>,
    /// Source lines to mark, from 0: what changes in a diff. An empty range
    /// is where lines are gone.
    pub marks: Vec<std::ops::Range<u32>>,
    /// It is the new side of that diff.
    pub is_new_side: bool,
    /// Recently copied code `(block, button, copied_at)` for brief «Copied» feedback.
    pub copied_code: Option<(usize, usize, Instant)>,
    /// Images, highlights and diagrams, with what is asked of the workers.
    pub assets: Assets,
    /// Mermaid blocks toggled by the user to display source code, by source line.
    pub mermaid_show_code: BTreeSet<u32>,
    /// Link pressed on mouse-down, opened on mouse-up if not dragged.
    pub pending_link: Option<(String, [f32; 2])>,
    /// Multi-click tracking `(at, pos, click_count)` for double/triple click.
    pub last_click: Option<(Instant, [f32; 2], u8)>,
}

impl MarkdownPreview {
    /// Replaces the parsed document, drops stale cached layouts, and prunes
    /// GPU textures no longer referenced by `document`. Returns the [`ImageId`]s
    /// the caller must free on the renderer.
    pub fn set_doc(&mut self, document: Arc<MdDocument>, scale: f32) -> Vec<ImageId> {
        self.doc_version = document.version;
        // The same line stays at the top while the text changes.
        if self.target.is_none()
            && let Some(old) = &self.doc
            && let Some((idx, above)) = self.top_block()
            && let Some(block) = old.blocks.get(idx)
            && !document.blocks.is_empty()
        {
            let line = block.source_lines.0;
            self.target = Some((
                find_block_for_line(&document.blocks, line),
                Above::Px(above),
            ));
        }
        let has_mermaid = doc_has_mermaid(&document.blocks);
        let mut remote = HashSet::new();
        let mut has_local = false;
        crate::markdown::walk_blocks(&document.blocks, &mut |inline| {
            if let Inline::Image(img) = inline {
                for src in [Some(&img.src), img.dark.as_ref(), img.light.as_ref()] {
                    match src {
                        Some(ImageSrc::Remote(url)) => {
                            remote.insert(url.clone());
                        }
                        Some(ImageSrc::Local(_)) => has_local = true,
                        None => {}
                    }
                }
            }
        });
        let mut freed = Vec::new();
        self.assets.images.retain(|key, slot| {
            let keep = match key {
                ImageKey::Remote(url) => remote.contains(url.as_str()),
                ImageKey::Local(_) => has_local,
                ImageKey::Emoji(..) => true,
            };
            if !keep && let ImageSlot::Decoded { id, .. } | ImageSlot::Ready { id, .. } = slot {
                freed.push(*id);
            }
            keep
        });
        if !has_mermaid {
            for (_, slot) in self.assets.diagrams.drain() {
                if let DiagramSlot::Decoded { id, .. } | DiagramSlot::Ready { id, .. } = slot {
                    freed.push(id);
                }
            }
        }
        self.doc = Some(document);
        self.layout_cache.clear();
        self.block_spans.clear();
        self.selection = None;
        if let Some(anchor) = self.pending_anchor.take() {
            self.scroll_to_anchor(&anchor, scale);
        } else if let Some(line) = self.pending_scroll_line.take() {
            self.scroll_to_source_line(line, scale);
        }
        freed
    }

    /// Releases layout, syntax-highlight, image and diagram caches (e.g. when
    /// toggling from Preview back to Code) and returns all GPU [`ImageId`]s
    /// that must be freed on the renderer.
    pub fn release_caches(&mut self) -> Vec<ImageId> {
        let freed = self.image_ids();
        self.layout_cache.clear();
        self.block_spans.clear();
        self.assets = Assets::default();
        freed
    }

    /// Maximum valid `scroll_y` in physical pixels.
    pub fn max_scroll(&self) -> f32 {
        (self.total_height - self.body.h).max(0.0)
    }

    /// Scrolls vertically by `dy_px` physical pixels, clamped to document bounds.
    pub fn scroll_by(&mut self, dy_px: f32) {
        self.scroll_to(self.scroll_y + dy_px);
    }

    /// Scrolls vertically to `y_px` physical pixels, clamped to document bounds.
    pub fn scroll_to(&mut self, y_px: f32) {
        self.scroll_y = y_px.clamp(0.0, self.max_scroll());
        self.target = None;
    }

    /// The block at the top of the view, and how much of it is above.
    fn top_block(&self) -> Option<(usize, f32)> {
        let idx = self
            .block_spans
            .iter()
            .position(|&(_, bottom)| bottom > self.scroll_y)?;
        Some((idx, self.scroll_y - self.block_spans[idx].0))
    }

    /// The source line at the top of the view, with its fraction, and how
    /// far above the block the top is.
    pub fn top_position(&self) -> Option<(f32, f32)> {
        let (idx, above) = self.top_block()?;
        let (first, last) = self.doc.as_ref()?.blocks.get(idx)?.source_lines;
        if above <= 0.0 {
            return Some((first as f32, above));
        }
        let (top, bottom) = self.block_spans[idx];
        let part = above / (bottom - top).max(1.0);
        Some((first as f32 + part * (last - first + 1) as f32, 0.0))
    }

    /// Puts there the line of another version of the document.
    pub fn put_at_top(&mut self, line: f32, above: f32) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.blocks.is_empty()) else {
            return;
        };
        let after = doc
            .blocks
            .partition_point(|b| b.source_lines.0 as f32 <= line);
        let idx = after.saturating_sub(1);
        let (first, last) = doc.blocks[idx].source_lines;
        let part = (line - first as f32) / (last - first + 1) as f32;
        let above = if part > 0.0 {
            Above::Part(part.min(1.0))
        } else {
            Above::Px(above)
        };
        self.target = Some((idx, above));
    }

    pub(super) fn is_marked(&self, block: &MdBlock) -> bool {
        let (first, last) = block.source_lines;
        self.marks.iter().any(|mark| {
            if mark.is_empty() {
                first < mark.start && mark.start <= last
            } else {
                first < mark.end && mark.start <= last
            }
        })
    }

    /// Where the view goes to show each run of marked blocks.
    pub fn marked_tops(&self) -> Vec<f32> {
        let blocks = self.doc.iter().flat_map(|d| &d.blocks);
        let mut was_marked = false;
        let mut tops = Vec::new();
        for (block, (top, _)) in blocks.zip(&self.block_spans) {
            let marked = self.is_marked(block);
            if marked && !was_marked {
                tops.push((top - self.body.h * 0.2).clamp(0.0, self.max_scroll()));
            }
            was_marked = marked;
        }
        tops
    }

    /// Puts the start of a block at the top of the view.
    fn scroll_to_block(&mut self, blocks: &[MdBlock], target: usize, scale: f32) {
        let y = if self.block_spans.len() == blocks.len() {
            self.block_spans[target].0
        } else {
            let gap = block_gap(scale);
            blocks[..target]
                .iter()
                .fold((PAD_Y * scale).round(), |y, block| {
                    y + estimate_block_height(block, scale) + gap
                })
        };
        let pad = (PAD_Y * scale).round();
        self.scroll_y = (y - pad).max(0.0);
        // What is above can turn out to be taller.
        self.target = Some((target, Above::Px(-pad)));
    }

    /// Returns the 0-based source line of the block currently at the top of
    /// the preview viewport (used when switching Preview -> Code).
    pub fn top_source_line(&self) -> u32 {
        let Some(doc) = &self.doc else {
            return self.pending_scroll_line.unwrap_or(0);
        };
        if doc.blocks.is_empty() {
            return 0;
        }
        let target_y = self.scroll_y;
        if self.block_spans.len() == doc.blocks.len() {
            for (idx, &(_, bottom)) in self.block_spans.iter().enumerate() {
                if bottom > target_y {
                    return doc.blocks[idx].source_lines.0;
                }
            }
            return doc.blocks.last().map_or(0, |b| b.source_lines.0);
        }
        doc.blocks[0].source_lines.0
    }

    /// Scrolls the preview so the block covering `line` (0-based) is at the
    /// top of the viewport. If the document is not parsed yet, records it to
    /// apply on arrival.
    pub fn scroll_to_source_line(&mut self, line: u32, scale: f32) {
        let Some(doc) = &self.doc else {
            self.pending_scroll_line = Some(line);
            return;
        };
        if doc.blocks.is_empty() {
            self.scroll_y = 0.0;
            return;
        }
        let doc = Arc::clone(doc);
        let target = find_block_for_line(&doc.blocks, line);
        self.scroll_to_block(&doc.blocks, target, scale);
    }

    /// The laid out block under a point of the window, and where in it.
    fn at(&self, pos: [f32; 2]) -> Option<(usize, &BlockLayout, [f32; 2])> {
        if !self.body.contains(pos[0], pos[1]) || self.col_w_px == 0 {
            return None;
        }
        let doc_y = pos[1] - self.body.y + self.scroll_y;
        let idx = self
            .block_spans
            .iter()
            .position(|&(top, bottom)| doc_y >= top && doc_y <= bottom)?;
        let layout = self.layout_cache.get(&(idx, self.col_w_px))?;
        let scroll_x = self.table_scroll.get(&idx).copied().unwrap_or(0.0);
        let x = pos[0] - self.col_x + scroll_x;
        Some((idx, layout, [x, doc_y - self.block_spans[idx].0]))
    }

    /// Handles a left click at screen position `pos`. Returns `true` if a
    /// `<details>` header was toggled (so no text selection should start).
    pub fn try_toggle_details_at(&mut self, pos: [f32; 2]) -> bool {
        let Some((idx, layout, [x, y])) = self.at(pos) else {
            return false;
        };
        let hit = layout.details.iter().find(|(r, _)| r.contains(x, y));
        let Some(&(_, line)) = hit else {
            return false;
        };
        if self.link_at(pos).is_some() {
            return false;
        }
        if !self.toggled_details.remove(&line) {
            self.toggled_details.insert(line);
        }
        self.layout_cache.remove(&(idx, self.col_w_px));
        self.selection = None;
        true
    }

    /// Scrolls a wide table under screen point `(x, y)` horizontally by `dx_px`.
    /// Returns `true` if a scrollable table consumed the delta.
    pub fn scroll_table_at(&mut self, x: f32, y: f32, dx_px: f32) -> bool {
        let Some((idx, Some(table_w))) = self
            .at([x, y])
            .map(|(idx, layout, _)| (idx, layout.scroll_width))
        else {
            return false;
        };
        let max_x = (table_w - self.col_w_px as f32).max(0.0);
        if max_x <= 0.5 {
            return false;
        }
        let entry = self.table_scroll.entry(idx).or_insert(0.0);
        let next = (*entry + dx_px).clamp(0.0, max_x);
        if (next - *entry).abs() > 0.01 {
            *entry = next;
            true
        } else {
            false
        }
    }

    /// Maps a screen position `[x, y]` to the nearest text position [`MdPos`].
    pub fn pos_at(&self, pos: [f32; 2]) -> Option<MdPos> {
        if self.block_spans.is_empty() || self.col_w_px == 0 {
            return None;
        }
        let doc_y = (pos[1] - self.body.y + self.scroll_y).max(0.0);
        let block_idx = self.nearest_laid_out_block(doc_y)?;
        let layout = self.layout_cache.get(&(block_idx, self.col_w_px))?;
        if layout.lines.is_empty() {
            return Some(MdPos {
                block: block_idx,
                line: 0,
                run: 0,
                char_idx: 0,
            });
        }
        let block_top = self.block_spans[block_idx].0;
        let rel_y = doc_y - block_top;
        let scroll_x = self.table_scroll.get(&block_idx).copied().unwrap_or(0.0);
        let rel_x = pos[0] - self.col_x + scroll_x;

        // Pick line whose vertical span covers `rel_y` (or nearest line).
        let mut line_idx = 0usize;
        let mut best_dist = f32::MAX;
        for (i, line) in layout.lines.iter().enumerate() {
            let mid = line.y + line.height * 0.5;
            let dist = if rel_y >= line.y && rel_y <= line.y + line.height {
                0.0
            } else {
                (rel_y - mid).abs()
            };
            if dist < best_dist {
                best_dist = dist;
                line_idx = i;
            }
        }
        let line = &layout.lines[line_idx];
        if line.runs.is_empty() {
            return Some(MdPos {
                block: block_idx,
                line: line_idx,
                run: 0,
                char_idx: 0,
            });
        }

        // Pick run on `line` closest to `rel_x`.
        let mut run_idx = 0usize;
        for (i, run) in line.runs.iter().enumerate() {
            let run_end = run.x + run.shaped.width;
            if rel_x <= run_end || i + 1 == line.runs.len() {
                run_idx = i;
                break;
            }
        }
        let run = &line.runs[run_idx];
        let char_count = run.text.chars().count();
        let char_idx = char_idx_at_x(run, rel_x);

        Some(MdPos {
            block: block_idx,
            line: line_idx,
            run: run_idx,
            char_idx: char_idx.min(char_count),
        })
    }

    /// Whether a non-empty text selection is active.
    pub fn has_selection(&self) -> bool {
        self.selection.is_some_and(|(a, b)| a != b)
    }

    /// Selects the word containing `pos` (for double-click).
    pub fn word_bounds_at(&self, pos: MdPos) -> Option<(MdPos, MdPos)> {
        let layout = self.layout_cache.get(&(pos.block, self.col_w_px))?;
        let line = layout.lines.get(pos.line)?;
        if line.runs.is_empty() {
            return None;
        }
        let mut flat: Vec<(usize, usize, char)> = Vec::new();
        let mut target_idx = None;
        for (r_idx, run) in line.runs.iter().enumerate() {
            for (c_idx, ch) in run.text.chars().enumerate() {
                if r_idx == pos.run && c_idx == pos.char_idx {
                    target_idx = Some(flat.len());
                }
                flat.push((r_idx, c_idx, ch));
            }
            if r_idx == pos.run && target_idx.is_none() {
                target_idx = Some(flat.len().saturating_sub(1));
            }
        }
        if flat.is_empty() {
            return None;
        }
        let center = target_idx.unwrap_or(flat.len() - 1).min(flat.len() - 1);
        let class = |c: char| -> u8 {
            if c.is_alphanumeric() || c == '_' {
                1
            } else if c.is_whitespace() {
                2
            } else {
                3
            }
        };
        let want = class(flat[center].2);
        let mut s = center;
        while s > 0 && class(flat[s - 1].2) == want {
            s -= 1;
        }
        let mut e = center + 1;
        while e < flat.len() && class(flat[e].2) == want {
            e += 1;
        }
        let (sr, sc, _) = flat[s];
        let (er, ec) = if e < flat.len() {
            (flat[e].0, flat[e].1)
        } else {
            let last_r = line.runs.len() - 1;
            (last_r, line.runs[last_r].text.chars().count())
        };
        Some((
            MdPos {
                block: pos.block,
                line: pos.line,
                run: sr,
                char_idx: sc,
            },
            MdPos {
                block: pos.block,
                line: pos.line,
                run: er,
                char_idx: ec,
            },
        ))
    }

    /// Selects the current line (in code blocks) or whole block/paragraph (for triple-click).
    pub fn line_or_block_bounds_at(&self, pos: MdPos) -> Option<(MdPos, MdPos)> {
        let layout = self.layout_cache.get(&(pos.block, self.col_w_px))?;
        if layout.lines.is_empty() {
            return None;
        }
        let is_code = self
            .doc
            .as_ref()
            .and_then(|d| d.blocks.get(pos.block))
            .is_some_and(|b| matches!(b.kind, MdBlockKind::Code { .. }));
        let (l0, l1) = if is_code {
            let l = pos.line.min(layout.lines.len() - 1);
            (l, l)
        } else {
            (0, layout.lines.len() - 1)
        };
        let (last_run, last_char) = layout
            .lines
            .get(l1)
            .and_then(|l| {
                l.runs
                    .len()
                    .checked_sub(1)
                    .map(|r| (r, l.runs[r].text.chars().count()))
            })
            .unwrap_or((0, 0));
        Some((
            MdPos {
                block: pos.block,
                line: l0,
                run: 0,
                char_idx: 0,
            },
            MdPos {
                block: pos.block,
                line: l1,
                run: last_run,
                char_idx: last_char,
            },
        ))
    }

    /// Selects the entire parsed Markdown document (including off-screen blocks).
    pub fn select_all(&mut self) {
        let Some(doc) = &self.doc else {
            return;
        };
        if doc.blocks.is_empty() {
            return;
        }
        self.selection = Some((
            MdPos {
                block: 0,
                line: 0,
                run: 0,
                char_idx: 0,
            },
            MdPos {
                block: doc.blocks.len() - 1,
                line: usize::MAX,
                run: usize::MAX,
                char_idx: usize::MAX,
            },
        ));
    }

    /// Extracts the currently selected text as plain text for `Ctrl+C`,
    /// falling back to [`MdDocument`] blocks that are not in `layout_cache`.
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        if a == b {
            return None;
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        let mut first_block = true;
        for b_idx in start.block..=end.block {
            let full_block = (b_idx > start.block
                || (start.line == 0 && start.run == 0 && start.char_idx == 0))
                && (b_idx < end.block || end.line == usize::MAX);
            if let Some(layout) = (self.col_w_px > 0)
                .then(|| self.layout_cache.get(&(b_idx, self.col_w_px)))
                .flatten()
            {
                if layout.lines.is_empty() {
                    continue;
                }
                if !first_block {
                    out.push_str("\n\n");
                }
                first_block = false;
                let l_start = if b_idx == start.block {
                    start.line.min(layout.lines.len().saturating_sub(1))
                } else {
                    0
                };
                let l_end = if b_idx == end.block {
                    end.line.min(layout.lines.len().saturating_sub(1))
                } else {
                    layout.lines.len().saturating_sub(1)
                };
                for l_idx in l_start..=l_end {
                    let Some(line) = layout.lines.get(l_idx) else {
                        continue;
                    };
                    if l_idx > l_start {
                        out.push('\n');
                    }
                    if line.runs.is_empty() {
                        continue;
                    }
                    let r_start = if b_idx == start.block && l_idx == start.line {
                        start.run.min(line.runs.len().saturating_sub(1))
                    } else {
                        0
                    };
                    let r_end = if b_idx == end.block && l_idx == end.line {
                        end.run.min(line.runs.len().saturating_sub(1))
                    } else {
                        line.runs.len().saturating_sub(1)
                    };
                    for r_idx in r_start..=r_end {
                        let Some(run) = line.runs.get(r_idx) else {
                            continue;
                        };
                        let c_start =
                            if b_idx == start.block && l_idx == start.line && r_idx == start.run {
                                start.char_idx
                            } else {
                                0
                            };
                        let c_end = if b_idx == end.block && l_idx == end.line && r_idx == end.run {
                            end.char_idx
                        } else {
                            run.text.chars().count()
                        };
                        if c_start < c_end {
                            for ch in run.text.chars().skip(c_start).take(c_end - c_start) {
                                out.push(ch);
                            }
                        }
                    }
                }
            } else if full_block
                && let Some(block) = self.doc.as_ref().and_then(|d| d.blocks.get(b_idx))
            {
                let text = block_plain_text(block);
                if !text.is_empty() {
                    if !first_block {
                        out.push_str("\n\n");
                    }
                    first_block = false;
                    out.push_str(&text);
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// Stores highlighted lines for a fenced code snippet and invalidates any
    /// cached block layout that used that snippet. Returns `true` if updated.
    pub fn set_snippet_highlight(&mut self, key: u64, lines: Vec<Vec<StyledSpan>>) -> bool {
        if !self.assets.code_highlights.contains_key(&key) {
            return false;
        }
        self.assets.code_highlights.insert(key, Some(lines));
        self.layout_cache
            .retain(|_, layout| !layout.snippets.contains(&key));
        true
    }

    /// Drains newly queued fenced code snippets to send to `highlight-worker`.
    pub fn take_pending_snippets(&mut self) -> Vec<(u64, String, Arc<str>)> {
        std::mem::take(&mut self.assets.pending_snippets)
    }

    /// Drains newly queued local images to send to `media-worker`.
    pub fn take_pending_local_images(&mut self) -> Vec<(ImageKey, PathBuf, u32)> {
        std::mem::take(&mut self.assets.pending_local_images)
    }

    /// Drains newly queued remote images to send to `md-fetch`.
    pub fn take_pending_remote_images(&mut self) -> Vec<(ImageKey, String, u32)> {
        std::mem::take(&mut self.assets.pending_remote_images)
    }

    /// Drains newly queued Mermaid diagrams to send to `mermaid-worker`.
    pub fn take_pending_diagrams(&mut self) -> Vec<(u64, Arc<str>, MermaidThemeColors, u32)> {
        std::mem::take(&mut self.assets.pending_diagrams)
    }

    /// Receives a rendered Mermaid diagram from `mermaid-worker` and invalidates
    /// affected block layouts. Returns `true` if this preview referenced `hash`.
    pub fn set_diagram_ready(&mut self, hash: u64, result: Result<DecodedImage, String>) -> bool {
        if !self.assets.diagrams.contains_key(&hash) {
            return false;
        }
        let slot = match result {
            Ok(image) => DiagramSlot::Decoded {
                id: ImageId::next(),
                image,
            },
            Err(err) => DiagramSlot::Failed(err),
        };
        self.assets.diagrams.insert(hash, slot);
        self.layout_cache
            .retain(|_, layout| !layout.diagrams.contains(&hash));
        true
    }

    /// If `pos` clicks a Mermaid block's «Code» / «Diagram» toggle button,
    /// switches its mode and invalidates that block's layout.
    pub fn try_toggle_mermaid_at(&mut self, pos: [f32; 2]) -> bool {
        let Some((idx, layout, [x, y])) = self.at(pos) else {
            return false;
        };
        let hit = layout.toggles.iter().find(|(r, ..)| r.contains(x, y));
        let Some(&(_, _, line)) = hit else {
            return false;
        };
        if !self.mermaid_show_code.remove(&line) {
            self.mermaid_show_code.insert(line);
        }
        self.layout_cache.remove(&(idx, self.col_w_px));
        true
    }

    /// All GPU texture ids currently owned by this preview (for cleanup on close).
    pub fn image_ids(&self) -> Vec<ImageId> {
        let img_ids = self.assets.images.values().filter_map(|slot| match *slot {
            ImageSlot::Decoded { id, .. } | ImageSlot::Ready { id, .. } => Some(id),
            ImageSlot::Pending | ImageSlot::Failed(_) => None,
        });
        let diag_ids = self
            .assets
            .diagrams
            .values()
            .filter_map(|slot| match *slot {
                DiagramSlot::Decoded { id, .. } | DiagramSlot::Ready { id, .. } => Some(id),
                DiagramSlot::Pending | DiagramSlot::Failed(_) => None,
            });
        img_ids.chain(diag_ids).collect()
    }

    /// Receives a decoded local or remote image and invalidates the blocks
    /// with it. Returns `true` if this preview referenced `key`.
    pub fn set_image_ready(&mut self, key: &ImageKey, result: Result<MdImage, String>) -> bool {
        let Some(slot) = self.assets.images.get_mut(key) else {
            return false;
        };
        *slot = match result {
            Ok(image) => ImageSlot::Decoded {
                id: ImageId::next(),
                image,
            },
            Err(err) => ImageSlot::Failed(err),
        };
        self.layout_cache
            .retain(|_, layout| !layout.image_keys.contains(key));
        true
    }

    /// If `pos` clicks a code block's «Copy» button, records brief feedback
    /// and returns the code text to copy.
    pub fn try_copy_code_at(&mut self, pos: [f32; 2]) -> Option<String> {
        let (idx, layout, [x, y]) = self.at(pos)?;
        let button = layout.copies.iter().position(|(r, _)| r.contains(x, y))?;
        let text = layout.copies[button].1.to_string();
        self.copied_code = Some((idx, button, Instant::now()));
        Some(text)
    }

    /// Returns the link target (`href`) under screen point `pos`, if any.
    pub fn link_at(&self, pos: [f32; 2]) -> Option<String> {
        let (_, layout, [x, y]) = self.at(pos)?;
        if let Some((_, href)) = layout.links.iter().find(|(r, _)| r.contains(x, y)) {
            return Some(href.to_string());
        }
        layout
            .lines
            .iter()
            .filter(|line| y >= line.y && y <= line.y + line.height)
            .flat_map(|line| &line.runs)
            .find(|run| run.href.is_some() && x >= run.x && x <= run.x + run.shaped.width)
            .and_then(|run| run.href.as_deref().map(str::to_owned))
    }

    /// Scrolls the preview to an in-document `#anchor` (heading slug,
    /// `#fn-<label>` footnote definition, or `#fnref-<label>` footnote reference).
    pub fn scroll_to_anchor(&mut self, raw_anchor: &str, scale: f32) -> bool {
        let anchor = raw_anchor.trim().trim_start_matches('#');
        if anchor.is_empty() {
            return false;
        }
        let Some(doc) = &self.doc else {
            self.pending_anchor = Some(anchor.to_owned());
            return true;
        };

        let doc = Arc::clone(doc);
        let slug = crate::markdown::parse::slugify(anchor);
        let name = anchor.strip_prefix("user-content-").unwrap_or(anchor);
        let target = doc
            .headings
            .iter()
            .find(|(id, _)| id == name || id.eq_ignore_ascii_case(name) || *id == slug);
        let Some(&(_, idx)) = target else {
            return false;
        };
        self.scroll_to_block(&doc.blocks, idx, scale);
        true
    }

    fn nearest_laid_out_block(&self, doc_y: f32) -> Option<usize> {
        let mut best = None;
        let mut best_dist = f32::MAX;
        for (idx, &(top, bottom)) in self.block_spans.iter().enumerate() {
            if !self.layout_cache.contains_key(&(idx, self.col_w_px)) {
                continue;
            }
            let dist = if doc_y >= top && doc_y <= bottom {
                0.0
            } else if doc_y < top {
                top - doc_y
            } else {
                doc_y - bottom
            };
            if dist < best_dist {
                best_dist = dist;
                best = Some(idx);
            }
        }
        best
    }
}

/// Resolves a relative (or absolute local) Markdown link against `base_file`,
/// splitting an optional `#fragment` and normalizing `.` / `..` components.
pub fn resolve_relative_link(
    base_file: &std::path::Path,
    href: &str,
) -> Option<(std::path::PathBuf, Option<String>)> {
    let trimmed = href.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("javascript:")
    {
        return None;
    }
    let (raw_path, fragment) = match trimmed.split_once('#') {
        Some((p, f)) => (p, (!f.is_empty()).then(|| f.to_owned())),
        None => (trimmed, None),
    };
    if raw_path.is_empty() {
        return None;
    }
    let decoded = crate::markdown::percent_decode(raw_path);
    let candidate = std::path::Path::new(&decoded);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base_file
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(candidate)
    };
    Some((normalize_path(&joined), fragment))
}

pub(super) fn normalize_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Finds the block index whose `source_lines` contains `line`, or the nearest
/// block starting at or after `line`.
pub fn find_block_for_line(blocks: &[MdBlock], line: u32) -> usize {
    if blocks.is_empty() {
        return 0;
    }
    for (idx, block) in blocks.iter().enumerate() {
        if line >= block.source_lines.0 && line <= block.source_lines.1 {
            return idx;
        }
        if block.source_lines.0 > line {
            return idx;
        }
    }
    blocks.len() - 1
}

fn block_gap(scale: f32) -> f32 {
    (14.0 * scale).round()
}

fn hash_rgb(rgb: crate::config::theme::Rgb, h: &mut impl Hasher) {
    (rgb.0, rgb.1, rgb.2).hash(h);
}

fn theme_fingerprint(p: &Painter<'_>, config: MarkdownConfig) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let t = p.tokens();
    hash_rgb(p.theme.foreground, &mut hasher);
    hash_rgb(p.theme.background, &mut hasher);
    hash_rgb(t.text_muted, &mut hasher);
    hash_rgb(t.accent, &mut hasher);
    hash_rgb(t.border, &mut hasher);
    hash_rgb(t.surface, &mut hasher);
    p.scale.to_bits().hash(&mut hasher);
    config.remote_images.hash(&mut hasher);
    config.mermaid.hash(&mut hasher);
    hasher.finish()
}

/// Renders the Markdown preview into `body` with virtualized per-block layout.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    p: &mut Painter<'_>,
    preview: &mut MarkdownPreview,
    base_dir: Option<&Path>,
    code_theme: &ResolvedCodeTheme,
    config: MarkdownConfig,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    preview.body = body;
    super::push_text_hit(hits, body);
    let tokens = *p.tokens();
    let bg = p.theme.background;
    p.rect(body, rgba(bg, 1.0), None, 0.0, body);

    let fp = theme_fingerprint(p, config);
    if preview.layout_theme_key != fp {
        preview.layout_cache.clear();
        preview.layout_theme_key = fp;
    }

    let Some(doc) = preview.doc.clone() else {
        let msg = p.styled("Rendering preview…", BODY, Some(body.w));
        let x = body.x + ((body.w - msg.width) * 0.5).max(0.0);
        let y = body.y + p.s(PAD_Y);
        p.emit(&msg, x, y, rgba(tokens.text_muted, 1.0), body);
        preview.total_height = 0.0;
        preview.scroll_y = 0.0;
        return;
    };

    if doc.blocks.is_empty() {
        let msg = p.styled("Empty Markdown document", BODY, Some(body.w));
        let x = body.x + ((body.w - msg.width) * 0.5).max(0.0);
        let y = body.y + p.s(PAD_Y);
        p.emit(&msg, x, y, rgba(tokens.text_muted, 1.0), body);
        preview.total_height = 0.0;
        preview.scroll_y = 0.0;
        return;
    }

    let pad_x = p.s(PAD_X);
    let pad_y = p.s(PAD_Y);
    let max_col = p.s(MAX_READING_WIDTH);
    let col_w = (body.w - pad_x * 2.0).clamp(p.s(160.0), max_col);
    let col_w_px = col_w.round().max(1.0) as u32;
    let col_x = (body.x + ((body.w - col_w) * 0.5)).floor();
    preview.col_x = col_x;
    preview.col_w_px = col_w_px;

    let gap = block_gap(p.scale);
    let norm_sel = preview
        .selection
        .filter(|(a, b)| a != b)
        .map(|(a, b)| if a <= b { (a, b) } else { (b, a) });

    preview
        .copied_code
        .take_if(|(.., at)| at.elapsed() >= Duration::from_millis(1500));
    let copied = preview.copied_code.map(|(idx, button, _)| (idx, button));

    let mermaid_colors = MermaidThemeColors::from_theme(p.theme, &tokens);

    // The block at the top stays where it is, whatever the ones above turn
    // out to be; then others can come into view.
    let top_block = || preview.top_block().map(|(i, px)| (i, Above::Px(px)));
    let anchor = preview.target.or_else(top_block);
    preview.target = None;
    let mut near = (usize::MAX, 0);
    for _ in 0..4 {
        let view = (preview.scroll_y, preview.scroll_y + body.h);
        let mut spans = Vec::with_capacity(doc.blocks.len());
        let mut y = pad_y;
        near = (usize::MAX, 0);
        for (idx, block) in doc.blocks.iter().enumerate() {
            let key = (idx, col_w_px);
            let mut height = preview
                .layout_cache
                .get(&key)
                .map_or_else(|| estimate_block_height(block, p.scale), |l| l.height);
            if y + height >= view.0 - body.h && y <= view.1 + body.h {
                near = (near.0.min(idx), idx);
                height = preview
                    .layout_cache
                    .entry(key)
                    .or_insert_with(|| {
                        let setup = Setup {
                            base_dir,
                            config,
                            mermaid_colors: &mermaid_colors,
                            toggled_details: &preview.toggled_details,
                            mermaid_code: &preview.mermaid_show_code,
                            col_w,
                        };
                        layout_block(p, &mut preview.assets, &setup, block)
                    })
                    .height;
            }
            spans.push((y, y + height));
            y += height + gap;
        }
        preview.block_spans = spans;
        preview.total_height = (y - gap + pad_y).max(0.0);
        if let Some((idx, above)) = anchor
            && let Some(&(top, bottom)) = preview.block_spans.get(idx)
        {
            preview.scroll_y = match above {
                Above::Px(px) => top + px.min(bottom - top),
                Above::Part(part) => top + (part * (bottom - top)).round(),
            };
        }
        preview.scroll_y = preview.scroll_y.clamp(0.0, preview.max_scroll());
        let moved = (preview.scroll_y - view.0).abs();
        if moved < body.h {
            break;
        }
    }

    let view = (preview.scroll_y, preview.scroll_y + body.h);
    let mut evicted_blocks: Vec<usize> = Vec::new();
    let mut tips = 0;
    for (idx, &(top, bottom)) in preview.block_spans.iter().enumerate() {
        if bottom < view.0 || top > view.1 {
            continue;
        }
        let Some(layout) = preview.layout_cache.get(&(idx, col_w_px)) else {
            continue;
        };
        let screen_y = body.y + top - preview.scroll_y;
        let scroll_x = preview.table_scroll.get(&idx).copied().unwrap_or(0.0);
        let block_clip = if layout.scroll_width.is_some() {
            Rect::new(col_x, body.y, col_w, body.h).intersect(body)
        } else {
            body
        };
        let block_rect = Rect::new(col_x, screen_y, col_w, bottom - top);
        if !preview.marks.is_empty() && doc.blocks.get(idx).is_some_and(|b| preview.is_marked(b)) {
            let color = if preview.is_new_side {
                tokens.git_added
            } else {
                tokens.git_deleted
            };
            let out = p.s(5.0).round();
            let mark = Rect::new(
                col_x - out * 2.0,
                screen_y - out,
                col_w + out * 4.0,
                block_rect.h + out * 2.0,
            );
            p.rect(mark, rgba(color, 0.1), None, 0.0, body);
            let strip = Rect::new(mark.x, mark.y, p.s(3.0).round().max(2.0), mark.h);
            p.rect(strip, rgba(color, 1.0), None, 0.0, body);
        }
        let block_hovered = ui
            .cursor_pos
            .is_some_and(|[mx, my]| block_rect.contains(mx, my));
        if paint_block(
            p,
            layout,
            idx,
            [col_x - scroll_x, screen_y],
            code_theme,
            &mut preview.assets,
            norm_sel,
            block_hovered,
            copied.and_then(|(block, button)| (block == idx).then_some(button)),
            block_clip,
        ) {
            evicted_blocks.push(idx);
        }
        for (rect, tip) in &layout.tips {
            let rect = Rect::new(col_x - scroll_x + rect.x, screen_y + rect.y, rect.w, rect.h);
            hits.push(HitRegion {
                id: WidgetId::ViewerTip(tips),
                rect: rect.intersect(block_clip),
                cursor: winit::window::CursorIcon::Text,
                tooltip: Some(tip.to_string()),
                enabled: true,
            });
            tips = tips.saturating_add(1);
        }
        // Subtle horizontal scrollbar indicator under wide scrolled tables.
        if let Some(table_w) = layout.scroll_width {
            let bar_h = p.s(3.0).max(2.0);
            let ratio = (col_w / table_w).clamp(0.1, 1.0);
            let thumb_w = (col_w * ratio).max(p.s(24.0));
            let max_sx = (table_w - col_w).max(1.0);
            let thumb_x = col_x + (col_w - thumb_w) * (scroll_x / max_sx).clamp(0.0, 1.0);
            p.rect(
                Rect::new(
                    thumb_x,
                    body.y + bottom - preview.scroll_y - bar_h,
                    thumb_w,
                    bar_h,
                ),
                rgba(tokens.text_muted, 0.35),
                None,
                bar_h * 0.5,
                body,
            );
        }
    }

    // Bound layout_cache to the active column width and a window around the
    // visible blocks so long documents do not grow heap usage unboundedly.
    let near = near.0.saturating_sub(32)..=near.1.saturating_add(32);
    preview
        .layout_cache
        .retain(|&(b, w), _| w == col_w_px && near.contains(&b));
    for idx in evicted_blocks {
        preview.layout_cache.remove(&(idx, col_w_px));
    }
}

fn resolve_decor_color(
    p: &Painter<'_>,
    code_theme: &ResolvedCodeTheme,
    color: DecorColor,
    alpha: f32,
) -> [f32; 4] {
    let t = p.tokens();
    let rgb = match color {
        DecorColor::Border => t.border,
        DecorColor::Surface => t.surface,
        DecorColor::Accent => t.accent,
        DecorColor::Success => t.success,
        DecorColor::Warning => t.warning,
        DecorColor::Error => t.error,
        DecorColor::Important => p.theme.ansi.magenta,
        DecorColor::CodeBg => code_theme.colors.background,
    };
    rgba(rgb, alpha)
}

fn syntax_rgb(code_theme: &ResolvedCodeTheme, color: SyntaxColor) -> crate::config::theme::Rgb {
    let colors = &code_theme.colors;
    super::code::resolve_color(&colors.syntax, color, colors.foreground)
}

/// What to draw an image with, uploading it the first time. `None` while it
/// is not there; `evicted` if its texture had to leave and has to be made
/// again.
fn image_texture(
    p: &mut Painter<'_>,
    images: &mut HashMap<ImageKey, ImageSlot>,
    key: &ImageKey,
    evicted: &mut bool,
) -> Option<ImageId> {
    let slot = images.get_mut(key)?;
    match slot {
        ImageSlot::Decoded { id, image } => {
            let id = *id;
            let (width, height) = image.natural;
            let uploaded = p.renderer.upload_image(id, &image.image);
            *slot = if uploaded {
                ImageSlot::Ready { id, width, height }
            } else {
                ImageSlot::Failed("Image exceeds GPU texture limit".to_owned())
            };
            uploaded.then_some(id)
        }
        ImageSlot::Ready { id, .. } if p.renderer.has_image(*id) => Some(*id),
        ImageSlot::Ready { .. } => {
            images.remove(key);
            *evicted = true;
            None
        }
        ImageSlot::Pending | ImageSlot::Failed(_) => None,
    }
}

fn diagram_texture(
    p: &mut Painter<'_>,
    diagrams: &mut HashMap<u64, DiagramSlot>,
    hash: u64,
    evicted: &mut bool,
) -> Option<ImageId> {
    let slot = diagrams.get_mut(&hash)?;
    match slot {
        DiagramSlot::Decoded { id, image } => {
            let id = *id;
            let (width, height) = (image.width, image.height);
            let uploaded = p.renderer.upload_image(id, image);
            *slot = if uploaded {
                DiagramSlot::Ready { id, width, height }
            } else {
                DiagramSlot::Failed("Diagram exceeds GPU texture limit".to_owned())
            };
            uploaded.then_some(id)
        }
        DiagramSlot::Ready { id, .. } if p.renderer.has_image(*id) => Some(*id),
        DiagramSlot::Ready { .. } => {
            diagrams.remove(&hash);
            *evicted = true;
            None
        }
        DiagramSlot::Pending | DiagramSlot::Failed(_) => None,
    }
}

/// Draws a laid out block with its corner at `origin`. Returns whether it
/// has to be laid out again.
#[allow(clippy::too_many_arguments)]
fn paint_block(
    p: &mut Painter<'_>,
    layout: &BlockLayout,
    block_idx: usize,
    origin: [f32; 2],
    code_theme: &ResolvedCodeTheme,
    assets: &mut Assets,
    selection: Option<(MdPos, MdPos)>,
    block_hovered: bool,
    copied: Option<usize>,
    clip: Rect,
) -> bool {
    let mut evicted = false;
    let tokens = *p.tokens();
    let hairline = p.hairline();
    let radius = p.s(radius_sm());
    let [origin_x, block_y] = origin;
    let on_screen = |r: &Rect| Rect::new(origin_x + r.x, block_y + r.y, r.w, r.h);
    let is_seen = |r: &Rect| r.bottom() >= clip.y && r.y <= clip.bottom();

    // 1. Backgrounds, borders, rules, bullets, checkboxes and images.
    for decor in &layout.decorations {
        let rect = match decor {
            BlockDecoration::Rule { x, y, w } => Rect::new(*x, *y, *w, hairline),
            BlockDecoration::Rect { rect, .. }
            | BlockDecoration::Bullet { rect, .. }
            | BlockDecoration::Checkbox { rect, .. }
            | BlockDecoration::Image { rect, .. }
            | BlockDecoration::Diagram { rect, .. } => *rect,
        };
        let rect = on_screen(&rect);
        if !is_seen(&rect) {
            continue;
        }
        match decor {
            BlockDecoration::Rect {
                fill,
                border,
                radius,
                ..
            } => {
                let color = |(c, a)| resolve_decor_color(p, code_theme, c, a);
                let (fill, border) = (fill.map_or([0.0; 4], color), border.map(color));
                p.rect(rect, fill, border, *radius, clip);
            }
            BlockDecoration::Rule { .. } => {
                let rect = Rect::new(rect.x, rect.y.round(), rect.w, rect.h);
                p.rect(rect, rgba(tokens.border, 0.8), None, 0.0, clip);
            }
            BlockDecoration::Bullet { depth, .. } => {
                let color = rgba(p.theme.foreground, 0.9);
                let (fill, border, radius) = match depth {
                    0 => (color, None, rect.w * 0.5),
                    1 => ([0.0; 4], Some(color), rect.w * 0.5),
                    _ => (color, None, 0.0),
                };
                p.rect(rect, fill, border, radius, clip);
            }
            BlockDecoration::Checkbox { checked, .. } => {
                let r = p.s(3.0).max(2.0);
                if *checked {
                    p.rect(rect, rgba(tokens.accent, 0.9), None, r, clip);
                    let check = p.text("✓", UiFont::Sans, 10.0, 700, None);
                    let cx = rect.x + ((rect.w - check.width) * 0.5).floor();
                    let cy = rect.y + ((rect.h - check.height) * 0.5).floor();
                    p.emit(&check, cx, cy, rgba(p.theme.background, 1.0), clip);
                } else {
                    let border = Some(rgba(tokens.border, 0.95));
                    p.rect(rect, rgba(tokens.surface, 0.6), border, r, clip);
                }
            }
            BlockDecoration::Image { .. } | BlockDecoration::Diagram { .. } => {
                let id = match decor {
                    BlockDecoration::Image { key, .. } => {
                        image_texture(p, &mut assets.images, key, &mut evicted)
                    }
                    BlockDecoration::Diagram { hash, .. } => {
                        diagram_texture(p, &mut assets.diagrams, *hash, &mut evicted)
                    }
                    _ => None,
                };
                if let Some(id) = id {
                    p.out.push_image(
                        id,
                        [rect.x.round(), rect.y.round()],
                        [rect.w.round(), rect.h.round()],
                        clip.clip_array(),
                        false,
                        [0.0, 0.0],
                    );
                }
            }
        }
    }

    // 2. Text lines, selection highlights, boxes around keys and code, and underlines.
    let pad = p.s(4.0).round();
    for (line_idx, line) in layout.lines.iter().enumerate() {
        let ly = block_y + line.y;
        if ly + line.height < clip.y || ly > clip.bottom() {
            continue;
        }
        for (run_idx, run) in line.runs.iter().enumerate() {
            let rx = origin_x + run.x;
            let ty = ly + ((line.height - run.shaped.height) * 0.5).floor() + run.dy;
            if run.pill != Pill::None {
                let rect = Rect::new(
                    rx - pad,
                    ty,
                    run.shaped.width + pad * 2.0,
                    run.shaped.height,
                );
                let is_key = run.pill == Pill::Key;
                let border = Some(rgba(tokens.border, if is_key { 1.0 } else { 0.5 }));
                if is_key {
                    // Its edge, below.
                    let edge = Rect::new(rect.x, rect.y + hairline, rect.w, rect.h);
                    p.rect(edge, rgba(tokens.border, 1.0), border, radius, clip);
                }
                p.rect(rect, rgba(tokens.surface, 1.0), border, radius, clip);
            }

            if let Some((start, end)) = selection
                && let Some((sx, sw)) =
                    run_selection_span(block_idx, line_idx, run_idx, run, start, end)
            {
                p.rect(
                    Rect::new(rx + sx, ly, sw, line.height),
                    rgba(tokens.accent, 0.28),
                    None,
                    0.0,
                    clip,
                );
            }

            let color = match run.color {
                RunColor::Body => p.theme.foreground,
                RunColor::Muted => tokens.text_muted,
                RunColor::Accent => tokens.accent,
                RunColor::Success => tokens.success,
                RunColor::Important => p.theme.ansi.magenta,
                RunColor::Warning => tokens.warning,
                RunColor::Error => tokens.error,
                RunColor::Code => p.theme.foreground,
                RunColor::Syntax(sc) => syntax_rgb(code_theme, sc),
            };
            let color = rgba(color, 1.0);
            p.emit(&run.shaped, rx, ty, color, clip);
            let lines = [
                (run.underline, run.shaped.height - hairline),
                (run.strike, run.shaped.height * 0.55),
            ];
            for (_, down) in lines.into_iter().filter(|(is_on, _)| *is_on) {
                let rect = Rect::new(rx, (ty + down).round(), run.shaped.width, hairline);
                p.rect(rect, color, None, 0.0, clip);
            }
        }
    }

    // 3. «Copy» on fenced code, with the pointer over the block, and «Code» /
    // «Diagram» on Mermaid.
    let copies = layout.copies.iter().enumerate().filter_map(|(i, (r, _))| {
        if copied == Some(i) {
            Some((r, "Copied", tokens.success))
        } else {
            block_hovered.then_some((r, "Copy", tokens.text_muted))
        }
    });
    let toggles = layout.toggles.iter().map(|(r, shows_code, _)| {
        let label = if *shows_code { "Diagram" } else { "Code" };
        (r, label, tokens.text_muted)
    });
    for (rect, label, color) in copies.chain(toggles) {
        let button = on_screen(rect);
        if !is_seen(&button) {
            continue;
        }
        let border = Some(rgba(tokens.border, 0.8));
        p.rect(
            button,
            rgba(tokens.surface_elevated, 0.95),
            border,
            radius,
            clip,
        );
        let shaped = p.text(label, UiFont::Sans, CAPTION.size, 500, None);
        let x = button.x + ((button.w - shaped.width) * 0.5).floor();
        p.emit_centered_y(&shaped, x, button.y, button.h, rgba(color, 1.0), clip);
    }
    evicted
}

fn doc_has_mermaid(blocks: &[MdBlock]) -> bool {
    blocks.iter().any(|b| match &b.kind {
        MdBlockKind::Mermaid { .. } => true,
        MdBlockKind::Quote(inner)
        | MdBlockKind::Alert { blocks: inner, .. }
        | MdBlockKind::Details { blocks: inner, .. }
        | MdBlockKind::FootnoteDef { blocks: inner, .. } => doc_has_mermaid(inner),
        MdBlockKind::List { items, .. } => items.iter().any(|i| doc_has_mermaid(&i.blocks)),
        MdBlockKind::Table { rows, .. } => {
            rows.iter().flatten().any(|c| doc_has_mermaid(&c.blocks))
        }
        _ => false,
    })
}

/// X offset (relative to `run.x`) of character `char_idx` using shaped glyph
/// positions when available, falling back to proportional interpolation.
fn char_x_in_run(run: &LayoutRun, char_idx: usize) -> f32 {
    let count = run.text.chars().count();
    if char_idx == 0 || count == 0 || run.shaped.width <= 0.0 {
        return 0.0;
    }
    if char_idx >= count {
        return run.shaped.width;
    }
    let glyphs = &run.shaped.glyphs;
    if !glyphs.is_empty() {
        let g_idx = if glyphs.len() == count {
            char_idx
        } else {
            (char_idx * glyphs.len() / count).min(glyphs.len() - 1)
        };
        return glyphs[g_idx].x.clamp(0.0, run.shaped.width);
    }
    run.shaped.width * (char_idx as f32 / count as f32)
}

/// Character index inside `run` closest to `rel_x` (document-column X).
fn char_idx_at_x(run: &LayoutRun, rel_x: f32) -> usize {
    let count = run.text.chars().count();
    let local_x = rel_x - run.x;
    if local_x <= 0.0 || count == 0 || run.shaped.width <= 0.0 {
        return 0;
    }
    if local_x >= run.shaped.width {
        return count;
    }
    if !run.shaped.glyphs.is_empty() {
        for i in 0..count {
            let x0 = char_x_in_run(run, i);
            let x1 = char_x_in_run(run, i + 1);
            if local_x < (x0 + x1) * 0.5 {
                return i;
            }
        }
        return count;
    }
    ((local_x / run.shaped.width).clamp(0.0, 1.0) * count as f32).round() as usize
}

/// Plain text extraction for an un-laid-out [`MdBlock`] (used by full-document
/// `select_all()` + `selected_text()`).
fn block_plain_text(block: &MdBlock) -> String {
    match &block.kind {
        MdBlockKind::Heading { inlines, .. } | MdBlockKind::Paragraph(inlines) => {
            inlines_plain_text(inlines)
        }
        MdBlockKind::Code { text, .. } | MdBlockKind::Mermaid { source: text } => {
            text.trim_end_matches('\n').to_owned()
        }
        MdBlockKind::Quote(blocks)
        | MdBlockKind::Alert { blocks, .. }
        | MdBlockKind::FootnoteDef { blocks, .. } => blocks
            .iter()
            .map(block_plain_text)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        MdBlockKind::Details {
            summary, blocks, ..
        } => {
            let mut parts = Vec::new();
            let s = inlines_plain_text(summary);
            if !s.is_empty() {
                parts.push(s);
            }
            for b in blocks {
                let t = block_plain_text(b);
                if !t.is_empty() {
                    parts.push(t);
                }
            }
            parts.join("\n")
        }
        MdBlockKind::List { items, .. } => items
            .iter()
            .map(|item| {
                item.blocks
                    .iter()
                    .map(block_plain_text)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        MdBlockKind::Table { head, rows } => {
            let mut lines = Vec::new();
            if !head.is_empty() {
                lines.push(
                    head.iter()
                        .map(cell_plain_text)
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
            for row in rows {
                lines.push(
                    row.iter()
                        .map(cell_plain_text)
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
            lines.join("\n")
        }
        MdBlockKind::Rule => String::new(),
    }
}

fn cell_plain_text(cell: &MdCell) -> String {
    let blocks = cell.blocks.iter().map(block_plain_text);
    blocks.collect::<Vec<_>>().join(" ")
}

fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::Image(img) => out.push_str(&img.alt),
            Inline::FootnoteRef(label) => {
                out.push('[');
                out.push_str(label);
                out.push(']');
            }
            Inline::LineBreak => out.push('\n'),
            _ => out.push_str(&inlines_plain_text(inline.children())),
        }
    }
    out
}

/// Returns `(offset_x, width)` of the selected portion of `run`, if any.
fn run_selection_span(
    block: usize,
    line: usize,
    run_idx: usize,
    run: &LayoutRun,
    start: MdPos,
    end: MdPos,
) -> Option<(f32, f32)> {
    let count = run.text.chars().count();
    let r_start = MdPos {
        block,
        line,
        run: run_idx,
        char_idx: 0,
    };
    let r_end = MdPos {
        block,
        line,
        run: run_idx,
        char_idx: count,
    };
    if end <= r_start || start >= r_end || count == 0 || run.shaped.width <= 0.0 {
        return None;
    }
    let c0 = if start > r_start { start.char_idx } else { 0 };
    let c1 = if end < r_end { end.char_idx } else { count };
    if c0 >= c1 {
        return None;
    }
    let x0 = char_x_in_run(run, c0);
    let x1 = char_x_in_run(run, c1);
    Some((x0, (x1 - x0).max(2.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse::parse_markdown;

    #[test]
    fn find_block_for_line_matches_and_clamps() {
        let doc = parse_markdown("# Top\n\nPara 1\nline 2\n\n## Next\n", 1, false);
        assert_eq!(find_block_for_line(&doc.blocks, 0), 0);
        assert_eq!(find_block_for_line(&doc.blocks, 1), 1);
        assert_eq!(find_block_for_line(&doc.blocks, 2), 1);
        assert_eq!(find_block_for_line(&doc.blocks, 3), 1);
        assert_eq!(find_block_for_line(&doc.blocks, 5), 2);
        assert_eq!(find_block_for_line(&doc.blocks, 99), 2);
    }

    #[test]
    fn preview_position_sync_roundtrips_within_one_block() {
        let md = "# Title\n\nParagraph one.\n\n## Section\n\nParagraph two.\n";
        let doc = Arc::new(parse_markdown(md, 1, false));
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            ..Default::default()
        };
        preview.scroll_to_source_line(4, 1.0);
        assert_eq!(preview.pending_scroll_line, Some(4));
        preview.set_doc(doc.clone(), 1.0);
        assert_eq!(preview.pending_scroll_line, None);
        assert!(preview.scroll_y > 0.0);

        preview.block_spans = vec![(20.0, 60.0), (72.0, 100.0), (112.0, 150.0), (162.0, 190.0)];
        preview.scroll_y = 115.0;
        assert_eq!(preview.top_source_line(), doc.blocks[2].source_lines.0);
    }

    #[test]
    fn scroll_clamps_to_bounds() {
        let mut preview = MarkdownPreview {
            body: Rect::new(0.0, 0.0, 800.0, 300.0),
            total_height: 1000.0,
            ..Default::default()
        };
        preview.scroll_by(-50.0);
        assert_eq!(preview.scroll_y, 0.0);
        preview.scroll_by(9999.0);
        assert_eq!(preview.scroll_y, 700.0);
    }

    #[test]
    fn details_click_toggles_open_state_and_invalidates_layout() {
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            col_x: 24.0,
            col_w_px: 700,
            block_spans: vec![(20.0, 60.0)],
            ..Default::default()
        };
        preview.layout_cache.insert(
            (0, 700),
            BlockLayout {
                height: 40.0,
                lines: Vec::new(),
                details: vec![(Rect::new(0.0, 0.0, 700.0, 32.0), 7)],
                ..Default::default()
            },
        );
        assert!(preview.try_toggle_details_at([100.0, 35.0]));
        assert!(preview.toggled_details.contains(&7));
        assert!(!preview.layout_cache.contains_key(&(0, 700)));
    }

    #[test]
    fn selected_text_extracts_plain_text_across_runs_and_blocks() {
        let dummy = |w: f32| ShapedText {
            width: w,
            height: 16.0,
            glyphs: Arc::from([]),
            truncated: false,
        };
        let mut preview = MarkdownPreview {
            col_w_px: 700,
            ..Default::default()
        };
        preview.layout_cache.insert(
            (0, 700),
            BlockLayout {
                height: 20.0,
                lines: vec![LayoutLine {
                    y: 0.0,
                    height: 20.0,
                    runs: vec![
                        LayoutRun::new(0.0, "Hello ", dummy(40.0), RunColor::Body),
                        LayoutRun::new(40.0, "world", dummy(40.0), RunColor::Body),
                    ],
                }],
                ..Default::default()
            },
        );
        preview.layout_cache.insert(
            (1, 700),
            BlockLayout {
                height: 20.0,
                lines: vec![LayoutLine {
                    y: 0.0,
                    height: 20.0,
                    runs: vec![LayoutRun::new(
                        0.0,
                        "Second block",
                        dummy(80.0),
                        RunColor::Body,
                    )],
                }],
                ..Default::default()
            },
        );
        preview.selection = Some((
            MdPos {
                block: 0,
                line: 0,
                run: 0,
                char_idx: 2,
            },
            MdPos {
                block: 1,
                line: 0,
                run: 0,
                char_idx: 6,
            },
        ));
        assert_eq!(
            preview.selected_text().as_deref(),
            Some("llo world\n\nSecond")
        );
    }

    #[test]
    fn code_copy_and_snippet_highlight_invalidation() {
        let key = snippet_key(Some("rust"), "fn main() {}");
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            col_x: 24.0,
            col_w_px: 700,
            block_spans: vec![(20.0, 100.0)],
            ..Default::default()
        };
        preview.assets.code_highlights.insert(key, None);
        preview.layout_cache.insert(
            (0, 700),
            BlockLayout {
                height: 80.0,
                lines: Vec::new(),
                snippets: vec![key],
                copies: vec![(Rect::new(640.0, 4.0, 54.0, 20.0), Arc::from("fn main() {}"))],
                ..Default::default()
            },
        );
        // Click inside the «Copy» button.
        let copied = preview.try_copy_code_at([24.0 + 650.0, 20.0 + 10.0]);
        assert_eq!(copied.as_deref(), Some("fn main() {}"));

        // Arriving highlight invalidates that block's layout.
        let spans = crate::files::highlight::highlight_snippet("rust", "fn main() {}");
        assert!(!spans.is_empty() && !spans[0].is_empty());
        assert!(preview.set_snippet_highlight(key, spans));
        assert!(!preview.layout_cache.contains_key(&(0, 700)));

        // Astro grammar from SPEC 22 also highlights snippets.
        let astro = crate::files::highlight::highlight_snippet(
            "astro",
            "---\nconst x = 1;\n---\n<h1>Hi</h1>",
        );
        assert!(astro.iter().any(|l| !l.is_empty()));
    }

    #[test]
    fn anchor_and_footnote_navigation_and_relative_links() {
        let md =
            "# Intro\n\nSee note[^1].\n\n## Details Section\n\nBody.\n\n[^1]: Footnote text.\n";
        let doc = Arc::new(parse_markdown(md, 1, false));
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            ..Default::default()
        };
        preview.set_doc(doc, 1.0);
        preview.block_spans = vec![
            (20.0, 60.0),
            (72.0, 100.0),
            (112.0, 150.0),
            (162.0, 190.0),
            (202.0, 240.0),
        ];

        // Heading anchor.
        assert!(preview.scroll_to_anchor("#details-section", 1.0));
        assert!((preview.scroll_y - 92.0).abs() < 1.0);

        // Footnote definition anchor (#fn-1) -> jumps to footnote block.
        assert!(preview.scroll_to_anchor("#fn-1", 1.0));
        assert!((preview.scroll_y - 182.0).abs() < 1.0);

        // Footnote back-link (#fnref-1) -> jumps back to paragraph containing [^1].
        assert!(preview.scroll_to_anchor("#fnref-1", 1.0));
        assert!((preview.scroll_y - 52.0).abs() < 1.0);

        // Relative link resolution with `..` and `#fragment`.
        let base = std::path::Path::new("/repo/docs/guide.md");
        let (path, frag) = resolve_relative_link(base, "../README.md#install").unwrap();
        assert!(path.ends_with("README.md"));
        assert_eq!(frag.as_deref(), Some("install"));
        assert!(resolve_relative_link(base, "https://example.com").is_none());
        assert!(resolve_relative_link(base, "#local").is_none());
    }

    #[test]
    fn what_changes_above_does_not_move_what_is_read() {
        let doc = |md: &str| Arc::new(parse_markdown(md, 1, false));
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            col_w_px: 700,
            ..Default::default()
        };
        preview.set_doc(doc("![Pic](pic.png)\n\n# Below\n\ntext\n"), 1.0);
        preview.block_spans = vec![(20.0, 44.0), (56.0, 96.0), (110.0, 130.0)];
        preview.scroll_y = 66.0;
        assert_eq!(preview.top_block(), Some((1, 10.0)));

        // An image arrives: only its block is laid out again.
        let key = ImageKey::Local(PathBuf::from("pic.png"));
        let slot = ImageSlot::Pending;
        preview.assets.images.insert(key.clone(), slot);
        for idx in 0..2 {
            let image_keys = if idx == 0 {
                vec![key.clone()]
            } else {
                Vec::new()
            };
            let layout = BlockLayout {
                image_keys,
                ..Default::default()
            };
            preview.layout_cache.insert((idx, 700), layout);
        }
        let image = MdImage {
            image: DecodedImage {
                width: 400,
                height: 200,
                pixels: Arc::from([]),
            },
            natural: (200, 100),
        };
        assert!(preview.set_image_ready(&key, Ok(image)));
        assert_eq!(preview.assets.images[&key].natural(), Some((200, 100)));
        assert_eq!(preview.layout_cache.len(), 1);
        assert!(!preview.set_image_ready(&ImageKey::Remote(String::new()), Err(String::new())));

        // Text above the heading that was at the top.
        preview.set_doc(doc("New\n\n![Pic](pic.png)\n\n# Below\n\ntext\n"), 1.0);
        assert_eq!(preview.target, Some((1, Above::Px(10.0))));
    }

    #[test]
    fn glyph_positions_drive_hit_test_and_selection_span() {
        use crate::ui::text::PositionedGlyph;
        let xs = [0.0, 3.0, 6.0, 9.0, 12.0, 24.0, 36.0, 48.0];
        let glyphs: Vec<PositionedGlyph> = xs
            .iter()
            .map(|&x| PositionedGlyph {
                font_id: cosmic_text::fontdb::ID::dummy(),
                glyph_id: 1,
                x,
                y: 0.0,
                size_px: 14.0,
                emoji: false,
            })
            .collect();
        let run = LayoutRun::new(
            10.0,
            "iiiiMMMM",
            ShapedText {
                width: 60.0,
                height: 16.0,
                glyphs: glyphs.into(),
                truncated: false,
            },
            RunColor::Body,
        );
        // Character 4 ('M') starts at x=12.0 relative to run.x=10.0 -> 22.0.
        assert_eq!(char_x_in_run(&run, 4), 12.0);
        assert_eq!(char_idx_at_x(&run, 10.0 + 13.0), 4);
        assert_eq!(char_idx_at_x(&run, 10.0 + 20.0), 5);
        let span = run_selection_span(
            0,
            0,
            0,
            &run,
            MdPos {
                block: 0,
                line: 0,
                run: 0,
                char_idx: 4,
            },
            MdPos {
                block: 0,
                line: 0,
                run: 0,
                char_idx: 6,
            },
        );
        assert_eq!(span, Some((12.0, 24.0)));
    }

    #[test]
    fn select_all_extracts_full_document_even_without_layout_cache() {
        let doc = Arc::new(parse_markdown(
            "# Heading\n\nFirst **bold** paragraph.\n\n- item one\n- item two\n\n```rs\nfn main() {}\n```\n",
            1,
            false,
        ));
        let mut preview = MarkdownPreview::default();
        preview.set_doc(doc, 1.0);
        preview.select_all();
        let text = preview.selected_text().expect("full doc text");
        assert!(text.contains("Heading"));
        assert!(text.contains("First bold paragraph."));
        assert!(text.contains("item one"));
        assert!(text.contains("fn main() {}"));
    }

    #[test]
    fn word_and_block_bounds_select_expected_ranges() {
        let doc = Arc::new(parse_markdown("hello world\n", 1, false));
        let mut preview = MarkdownPreview {
            col_w_px: 400,
            ..Default::default()
        };
        preview.set_doc(doc, 1.0);
        preview.layout_cache.insert(
            (0, 400),
            BlockLayout {
                height: 20.0,
                lines: vec![LayoutLine {
                    y: 0.0,
                    height: 20.0,
                    runs: vec![LayoutRun::new(
                        0.0,
                        "hello world",
                        ShapedText {
                            width: 110.0,
                            height: 20.0,
                            glyphs: Arc::from([]),
                            truncated: false,
                        },
                        RunColor::Body,
                    )],
                }],
                ..Default::default()
            },
        );
        let at_world = MdPos {
            block: 0,
            line: 0,
            run: 0,
            char_idx: 7,
        };
        preview.selection = preview.word_bounds_at(at_world);
        assert_eq!(preview.selected_text().as_deref(), Some("world"));
        preview.selection = preview.line_or_block_bounds_at(at_world);
        assert_eq!(preview.selected_text().as_deref(), Some("hello world"));
    }

    #[test]
    fn set_doc_prunes_orphaned_textures_and_release_caches_frees_all() {
        let mut preview = MarkdownPreview::default();
        let img1 = ImageId::next();
        let img2 = ImageId::next();
        let diag1 = ImageId::next();
        preview.assets.images.insert(
            ImageKey::Remote("https://example.com/keep.png".into()),
            ImageSlot::Ready {
                id: img1,
                width: 10,
                height: 10,
            },
        );
        preview.assets.images.insert(
            ImageKey::Remote("https://example.com/drop.png".into()),
            ImageSlot::Ready {
                id: img2,
                width: 10,
                height: 10,
            },
        );
        preview.assets.diagrams.insert(
            42,
            DiagramSlot::Ready {
                id: diag1,
                width: 20,
                height: 20,
            },
        );
        let doc = Arc::new(parse_markdown(
            "![keep](https://example.com/keep.png)\n",
            2,
            false,
        ));
        let orphaned = preview.set_doc(doc, 1.0);
        assert!(orphaned.contains(&img2));
        assert!(orphaned.contains(&diag1));
        assert!(!orphaned.contains(&img1));

        let remaining = preview.release_caches();
        assert_eq!(remaining, vec![img1]);
        assert!(preview.assets.images.is_empty());
        assert!(preview.assets.diagrams.is_empty());
        assert!(preview.layout_cache.is_empty());
    }
}
