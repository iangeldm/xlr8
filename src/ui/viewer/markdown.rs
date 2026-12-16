//! Markdown preview state, virtualized block layout and renderer (SPEC 24).
//!
//! Layout (word wrapping and text shaping) is computed lazily per block and
//! cached by `(block_index, column_width_px)`. Only blocks inside the visible
//! viewport plus a one-screen margin are laid out; distant blocks use a fast
//! height estimate until scrolled near.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::MarkdownConfig;
use crate::config::code_theme::ResolvedCodeTheme;
use crate::files::highlight::{StyledSpan, SyntaxColor};
use crate::markdown::mermaid::{MermaidThemeColors, diagram_hash};
use crate::markdown::{
    AlertKind, Align, ImageKey, ImageRef, ImageSrc, Inline, MdBlock, MdBlockKind, MdDocument,
};
use crate::media::{DecodedImage, ImageId};
use crate::ui::design::{BODY, CAPTION, radius_sm};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState};
use crate::ui::text::{ShapedText, UiFont};
use crate::ui::widgets::Painter;

/// Maximum logical width of the centered reading column (~860 px per SPEC 24).
pub const MAX_READING_WIDTH: f32 = 860.0;
/// Logical horizontal padding around the reading column.
const PAD_X: f32 = 24.0;
/// Logical vertical padding at the top and bottom of the document.
const PAD_Y: f32 = 20.0;
/// Base prose font size in logical pixels.
const BASE_FONT_SIZE: f32 = 14.5;
/// Line height multiplier for prose.
const LINE_HEIGHT_RATIO: f32 = 1.55;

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
    Decoded { id: ImageId, image: DecodedImage },
    /// Uploaded to the GPU renderer and ready to draw.
    Ready {
        id: ImageId,
        width: u32,
        height: u32,
    },
    /// Failed to load or decode.
    #[allow(dead_code)]
    Failed(String),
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
    /// Expanded `<details>` block indices.
    pub open_details: BTreeSet<usize>,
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
    /// Syntax highlights for fenced code blocks keyed by `snippet_key(lang, text)`.
    /// `None` means a request is in flight on `highlight-worker`.
    pub code_highlights: HashMap<u64, Option<Vec<Vec<StyledSpan>>>>,
    /// Newly discovered code snippets queued for `highlight-worker` during render.
    pub pending_snippets: Vec<(u64, String, Arc<str>)>,
    /// Recently copied code block `(block_idx, copied_at)` for brief «Copied» feedback.
    pub copied_code: Option<(usize, Instant)>,
    /// Loaded/pending images keyed by resolved [`ImageKey`].
    pub images: HashMap<ImageKey, ImageSlot>,
    /// Newly discovered local images queued for `media-worker` during render.
    pub pending_local_images: Vec<(ImageKey, PathBuf, u32)>,
    /// Newly discovered remote images queued for `md-fetch` during render.
    pub pending_remote_images: Vec<(ImageKey, String, u32)>,
    /// Rendered/pending Mermaid diagrams keyed by `diagram_hash(source, theme)`.
    pub diagrams: HashMap<u64, DiagramSlot>,
    /// Newly discovered Mermaid diagrams queued for `mermaid-worker` during render.
    pub pending_diagrams: Vec<(u64, Arc<str>, MermaidThemeColors, u32)>,
    /// Mermaid block indices toggled by the user to display source code.
    pub mermaid_show_code: BTreeSet<usize>,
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
        let has_mermaid = doc_has_mermaid(&document.blocks);
        let mut referenced_remote = HashSet::new();
        collect_doc_remote_urls(&document.blocks, &mut referenced_remote);
        let mut freed = Vec::new();
        self.images.retain(|key, slot| {
            let keep = match key {
                ImageKey::Remote(url) => referenced_remote.contains(url.as_str()),
                ImageKey::Local(_) => doc_has_any_image(&document.blocks),
            };
            if !keep && let ImageSlot::Decoded { id, .. } | ImageSlot::Ready { id, .. } = slot {
                freed.push(*id);
            }
            keep
        });
        if !has_mermaid {
            for (_, slot) in self.diagrams.drain() {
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
        self.code_highlights.clear();
        self.images.clear();
        self.diagrams.clear();
        self.pending_snippets.clear();
        self.pending_local_images.clear();
        self.pending_remote_images.clear();
        self.pending_diagrams.clear();
        freed
    }

    /// Maximum valid `scroll_y` in physical pixels.
    pub fn max_scroll(&self) -> f32 {
        (self.total_height - self.body.h).max(0.0)
    }

    /// Scrolls vertically by `dy_px` physical pixels, clamped to document bounds.
    pub fn scroll_by(&mut self, dy_px: f32) {
        self.scroll_y = (self.scroll_y + dy_px).clamp(0.0, self.max_scroll());
    }

    /// Scrolls vertically to `y_px` physical pixels, clamped to document bounds.
    pub fn scroll_to(&mut self, y_px: f32) {
        self.scroll_y = y_px.clamp(0.0, self.max_scroll());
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
        let target_idx = find_block_for_line(&doc.blocks, line);
        if self.block_spans.len() == doc.blocks.len() {
            let y = self.block_spans[target_idx].0;
            self.scroll_y = (y - (PAD_Y * scale).round()).max(0.0);
            return;
        }
        let mut y = (PAD_Y * scale).round();
        let gap = block_gap(scale);
        for block in &doc.blocks[..target_idx] {
            y += estimate_block_height(block, scale) + gap;
        }
        self.scroll_y = (y - (PAD_Y * scale).round()).max(0.0);
    }

    /// Handles a left click at screen position `pos`. Returns `true` if a
    /// `<details>` header was toggled (so no text selection should start).
    pub fn try_toggle_details_at(&mut self, pos: [f32; 2]) -> bool {
        if !self.body.contains(pos[0], pos[1]) || self.col_w_px == 0 {
            return false;
        }
        let doc_y = pos[1] - self.body.y + self.scroll_y;
        let Some(idx) = self.block_at_doc_y(doc_y) else {
            return false;
        };
        let Some(layout) = self.layout_cache.get(&(idx, self.col_w_px)) else {
            return false;
        };
        let Some(header_h) = layout.details_header_h else {
            return false;
        };
        let block_top = self.block_spans[idx].0;
        if doc_y >= block_top
            && doc_y <= block_top + header_h
            && pos[0] >= self.col_x
            && pos[0] <= self.col_x + self.col_w_px as f32
        {
            if !self.open_details.remove(&idx) {
                self.open_details.insert(idx);
            }
            self.layout_cache.remove(&(idx, self.col_w_px));
            self.selection = None;
            return true;
        }
        false
    }

    /// Scrolls a wide table under screen point `(x, y)` horizontally by `dx_px`.
    /// Returns `true` if a scrollable table consumed the delta.
    pub fn scroll_table_at(&mut self, x: f32, y: f32, dx_px: f32) -> bool {
        if !self.body.contains(x, y) || self.col_w_px == 0 || dx_px == 0.0 {
            return false;
        }
        let doc_y = y - self.body.y + self.scroll_y;
        let Some(idx) = self.block_at_doc_y(doc_y) else {
            return false;
        };
        let Some(layout) = self.layout_cache.get(&(idx, self.col_w_px)) else {
            return false;
        };
        let Some(table_w) = layout.table_scroll_width else {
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
        if !self.code_highlights.contains_key(&key) {
            return false;
        }
        self.code_highlights.insert(key, Some(lines));
        self.layout_cache
            .retain(|_, layout| layout.code_snippet_key != Some(key));
        true
    }

    /// Drains newly queued fenced code snippets to send to `highlight-worker`.
    pub fn take_pending_snippets(&mut self) -> Vec<(u64, String, Arc<str>)> {
        std::mem::take(&mut self.pending_snippets)
    }

    /// Drains newly queued local images to send to `media-worker`.
    pub fn take_pending_local_images(&mut self) -> Vec<(ImageKey, PathBuf, u32)> {
        std::mem::take(&mut self.pending_local_images)
    }

    /// Drains newly queued remote images to send to `md-fetch`.
    pub fn take_pending_remote_images(&mut self) -> Vec<(ImageKey, String, u32)> {
        std::mem::take(&mut self.pending_remote_images)
    }

    /// Drains newly queued Mermaid diagrams to send to `mermaid-worker`.
    pub fn take_pending_diagrams(&mut self) -> Vec<(u64, Arc<str>, MermaidThemeColors, u32)> {
        std::mem::take(&mut self.pending_diagrams)
    }

    /// Receives a rendered Mermaid diagram from `mermaid-worker` and invalidates
    /// affected block layouts. Returns `true` if this preview referenced `hash`.
    pub fn set_diagram_ready(&mut self, hash: u64, result: Result<DecodedImage, String>) -> bool {
        if !self.diagrams.contains_key(&hash) {
            return false;
        }
        let slot = match result {
            Ok(image) => DiagramSlot::Decoded {
                id: ImageId::next(),
                image,
            },
            Err(err) => DiagramSlot::Failed(err),
        };
        self.diagrams.insert(hash, slot);
        self.layout_cache
            .retain(|_, layout| layout.mermaid_hash != Some(hash));
        true
    }

    /// If `pos` clicks a Mermaid block's «Code» / «Diagram» toggle button,
    /// switches its mode and invalidates that block's layout.
    pub fn try_toggle_mermaid_at(&mut self, pos: [f32; 2]) -> bool {
        if !self.body.contains(pos[0], pos[1]) || self.col_w_px == 0 {
            return false;
        }
        let doc_y = pos[1] - self.body.y + self.scroll_y;
        let Some(idx) = self.block_at_doc_y(doc_y) else {
            return false;
        };
        let Some(layout) = self.layout_cache.get(&(idx, self.col_w_px)) else {
            return false;
        };
        let Some((btn_rel, _)) = layout.mermaid_toggle else {
            return false;
        };
        let block_top = self.block_spans[idx].0;
        let screen_btn = Rect::new(
            self.col_x + btn_rel.x,
            self.body.y + block_top - self.scroll_y + btn_rel.y,
            btn_rel.w,
            btn_rel.h,
        );
        if screen_btn.contains(pos[0], pos[1]) {
            if !self.mermaid_show_code.remove(&idx) {
                self.mermaid_show_code.insert(idx);
            }
            self.layout_cache.remove(&(idx, self.col_w_px));
            return true;
        }
        false
    }

    /// All GPU texture ids currently owned by this preview (for cleanup on close).
    pub fn image_ids(&self) -> Vec<ImageId> {
        let img_ids = self.images.values().filter_map(|slot| match *slot {
            ImageSlot::Decoded { id, .. } | ImageSlot::Ready { id, .. } => Some(id),
            ImageSlot::Pending | ImageSlot::Failed(_) => None,
        });
        let diag_ids = self.diagrams.values().filter_map(|slot| match *slot {
            DiagramSlot::Decoded { id, .. } | DiagramSlot::Ready { id, .. } => Some(id),
            DiagramSlot::Pending | DiagramSlot::Failed(_) => None,
        });
        img_ids.chain(diag_ids).collect()
    }

    /// Receives a decoded local or remote image, compensates `scroll_y` when
    /// an image above the viewport changes height, and invalidates affected
    /// block layouts. Returns `true` if this preview referenced `key`.
    pub fn set_image_ready(
        &mut self,
        key: &ImageKey,
        result: Result<DecodedImage, String>,
        scale: f32,
    ) -> bool {
        if !self.images.contains_key(key) {
            return false;
        }
        let new_slot = match result {
            Ok(image) => ImageSlot::Decoded {
                id: ImageId::next(),
                image,
            },
            Err(err) => ImageSlot::Failed(err),
        };
        let new_dims = match &new_slot {
            ImageSlot::Decoded { image, .. } => Some((image.width, image.height)),
            _ => None,
        };
        self.images.insert(key.clone(), new_slot);

        // Compensate scroll_y if an image block above the current viewport top
        // changed height so the visible reading block does not jump.
        if let (Some(doc), Some((nw, nh))) = (&self.doc, new_dims)
            && self.col_w_px > 0
            && self.block_spans.len() == doc.blocks.len()
        {
            let col_w = self.col_w_px as f32;
            let mut delta_y = 0.0f32;
            for (idx, block) in doc.blocks.iter().enumerate() {
                if self.block_spans[idx].0 >= self.scroll_y {
                    break;
                }
                if let MdBlockKind::Image(img) = &block.kind
                    && let Some(layout) = self.layout_cache.get(&(idx, self.col_w_px))
                    && layout.image_keys.contains(key)
                {
                    let old_h = self.block_spans[idx].1 - self.block_spans[idx].0;
                    let (_, new_h) = compute_image_display_size(img, nw, nh, col_w, scale);
                    delta_y += new_h - old_h;
                }
            }
            if delta_y.abs() > 0.5 {
                self.scroll_y = (self.scroll_y + delta_y).max(0.0);
            }
        }

        self.layout_cache
            .retain(|_, layout| !layout.image_keys.contains(key));
        true
    }

    /// If `pos` clicks a code block's «Copy» button, records brief feedback
    /// and returns the code text to copy.
    pub fn try_copy_code_at(&mut self, pos: [f32; 2]) -> Option<String> {
        if !self.body.contains(pos[0], pos[1]) || self.col_w_px == 0 {
            return None;
        }
        let doc_y = pos[1] - self.body.y + self.scroll_y;
        let idx = self.block_at_doc_y(doc_y)?;
        let layout = self.layout_cache.get(&(idx, self.col_w_px))?;
        let (btn_rel, text) = layout.code_copy.as_ref()?;
        let block_top = self.block_spans[idx].0;
        let screen_btn = Rect::new(
            self.col_x + btn_rel.x,
            self.body.y + block_top - self.scroll_y + btn_rel.y,
            btn_rel.w,
            btn_rel.h,
        );
        if screen_btn.contains(pos[0], pos[1]) {
            self.copied_code = Some((idx, Instant::now()));
            return Some(text.to_string());
        }
        None
    }

    /// Returns the link target (`href`) under screen point `pos`, if any.
    pub fn link_at(&self, pos: [f32; 2]) -> Option<String> {
        if !self.body.contains(pos[0], pos[1]) || self.col_w_px == 0 {
            return None;
        }
        let doc_y = pos[1] - self.body.y + self.scroll_y;
        let idx = self.block_at_doc_y(doc_y)?;
        let layout = self.layout_cache.get(&(idx, self.col_w_px))?;
        let block_top = self.block_spans[idx].0;
        let rel_y = doc_y - block_top;
        let scroll_x = self.table_scroll.get(&idx).copied().unwrap_or(0.0);
        let rel_x = pos[0] - self.col_x + scroll_x;

        for line in &layout.lines {
            if rel_y < line.y || rel_y > line.y + line.height {
                continue;
            }
            for run in &line.runs {
                if let Some(href) = &run.href
                    && rel_x >= run.x
                    && rel_x <= run.x + run.shaped.width
                {
                    return Some(href.clone());
                }
            }
        }
        None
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

        let target_idx = if let Some(label) = anchor.strip_prefix("fn-") {
            doc.blocks.iter().position(
                |b| matches!(&b.kind, MdBlockKind::FootnoteDef { label: l, .. } if l == label),
            )
        } else if let Some(label) = anchor.strip_prefix("fnref-") {
            doc.blocks
                .iter()
                .position(|b| block_has_footnote_ref(b, label))
        } else {
            let slug = crate::markdown::parse::slugify(anchor);
            doc.headings
                .iter()
                .find(|(id, _)| id == anchor || id.eq_ignore_ascii_case(anchor) || *id == slug)
                .map(|(_, idx)| *idx)
        };

        let Some(idx) = target_idx else {
            return false;
        };
        if self.block_spans.len() == doc.blocks.len() {
            let y = self.block_spans[idx].0;
            self.scroll_y = (y - (PAD_Y * scale).round()).max(0.0);
        } else {
            let mut y = (PAD_Y * scale).round();
            let gap = block_gap(scale);
            for block in &doc.blocks[..idx] {
                y += estimate_block_height(block, scale) + gap;
            }
            self.scroll_y = (y - (PAD_Y * scale).round()).max(0.0);
        }
        true
    }

    fn block_at_doc_y(&self, doc_y: f32) -> Option<usize> {
        for (idx, &(top, bottom)) in self.block_spans.iter().enumerate() {
            if doc_y >= top && doc_y <= bottom {
                return Some(idx);
            }
        }
        None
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
    let decoded = raw_path.replace("%20", " ");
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

fn normalize_path(path: &std::path::Path) -> std::path::PathBuf {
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

fn block_has_footnote_ref(block: &MdBlock, label: &str) -> bool {
    match &block.kind {
        MdBlockKind::Paragraph(inlines) | MdBlockKind::Heading { inlines, .. } => {
            inlines_have_footnote_ref(inlines, label)
        }
        MdBlockKind::Quote(bs) | MdBlockKind::Alert { blocks: bs, .. } => {
            bs.iter().any(|b| block_has_footnote_ref(b, label))
        }
        MdBlockKind::List { items, .. } => items
            .iter()
            .any(|it| it.blocks.iter().any(|b| block_has_footnote_ref(b, label))),
        MdBlockKind::Table { head, rows, .. } => {
            head.iter().any(|c| inlines_have_footnote_ref(c, label))
                || rows
                    .iter()
                    .any(|r| r.iter().any(|c| inlines_have_footnote_ref(c, label)))
        }
        MdBlockKind::Details { summary, blocks } => {
            inlines_have_footnote_ref(summary, label)
                || blocks.iter().any(|b| block_has_footnote_ref(b, label))
        }
        _ => false,
    }
}

fn inlines_have_footnote_ref(inlines: &[Inline], label: &str) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::FootnoteRef(l) => l == label,
        Inline::Strong(c)
        | Inline::Emphasis(c)
        | Inline::Strike(c)
        | Inline::Link { children: c, .. } => inlines_have_footnote_ref(c, label),
        _ => false,
    })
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

/// Color role for block decorations resolved from the app or code theme at paint time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecorColor {
    Border,
    Surface,
    SurfaceElevated,
    Accent,
    Success,
    Warning,
    Error,
    QuoteBar,
    CodeBg,
}

/// Geometric decoration positioned relative to `(col_x, block_y)`.
#[derive(Debug, Clone)]
pub enum BlockDecoration {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: Option<(DecorColor, f32)>,
        border: Option<(DecorColor, f32)>,
        radius: f32,
    },
    Rule {
        x: f32,
        y: f32,
        w: f32,
        color: DecorColor,
    },
    Bullet {
        x: f32,
        y: f32,
        size: f32,
        filled: bool,
    },
    Checkbox {
        x: f32,
        y: f32,
        size: f32,
        checked: bool,
    },
    Image {
        key: ImageKey,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Diagram {
        hash: u64,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
}

/// Cached layout for a single top-level block at a specific column width.
#[derive(Debug, Clone)]
pub struct BlockLayout {
    pub height: f32,
    pub lines: Vec<LayoutLine>,
    pub decorations: Vec<BlockDecoration>,
    /// Set for wide tables that exceed `col_w` and can scroll horizontally.
    pub table_scroll_width: Option<f32>,
    /// Set for `<details>` blocks: height of the clickable `<summary>` bar.
    pub details_header_h: Option<f32>,
    /// Set for fenced code blocks: snippet hash waiting on `highlight-worker`.
    pub code_snippet_key: Option<u64>,
    /// Set for fenced code blocks: relative rect of the «Copy» button and text to copy.
    pub code_copy: Option<(Rect, Arc<str>)>,
    /// Resolved image keys referenced by this block (for layout invalidation).
    pub image_keys: Vec<ImageKey>,
    /// Set for Mermaid blocks: hash of `(source, theme)` waiting on `mermaid-worker`.
    pub mermaid_hash: Option<u64>,
    /// Set for Mermaid blocks: `(button_rect, showing_code)` for «Code» / «Diagram» toggle.
    pub mermaid_toggle: Option<(Rect, bool)>,
}

/// One wrapped visual line inside a [`BlockLayout`].
#[derive(Debug, Clone)]
pub struct LayoutLine {
    /// Y offset from the top of the block (physical pixels).
    pub y: f32,
    /// Height of this line (physical pixels).
    pub height: f32,
    pub runs: Vec<LayoutRun>,
}

/// Color role of a text run, resolved from the app or code theme at paint time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunColor {
    Body,
    Muted,
    Accent,
    Success,
    Warning,
    Error,
    Code,
    Syntax(SyntaxColor),
}

/// One shaped inline fragment positioned inside a [`LayoutLine`].
#[derive(Debug, Clone)]
pub struct LayoutRun {
    pub x: f32,
    pub text: String,
    pub shaped: ShapedText,
    pub color: RunColor,
    pub underline: bool,
    pub strike: bool,
    pub code_bg: bool,
    #[allow(dead_code)]
    pub href: Option<String>,
}

#[derive(Debug, Clone)]
struct InlineAtom {
    text: String,
    font: UiFont,
    weight: u16,
    color: RunColor,
    underline: bool,
    strike: bool,
    code_bg: bool,
    href: Option<String>,
    line_break: bool,
}

fn block_gap(scale: f32) -> f32 {
    (12.0 * scale).round()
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

/// Stable hash key for a fenced code snippet (`lang` + `text`).
pub fn snippet_key(lang: Option<&str>, text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    lang.unwrap_or("").to_ascii_lowercase().hash(&mut hasher);
    text.hash(&mut hasher);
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
    let view_top = preview.scroll_y;
    let view_bottom = preview.scroll_y + body.h;
    let margin_top = (view_top - body.h).max(0.0);
    let margin_bottom = view_bottom + body.h;

    let norm_sel = preview
        .selection
        .filter(|(a, b)| a != b)
        .map(|(a, b)| if a <= b { (a, b) } else { (b, a) });

    preview.block_spans.clear();
    preview.block_spans.reserve(doc.blocks.len());

    let copied_block = preview
        .copied_code
        .and_then(|(idx, at)| (at.elapsed() < Duration::from_millis(1500)).then_some(idx));
    if copied_block.is_none() {
        preview.copied_code = None;
    }

    let mermaid_colors = MermaidThemeColors::from_theme(p.theme, &tokens);

    let mut y = pad_y;
    let mut first_near = usize::MAX;
    let mut last_near = 0usize;
    let mut evicted_blocks: Vec<usize> = Vec::new();
    for (idx, block) in doc.blocks.iter().enumerate() {
        let est_h = preview
            .layout_cache
            .get(&(idx, col_w_px))
            .map_or_else(|| estimate_block_height(block, p.scale), |l| l.height);
        let near_viewport = (y + est_h) >= margin_top && y <= margin_bottom;

        let height = if near_viewport {
            first_near = first_near.min(idx);
            last_near = last_near.max(idx);
            let is_open = preview.open_details.contains(&idx);
            let show_mermaid_code = preview.mermaid_show_code.contains(&idx);
            if !preview.layout_cache.contains_key(&(idx, col_w_px)) {
                let built = layout_block(
                    p,
                    block,
                    col_w,
                    is_open,
                    show_mermaid_code,
                    base_dir,
                    config,
                    &mermaid_colors,
                    &mut preview.code_highlights,
                    &mut preview.pending_snippets,
                    &mut preview.images,
                    &mut preview.pending_local_images,
                    &mut preview.pending_remote_images,
                    &mut preview.diagrams,
                    &mut preview.pending_diagrams,
                );
                preview.layout_cache.insert((idx, col_w_px), built);
            }
            let layout = &preview.layout_cache[&(idx, col_w_px)];
            let h = layout.height;
            if (y + h) >= view_top && y <= view_bottom {
                let screen_y = body.y + y - preview.scroll_y;
                let scroll_x = preview.table_scroll.get(&idx).copied().unwrap_or(0.0);
                let block_clip = if layout.table_scroll_width.is_some() {
                    Rect::new(col_x, body.y, col_w, body.h).intersect(body)
                } else {
                    body
                };
                let block_rect = Rect::new(col_x, screen_y, col_w, h);
                let block_hovered = ui
                    .cursor_pos
                    .is_some_and(|[mx, my]| block_rect.contains(mx, my));
                if paint_block(
                    p,
                    layout,
                    idx,
                    col_x - scroll_x,
                    screen_y,
                    code_theme,
                    &mut preview.images,
                    &mut preview.diagrams,
                    norm_sel,
                    block_hovered,
                    copied_block == Some(idx),
                    block_clip,
                ) {
                    evicted_blocks.push(idx);
                }
                // Subtle horizontal scrollbar indicator under wide scrolled tables.
                if let Some(table_w) = layout.table_scroll_width
                    && table_w > col_w + 1.0
                {
                    let bar_h = p.s(3.0).max(2.0);
                    let bar_y = screen_y + h - bar_h;
                    let ratio = (col_w / table_w).clamp(0.1, 1.0);
                    let thumb_w = (col_w * ratio).max(p.s(24.0));
                    let max_sx = (table_w - col_w).max(1.0);
                    let thumb_x = col_x + (col_w - thumb_w) * (scroll_x / max_sx).clamp(0.0, 1.0);
                    p.rect(
                        Rect::new(thumb_x, bar_y, thumb_w, bar_h),
                        rgba(tokens.text_muted, 0.35),
                        None,
                        bar_h * 0.5,
                        body,
                    );
                }
            }
            h
        } else {
            est_h
        };

        preview.block_spans.push((y, y + height));
        y += height + gap;
    }

    preview.total_height = (y - gap + pad_y).max(0.0);
    preview.scroll_y = preview.scroll_y.clamp(0.0, preview.max_scroll());
    // Bound layout_cache to the active column width and a window around the
    // visible blocks so long documents do not grow heap usage unboundedly.
    if first_near != usize::MAX {
        let lo = first_near.saturating_sub(32);
        let hi = last_near.saturating_add(32);
        preview
            .layout_cache
            .retain(|&(b, w), _| w == col_w_px && b >= lo && b <= hi);
    } else {
        preview.layout_cache.retain(|&(_, w), _| w == col_w_px);
    }
    for idx in evicted_blocks {
        preview.layout_cache.remove(&(idx, col_w_px));
    }
}

/// Fast height estimate for off-screen blocks that have not been laid out yet.
fn estimate_block_height(block: &MdBlock, scale: f32) -> f32 {
    let lines = (block.source_lines.1.saturating_sub(block.source_lines.0) + 1) as f32;
    let line_h = (BASE_FONT_SIZE * LINE_HEIGHT_RATIO * scale).round();
    match &block.kind {
        MdBlockKind::Heading { level, .. } => {
            let size = heading_font_size(*level);
            (size * 1.45 * scale).round()
                + if *level <= 2 {
                    (8.0 * scale).round()
                } else {
                    0.0
                }
        }
        MdBlockKind::Rule => (16.0 * scale).round(),
        MdBlockKind::Image(img) => img
            .height
            .map_or((180.0 * scale).round(), |h| (h * scale).round()),
        MdBlockKind::Mermaid { .. } => (220.0 * scale).round(),
        MdBlockKind::Code { .. } => (lines * line_h + 24.0 * scale).round(),
        MdBlockKind::Table { rows, .. } => {
            ((rows.len() as f32 + 1.0) * (line_h + 12.0 * scale)).round()
        }
        MdBlockKind::Details { .. } => (32.0 * scale).round(),
        _ => (lines * line_h).max(line_h),
    }
}

fn heading_font_size(level: u8) -> f32 {
    match level {
        1 => 26.0,
        2 => 21.0,
        3 => 17.5,
        4 => 15.5,
        5 => 14.0,
        _ => 13.0,
    }
}

struct LayoutCtx<'a> {
    lines: Vec<LayoutLine>,
    decorations: Vec<BlockDecoration>,
    table_scroll_width: Option<f32>,
    details_header_h: Option<f32>,
    code_snippet_key: Option<u64>,
    code_copy: Option<(Rect, Arc<str>)>,
    image_keys: Vec<ImageKey>,
    mermaid_hash: Option<u64>,
    mermaid_toggle: Option<(Rect, bool)>,
    base_dir: Option<&'a Path>,
    remote_images_enabled: bool,
    mermaid_enabled: bool,
    mermaid_show_code: bool,
    mermaid_colors: &'a MermaidThemeColors,
    code_highlights: &'a mut HashMap<u64, Option<Vec<Vec<StyledSpan>>>>,
    pending_snippets: &'a mut Vec<(u64, String, Arc<str>)>,
    images: &'a mut HashMap<ImageKey, ImageSlot>,
    pending_local_images: &'a mut Vec<(ImageKey, PathBuf, u32)>,
    pending_remote_images: &'a mut Vec<(ImageKey, String, u32)>,
    diagrams: &'a mut HashMap<u64, DiagramSlot>,
    pending_diagrams: &'a mut Vec<(u64, Arc<str>, MermaidThemeColors, u32)>,
}

#[allow(clippy::too_many_arguments)]
fn layout_block(
    p: &mut Painter<'_>,
    block: &MdBlock,
    col_w: f32,
    details_open: bool,
    mermaid_show_code: bool,
    base_dir: Option<&Path>,
    config: MarkdownConfig,
    mermaid_colors: &MermaidThemeColors,
    code_highlights: &mut HashMap<u64, Option<Vec<Vec<StyledSpan>>>>,
    pending_snippets: &mut Vec<(u64, String, Arc<str>)>,
    images: &mut HashMap<ImageKey, ImageSlot>,
    pending_local_images: &mut Vec<(ImageKey, PathBuf, u32)>,
    pending_remote_images: &mut Vec<(ImageKey, String, u32)>,
    diagrams: &mut HashMap<u64, DiagramSlot>,
    pending_diagrams: &mut Vec<(u64, Arc<str>, MermaidThemeColors, u32)>,
) -> BlockLayout {
    let mut ctx = LayoutCtx {
        lines: Vec::new(),
        decorations: Vec::new(),
        table_scroll_width: None,
        details_header_h: None,
        code_snippet_key: None,
        code_copy: None,
        image_keys: Vec::new(),
        mermaid_hash: None,
        mermaid_toggle: None,
        base_dir,
        remote_images_enabled: config.remote_images,
        mermaid_enabled: config.mermaid,
        mermaid_show_code,
        mermaid_colors,
        code_highlights,
        pending_snippets,
        images,
        pending_local_images,
        pending_remote_images,
        diagrams,
        pending_diagrams,
    };
    let height = layout_block_into(p, block, 0.0, 0.0, col_w, 0, details_open, &mut ctx);
    BlockLayout {
        height,
        lines: ctx.lines,
        decorations: ctx.decorations,
        table_scroll_width: ctx.table_scroll_width,
        details_header_h: ctx.details_header_h,
        code_snippet_key: ctx.code_snippet_key,
        code_copy: ctx.code_copy,
        image_keys: ctx.image_keys,
        mermaid_hash: ctx.mermaid_hash,
        mermaid_toggle: ctx.mermaid_toggle,
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_block_into(
    p: &mut Painter<'_>,
    block: &MdBlock,
    x_off: f32,
    y_off: f32,
    avail_w: f32,
    list_depth: usize,
    details_open: bool,
    ctx: &mut LayoutCtx<'_>,
) -> f32 {
    match &block.kind {
        MdBlockKind::Heading { level, inlines, .. } => {
            let size = heading_font_size(*level);
            let top_pad = if *level <= 2 { p.s(8.0) } else { p.s(4.0) };
            let mut atoms = Vec::new();
            flatten_inlines(inlines, 700, RunColor::Body, false, false, None, &mut atoms);
            let (mut lines, text_h) = wrap_atoms(p, &atoms, size, avail_w);
            offset_lines(&mut lines, x_off, y_off + top_pad);
            ctx.lines.extend(lines);
            if *level <= 2 {
                let rule_y = y_off + top_pad + text_h + p.s(6.0);
                ctx.decorations.push(BlockDecoration::Rule {
                    x: x_off,
                    y: rule_y,
                    w: avail_w,
                    color: DecorColor::Border,
                });
                top_pad + text_h + p.s(10.0)
            } else {
                top_pad + text_h
            }
        }
        MdBlockKind::Paragraph(inlines) => {
            let mut atoms = Vec::new();
            flatten_inlines(inlines, 400, RunColor::Body, false, false, None, &mut atoms);
            let (mut lines, h) = wrap_atoms(p, &atoms, BASE_FONT_SIZE, avail_w);
            offset_lines(&mut lines, x_off, y_off);
            ctx.lines.extend(lines);
            h
        }
        MdBlockKind::Rule => {
            ctx.decorations.push(BlockDecoration::Rule {
                x: x_off,
                y: y_off + p.s(8.0),
                w: avail_w,
                color: DecorColor::Border,
            });
            p.s(16.0)
        }
        MdBlockKind::Quote(blocks) => {
            let bar_w = p.s(3.0).max(2.0);
            let indent = p.s(16.0);
            let pad_v = p.s(4.0);
            let child_w = (avail_w - indent).max(p.s(80.0));
            let gap = p.s(8.0);
            let mut cy = pad_v;
            for (i, child) in blocks.iter().enumerate() {
                if i > 0 {
                    cy += gap;
                }
                let start_len = ctx.lines.len();
                let ch = layout_block_into(
                    p,
                    child,
                    x_off + indent,
                    y_off + cy,
                    child_w,
                    list_depth,
                    false,
                    ctx,
                );
                for line in &mut ctx.lines[start_len..] {
                    for run in &mut line.runs {
                        if run.color == RunColor::Body {
                            run.color = RunColor::Muted;
                        }
                    }
                }
                cy += ch;
            }
            let total_h = (cy + pad_v).max(p.s(20.0));
            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off,
                w: bar_w,
                h: total_h,
                fill: Some((DecorColor::QuoteBar, 0.75)),
                border: None,
                radius: bar_w * 0.5,
            });
            total_h
        }
        MdBlockKind::Alert { kind, blocks } => {
            let (accent_decor, accent_run, icon) = match kind {
                AlertKind::Note => (DecorColor::Accent, RunColor::Accent, Icon::Info),
                AlertKind::Tip => (DecorColor::Success, RunColor::Success, Icon::Success),
                AlertKind::Important => (DecorColor::Accent, RunColor::Accent, Icon::AlertCircle),
                AlertKind::Warning => (DecorColor::Warning, RunColor::Warning, Icon::Warning),
                AlertKind::Caution => (DecorColor::Error, RunColor::Error, Icon::Error),
            };
            let bar_w = p.s(3.5).max(3.0);
            let pad_x = p.s(14.0);
            let pad_y = p.s(10.0);
            let child_w = (avail_w - pad_x * 2.0 - bar_w).max(p.s(80.0));
            let line_h = (BASE_FONT_SIZE * LINE_HEIGHT_RATIO * p.scale)
                .round()
                .max(14.0);

            // Header row: Lucide icon + bold alert title.
            let icon_str = icon.codepoint().to_string();
            let shaped_icon = p.text(&icon_str, UiFont::Icon, BASE_FONT_SIZE, 400, None);
            let title_str = kind.title().to_owned();
            let shaped_title = p.text(&title_str, UiFont::Sans, BASE_FONT_SIZE, 700, None);
            let icon_x = x_off + bar_w + pad_x;
            let title_x = icon_x + shaped_icon.width + p.s(6.0);
            ctx.lines.push(LayoutLine {
                y: y_off + pad_y,
                height: line_h,
                runs: vec![
                    LayoutRun {
                        x: icon_x,
                        text: String::new(),
                        shaped: shaped_icon,
                        color: accent_run,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    },
                    LayoutRun {
                        x: title_x,
                        text: title_str,
                        shaped: shaped_title,
                        color: accent_run,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    },
                ],
            });

            let mut cy = pad_y + line_h + p.s(6.0);
            let gap = p.s(6.0);
            for (i, child) in blocks.iter().enumerate() {
                if i > 0 {
                    cy += gap;
                }
                cy += layout_block_into(
                    p,
                    child,
                    x_off + bar_w + pad_x,
                    y_off + cy,
                    child_w,
                    list_depth,
                    false,
                    ctx,
                );
            }
            let total_h = (cy + pad_y).max(line_h + pad_y * 2.0);
            let radius = p.s(radius_sm());
            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off,
                w: avail_w,
                h: total_h,
                fill: Some((accent_decor, 0.09)),
                border: Some((accent_decor, 0.30)),
                radius,
            });
            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off,
                w: bar_w,
                h: total_h,
                fill: Some((accent_decor, 0.95)),
                border: None,
                radius: bar_w * 0.5,
            });
            total_h
        }
        MdBlockKind::Code { lang, text } => {
            let key = snippet_key(lang.as_deref(), text);
            ctx.code_snippet_key = Some(key);
            let highlighted = match ctx.code_highlights.get(&key) {
                Some(Some(lines)) => Some(lines.clone()),
                Some(None) => None,
                None => {
                    if let Some(l) = lang.as_ref().filter(|s| !s.is_empty()) {
                        ctx.code_highlights.insert(key, None);
                        ctx.pending_snippets
                            .push((key, l.clone(), Arc::clone(text)));
                    }
                    None
                }
            };

            let pad_x = p.s(12.0);
            let pad_y = p.s(10.0);
            let header_h = p.s(26.0);
            let font_size = (BASE_FONT_SIZE - 1.5).max(11.5);
            let line_h = (font_size * 1.48 * p.scale).round().max(14.0);
            let radius = p.s(radius_sm());

            // Header bar with language label on the left and hover «Copy» button on the right.
            let label = lang.as_deref().unwrap_or("text");
            let shaped_lang = p.text(label, UiFont::Mono, CAPTION.size, 500, None);
            ctx.lines.push(LayoutLine {
                y: y_off,
                height: header_h,
                runs: vec![LayoutRun {
                    x: x_off + pad_x,
                    text: label.to_owned(),
                    shaped: shaped_lang,
                    color: RunColor::Muted,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: None,
                }],
            });

            let btn_w = p.s(54.0);
            let btn_h = p.s(20.0);
            let btn_rect = Rect::new(
                x_off + avail_w - btn_w - p.s(6.0),
                y_off + ((header_h - btn_h) * 0.5).floor(),
                btn_w,
                btn_h,
            );
            ctx.code_copy = Some((btn_rect, Arc::clone(text)));

            ctx.decorations.push(BlockDecoration::Rule {
                x: x_off,
                y: y_off + header_h,
                w: avail_w,
                color: DecorColor::Border,
            });

            let mut cy = header_h + pad_y;
            let mut max_line_w = 0.0f32;
            let code_lines: Vec<&str> = if text.is_empty() {
                vec![""]
            } else {
                text.lines().collect()
            };
            for (li, raw_line) in code_lines.iter().enumerate() {
                let spans = highlighted
                    .as_ref()
                    .and_then(|v| v.get(li))
                    .map_or(&[][..], Vec::as_slice);
                let mut runs = Vec::new();
                let mut cx = x_off + pad_x;
                for (seg, color, bold) in slice_highlighted_line(raw_line, spans) {
                    if seg.is_empty() {
                        continue;
                    }
                    let weight = if bold { 700 } else { 400 };
                    let shaped = p.text(seg, UiFont::Mono, font_size, weight, None);
                    let w = shaped.width;
                    runs.push(LayoutRun {
                        x: cx,
                        text: seg.to_owned(),
                        shaped,
                        color: RunColor::Syntax(color),
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    });
                    cx += w;
                }
                max_line_w = max_line_w.max((cx - x_off) + pad_x);
                ctx.lines.push(LayoutLine {
                    y: y_off + cy,
                    height: line_h,
                    runs,
                });
                cy += line_h;
            }
            let total_h = cy + pad_y;
            if max_line_w > avail_w + 1.0 {
                ctx.table_scroll_width = Some(max_line_w);
            }
            ctx.decorations.insert(
                0,
                BlockDecoration::Rect {
                    x: x_off,
                    y: y_off,
                    w: avail_w.max(max_line_w),
                    h: total_h,
                    fill: Some((DecorColor::CodeBg, 1.0)),
                    border: Some((DecorColor::Border, 0.7)),
                    radius,
                },
            );
            total_h
        }
        MdBlockKind::List { ordered, items } => {
            let indent = p.s(24.0);
            let child_w = (avail_w - indent).max(p.s(80.0));
            let item_gap = p.s(4.0);
            let line_h = (BASE_FONT_SIZE * LINE_HEIGHT_RATIO * p.scale)
                .round()
                .max(12.0);
            let mut cy = 0.0f32;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    cy += item_gap;
                }
                let marker_y = y_off + cy;
                if let Some(checked) = item.task {
                    let sz = p.s(13.0).max(10.0);
                    ctx.decorations.push(BlockDecoration::Checkbox {
                        x: x_off + p.s(4.0),
                        y: marker_y + ((line_h - sz) * 0.5).floor(),
                        size: sz,
                        checked,
                    });
                } else if let Some(start) = ordered {
                    let num = format!("{}.", start + i as u64);
                    let shaped = p.text(&num, UiFont::Sans, BASE_FONT_SIZE, 500, None);
                    let mx = (x_off + indent - p.s(6.0) - shaped.width).max(x_off);
                    ctx.lines.push(LayoutLine {
                        y: marker_y,
                        height: line_h,
                        runs: vec![LayoutRun {
                            x: mx,
                            text: num,
                            shaped,
                            color: RunColor::Muted,
                            underline: false,
                            strike: false,
                            code_bg: false,
                            href: None,
                        }],
                    });
                } else {
                    let sz = p.s(5.0).max(4.0);
                    ctx.decorations.push(BlockDecoration::Bullet {
                        x: x_off + p.s(8.0),
                        y: marker_y + ((line_h - sz) * 0.5).floor(),
                        size: sz,
                        filled: list_depth == 0,
                    });
                }

                let mut item_h = 0.0f32;
                for (bi, child) in item.blocks.iter().enumerate() {
                    if bi > 0 {
                        item_h += item_gap;
                    }
                    let ch = layout_block_into(
                        p,
                        child,
                        x_off + indent,
                        y_off + cy + item_h,
                        child_w,
                        list_depth + 1,
                        false,
                        ctx,
                    );
                    item_h += ch;
                }
                cy += item_h.max(line_h);
            }
            cy
        }
        MdBlockKind::Table { align, head, rows } => layout_table(
            p,
            x_off,
            y_off,
            avail_w,
            align,
            head,
            rows,
            &mut ctx.lines,
            &mut ctx.decorations,
            &mut ctx.table_scroll_width,
        ),
        MdBlockKind::FootnoteDef { label, blocks } => {
            let mut cy = p.s(6.0);
            ctx.decorations.push(BlockDecoration::Rule {
                x: x_off,
                y: y_off,
                w: (avail_w * 0.35).min(p.s(180.0)),
                color: DecorColor::Border,
            });
            let prefix = format!("[{label}] ");
            let shaped_prefix = p.text(&prefix, UiFont::Sans, CAPTION.size + 1.0, 600, None);
            let indent = shaped_prefix.width + p.s(4.0);
            let line_h = ((CAPTION.size + 1.0) * LINE_HEIGHT_RATIO * p.scale)
                .round()
                .max(12.0);
            ctx.lines.push(LayoutLine {
                y: y_off + cy,
                height: line_h,
                runs: vec![LayoutRun {
                    x: x_off,
                    text: prefix,
                    shaped: shaped_prefix,
                    color: RunColor::Accent,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: Some(format!("#fnref-{label}")),
                }],
            });
            let child_w = (avail_w - indent).max(p.s(80.0));
            for (i, child) in blocks.iter().enumerate() {
                if i > 0 {
                    cy += p.s(4.0);
                }
                cy += layout_block_into(
                    p,
                    child,
                    x_off + indent,
                    y_off + cy,
                    child_w,
                    list_depth,
                    false,
                    ctx,
                );
            }
            let back = " ↩".to_owned();
            let shaped_back = p.text(&back, UiFont::Sans, CAPTION.size + 1.0, 500, None);
            if let Some(last_line) = ctx.lines.last_mut() {
                let bx = last_line
                    .runs
                    .last()
                    .map_or(x_off + indent, |r| r.x + r.shaped.width);
                last_line.runs.push(LayoutRun {
                    x: bx,
                    text: back,
                    shaped: shaped_back,
                    color: RunColor::Accent,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: Some(format!("#fnref-{label}")),
                });
            }
            cy.max(line_h)
        }
        MdBlockKind::Details { summary, blocks } => {
            let pad_x = p.s(10.0);
            let pad_y = p.s(6.0);
            let radius = p.s(radius_sm());
            let arrow = if details_open { "▾ " } else { "▸ " };
            let mut atoms = vec![InlineAtom {
                text: arrow.to_owned(),
                font: UiFont::Sans,
                weight: 700,
                color: RunColor::Muted,
                underline: false,
                strike: false,
                code_bg: false,
                href: None,
                line_break: false,
            }];
            flatten_inlines(summary, 600, RunColor::Body, false, false, None, &mut atoms);
            let (mut sum_lines, sum_h) = wrap_atoms(
                p,
                &atoms,
                BASE_FONT_SIZE,
                (avail_w - pad_x * 2.0).max(p.s(60.0)),
            );
            let header_h = sum_h + pad_y * 2.0;
            ctx.details_header_h = Some(header_h);

            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off,
                w: avail_w,
                h: header_h,
                fill: Some((DecorColor::Surface, 0.75)),
                border: Some((DecorColor::Border, 0.7)),
                radius,
            });
            offset_lines(&mut sum_lines, x_off + pad_x, y_off + pad_y);
            ctx.lines.extend(sum_lines);

            if !details_open {
                return header_h;
            }
            let body_pad = p.s(12.0);
            let gap = p.s(8.0);
            let child_w = (avail_w - body_pad * 2.0).max(p.s(80.0));
            let mut cy = header_h + p.s(8.0);
            for (i, child) in blocks.iter().enumerate() {
                if i > 0 {
                    cy += gap;
                }
                cy += layout_block_into(
                    p,
                    child,
                    x_off + body_pad,
                    y_off + cy,
                    child_w,
                    list_depth,
                    false,
                    ctx,
                );
            }
            let total_h = cy + p.s(6.0);
            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off + header_h,
                w: avail_w,
                h: (total_h - header_h).max(0.0),
                fill: Some((DecorColor::Surface, 0.3)),
                border: Some((DecorColor::Border, 0.45)),
                radius,
            });
            total_h
        }
        MdBlockKind::Html(raw) => {
            let pad_x = p.s(10.0);
            let pad_y = p.s(6.0);
            let font_size = (BASE_FONT_SIZE * 0.85).max(11.0);
            let line_h = (font_size * 1.4 * p.scale).round().max(12.0);
            let inner_w = (avail_w - pad_x * 2.0).max(p.s(60.0));
            let mut cy = pad_y;
            for raw_line in raw.lines() {
                let shaped = p.text(raw_line, UiFont::Mono, font_size, 400, Some(inner_w));
                ctx.lines.push(LayoutLine {
                    y: y_off + cy,
                    height: line_h,
                    runs: vec![LayoutRun {
                        x: x_off + pad_x,
                        text: raw_line.to_owned(),
                        shaped,
                        color: RunColor::Muted,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    }],
                });
                cy += line_h;
            }
            let total_h = (cy + pad_y).max(line_h + pad_y * 2.0);
            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off,
                w: avail_w,
                h: total_h,
                fill: Some((DecorColor::Surface, 0.4)),
                border: Some((DecorColor::Border, 0.4)),
                radius: p.s(radius_sm()),
            });
            total_h
        }
        MdBlockKind::Mermaid { source } => {
            layout_mermaid_block(p, source, x_off, y_off, avail_w, ctx)
        }
        MdBlockKind::Image(img) => layout_image_block(p, img, x_off, y_off, avail_w, ctx),
    }
}

fn layout_mermaid_block(
    p: &mut Painter<'_>,
    source: &Arc<str>,
    x_off: f32,
    y_off: f32,
    avail_w: f32,
    ctx: &mut LayoutCtx<'_>,
) -> f32 {
    if !ctx.mermaid_enabled || ctx.mermaid_show_code {
        let code_block = MdBlock {
            kind: MdBlockKind::Code {
                lang: Some("mermaid".to_owned()),
                text: Arc::clone(source),
            },
            source_lines: (0, 0),
        };
        let h = layout_block_into(p, &code_block, x_off, y_off, avail_w, 0, false, ctx);
        if ctx.mermaid_enabled {
            let header_h = p.s(26.0);
            let btn_w = p.s(64.0);
            let btn_h = p.s(20.0);
            let btn_rect = Rect::new(
                x_off + avail_w - btn_w - p.s(66.0),
                y_off + ((header_h - btn_h) * 0.5).floor(),
                btn_w,
                btn_h,
            );
            ctx.mermaid_toggle = Some((btn_rect, true));
        }
        return h;
    }

    let hash = diagram_hash(source, ctx.mermaid_colors);
    ctx.mermaid_hash = Some(hash);

    if let std::collections::hash_map::Entry::Vacant(e) = ctx.diagrams.entry(hash) {
        let max_side = (avail_w.max(640.0) * 2.0).round() as u32;
        e.insert(DiagramSlot::Pending);
        ctx.pending_diagrams.push((
            hash,
            Arc::clone(source),
            ctx.mermaid_colors.clone(),
            max_side,
        ));
    }

    match ctx.diagrams.get(&hash).cloned() {
        Some(DiagramSlot::Failed(err)) => {
            let code_block = MdBlock {
                kind: MdBlockKind::Code {
                    lang: Some("mermaid".to_owned()),
                    text: Arc::clone(source),
                },
                source_lines: (0, 0),
            };
            let code_h = layout_block_into(p, &code_block, x_off, y_off, avail_w, 0, false, ctx);
            let err_msg = format!("Mermaid: {err}");
            let err_h = layout_muted_line(
                p,
                x_off + p.s(4.0),
                y_off + code_h + p.s(4.0),
                avail_w - p.s(8.0),
                &err_msg,
                &mut ctx.lines,
            );
            code_h + p.s(4.0) + err_h
        }
        Some(DiagramSlot::Decoded { image, .. }) => layout_mermaid_ready(
            p,
            hash,
            image.width,
            image.height,
            x_off,
            y_off,
            avail_w,
            ctx,
        ),
        Some(DiagramSlot::Ready { width, height, .. }) => {
            layout_mermaid_ready(p, hash, width, height, x_off, y_off, avail_w, ctx)
        }
        Some(DiagramSlot::Pending) | None => {
            let header_h = p.s(26.0);
            let pad_x = p.s(12.0);
            let pad_y = p.s(10.0);
            let radius = p.s(radius_sm());
            let shaped_lbl = p.text("mermaid", UiFont::Mono, CAPTION.size, 500, None);
            ctx.lines.push(LayoutLine {
                y: y_off,
                height: header_h,
                runs: vec![LayoutRun {
                    x: x_off + pad_x,
                    text: "mermaid".to_owned(),
                    shaped: shaped_lbl,
                    color: RunColor::Muted,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: None,
                }],
            });
            let btn_w = p.s(48.0);
            let btn_h = p.s(20.0);
            ctx.mermaid_toggle = Some((
                Rect::new(
                    x_off + avail_w - btn_w - p.s(6.0),
                    y_off + ((header_h - btn_h) * 0.5).floor(),
                    btn_w,
                    btn_h,
                ),
                false,
            ));
            let msg_h = layout_muted_line(
                p,
                x_off + pad_x,
                y_off + header_h + pad_y,
                avail_w - pad_x * 2.0,
                "Rendering Mermaid diagram…",
                &mut ctx.lines,
            );
            let total_h = header_h + msg_h + pad_y * 2.0;
            ctx.decorations.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off,
                w: avail_w,
                h: total_h,
                fill: Some((DecorColor::Surface, 0.45)),
                border: Some((DecorColor::Border, 0.7)),
                radius,
            });
            total_h
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_mermaid_ready(
    p: &mut Painter<'_>,
    hash: u64,
    natural_w: u32,
    natural_h: u32,
    x_off: f32,
    y_off: f32,
    avail_w: f32,
    ctx: &mut LayoutCtx<'_>,
) -> f32 {
    let header_h = p.s(26.0);
    let pad_x = p.s(12.0);
    let pad_y = p.s(12.0);
    let radius = p.s(radius_sm());
    let inner_w = (avail_w - pad_x * 2.0).max(64.0);

    let mut w = ((natural_w.max(1) as f32) * 0.5 * p.scale).round();
    let mut h = ((natural_h.max(1) as f32) * 0.5 * p.scale).round();
    if w > inner_w {
        let ratio = inner_w / w;
        w = inner_w.floor();
        h = (h * ratio).round().max(1.0);
    }

    let shaped_lbl = p.text("mermaid", UiFont::Mono, CAPTION.size, 500, None);
    ctx.lines.push(LayoutLine {
        y: y_off,
        height: header_h,
        runs: vec![LayoutRun {
            x: x_off + pad_x,
            text: "mermaid".to_owned(),
            shaped: shaped_lbl,
            color: RunColor::Muted,
            underline: false,
            strike: false,
            code_bg: false,
            href: None,
        }],
    });
    let btn_w = p.s(48.0);
    let btn_h = p.s(20.0);
    ctx.mermaid_toggle = Some((
        Rect::new(
            x_off + avail_w - btn_w - p.s(6.0),
            y_off + ((header_h - btn_h) * 0.5).floor(),
            btn_w,
            btn_h,
        ),
        false,
    ));

    let total_h = header_h + h + pad_y * 2.0;
    ctx.decorations.push(BlockDecoration::Rect {
        x: x_off,
        y: y_off,
        w: avail_w,
        h: total_h,
        fill: Some((DecorColor::Surface, 0.35)),
        border: Some((DecorColor::Border, 0.7)),
        radius,
    });
    ctx.decorations.push(BlockDecoration::Rule {
        x: x_off,
        y: y_off + header_h,
        w: avail_w,
        color: DecorColor::Border,
    });
    let dx = x_off + pad_x + ((inner_w - w) * 0.5).max(0.0).floor();
    ctx.decorations.push(BlockDecoration::Diagram {
        hash,
        x: dx,
        y: y_off + header_h + pad_y,
        w,
        h,
    });
    total_h
}

/// Resolves an [`ImageSrc`] against the Markdown file's directory into a stable [`ImageKey`].
fn resolve_image_key(src: &ImageSrc, base_dir: Option<&Path>) -> ImageKey {
    match src {
        ImageSrc::Remote(url) => ImageKey::Remote(url.clone()),
        ImageSrc::Local(rel) => {
            let decoded = rel.to_string_lossy().replace("%20", " ");
            let p = Path::new(&decoded);
            let full = if p.is_absolute() {
                p.to_path_buf()
            } else if let Some(dir) = base_dir {
                dir.join(p)
            } else {
                p.to_path_buf()
            };
            ImageKey::Local(normalize_path(&full))
        }
    }
}

/// Computes `(display_w, display_h)` in physical pixels for an image given its
/// natural pixel size, optional HTML `width`/`height` hints, column width, and UI scale.
pub fn compute_image_display_size(
    img: &ImageRef,
    natural_w: u32,
    natural_h: u32,
    avail_w: f32,
    scale: f32,
) -> (f32, f32) {
    let nw = (natural_w.max(1) as f32) * scale.clamp(1.0, 2.0);
    let nh = (natural_h.max(1) as f32) * scale.clamp(1.0, 2.0);
    let aspect = (natural_w.max(1) as f32) / (natural_h.max(1) as f32);
    let (mut w, mut h) = match (img.width, img.height) {
        (Some(ew), Some(eh)) => ((ew * scale).round(), (eh * scale).round()),
        (Some(ew), None) => {
            let w = (ew * scale).round();
            (w, (w / aspect).round().max(1.0))
        }
        (None, Some(eh)) => {
            let h = (eh * scale).round();
            ((h * aspect).round().max(1.0), h)
        }
        (None, None) => (nw.round(), nh.round()),
    };
    if w > avail_w && avail_w > 0.0 {
        let ratio = avail_w / w;
        w = avail_w.floor();
        h = (h * ratio).round().max(1.0);
    }
    (w.max(1.0), h.max(1.0))
}

fn layout_image_block(
    p: &mut Painter<'_>,
    img: &ImageRef,
    x_off: f32,
    y_off: f32,
    avail_w: f32,
    ctx: &mut LayoutCtx<'_>,
) -> f32 {
    let key = resolve_image_key(&img.src, ctx.base_dir);
    // When `markdown.remote_images` is false, remote images render as clickable
    // links with their alt text and make zero network requests (SPEC 24).
    if let ImageKey::Remote(url) = &key
        && !ctx.remote_images_enabled
    {
        let label = if img.alt.is_empty() {
            url.clone()
        } else {
            img.alt.clone()
        };
        let atoms = vec![InlineAtom {
            text: label,
            font: UiFont::Sans,
            weight: 400,
            color: RunColor::Accent,
            underline: true,
            strike: false,
            code_bg: false,
            href: Some(url.clone()),
            line_break: false,
        }];
        let (mut lines, h) = wrap_atoms(p, &atoms, BASE_FONT_SIZE, avail_w);
        offset_lines(&mut lines, x_off, y_off);
        ctx.lines.extend(lines);
        return h;
    }

    ctx.image_keys.push(key.clone());

    if !ctx.images.contains_key(&key) {
        let max_side = (avail_w.max(512.0) * 2.0).round() as u32;
        match &key {
            ImageKey::Local(path) => {
                ctx.images.insert(key.clone(), ImageSlot::Pending);
                ctx.pending_local_images
                    .push((key.clone(), path.clone(), max_side));
            }
            ImageKey::Remote(url) => {
                ctx.images.insert(key.clone(), ImageSlot::Pending);
                ctx.pending_remote_images
                    .push((key.clone(), url.clone(), max_side));
            }
        }
    }

    match ctx.images.get(&key).cloned() {
        Some(ImageSlot::Decoded { image, .. }) => {
            let (w, h) =
                compute_image_display_size(img, image.width, image.height, avail_w, p.scale);
            let x = if img.center {
                x_off + ((avail_w - w) * 0.5).max(0.0).floor()
            } else {
                x_off
            };
            ctx.decorations.push(BlockDecoration::Image {
                key,
                x,
                y: y_off,
                w,
                h,
            });
            h
        }
        Some(ImageSlot::Ready { width, height, .. }) => {
            let (w, h) = compute_image_display_size(img, width, height, avail_w, p.scale);
            let x = if img.center {
                x_off + ((avail_w - w) * 0.5).max(0.0).floor()
            } else {
                x_off
            };
            ctx.decorations.push(BlockDecoration::Image {
                key,
                x,
                y: y_off,
                w,
                h,
            });
            h
        }
        Some(ImageSlot::Failed(_)) => {
            // Broken image fallback: warning icon + alt text (or source path/URL).
            let label = if !img.alt.is_empty() {
                img.alt.clone()
            } else {
                match &img.src {
                    ImageSrc::Local(lp) => lp.display().to_string(),
                    ImageSrc::Remote(u) => u.clone(),
                }
            };
            let pad_x = p.s(10.0);
            let pad_y = p.s(6.0);
            let line_h = (CAPTION.size * 1.5 * p.scale).round().max(16.0);
            let icon_str = Icon::Warning.codepoint().to_string();
            let shaped_icon = p.text(&icon_str, UiFont::Icon, CAPTION.size + 1.0, 400, None);
            let shaped_text = p.text(
                &label,
                UiFont::Sans,
                CAPTION.size + 1.0,
                400,
                Some((avail_w - pad_x * 2.0 - shaped_icon.width - p.s(6.0)).max(40.0)),
            );
            let box_w =
                (shaped_icon.width + p.s(6.0) + shaped_text.width + pad_x * 2.0).min(avail_w);
            let box_h = line_h + pad_y * 2.0;
            let bx = if img.center {
                x_off + ((avail_w - box_w) * 0.5).max(0.0).floor()
            } else {
                x_off
            };
            ctx.decorations.push(BlockDecoration::Rect {
                x: bx,
                y: y_off,
                w: box_w,
                h: box_h,
                fill: Some((DecorColor::Surface, 0.55)),
                border: Some((DecorColor::Border, 0.7)),
                radius: p.s(radius_sm()),
            });
            ctx.lines.push(LayoutLine {
                y: y_off + pad_y,
                height: line_h,
                runs: vec![
                    LayoutRun {
                        x: bx + pad_x,
                        text: String::new(),
                        shaped: shaped_icon,
                        color: RunColor::Warning,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    },
                    LayoutRun {
                        x: bx + pad_x + p.s(18.0),
                        text: label,
                        shaped: shaped_text,
                        color: RunColor::Muted,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    },
                ],
            });
            box_h
        }
        Some(ImageSlot::Pending) | None => {
            // Reserve explicit width/height if given, else a compact 1-line placeholder.
            let label = if img.alt.is_empty() {
                "Loading image…".to_owned()
            } else {
                img.alt.clone()
            };
            if let (Some(ew), Some(eh)) = (img.width, img.height) {
                let w = (ew * p.scale).round().min(avail_w).max(24.0);
                let h = (eh * p.scale).round().max(24.0);
                let bx = if img.center {
                    x_off + ((avail_w - w) * 0.5).max(0.0).floor()
                } else {
                    x_off
                };
                ctx.decorations.push(BlockDecoration::Rect {
                    x: bx,
                    y: y_off,
                    w,
                    h,
                    fill: Some((DecorColor::Surface, 0.45)),
                    border: Some((DecorColor::Border, 0.5)),
                    radius: p.s(radius_sm()),
                });
                let shaped = p.text(
                    &label,
                    UiFont::Sans,
                    CAPTION.size,
                    400,
                    Some((w - p.s(8.0)).max(16.0)),
                );
                let tx = bx + ((w - shaped.width) * 0.5).max(p.s(4.0)).floor();
                let line_h = shaped.height.max(14.0);
                ctx.lines.push(LayoutLine {
                    y: y_off + ((h - line_h) * 0.5).max(0.0).floor(),
                    height: line_h,
                    runs: vec![LayoutRun {
                        x: tx,
                        text: label,
                        shaped,
                        color: RunColor::Muted,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    }],
                });
                h
            } else {
                layout_muted_line(p, x_off, y_off, avail_w, &label, &mut ctx.lines)
            }
        }
    }
}

/// Splits a code line into `(slice, SyntaxColor, bold)` segments from sorted
/// [`StyledSpan`]s, filling gaps with `SyntaxColor::Plain`.
fn slice_highlighted_line<'a>(
    line: &'a str,
    spans: &[StyledSpan],
) -> Vec<(&'a str, SyntaxColor, bool)> {
    let mut out = Vec::new();
    let len = line.len();
    let mut pos = 0usize;
    for span in spans {
        let s = (span.byte_start as usize).min(len);
        let e = (span.byte_end as usize).min(len);
        if s > pos && line.is_char_boundary(pos) && line.is_char_boundary(s) {
            out.push((&line[pos..s], SyntaxColor::Plain, false));
        }
        if e > s && line.is_char_boundary(s) && line.is_char_boundary(e) {
            out.push((&line[s..e], span.color, span.bold));
            pos = e;
        }
    }
    if pos < len && line.is_char_boundary(pos) {
        out.push((&line[pos..], SyntaxColor::Plain, false));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn layout_table(
    p: &mut Painter<'_>,
    x_off: f32,
    y_off: f32,
    avail_w: f32,
    align: &[Align],
    head: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    out_lines: &mut Vec<LayoutLine>,
    out_decor: &mut Vec<BlockDecoration>,
    out_table_w: &mut Option<f32>,
) -> f32 {
    let col_count = head.len().max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 {
        return 0.0;
    }

    let cell_pad_x = p.s(10.0);
    let cell_pad_y = p.s(6.0);
    let min_col_w = p.s(72.0);
    let max_col_w = p.s(320.0);
    let font_size = (BASE_FONT_SIZE - 0.5).max(12.0);

    // Estimate natural width per column.
    let mut col_widths = vec![min_col_w; col_count];
    for (ci, cell) in head.iter().enumerate() {
        let w = measure_inlines_width(p, cell, font_size, 700) + cell_pad_x * 2.0;
        col_widths[ci] = col_widths[ci].max(w).min(max_col_w);
    }
    for row in rows {
        for (ci, cell) in row.iter().enumerate().take(col_count) {
            let w = measure_inlines_width(p, cell, font_size, 400) + cell_pad_x * 2.0;
            col_widths[ci] = col_widths[ci].max(w).min(max_col_w);
        }
    }

    let total_w: f32 = col_widths.iter().sum();
    let table_w = if total_w < avail_w {
        // Keep natural table width (capped to avail_w) without over-stretching tiny tables.
        total_w
    } else {
        *out_table_w = Some(total_w);
        total_w
    };

    let mut cy = 0.0f32;
    let all_rows = std::iter::once((true, head)).chain(rows.iter().map(|r| (false, r.as_slice())));

    for (row_idx, (is_head, cells)) in all_rows.enumerate() {
        let mut cell_layouts: Vec<(Vec<LayoutLine>, f32)> = Vec::with_capacity(col_count);
        let mut row_h = (font_size * LINE_HEIGHT_RATIO * p.scale).round() + cell_pad_y * 2.0;
        for (ci, &col_w) in col_widths.iter().enumerate().take(col_count) {
            let cw = (col_w - cell_pad_x * 2.0).max(p.s(32.0));
            let cell = cells.get(ci).map_or(&[][..], Vec::as_slice);
            let mut atoms = Vec::new();
            flatten_inlines(
                cell,
                if is_head { 700 } else { 400 },
                RunColor::Body,
                false,
                false,
                None,
                &mut atoms,
            );
            let (lines, h) = wrap_atoms(p, &atoms, font_size, cw);
            row_h = row_h.max(h + cell_pad_y * 2.0);
            cell_layouts.push((lines, cw));
        }

        if is_head {
            out_decor.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off + cy,
                w: table_w,
                h: row_h,
                fill: Some((DecorColor::SurfaceElevated, 0.85)),
                border: None,
                radius: 0.0,
            });
        } else if row_idx % 2 == 0 {
            out_decor.push(BlockDecoration::Rect {
                x: x_off,
                y: y_off + cy,
                w: table_w,
                h: row_h,
                fill: Some((DecorColor::Surface, 0.35)),
                border: None,
                radius: 0.0,
            });
        }

        let mut cx = x_off;
        for (ci, (mut lines, inner_w)) in cell_layouts.into_iter().enumerate() {
            let col_align = align.get(ci).copied().unwrap_or(Align::None);
            for line in &mut lines {
                let line_w = line.runs.last().map_or(0.0, |r| r.x + r.shaped.width);
                let align_shift = match col_align {
                    Align::Center => ((inner_w - line_w) * 0.5).max(0.0).floor(),
                    Align::Right => (inner_w - line_w).max(0.0).floor(),
                    Align::Left | Align::None => 0.0,
                };
                line.y += y_off + cy + cell_pad_y;
                for run in &mut line.runs {
                    run.x += cx + cell_pad_x + align_shift;
                }
            }
            out_lines.extend(lines);
            cx += col_widths[ci];
        }

        // Row bottom hairline.
        out_decor.push(BlockDecoration::Rule {
            x: x_off,
            y: y_off + cy + row_h,
            w: table_w,
            color: DecorColor::Border,
        });
        cy += row_h;
    }

    // Outer table border.
    out_decor.push(BlockDecoration::Rect {
        x: x_off,
        y: y_off,
        w: table_w,
        h: cy,
        fill: None,
        border: Some((DecorColor::Border, 0.7)),
        radius: p.s(radius_sm()),
    });

    if out_table_w.is_some() {
        cy + p.s(6.0)
    } else {
        cy
    }
}

fn measure_inlines_width(p: &mut Painter<'_>, inlines: &[Inline], size: f32, weight: u16) -> f32 {
    let text = crate::markdown::parse::plain_text(inlines);
    if text.is_empty() {
        return 0.0;
    }
    p.text(&text, UiFont::Sans, size, weight, None).width
}

fn layout_muted_line(
    p: &mut Painter<'_>,
    x_off: f32,
    y_off: f32,
    avail_w: f32,
    text: &str,
    out_lines: &mut Vec<LayoutLine>,
) -> f32 {
    let atoms = vec![InlineAtom {
        text: text.to_owned(),
        font: UiFont::Sans,
        weight: 400,
        color: RunColor::Muted,
        underline: false,
        strike: false,
        code_bg: false,
        href: None,
        line_break: false,
    }];
    let (mut lines, h) = wrap_atoms(p, &atoms, CAPTION.size + 1.0, avail_w);
    offset_lines(&mut lines, x_off, y_off);
    out_lines.extend(lines);
    h
}

fn offset_lines(lines: &mut [LayoutLine], dx: f32, dy: f32) {
    for line in lines {
        line.y += dy;
        for run in &mut line.runs {
            run.x += dx;
        }
    }
}

fn flatten_inlines(
    inlines: &[Inline],
    weight: u16,
    color: RunColor,
    underline: bool,
    strike: bool,
    href: Option<&str>,
    out: &mut Vec<InlineAtom>,
) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                for piece in split_wrappable(text) {
                    out.push(InlineAtom {
                        text: piece.to_owned(),
                        font: UiFont::Sans,
                        weight,
                        color,
                        underline,
                        strike,
                        code_bg: false,
                        href: href.map(str::to_owned),
                        line_break: false,
                    });
                }
            }
            Inline::Strong(children) => {
                flatten_inlines(children, 700, color, underline, strike, href, out);
            }
            Inline::Emphasis(children) => {
                let em_weight = if weight >= 700 { 700 } else { 500 };
                flatten_inlines(children, em_weight, color, underline, strike, href, out);
            }
            Inline::Strike(children) => {
                flatten_inlines(
                    children,
                    weight,
                    RunColor::Muted,
                    underline,
                    true,
                    href,
                    out,
                );
            }
            Inline::Code(code) => {
                out.push(InlineAtom {
                    text: code.clone(),
                    font: UiFont::Mono,
                    weight: 400,
                    color: RunColor::Code,
                    underline: false,
                    strike,
                    code_bg: true,
                    href: href.map(str::to_owned),
                    line_break: false,
                });
            }
            Inline::Link {
                href: link_href,
                children,
            } => {
                flatten_inlines(
                    children,
                    weight,
                    RunColor::Accent,
                    true,
                    strike,
                    Some(link_href.as_str()),
                    out,
                );
            }
            Inline::Image(img) => {
                let alt = if img.alt.is_empty() {
                    "[image]".to_owned()
                } else {
                    format!("[{}]", img.alt)
                };
                out.push(InlineAtom {
                    text: alt,
                    font: UiFont::Sans,
                    weight: 400,
                    color: RunColor::Muted,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: href.map(str::to_owned),
                    line_break: false,
                });
            }
            Inline::FootnoteRef(label) => {
                out.push(InlineAtom {
                    text: format!("[{label}]"),
                    font: UiFont::Sans,
                    weight: 600,
                    color: RunColor::Accent,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: Some(format!("#fn-{label}")),
                    line_break: false,
                });
            }
            Inline::LineBreak => {
                out.push(InlineAtom {
                    text: String::new(),
                    font: UiFont::Sans,
                    weight,
                    color,
                    underline: false,
                    strike: false,
                    code_bg: false,
                    href: None,
                    line_break: true,
                });
            }
        }
    }
}

fn split_wrappable(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            parts.push(&text[start..i]);
            start = i;
        } else {
            i += 1;
        }
    }
    if start < text.len() {
        parts.push(&text[start..]);
    }
    parts
}

fn wrap_atoms(
    p: &mut Painter<'_>,
    atoms: &[InlineAtom],
    font_size: f32,
    max_w: f32,
) -> (Vec<LayoutLine>, f32) {
    let line_h = (font_size * LINE_HEIGHT_RATIO * p.scale).round().max(12.0);
    let code_pad_x = p.s(4.0);
    let mut lines = Vec::new();
    let mut cur_runs = Vec::new();
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;

    for atom in atoms {
        if atom.line_break {
            lines.push(LayoutLine {
                y: cur_y,
                height: line_h,
                runs: std::mem::take(&mut cur_runs),
            });
            cur_x = 0.0;
            cur_y += line_h;
            continue;
        }
        if atom.text.is_empty() {
            continue;
        }
        let atom_size = if atom.code_bg {
            (font_size * 0.9).max(11.0)
        } else {
            font_size
        };
        let shaped = p.text(&atom.text, atom.font, atom_size, atom.weight, None);
        let extra = if atom.code_bg { code_pad_x * 2.0 } else { 0.0 };
        let run_w = shaped.width + extra;

        if cur_x > 0.0 && cur_x + run_w > max_w {
            lines.push(LayoutLine {
                y: cur_y,
                height: line_h,
                runs: std::mem::take(&mut cur_runs),
            });
            cur_x = 0.0;
            cur_y += line_h;
            if atom.text.trim().is_empty() {
                continue;
            }
        }

        let draw_x = if atom.code_bg {
            cur_x + code_pad_x
        } else {
            cur_x
        };
        cur_runs.push(LayoutRun {
            x: draw_x,
            text: atom.text.clone(),
            shaped,
            color: atom.color,
            underline: atom.underline,
            strike: atom.strike,
            code_bg: atom.code_bg,
            href: atom.href.clone(),
        });
        cur_x += run_w;
    }

    if !cur_runs.is_empty() || lines.is_empty() {
        lines.push(LayoutLine {
            y: cur_y,
            height: line_h,
            runs: cur_runs,
        });
        cur_y += line_h;
    }

    (lines, cur_y)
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
        DecorColor::SurfaceElevated => t.surface_elevated,
        DecorColor::Accent => t.accent,
        DecorColor::Success => t.success,
        DecorColor::Warning => t.warning,
        DecorColor::Error => t.error,
        DecorColor::QuoteBar => t.border,
        DecorColor::CodeBg => code_theme.colors.background,
    };
    rgba(rgb, alpha)
}

fn syntax_rgb(code_theme: &ResolvedCodeTheme, color: SyntaxColor) -> crate::config::theme::Rgb {
    let syntax = &code_theme.colors.syntax;
    match color {
        SyntaxColor::Comment => syntax.comment,
        SyntaxColor::String => syntax.string,
        SyntaxColor::Number => syntax.number,
        SyntaxColor::Keyword => syntax.keyword,
        SyntaxColor::Function => syntax.function,
        SyntaxColor::Type => syntax.r#type,
        SyntaxColor::Parameter => syntax.parameter,
        SyntaxColor::Tag => syntax.tag,
        SyntaxColor::Property => syntax.property,
        SyntaxColor::Operator => syntax.operator,
        SyntaxColor::Punctuation => syntax.punctuation,
        SyntaxColor::Heading => syntax.heading,
        SyntaxColor::Plain => code_theme.colors.foreground,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_block(
    p: &mut Painter<'_>,
    layout: &BlockLayout,
    block_idx: usize,
    origin_x: f32,
    block_y: f32,
    code_theme: &ResolvedCodeTheme,
    images: &mut HashMap<ImageKey, ImageSlot>,
    diagrams: &mut HashMap<u64, DiagramSlot>,
    selection: Option<(MdPos, MdPos)>,
    block_hovered: bool,
    copied: bool,
    clip: Rect,
) -> bool {
    let mut evicted = false;
    let tokens = *p.tokens();
    let hairline = p.hairline();
    let code_pad_x = p.s(3.0);
    let code_pad_y = p.s(1.0);
    let radius = p.s(radius_sm());

    // 1. Paint block decorations (backgrounds, borders, rules, bullets, checkboxes, images).
    for decor in &layout.decorations {
        match decor {
            &BlockDecoration::Rect {
                x,
                y,
                w,
                h,
                fill,
                border,
                radius: r,
            } => {
                let rect = Rect::new(origin_x + x, block_y + y, w, h);
                if rect.bottom() < clip.y || rect.y > clip.bottom() {
                    continue;
                }
                let fill_c =
                    fill.map_or([0.0; 4], |(c, a)| resolve_decor_color(p, code_theme, c, a));
                let border_c = border.map(|(c, a)| resolve_decor_color(p, code_theme, c, a));
                p.rect(rect, fill_c, border_c, r, clip);
            }
            &BlockDecoration::Rule { x, y, w, color } => {
                let ry = (block_y + y).round();
                if ry < clip.y || ry > clip.bottom() {
                    continue;
                }
                p.rect(
                    Rect::new(origin_x + x, ry, w, hairline),
                    resolve_decor_color(p, code_theme, color, 0.8),
                    None,
                    0.0,
                    clip,
                );
            }
            &BlockDecoration::Bullet { x, y, size, filled } => {
                let rect = Rect::new(origin_x + x, block_y + y, size, size);
                if rect.bottom() < clip.y || rect.y > clip.bottom() {
                    continue;
                }
                if filled {
                    p.rect(rect, rgba(tokens.text_muted, 0.9), None, size * 0.5, clip);
                } else {
                    p.rect(
                        rect,
                        [0.0; 4],
                        Some(rgba(tokens.text_muted, 0.9)),
                        size * 0.5,
                        clip,
                    );
                }
            }
            &BlockDecoration::Checkbox {
                x,
                y,
                size,
                checked,
            } => {
                let rect = Rect::new(origin_x + x, block_y + y, size, size);
                if rect.bottom() < clip.y || rect.y > clip.bottom() {
                    continue;
                }
                let r = p.s(3.0).max(2.0);
                if checked {
                    p.rect(rect, rgba(tokens.accent, 0.9), None, r, clip);
                    let check = p.text("✓", UiFont::Sans, 10.0, 700, None);
                    let cx = rect.x + ((rect.w - check.width) * 0.5).floor();
                    let cy = rect.y + ((rect.h - check.height) * 0.5).floor();
                    p.emit(&check, cx, cy, rgba(p.theme.background, 1.0), clip);
                } else {
                    p.rect(
                        rect,
                        rgba(tokens.surface, 0.6),
                        Some(rgba(tokens.border, 0.95)),
                        r,
                        clip,
                    );
                }
            }
            BlockDecoration::Image { key, x, y, w, h } => {
                let rect = Rect::new(origin_x + *x, block_y + *y, *w, *h);
                if rect.bottom() < clip.y || rect.y > clip.bottom() {
                    continue;
                }
                let id = match images.get_mut(key) {
                    Some(slot @ ImageSlot::Decoded { .. }) => {
                        let old = std::mem::replace(slot, ImageSlot::Pending);
                        if let ImageSlot::Decoded { id, image } = old {
                            let (iw, ih) = (image.width, image.height);
                            if p.renderer.upload_image(id, &image) {
                                *slot = ImageSlot::Ready {
                                    id,
                                    width: iw,
                                    height: ih,
                                };
                                Some(id)
                            } else {
                                *slot =
                                    ImageSlot::Failed("Image exceeds GPU texture limit".to_owned());
                                None
                            }
                        } else {
                            None
                        }
                    }
                    Some(ImageSlot::Ready { id, .. }) => {
                        if p.renderer.has_image(*id) {
                            Some(*id)
                        } else {
                            images.remove(key);
                            evicted = true;
                            None
                        }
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
            &BlockDecoration::Diagram { hash, x, y, w, h } => {
                let rect = Rect::new(origin_x + x, block_y + y, w, h);
                if rect.bottom() < clip.y || rect.y > clip.bottom() {
                    continue;
                }
                let id = match diagrams.get_mut(&hash) {
                    Some(slot @ DiagramSlot::Decoded { .. }) => {
                        let old = std::mem::replace(slot, DiagramSlot::Pending);
                        if let DiagramSlot::Decoded { id, image } = old {
                            let (iw, ih) = (image.width, image.height);
                            if p.renderer.upload_image(id, &image) {
                                *slot = DiagramSlot::Ready {
                                    id,
                                    width: iw,
                                    height: ih,
                                };
                                Some(id)
                            } else {
                                *slot = DiagramSlot::Failed(
                                    "Diagram exceeds GPU texture limit".to_owned(),
                                );
                                None
                            }
                        } else {
                            None
                        }
                    }
                    Some(DiagramSlot::Ready { id, .. }) => {
                        if p.renderer.has_image(*id) {
                            Some(*id)
                        } else {
                            diagrams.remove(&hash);
                            evicted = true;
                            None
                        }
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

    // 2. Paint text lines, selection highlights, inline code pills, and underlines.
    for (line_idx, line) in layout.lines.iter().enumerate() {
        let ly = block_y + line.y;
        if ly + line.height < clip.y || ly > clip.bottom() {
            continue;
        }
        for (run_idx, run) in line.runs.iter().enumerate() {
            let rx = origin_x + run.x;
            let ty = ly + ((line.height - run.shaped.height) * 0.5).floor();
            if run.code_bg {
                let bg = Rect::new(
                    rx - code_pad_x,
                    ty - code_pad_y,
                    run.shaped.width + code_pad_x * 2.0,
                    run.shaped.height + code_pad_y * 2.0,
                );
                p.rect(
                    bg,
                    rgba(tokens.surface, 0.9),
                    Some(rgba(tokens.border, 0.6)),
                    radius,
                    clip,
                );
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

            let fg = p.theme.foreground;
            let color = match run.color {
                RunColor::Body => rgba(fg, 1.0),
                RunColor::Muted => rgba(tokens.text_muted, 1.0),
                RunColor::Accent => rgba(tokens.accent, 1.0),
                RunColor::Success => rgba(tokens.success, 1.0),
                RunColor::Warning => rgba(tokens.warning, 1.0),
                RunColor::Error => rgba(tokens.error, 1.0),
                RunColor::Code => rgba(fg, 0.95),
                RunColor::Syntax(sc) => rgba(syntax_rgb(code_theme, sc), 1.0),
            };
            p.emit(&run.shaped, rx, ty, color, clip);
            if run.underline {
                let uy = (ty + run.shaped.height - hairline).round();
                p.rect(
                    Rect::new(rx, uy, run.shaped.width, hairline),
                    color,
                    None,
                    0.0,
                    clip,
                );
            }
            if run.strike {
                let sy = (ty + run.shaped.height * 0.52).round();
                p.rect(
                    Rect::new(rx, sy, run.shaped.width, hairline),
                    color,
                    None,
                    0.0,
                    clip,
                );
            }
        }
    }

    // 3. Hover-visible «Copy» button on fenced code blocks.
    if (block_hovered || copied)
        && let Some((btn_rel, _)) = &layout.code_copy
    {
        let btn = Rect::new(
            origin_x + btn_rel.x,
            block_y + btn_rel.y,
            btn_rel.w,
            btn_rel.h,
        );
        if btn.bottom() >= clip.y && btn.y <= clip.bottom() {
            let (label, fg_c) = if copied {
                ("Copied", rgba(tokens.success, 1.0))
            } else {
                ("Copy", rgba(tokens.text_muted, 1.0))
            };
            p.rect(
                btn,
                rgba(tokens.surface_elevated, 0.95),
                Some(rgba(tokens.border, 0.8)),
                p.s(radius_sm()),
                clip,
            );
            let shaped = p.text(label, UiFont::Sans, CAPTION.size, 500, None);
            let tx = btn.x + ((btn.w - shaped.width) * 0.5).floor();
            let ty = btn.y + ((btn.h - shaped.height) * 0.5).floor();
            p.emit(&shaped, tx, ty, fg_c, clip);
        }
    }

    // 4. «Code» / «Diagram» toggle button on Mermaid blocks.
    if let Some((btn_rel, showing_code)) = layout.mermaid_toggle {
        let btn = Rect::new(
            origin_x + btn_rel.x,
            block_y + btn_rel.y,
            btn_rel.w,
            btn_rel.h,
        );
        if btn.bottom() >= clip.y && btn.y <= clip.bottom() {
            let label = if showing_code { "Diagram" } else { "Code" };
            p.rect(
                btn,
                rgba(tokens.surface_elevated, 0.95),
                Some(rgba(tokens.border, 0.8)),
                p.s(radius_sm()),
                clip,
            );
            let shaped = p.text(label, UiFont::Sans, CAPTION.size, 500, None);
            let tx = btn.x + ((btn.w - shaped.width) * 0.5).floor();
            let ty = btn.y + ((btn.h - shaped.height) * 0.5).floor();
            p.emit(&shaped, tx, ty, rgba(tokens.text_muted, 1.0), clip);
        }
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
        _ => false,
    })
}

fn doc_has_any_image(blocks: &[MdBlock]) -> bool {
    blocks.iter().any(|b| match &b.kind {
        MdBlockKind::Image(_) => true,
        MdBlockKind::Heading { inlines, .. } | MdBlockKind::Paragraph(inlines) => {
            inlines_have_image(inlines)
        }
        MdBlockKind::Quote(inner)
        | MdBlockKind::Alert { blocks: inner, .. }
        | MdBlockKind::FootnoteDef { blocks: inner, .. } => doc_has_any_image(inner),
        MdBlockKind::Details { summary, blocks } => {
            inlines_have_image(summary) || doc_has_any_image(blocks)
        }
        MdBlockKind::List { items, .. } => items.iter().any(|i| doc_has_any_image(&i.blocks)),
        MdBlockKind::Table { head, rows, .. } => {
            head.iter().any(|c| inlines_have_image(c))
                || rows.iter().any(|r| r.iter().any(|c| inlines_have_image(c)))
        }
        _ => false,
    })
}

fn inlines_have_image(inlines: &[Inline]) -> bool {
    inlines.iter().any(|i| match i {
        Inline::Image(_) => true,
        Inline::Strong(c)
        | Inline::Emphasis(c)
        | Inline::Strike(c)
        | Inline::Link { children: c, .. } => inlines_have_image(c),
        _ => false,
    })
}

fn collect_doc_remote_urls(blocks: &[MdBlock], out: &mut HashSet<String>) {
    for b in blocks {
        match &b.kind {
            MdBlockKind::Image(img) => {
                if let ImageSrc::Remote(url) = &img.src {
                    out.insert(url.clone());
                }
            }
            MdBlockKind::Heading { inlines, .. } | MdBlockKind::Paragraph(inlines) => {
                collect_inline_remote_urls(inlines, out);
            }
            MdBlockKind::Quote(inner)
            | MdBlockKind::Alert { blocks: inner, .. }
            | MdBlockKind::FootnoteDef { blocks: inner, .. } => {
                collect_doc_remote_urls(inner, out);
            }
            MdBlockKind::Details { summary, blocks } => {
                collect_inline_remote_urls(summary, out);
                collect_doc_remote_urls(blocks, out);
            }
            MdBlockKind::List { items, .. } => {
                for item in items {
                    collect_doc_remote_urls(&item.blocks, out);
                }
            }
            MdBlockKind::Table { head, rows, .. } => {
                for cell in head {
                    collect_inline_remote_urls(cell, out);
                }
                for row in rows {
                    for cell in row {
                        collect_inline_remote_urls(cell, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_inline_remote_urls(inlines: &[Inline], out: &mut HashSet<String>) {
    for i in inlines {
        match i {
            Inline::Image(img) => {
                if let ImageSrc::Remote(url) = &img.src {
                    out.insert(url.clone());
                }
            }
            Inline::Strong(c)
            | Inline::Emphasis(c)
            | Inline::Strike(c)
            | Inline::Link { children: c, .. } => collect_inline_remote_urls(c, out),
            _ => {}
        }
    }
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
        MdBlockKind::Details { summary, blocks } => {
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
        MdBlockKind::Table { head, rows, .. } => {
            let mut lines = Vec::new();
            if !head.is_empty() {
                lines.push(
                    head.iter()
                        .map(|cell| inlines_plain_text(cell))
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
            for row in rows {
                lines.push(
                    row.iter()
                        .map(|cell| inlines_plain_text(cell))
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
            lines.join("\n")
        }
        MdBlockKind::Image(img) => img.alt.clone(),
        MdBlockKind::Html(raw) => raw.clone(),
        MdBlockKind::Rule => String::new(),
    }
}

fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::Strong(c)
            | Inline::Emphasis(c)
            | Inline::Strike(c)
            | Inline::Link { children: c, .. } => out.push_str(&inlines_plain_text(c)),
            Inline::Image(img) => out.push_str(&img.alt),
            Inline::FootnoteRef(label) => {
                out.push('[');
                out.push_str(label);
                out.push(']');
            }
            Inline::LineBreak => out.push('\n'),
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
                decorations: Vec::new(),
                table_scroll_width: None,
                details_header_h: Some(32.0),
                code_snippet_key: None,
                code_copy: None,
                image_keys: Vec::new(),
                mermaid_hash: None,
                mermaid_toggle: None,
            },
        );
        assert!(preview.try_toggle_details_at([100.0, 35.0]));
        assert!(preview.open_details.contains(&0));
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
                        LayoutRun {
                            x: 0.0,
                            text: "Hello ".to_owned(),
                            shaped: dummy(40.0),
                            color: RunColor::Body,
                            underline: false,
                            strike: false,
                            code_bg: false,
                            href: None,
                        },
                        LayoutRun {
                            x: 40.0,
                            text: "world".to_owned(),
                            shaped: dummy(40.0),
                            color: RunColor::Body,
                            underline: false,
                            strike: false,
                            code_bg: false,
                            href: None,
                        },
                    ],
                }],
                decorations: Vec::new(),
                table_scroll_width: None,
                details_header_h: None,
                code_snippet_key: None,
                code_copy: None,
                image_keys: Vec::new(),
                mermaid_hash: None,
                mermaid_toggle: None,
            },
        );
        preview.layout_cache.insert(
            (1, 700),
            BlockLayout {
                height: 20.0,
                lines: vec![LayoutLine {
                    y: 0.0,
                    height: 20.0,
                    runs: vec![LayoutRun {
                        x: 0.0,
                        text: "Second block".to_owned(),
                        shaped: dummy(80.0),
                        color: RunColor::Body,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    }],
                }],
                decorations: Vec::new(),
                table_scroll_width: None,
                details_header_h: None,
                code_snippet_key: None,
                code_copy: None,
                image_keys: Vec::new(),
                mermaid_hash: None,
                mermaid_toggle: None,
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
        preview.code_highlights.insert(key, None);
        preview.layout_cache.insert(
            (0, 700),
            BlockLayout {
                height: 80.0,
                lines: Vec::new(),
                decorations: Vec::new(),
                table_scroll_width: None,
                details_header_h: None,
                code_snippet_key: Some(key),
                code_copy: Some((Rect::new(640.0, 4.0, 54.0, 20.0), Arc::from("fn main() {}"))),
                image_keys: Vec::new(),
                mermaid_hash: None,
                mermaid_toggle: None,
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
    fn image_display_size_and_scroll_compensation() {
        let img = ImageRef {
            src: ImageSrc::Local(PathBuf::from("logo.png")),
            alt: "Logo".to_owned(),
            width: Some(120.0),
            height: None,
            center: true,
        };
        // Aspect-preserving width=120 on a 240x120 image -> 120x60 at scale 1.0.
        assert_eq!(
            compute_image_display_size(&img, 240, 120, 800.0, 1.0),
            (120.0, 60.0)
        );
        // Clamped to column width if wider than avail_w.
        let wide = ImageRef {
            src: ImageSrc::Local(PathBuf::from("wide.png")),
            alt: String::new(),
            width: None,
            height: None,
            center: false,
        };
        assert_eq!(
            compute_image_display_size(&wide, 1600, 800, 800.0, 1.0),
            (800.0, 400.0)
        );

        // Scroll compensation when an image above scroll_y grows from 24px -> 200px.
        let md = "![Pic](pic.png)\n\n# Below\n";
        let doc = Arc::new(parse_markdown(md, 1, false));
        let key = ImageKey::Local(PathBuf::from("pic.png"));
        let mut preview = MarkdownPreview {
            active: true,
            body: Rect::new(0.0, 0.0, 800.0, 400.0),
            col_w_px: 700,
            scroll_y: 100.0,
            ..Default::default()
        };
        preview.set_doc(doc, 1.0);
        preview.block_spans = vec![(20.0, 44.0), (56.0, 96.0)];
        preview.images.insert(key.clone(), ImageSlot::Pending);
        preview.layout_cache.insert(
            (0, 700),
            BlockLayout {
                height: 24.0,
                lines: Vec::new(),
                decorations: Vec::new(),
                table_scroll_width: None,
                details_header_h: None,
                code_snippet_key: None,
                code_copy: None,
                image_keys: vec![key.clone()],
                mermaid_hash: None,
                mermaid_toggle: None,
            },
        );
        let decoded = DecodedImage {
            width: 400,
            height: 200,
            pixels: Arc::from([]),
        };
        assert!(preview.set_image_ready(&key, Ok(decoded), 1.0));
        // scroll_y should increase by (200 - 24) = 176px -> 276px.
        assert!((preview.scroll_y - 276.0).abs() < 1.0);
        assert!(!preview.layout_cache.contains_key(&(0, 700)));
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
            })
            .collect();
        let run = LayoutRun {
            x: 10.0,
            text: "iiiiMMMM".to_owned(),
            shaped: ShapedText {
                width: 60.0,
                height: 16.0,
                glyphs: glyphs.into(),
                truncated: false,
            },
            color: RunColor::Body,
            underline: false,
            strike: false,
            code_bg: false,
            href: None,
        };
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
                    runs: vec![LayoutRun {
                        x: 0.0,
                        text: "hello world".to_owned(),
                        shaped: ShapedText {
                            width: 110.0,
                            height: 20.0,
                            glyphs: Arc::from([]),
                            truncated: false,
                        },
                        color: RunColor::Body,
                        underline: false,
                        strike: false,
                        code_bg: false,
                        href: None,
                    }],
                }],
                decorations: Vec::new(),
                table_scroll_width: None,
                details_header_h: None,
                code_snippet_key: None,
                code_copy: None,
                image_keys: Vec::new(),
                mermaid_hash: None,
                mermaid_toggle: None,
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
        preview.images.insert(
            ImageKey::Remote("https://example.com/keep.png".into()),
            ImageSlot::Ready {
                id: img1,
                width: 10,
                height: 10,
            },
        );
        preview.images.insert(
            ImageKey::Remote("https://example.com/drop.png".into()),
            ImageSlot::Ready {
                id: img2,
                width: 10,
                height: 10,
            },
        );
        preview.diagrams.insert(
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
        assert!(preview.images.is_empty());
        assert!(preview.diagrams.is_empty());
        assert!(preview.layout_cache.is_empty());
    }
}
