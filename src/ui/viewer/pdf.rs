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
use super::media::{Drawing, MAX_ZOOM, MIN_ZOOM, MediaView, Zoom};

/// Pixels per point at 100 %, before the window's scale (96 per inch).
const POINT: f32 = 96.0 / 72.0;
/// Space around and between pages.
const GAP: f32 = 12.0;
/// Pages drawing at once: a fast scroll asks only for what it stops on.
const IN_FLIGHT: usize = 2;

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

/// The scrolling state of one document.
#[derive(Debug)]
pub struct PdfView {
    /// Width and height of each page, in points.
    pub sizes: Arc<[(f32, f32)]>,
    /// The visible pages and their neighbors.
    pub pages: HashMap<u32, Page>,
    pub scroll: f32,
    pub scroll_x: f32,
    /// The page number being typed.
    pub field: Option<String>,
    /// Pixels per point of the last paint.
    pub scale: f32,
    /// The window's scale factor, as of the last paint.
    dpi: f32,
}

impl PdfView {
    pub fn new(sizes: Arc<[(f32, f32)]>) -> Self {
        Self {
            sizes,
            pages: HashMap::new(),
            scroll: 0.0,
            scroll_x: 0.0,
            field: None,
            scale: 1.0,
            dpi: 1.0,
        }
    }

    fn widest(&self) -> f32 {
        self.sizes.iter().map(|s| s.0).fold(1.0, f32::max)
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
            self.scroll = self.offset_of(spot);
        }
        self.clamp(body);
    }

    fn page_height(&self, index: usize) -> f32 {
        self.sizes
            .get(index)
            .map_or(0.0, |s| (s.1 * self.scale).round())
    }

    /// Where page `index` starts.
    pub fn top(&self, index: usize) -> f32 {
        (0..index.min(self.sizes.len()))
            .map(|i| self.page_height(i) + GAP)
            .sum::<f32>()
            + GAP
    }

    /// The page under `offset` and how far into it, as a fraction.
    fn spot(&self, offset: f32) -> (usize, f32) {
        let mut top = GAP;
        for i in 0..self.sizes.len() {
            let height = self.page_height(i);
            if offset < top + height + GAP || i + 1 == self.sizes.len() {
                return (i, (offset - top) / height.max(1.0));
            }
            top += height + GAP;
        }
        (0, 0.0)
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
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let t = *p.tokens();
    let bar_h = p.s(22.0).min(area.h);
    let body = Rect::new(area.x, area.y, area.w, area.h - bar_h);
    view.body = body;
    let zoom = view.zoom;
    let dpi = p.scale;
    let Some(pdf) = &mut view.pdf else {
        return;
    };
    pdf.layout(body, zoom, dpi);
    for i in pdf.wanted(body) {
        let Ok(index) = u32::try_from(i) else {
            continue;
        };
        let w = (pdf.sizes[i].0 * pdf.scale).round();
        let h = pdf.page_height(i);
        let rect = Rect::new(
            body.x + ((body.w - w) * 0.5).floor() - pdf.scroll_x,
            body.y + pdf.top(i) - pdf.scroll,
            w,
            h,
        );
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
    hits.push(HitRegion {
        id: WidgetId::ViewerImage,
        rect: body,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });

    let bar = Rect::new(area.x, body.bottom(), area.w, bar_h);
    p.rect(bar, rgba(t.surface, 1.0), None, 0.0, area);
    let percent = pdf.scale / (POINT * dpi) * 100.0;
    let label = p.styled(&format!("{percent:.0}%"), CAPTION, None);
    let x = bar.right() - label.width - p.s(SPACE[4]);
    p.emit_centered_y(&label, x, bar.y, bar.h, rgba(t.text_muted, 1.0), bar);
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
