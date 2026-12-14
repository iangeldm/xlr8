//! The PDF viewer (SPEC 23): pages one under another, only the visible ones
//! and a neighbor on each side drawn.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use winit::window::CursorIcon;

use crate::media::{DecodedImage, ImageId};
use crate::ui::design::{CAPTION, SPACE};
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::Painter;

use super::ViewerAction;
use super::ViewerSearch;
use super::media::{Drawing, MAX_ZOOM, MIN_ZOOM, MediaView, Zoom};
use super::pdf_text::{Spot, Text};

/// Pixels per point at 100 %, before the window's scale (96 per inch).
const POINT: f32 = 96.0 / 72.0;
/// Space around and between pages.
const GAP: f32 = 12.0;
/// Pages drawing at once: a fast scroll asks only for what it stops on.
const IN_FLIGHT: usize = 2;
/// Width of the thumbnail column, in logical pixels.
const STRIP_WIDTH: f32 = 128.0;

/// One page and its texture.
#[derive(Debug)]
pub struct Page {
    pub image: ImageId,
    pub drawing: Drawing,
    /// Drawn and not yet uploaded.
    pub pending: Option<DecodedImage>,
    /// It has a texture (of some scale).
    pub ready: bool,
    /// Asked for and not answered.
    pub waiting: bool,
    /// Could not be drawn.
    pub failed: bool,
}

impl Page {
    fn new() -> Self {
        Self {
            image: ImageId::next(),
            drawing: Drawing::default(),
            pending: None,
            ready: false,
            waiting: false,
            failed: false,
        }
    }
}

/// The thumbnail column. Its pages exist, and are drawn, only while open.
#[derive(Debug, Default)]
pub struct Strip {
    pub open: bool,
    pub rect: Rect,
    pub scroll: f32,
    pub pages: HashMap<u32, Page>,
    /// Width of a thumbnail and space between them, as painted.
    width: f32,
    gap: f32,
    /// Prefix sums of thumbnail top offsets (`len == sizes.len() + 1`).
    tops: Vec<f32>,
    tops_key: (u32, u32, usize),
    /// The page last scrolled to.
    followed: Option<u32>,
}

impl Strip {
    fn ensure_tops(&mut self, sizes: &[(f32, f32)]) {
        let key = (self.width.to_bits(), self.gap.to_bits(), sizes.len());
        if self.tops_key == key && self.tops.len() == sizes.len() + 1 {
            return;
        }
        self.tops.clear();
        self.tops.reserve(sizes.len() + 1);
        let mut y = self.gap;
        for i in 0..sizes.len() {
            self.tops.push(y);
            y += self.height(sizes, i) + self.gap * 2.0;
        }
        self.tops.push(y);
        self.tops_key = key;
    }

    fn height(&self, sizes: &[(f32, f32)], index: usize) -> f32 {
        sizes
            .get(index)
            .map_or(0.0, |s| (self.width * s.1 / s.0.max(1.0)).round())
    }

    /// Where thumbnail `index` starts, its number under each one.
    fn top(&self, sizes: &[(f32, f32)], index: usize) -> f32 {
        let clamped = index.min(sizes.len());
        if self.tops.len() == sizes.len() + 1
            && self.tops_key == (self.width.to_bits(), self.gap.to_bits(), sizes.len())
        {
            return self.tops[clamped];
        }
        (0..clamped)
            .map(|i| self.height(sizes, i) + self.gap * 2.0)
            .sum::<f32>()
            + self.gap
    }

    fn visible(&self, sizes: &[(f32, f32)]) -> Range<usize> {
        if sizes.is_empty() {
            return 0..0;
        }
        if self.tops.len() == sizes.len() + 1
            && self.tops_key == (self.width.to_bits(), self.gap.to_bits(), sizes.len())
        {
            let mut first = self
                .tops
                .partition_point(|&t| t <= self.scroll)
                .saturating_sub(1)
                .min(sizes.len());
            while first < sizes.len() && self.tops[first] + self.height(sizes, first) <= self.scroll
            {
                first += 1;
            }
            let bottom = self.scroll + self.rect.h;
            let end = self.tops[first..sizes.len()].partition_point(|&t| t < bottom) + first;
            return first..end.max(first);
        }
        let mut top = self.gap;
        let mut first = sizes.len();
        let mut end = sizes.len();
        for i in 0..sizes.len() {
            let height = self.height(sizes, i);
            if first == sizes.len() && top + height > self.scroll {
                first = i;
            }
            if top >= self.scroll + self.rect.h {
                end = i;
                break;
            }
            top += height + self.gap * 2.0;
        }
        first..end.max(first)
    }

    fn clamp(&mut self, sizes: &[(f32, f32)]) {
        self.ensure_tops(sizes);
        let height = self.top(sizes, sizes.len());
        self.scroll = self.scroll.clamp(0.0, (height - self.rect.h).max(0.0));
    }

    /// Brings `page` into the column when the reader moved to another one.
    fn follow(&mut self, sizes: &[(f32, f32)], page: u32) {
        if self.followed.replace(page) == Some(page) {
            return;
        }
        let index = page as usize;
        let top = self.top(sizes, index);
        let bottom = top + self.height(sizes, index) + self.gap * 2.0;
        if top - self.gap < self.scroll {
            self.scroll = top - self.gap;
        } else if bottom > self.scroll + self.rect.h {
            self.scroll = bottom - self.rect.h;
        }
        self.clamp(sizes);
    }

    pub fn scroll_by(&mut self, sizes: &[(f32, f32)], dy: f32) {
        self.scroll += dy;
        self.clamp(sizes);
    }

    /// Like [`PdfView::want`], for the thumbnails on screen: `(page,
    /// request, pixels per point)`.
    fn want(&mut self, sizes: &[(f32, f32)], now: Instant) -> Vec<(u32, u64, f32)> {
        if !self.open || self.width <= 0.0 {
            self.pages.clear();
            return Vec::new();
        }
        let visible = self.visible(sizes);
        self.pages
            .retain(|&page, _| visible.contains(&(page as usize)));
        let mut in_flight = self.pages.values().filter(|p| p.waiting).count();
        let mut asked = Vec::new();
        for i in visible {
            let index = u32::try_from(i).unwrap_or(u32::MAX);
            let scale = self.width / sizes[i].0.max(1.0);
            let page = self.pages.entry(index).or_insert_with(Page::new);
            if page.failed || page.waiting || in_flight >= IN_FLIGHT {
                continue;
            }
            if let (Some(request), _) = page.drawing.want(0, scale, now) {
                page.waiting = true;
                in_flight += 1;
                asked.push((index, request, scale));
            }
        }
        asked
    }
}

/// The scrolling state of one document.
#[derive(Debug)]
pub struct PdfView {
    /// Width and height of each page, in points.
    pub sizes: Arc<[(f32, f32)]>,
    /// The visible pages and their neighbors.
    pub pages: HashMap<u32, Page>,
    pub strip: Strip,
    pub text: Text,
    /// A drag is selecting text.
    pub selecting: bool,
    pub scroll: f32,
    pub scroll_x: f32,
    /// The page number being typed.
    pub field: Option<String>,
    /// Pixels per point of the last paint.
    pub scale: f32,
    /// The window's scale factor, as of the last paint.
    dpi: f32,
    /// Precomputed prefix sums of page top offsets (`len == sizes.len() + 1`).
    tops: Vec<f32>,
    /// Widest page width in points.
    widest_pt: f32,
}

impl PdfView {
    pub fn new(sizes: Arc<[(f32, f32)]>) -> Self {
        let widest_pt = sizes.iter().map(|s| s.0).fold(1.0, f32::max);
        let mut view = Self {
            sizes,
            pages: HashMap::new(),
            strip: Strip::default(),
            text: Text::default(),
            selecting: false,
            scroll: 0.0,
            scroll_x: 0.0,
            field: None,
            scale: 1.0,
            dpi: 1.0,
            tops: Vec::new(),
            widest_pt,
        };
        view.rebuild_tops();
        view
    }

    fn rebuild_tops(&mut self) {
        self.tops.clear();
        self.tops.reserve(self.sizes.len() + 1);
        let mut y = GAP;
        for i in 0..self.sizes.len() {
            self.tops.push(y);
            y += self.page_height(i) + GAP;
        }
        self.tops.push(y);
    }

    fn widest(&self) -> f32 {
        self.widest_pt
    }

    /// Lays out for `body` at `zoom`: keeps the same spot in view when the
    /// scale changed.
    pub fn layout(&mut self, body: Rect, zoom: Zoom, dpi: f32) {
        self.dpi = dpi;
        let scale = match zoom {
            Zoom::Factor(factor) => factor * POINT * dpi,
            Zoom::Fit => ((body.w - GAP * 2.0).max(1.0)) / self.widest(),
        };
        if scale != self.scale {
            let spot = self.spot(self.scroll);
            self.scale = scale;
            self.rebuild_tops();
            self.scroll = self.offset_of(spot);
        }
        self.clamp(body);
    }

    fn page_height(&self, index: usize) -> f32 {
        self.sizes
            .get(index)
            .map_or(0.0, |s| (s.1 * self.scale).round())
    }

    /// Where page `index` starts (O(1) via cached prefix sums).
    pub fn top(&self, index: usize) -> f32 {
        self.tops[index.min(self.sizes.len())]
    }

    /// The page under `offset` and how far into it, as a fraction (O(log N)).
    fn spot(&self, offset: f32) -> (usize, f32) {
        if self.sizes.is_empty() {
            return (0, 0.0);
        }
        // Page `i` spans `[tops[i], tops[i + 1])`.
        let i = self.tops[1..=self.sizes.len()]
            .partition_point(|&next_top| next_top <= offset)
            .min(self.sizes.len() - 1);
        let top = self.tops[i];
        let height = self.page_height(i);
        (i, (offset - top) / height.max(1.0))
    }

    fn offset_of(&self, (page, fraction): (usize, f32)) -> f32 {
        self.top(page) + fraction * self.page_height(page)
    }

    fn clamp(&mut self, body: Rect) {
        let height = self.top(self.sizes.len());
        self.scroll = self.scroll.clamp(0.0, (height - body.h).max(0.0));
        let width = self.widest() * self.scale + GAP * 2.0;
        let side = ((width - body.w) * 0.5).max(0.0);
        self.scroll_x = self.scroll_x.clamp(-side, side);
    }

    /// The pages `body` shows.
    pub fn visible(&self, body: Rect) -> Range<usize> {
        let (mut first, _) = self.spot(self.scroll);
        // Only the gap under that page may be in view.
        if first + 1 < self.sizes.len() && self.top(first) + self.page_height(first) <= self.scroll
        {
            first += 1;
        }
        let mut end = first;
        let mut top = self.top(first);
        while end < self.sizes.len() && top < self.scroll + body.h {
            top += self.page_height(end) + GAP;
            end += 1;
        }
        first..end
    }

    /// The visible pages and one on each side.
    pub fn wanted(&self, body: Rect) -> Range<usize> {
        let visible = self.visible(body);
        visible.start.saturating_sub(1)..(visible.end + 1).min(self.sizes.len())
    }

    /// The page being read: the one a third of the way down.
    pub fn current(&self, body: Rect) -> u32 {
        let (page, _) = self.spot(self.scroll + body.h / 3.0);
        u32::try_from(page).unwrap_or(0)
    }

    pub fn scroll_by(&mut self, dx: f32, dy: f32, body: Rect) {
        self.scroll_x += dx;
        self.scroll += dy;
        self.clamp(body);
    }

    /// Shows page `index` (clamped) from its top.
    pub fn go_to(&mut self, index: usize, body: Rect) {
        let index = index.min(self.sizes.len().saturating_sub(1));
        self.scroll = self.top(index) - GAP;
        self.clamp(body);
    }

    /// The typed number, `Enter`: the page to go to.
    pub fn submit_field(&mut self, body: Rect) {
        if let Some(number) = self.field.take().and_then(|t| t.parse::<usize>().ok()) {
            self.go_to(number.saturating_sub(1), body);
        }
    }

    /// Where page `index` is painted in `body`.
    fn page_rect(&self, index: usize, body: Rect) -> Rect {
        let w = self
            .sizes
            .get(index)
            .map_or(0.0, |s| (s.0 * self.scale).round());
        Rect::new(
            body.x + ((body.w - w) * 0.5).floor() - self.scroll_x,
            body.y + self.top(index) - self.scroll,
            w,
            self.page_height(index),
        )
    }

    /// The page under a point of the screen (or the nearest) and the point
    /// in it, in points.
    pub fn spot_at(&self, pos: [f32; 2], body: Rect) -> Spot {
        let (page, _) = self.spot(self.scroll + pos[1] - body.y);
        let rect = self.page_rect(page, body);
        let scale = self.scale.max(f32::MIN_POSITIVE);
        (
            u32::try_from(page).unwrap_or(0),
            [(pos[0] - rect.x) / scale, (pos[1] - rect.y) / scale],
        )
    }

    /// Brings a match of the search into view.
    pub fn reveal(&mut self, (page, first, last): (u32, u32, u32), body: Rect) {
        let rect = self
            .text
            .page(page)
            .map(|t| t.rects(first as usize, last as usize));
        let Some(rect) = rect.and_then(|r| r.first().copied()) else {
            return;
        };
        let y = self.top(page as usize) + rect[1] * self.scale;
        if y < self.scroll || y + rect[3] * self.scale > self.scroll + body.h {
            self.scroll = y - body.h / 3.0;
            self.clamp(body);
        }
    }

    /// The pages whose text a selection or a search still needs.
    pub fn want_text(&mut self, body: Rect, searching: bool) -> Vec<u32> {
        let index = |i: usize| u32::try_from(i).unwrap_or(u32::MAX);
        let visible = self.visible(body);
        let selection = self
            .text
            .selection
            .map(|(a, b)| a.0.min(b.0)..=a.0.max(b.0));
        if !searching && selection.is_none() {
            return Vec::new();
        }
        // What is on screen first, then the rest of what is needed.
        let all = if searching { 0..self.sizes.len() } else { 0..0 };
        let needed: Vec<u32> = visible
            .map(index)
            .chain(selection.into_iter().flatten())
            .chain(all.map(index))
            .collect();
        self.text.want(needed.into_iter())
    }

    /// The thumbnails to draw: `(page, request, pixels per point)`.
    pub fn want_thumbnails(&mut self, now: Instant) -> Vec<(u32, u64, f32)> {
        self.strip.want(&self.sizes, now)
    }

    /// Keeps a page for each wanted index and drops the others (their
    /// textures are freed). Returns what to draw, visible pages first:
    /// `(page, request)`; and when to look again.
    pub fn want(&mut self, body: Rect, now: Instant) -> (Vec<(u32, u64)>, Option<Instant>) {
        let wanted = self.wanted(body);
        let visible = self.visible(body);
        let index = |i: usize| u32::try_from(i).unwrap_or(u32::MAX);
        self.pages
            .retain(|&page, _| wanted.contains(&(page as usize)));
        let mut order: Vec<usize> = visible.clone().collect();
        order.extend(wanted.filter(|i| !visible.contains(i)));
        let mut in_flight = self.pages.values().filter(|p| p.waiting).count();
        let mut asked = Vec::new();
        let mut next: Option<Instant> = None;
        for i in order {
            let page = self.pages.entry(index(i)).or_insert_with(Page::new);
            if page.failed || page.waiting || in_flight >= IN_FLIGHT {
                continue;
            }
            let (request, due) = page.drawing.want(0, self.scale, now);
            if let Some(due) = due {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
            if let Some(request) = request {
                page.waiting = true;
                in_flight += 1;
                asked.push((index(i), request));
            }
        }
        (asked, next)
    }
}

/// Zooms by `factor` keeping what is under `at` in place.
pub fn zoom_by(view: &mut MediaView, factor: f32, at: Option<[f32; 2]>) {
    let body = view.body;
    let Some(pdf) = &mut view.pdf else {
        return;
    };
    let old = pdf.scale / (POINT * pdf.dpi);
    let new = (old * factor).clamp(MIN_ZOOM.min(old), MAX_ZOOM);
    let y = at.map_or(body.h * 0.5, |at| at[1] - body.y);
    let spot = pdf.spot(pdf.scroll + y);
    view.zoom = Zoom::Factor(new);
    pdf.layout(body, view.zoom, pdf.dpi);
    pdf.scroll = pdf.offset_of(spot) - y;
    pdf.clamp(body);
}

/// Draws the pages of `view` in `area`, with the page and zoom in a bar under
/// them.
pub fn render(
    p: &mut Painter,
    view: &mut MediaView,
    search: Option<&ViewerSearch>,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let t = *p.tokens();
    let bar_h = p.s(22.0).min(area.h);
    let mut body = Rect::new(area.x, area.y, area.w, area.h - bar_h);
    let zoom = view.zoom;
    let dpi = p.scale;
    let Some(pdf) = &mut view.pdf else {
        return;
    };
    pdf.strip.rect = Rect::default();
    if pdf.strip.open {
        let width = p.s(STRIP_WIDTH).min(body.w * 0.3).floor();
        pdf.strip.rect = Rect::new(body.x, body.y, width, body.h);
        body.x += width;
        body.w -= width;
    }
    view.body = body;
    pdf.layout(body, zoom, dpi);
    render_strip(p, pdf, hits, body);
    for i in pdf.wanted(body) {
        let Ok(index) = u32::try_from(i) else {
            continue;
        };
        let rect = pdf.page_rect(i, body);
        let Some(page) = pdf.pages.get_mut(&index) else {
            continue;
        };
        if let Some(image) = page.pending.take() {
            page.ready = p.renderer.upload_image(page.image, &image);
        }
        // Freed to make room: draw it again.
        if page.ready && !p.renderer.has_image(page.image) {
            page.ready = false;
            page.drawing.reset();
        }
        if rect.intersect(body).is_empty() {
            continue;
        }
        if page.ready {
            p.out.push_image(
                page.image,
                [rect.x, rect.y],
                [rect.w, rect.h],
                body.clip_array(),
                false,
                [0.0; 2],
            );
        } else {
            p.rect(rect, rgba(t.surface_elevated, 1.0), None, 0.0, body);
            if page.failed {
                let label = p.styled("Cannot draw this page", CAPTION, None);
                let x = rect.x + ((rect.w - label.width) * 0.5).floor();
                p.emit(
                    &label,
                    x,
                    rect.y + p.s(SPACE[5]),
                    rgba(t.text_muted, 1.0),
                    body,
                );
            }
        }
    }
    render_marks(p, pdf, search, body);
    hits.push(HitRegion {
        id: WidgetId::ViewerImage,
        rect: body,
        cursor: CursorIcon::Text,
        tooltip: None,
        enabled: true,
    });

    let bar = Rect::new(area.x, body.bottom(), area.w, bar_h);
    p.rect(bar, rgba(t.surface, 1.0), None, 0.0, area);
    let percent = pdf.scale / (POINT * dpi) * 100.0;
    let label = p.styled(&format!("{percent:.0}%"), CAPTION, None);
    let x = bar.right() - label.width - p.s(SPACE[4]);
    p.emit_centered_y(&label, x, bar.y, bar.h, rgba(t.text_muted, 1.0), bar);
    super::compact_text(
        p,
        ui,
        hits,
        bar.x + p.s(72.0),
        bar,
        "Thumbnails",
        pdf.strip.open,
        WidgetId::ViewerAction(ViewerAction::Thumbnails),
    );
    let total = pdf.sizes.len();
    let page = match &pdf.field {
        Some(typed) => format!("Page {typed}▏ of {total}"),
        None => format!("Page {} of {total}", pdf.current(body) + 1),
    };
    super::compact_text(
        p,
        ui,
        hits,
        x - p.s(SPACE[4]),
        bar,
        &page,
        pdf.field.is_some(),
        WidgetId::ViewerAction(ViewerAction::PageField),
    );
}

/// The selection and the matches of the search, over the pages.
fn render_marks(p: &mut Painter, pdf: &PdfView, search: Option<&ViewerSearch>, body: Rect) {
    let t = *p.tokens();
    let selection = rgba(t.accent, 0.3);
    let found = rgba(t.warning, 0.3);
    let current = rgba(t.warning, 0.6);
    for i in pdf.visible(body) {
        let Ok(index) = u32::try_from(i) else {
            continue;
        };
        let Some(text) = pdf.text.page(index) else {
            continue;
        };
        let page = pdf.page_rect(i, body);
        let mark = |p: &mut Painter, first: usize, last: usize, color| {
            for [x, y, w, h] in text.rects(first, last) {
                let rect = Rect::new(
                    page.x + x * pdf.scale,
                    page.y + y * pdf.scale,
                    w * pdf.scale,
                    h * pdf.scale,
                );
                p.rect(rect, color, None, 0.0, body);
            }
        };
        if let Some(search) = search {
            let (start, on_page) = search.on_line(index);
            for (n, m) in on_page.iter().enumerate() {
                let color = if search.current == Some(start + n) {
                    current
                } else {
                    found
                };
                mark(p, m.1 as usize, m.2 as usize, color);
            }
        }
        if let Some((first, last)) = pdf.text.selected(index) {
            mark(p, first, last, selection);
        }
    }
}

fn render_strip(p: &mut Painter, pdf: &mut PdfView, hits: &mut Vec<HitRegion>, body: Rect) {
    let t = *p.tokens();
    let area = pdf.strip.rect;
    if !pdf.strip.open || area.w <= 0.0 {
        return;
    }
    p.rect(area, rgba(t.surface, 1.0), None, 0.0, area);
    let pad = p.s(SPACE[4]);
    pdf.strip.width = (area.w - pad * 2.0).max(1.0);
    pdf.strip.gap = p.s(SPACE[4]).max(p.s(12.0));
    let current = pdf.current(body);
    let sizes = Arc::clone(&pdf.sizes);
    let strip = &mut pdf.strip;
    strip.follow(&sizes, current);
    strip.clamp(&sizes);
    for i in strip.visible(&sizes) {
        let index = u32::try_from(i).unwrap_or(u32::MAX);
        let rect = Rect::new(
            area.x + pad,
            area.y + strip.top(&sizes, i) - strip.scroll,
            strip.width,
            strip.height(&sizes, i),
        );
        let gap = strip.gap;
        if index == current {
            let frame = p.s(2.0);
            let around = Rect::new(
                rect.x - frame,
                rect.y - frame,
                rect.w + frame * 2.0,
                rect.h + frame * 2.0,
            );
            p.rect(around, rgba(t.accent, 1.0), None, frame, area);
        }
        let mut drawn = false;
        if let Some(page) = strip.pages.get_mut(&index) {
            if let Some(image) = page.pending.take() {
                page.ready = p.renderer.upload_image(page.image, &image);
            }
            if page.ready && !p.renderer.has_image(page.image) {
                page.ready = false;
                page.drawing.reset();
            }
            if page.ready {
                p.out.push_image(
                    page.image,
                    [rect.x, rect.y],
                    [rect.w, rect.h],
                    area.clip_array(),
                    false,
                    [0.0; 2],
                );
                drawn = true;
            }
        }
        if !drawn {
            p.rect(rect, rgba(t.surface_elevated, 1.0), None, 0.0, area);
        }
        let number = p.styled(&(i + 1).to_string(), CAPTION, None);
        let x = rect.x + ((rect.w - number.width) * 0.5).floor();
        p.emit(
            &number,
            x,
            rect.bottom() + p.s(2.0),
            rgba(t.text_muted, 1.0),
            area,
        );
        hits.push(HitRegion {
            id: WidgetId::PdfThumb(index),
            rect: Rect::new(rect.x, rect.y, rect.w, rect.h + gap).intersect(area),
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten pages of 100 × 200 points, fitted into 224 px: 2 px per point.
    fn view() -> (PdfView, Rect) {
        let body = Rect::new(0.0, 0.0, 224.0, 500.0);
        let mut pdf = PdfView::new(vec![(100.0, 200.0); 10].into());
        pdf.layout(body, Zoom::Fit, 1.0);
        (pdf, body)
    }

    #[test]
    fn only_the_visible_pages_and_their_neighbors_are_wanted() {
        let (mut pdf, body) = view();
        assert_eq!(pdf.scale, 2.0);
        assert_eq!(pdf.visible(body), 0..2);
        assert_eq!(pdf.wanted(body), 0..3);
        pdf.go_to(5, body);
        assert_eq!(pdf.visible(body), 5..7);
        assert_eq!(pdf.wanted(body), 4..8);
        assert_eq!(pdf.current(body), 5);
        pdf.go_to(99, body);
        assert_eq!(pdf.current(body), 9);
    }

    #[test]
    fn two_pages_draw_at_once_visible_ones_first() {
        let (mut pdf, body) = view();
        pdf.go_to(5, body);
        let now = Instant::now();
        let (asked, _) = pdf.want(body, now);
        let pages: Vec<u32> = asked.iter().map(|a| a.0).collect();
        assert_eq!(pages, [5, 6]);
        assert_eq!(pdf.want(body, now).0, []);
        pdf.pages.get_mut(&5).unwrap().waiting = false;
        assert_eq!(pdf.want(body, now).0[0].0, 4);
        // Scrolling away drops what is no longer near.
        pdf.go_to(0, body);
        pdf.want(body, now);
        assert!(pdf.pages.keys().all(|&p| p < 3));
    }

    #[test]
    fn thumbnails_are_drawn_only_while_the_column_is_open() {
        let (mut pdf, body) = view();
        let now = Instant::now();
        pdf.strip.width = 100.0;
        pdf.strip.gap = 10.0;
        pdf.strip.rect = Rect::new(0.0, 0.0, 120.0, 500.0);
        assert!(pdf.want_thumbnails(now).is_empty());
        pdf.strip.open = true;
        // 200 px each and 20 between: three are on screen, two draw at once.
        assert_eq!(pdf.strip.visible(&pdf.sizes), 0..3);
        let asked = pdf.want_thumbnails(now);
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0], (0, 1, 1.0));
        pdf.go_to(6, body);
        let sizes = Arc::clone(&pdf.sizes);
        pdf.strip.follow(&sizes, 6);
        assert!(pdf.strip.visible(&sizes).contains(&6));
        pdf.strip.open = false;
        assert!(pdf.want_thumbnails(now).is_empty() && pdf.strip.pages.is_empty());
    }

    #[test]
    fn a_typed_page_number_jumps_there() {
        let (mut pdf, body) = view();
        pdf.field = Some("7".to_owned());
        pdf.submit_field(body);
        assert_eq!(pdf.current(body), 6);
        assert_eq!(pdf.field, None);
        pdf.field = Some(String::new());
        pdf.submit_field(body);
        assert_eq!(pdf.current(body), 6);
    }

    #[test]
    fn zooming_keeps_the_same_spot_in_view() {
        let (mut pdf, body) = view();
        pdf.go_to(3, body);
        pdf.layout(body, Zoom::Factor(3.0), 1.0);
        assert_eq!(pdf.scale, 4.0);
        assert_eq!(pdf.current(body), 3);
    }
}
