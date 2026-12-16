//! `Tab` completion popup of the input editor (SPEC 09): anchored above the
//! editor cursor, at most [`MAX_VISIBLE_ROWS`] rows with scroll, each row
//! with its label and a source tag in `ui.text_muted`.

use crate::config::theme::Theme;
use crate::editor::CompletionItem;
use crate::event::TabId;
use crate::renderer::Renderer;
#[allow(unused_imports)]
use crate::ui::design::*;

use super::design::{CAPTION, Elevation, MONO, SPACE, metric_row_compact_h, radius_lg};
use super::layout::{Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::TextCache;
use super::widgets::{self, Painter};

/// Rows shown at once; the list scrolls with the selection.
pub const MAX_VISIBLE_ROWS: usize = 10;

/// Open popup: candidates of one tab's editor.
#[derive(Debug, Clone)]
pub struct CompletionPopup {
    pub tab: TabId,
    pub items: Vec<CompletionItem>,
    pub selected: usize,
    /// First visible row.
    pub scroll: usize,
    /// Byte where the completed token starts: deleting before it closes
    /// the popup.
    pub token_start: usize,
    /// Last drawn rectangle (clicks outside close it).
    pub rect: Rect,
}

impl CompletionPopup {
    pub fn new(tab: TabId, items: Vec<CompletionItem>, token_start: usize) -> Self {
        Self {
            tab,
            items,
            selected: 0,
            scroll: 0,
            token_start,
            rect: Rect::default(),
        }
    }

    pub fn selected_item(&self) -> Option<&CompletionItem> {
        self.items.get(self.selected)
    }

    /// Next candidate (wraps around).
    pub fn next(&mut self) {
        if !self.items.is_empty() {
            self.selected = (self.selected + 1) % self.items.len();
            self.follow_selection();
        }
    }

    /// Previous candidate (wraps around).
    pub fn prev(&mut self) {
        if !self.items.is_empty() {
            self.selected = (self.selected + self.items.len() - 1) % self.items.len();
            self.follow_selection();
        }
    }

    /// New candidates after typing: keeps the selected one when it is still
    /// there, otherwise selects the first.
    pub fn set_items(&mut self, items: Vec<CompletionItem>) {
        let keep = self
            .selected_item()
            .map(|i| (i.insert_text.clone(), i.kind));
        self.items = items;
        self.selected = keep
            .and_then(|(text, kind)| {
                self.items
                    .iter()
                    .position(|i| i.insert_text == text && i.kind == kind)
            })
            .unwrap_or(0);
        self.follow_selection();
    }

    /// Scrolls so the selected row is visible.
    fn follow_selection(&mut self) {
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + MAX_VISIBLE_ROWS {
            self.scroll = self.selected + 1 - MAX_VISIBLE_ROWS;
        }
        let max_scroll = self.items.len().saturating_sub(MAX_VISIBLE_ROWS);
        self.scroll = self.scroll.min(max_scroll);
    }

    /// Candidate index of a visible row.
    pub fn index_of_row(&self, row: usize) -> usize {
        self.scroll + row
    }
}

/// Draws `popup` above `anchor` (the editor cursor rectangle), kept inside
/// `bounds`: a level 2 popup with `metric_row_compact_h()` rows, the selected one on
/// `accent_soft`. Registers one hit region per visible row.
#[allow(clippy::too_many_arguments)]
pub fn render_completion_popup(
    popup: &mut CompletionPopup,
    anchor: Rect,
    bounds: Rect,
    ui_state: &UiState,
    theme: &Theme,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if popup.items.is_empty() || bounds.w <= 0.0 || bounds.h <= 0.0 {
        popup.rect = Rect::default();
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let row_h = p.s(metric_row_compact_h());
    let pad = p.s(SPACE[2]);
    let text_pad = p.s(SPACE[3]);
    let gap = p.s(SPACE[4]);

    // Width: the widest visible label + tag, within limits.
    let visible = popup.items.len().min(MAX_VISIBLE_ROWS);
    let mut content_w: f32 = 0.0;
    for item in popup.items.iter().skip(popup.scroll).take(visible) {
        let label = p.styled(&item.label, MONO, None).width;
        let tag = p.styled(item.kind.tag(), CAPTION, None).width;
        content_w = content_w.max(label + gap + tag);
    }
    let max_w = p.s(COMPLETION_MAX_W).min(bounds.w);
    let w = (content_w + text_pad * 2.0 + pad * 2.0)
        .ceil()
        .clamp(p.s(COMPLETION_MIN_W).min(max_w), max_w);
    let h = (visible as f32 * row_h + pad * 2.0).min(bounds.h);

    // Above the cursor; below it only when there is no room above.
    let x = anchor.x.min(bounds.right() - w).max(bounds.x).round();
    let above = anchor.y - h - pad;
    let y = if above >= bounds.y {
        above
    } else {
        (anchor.bottom() + pad).min(bounds.bottom() - h)
    }
    .round();
    let rect = Rect::new(x, y, w, h);
    popup.rect = rect;
    let style = p.design.elevation(Elevation::Floating);
    let radius = p.s(radius_lg());
    p.surface(rect, &style, radius, bounds);

    for row in 0..visible {
        let index = popup.index_of_row(row);
        let Some(item) = popup.items.get(index) else {
            break;
        };
        let row_rect = Rect::new(
            rect.x + pad,
            rect.y + pad + row as f32 * row_h,
            (rect.w - pad * 2.0).max(0.0),
            row_h,
        );
        let id = WidgetId::CompletionItem(row);
        widgets::list_row(
            &mut p,
            ui_state,
            hits,
            row_rect,
            index == popup.selected,
            Some(id),
            rect,
        );
        let tag = p.styled(item.kind.tag(), CAPTION, None);
        let tag_x = row_rect.right() - text_pad - tag.width;
        let label_w = (tag_x - gap - row_rect.x - text_pad).max(8.0);
        let label = p.styled(&item.label, MONO, Some(label_w));
        let label_clip =
            Rect::new(row_rect.x, row_rect.y, label_w + text_pad, row_rect.h).intersect(rect);
        let fg = p.fg(1.0);
        p.emit_centered_y(
            &label,
            row_rect.x + text_pad,
            row_rect.y,
            row_h,
            fg,
            label_clip,
        );
        p.emit_centered_y(
            &tag,
            tag_x,
            row_rect.y,
            row_h,
            rgba(t.text_muted, 1.0),
            rect,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::CompletionKind;

    fn items(n: usize) -> Vec<CompletionItem> {
        (0..n)
            .map(|i| CompletionItem {
                label: format!("c{i}"),
                insert_text: format!("c{i}"),
                detail: None,
                kind: CompletionKind::File,
                replace: 0..1,
            })
            .collect()
    }

    #[test]
    fn navigation_wraps_and_scrolls() {
        let mut p = CompletionPopup::new(TabId(1), items(15), 0);
        p.prev();
        assert_eq!((p.selected, p.scroll), (14, 5));
        p.next();
        assert_eq!((p.selected, p.scroll), (0, 0));
        for _ in 0..10 {
            p.next();
        }
        assert_eq!((p.selected, p.scroll), (10, 1));
        assert_eq!(p.index_of_row(0), 1);
    }

    #[test]
    fn refilter_keeps_the_selection() {
        let mut p = CompletionPopup::new(TabId(1), items(5), 0);
        p.next();
        p.next();
        assert_eq!(p.selected_item().map(|i| i.label.as_str()), Some("c2"));
        let mut fewer = items(5);
        fewer.remove(0);
        p.set_items(fewer);
        assert_eq!(p.selected_item().map(|i| i.label.as_str()), Some("c2"));
        p.set_items(items(1));
        assert_eq!(p.selected, 0);
    }
}
