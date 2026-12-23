//! The image viewer (SPEC 23): a media file in a tab of the file window,
//! fitted, zoomed around the pointer and dragged.

use std::time::{Duration, Instant};

use winit::window::CursorIcon;

use crate::config::contrast::relative_luminance;
use crate::files::diff::MediaVersion;
use crate::files::document::{DocId, Stamp};
use crate::media::details::MediaDetails;
use crate::media::{Animation, DecodedImage, ImageId, MediaKind};
use crate::ui::design::{self, CAPTION, ICON_LG, SPACE};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::pdf::{self, PdfView};
use super::{ViewerAction, ViewerSearch};

/// Zoom limits of a chosen factor; fitting a huge image may go below.
pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 32.0;
/// Factor of one zoom step.
pub const ZOOM_STEP: f32 = 1.25;
/// From this factor on, the pixels show as squares.
const SHARP_ZOOM: f32 = 4.0;
/// Side of a square of the transparency checkerboard.
const CHECKER: f32 = 8.0;
/// A drawing is redrawn this long after its zoom stops changing.
const REDRAW_AFTER: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Zoom {
    /// The whole image as large as the view lets it, so a tiny one shows
    /// enlarged; a PDF, the width of its pages.
    #[default]
    Fit,
    /// Physical pixels per image pixel.
    Factor(f32),
}

/// An animation playing. Its clock only runs while it is drawn: painting a
/// frame sets when the next one is due, so a hidden tab wakes nothing.
#[derive(Debug)]
pub struct Playback {
    animation: Animation,
    index: usize,
    pub playing: bool,
    due: Option<Instant>,
    /// When the frame on screen was due: delays do not drift.
    last: Option<Instant>,
}

impl Playback {
    pub fn new(animation: Animation) -> Self {
        Self {
            animation,
            index: 0,
            playing: true,
            due: None,
            last: None,
        }
    }

    pub fn frame(&self) -> Option<&DecodedImage> {
        self.animation.frames.get(self.index)
    }

    /// The frame was painted at `now`: the next one gets its time.
    pub fn painted(&mut self, now: Instant) {
        if !self.playing || self.due.is_some() {
            return;
        }
        let delay = self
            .animation
            .delays
            .get(self.index)
            .copied()
            .unwrap_or(Duration::from_millis(100));
        let from = self
            .last
            .filter(|&at| now.saturating_duration_since(at) < delay)
            .unwrap_or(now);
        self.due = Some(from + delay);
    }

    /// Moves on when the next frame is due; `true` when it did.
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(due) = self.due.filter(|&due| now >= due) else {
            return false;
        };
        self.index = (self.index + 1) % self.animation.frames.len().max(1);
        self.last = Some(due);
        self.due = None;
        true
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Stops the clock until the next paint (paused, minimized).
    pub fn stop(&mut self) {
        self.due = None;
        self.last = None;
    }

    pub fn toggle(&mut self) {
        self.playing = !self.playing;
        self.stop();
    }
}

/// What was asked of `media-worker` for a drawing: its text (by version) at
/// a scale.
#[derive(Debug, Default)]
pub struct Drawing {
    asked: Option<(u64, u32)>,
    waiting: Option<((u64, u32), Instant)>,
    /// The request whose answer counts.
    pub request: u64,
}

impl Drawing {
    /// Whether to ask now, as request number, and if not yet, when. A new
    /// text is drawn at once; a new zoom after [`REDRAW_AFTER`] without
    /// another one.
    pub fn want(
        &mut self,
        version: u64,
        scale: f32,
        now: Instant,
    ) -> (Option<u64>, Option<Instant>) {
        let key = (version, scale.to_bits());
        if self.asked == Some(key) {
            self.waiting = None;
            return (None, None);
        }
        if self.asked.is_some_and(|(asked, _)| asked == version) {
            let due = match self.waiting {
                Some((waiting, due)) if waiting == key => due,
                _ => now + REDRAW_AFTER,
            };
            if now < due {
                self.waiting = Some((key, due));
                return (None, Some(due));
            }
        }
        self.asked = Some(key);
        self.waiting = None;
        self.request += 1;
        (Some(self.request), None)
    }

    /// Ask again, whatever was asked before.
    pub fn reset(&mut self) {
        self.asked = None;
        self.waiting = None;
    }
}

/// One media file shown in the file window.
#[derive(Debug)]
pub struct MediaView {
    pub kind: MediaKind,
    /// The read that opened it: names its work on `media-worker`.
    pub doc: DocId,
    /// The file it was decoded from.
    pub stamp: Option<Stamp>,
    /// Its texture.
    pub image: ImageId,
    pub zoom: Zoom,
    /// Offset of the image's center from the body's, in pixels.
    pub pan: [f32; 2],
    /// Size of the image in the file, once decoded.
    pub natural: Option<(u32, u32)>,
    /// Decoded and not yet uploaded.
    pub pending: Option<DecodedImage>,
    pub playback: Option<Playback>,
    pub drawing: Drawing,
    /// The pages of a PDF.
    pub pdf: Option<PdfView>,
    /// What the panel shows, once `media-worker` sent it.
    pub details: Option<Box<MediaDetails>>,
    /// An SVG shows its code instead of the image.
    pub show_source: bool,
    /// The animation was too large: only its first frame.
    pub frames_omitted: bool,
    pub error: Option<String>,
    /// The texture was freed: decode it again.
    pub reload: bool,
    /// Where it is painted.
    pub body: Rect,
    /// Where the pointer was, while dragging.
    pub drag: Option<[f32; 2]>,
    /// What it shows when that is not the file on disk: a side of a diff.
    pub version: Option<MediaVersion>,
}

impl MediaView {
    pub fn new(kind: MediaKind, doc: DocId) -> Self {
        Self {
            kind,
            doc,
            stamp: None,
            image: ImageId::next(),
            zoom: Zoom::Fit,
            pan: [0.0; 2],
            natural: None,
            pending: None,
            playback: None,
            drawing: Drawing::default(),
            pdf: None,
            details: None,
            show_source: false,
            frames_omitted: false,
            error: None,
            reload: false,
            body: Rect::default(),
            drag: None,
            version: None,
        }
    }

    /// Shows `version`, read as `doc`. Another version of the same kind keeps
    /// the zoom, and the old picture until the new one arrives.
    pub fn of_version(old: Option<Self>, version: MediaVersion, doc: DocId) -> Self {
        let mut view = old
            .filter(|view| view.kind == version.kind)
            .unwrap_or_else(|| Self::new(version.kind, doc));
        view.doc = doc;
        view.drawing.reset();
        view.error = version
            .lfs
            .then(|| "Git LFS keeps this version: only its pointer is here".to_owned());
        view.version = Some(version);
        view
    }

    /// Size in points of the PDF page being read.
    pub fn page_size(&self) -> Option<(f32, f32)> {
        let pdf = self.pdf.as_ref()?;
        pdf.sizes.get(pdf.current(self.body) as usize).copied()
    }

    /// Waiting for `media-worker`.
    pub fn loading(&self) -> bool {
        self.natural.is_none() && self.error.is_none()
    }

    /// Physical pixels per image pixel.
    pub fn scale(&self) -> f32 {
        match (self.zoom, self.natural) {
            (Zoom::Factor(factor), _) => factor,
            (Zoom::Fit, Some((w, h))) if w > 0 && h > 0 => (self.body.w / w as f32)
                .min(self.body.h / h as f32)
                .clamp(f32::MIN_POSITIVE, MAX_ZOOM),
            (Zoom::Fit, _) => 1.0,
        }
    }

    /// The image on screen.
    pub fn image_rect(&self) -> Rect {
        let (w, h) = self.natural.unwrap_or_default();
        let scale = self.scale();
        let (w, h) = (w as f32 * scale, h as f32 * scale);
        let [dx, dy] = self.clamped(self.pan);
        Rect::new(
            self.body.x + (self.body.w - w) * 0.5 + dx,
            self.body.y + (self.body.h - h) * 0.5 + dy,
            w,
            h,
        )
    }

    /// `pan` kept where the image covers the body, or centered on the axis
    /// it fits in.
    fn clamped(&self, pan: [f32; 2]) -> [f32; 2] {
        let (w, h) = self.natural.unwrap_or_default();
        let scale = self.scale();
        let limit = |size: f32, view: f32| ((size - view) * 0.5).max(0.0);
        let x = limit(w as f32 * scale, self.body.w);
        let y = limit(h as f32 * scale, self.body.h);
        [pan[0].clamp(-x, x), pan[1].clamp(-y, y)]
    }

    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan = self.clamped([self.pan[0] + dx, self.pan[1] + dy]);
    }

    /// Zooms by `factor` keeping the image point under `at` still (the
    /// body's center without one).
    pub fn zoom_by(&mut self, factor: f32, at: Option<[f32; 2]>) {
        if self.natural.is_none() {
            return;
        }
        let old = self.scale();
        // Below the minimum only when fitted so: zooming out stays there.
        let new = (old * factor).clamp(MIN_ZOOM.min(old), MAX_ZOOM);
        let center = [
            self.body.x + self.body.w * 0.5,
            self.body.y + self.body.h * 0.5,
        ];
        let at = at.unwrap_or(center);
        let ratio = new / old;
        let pan = self.clamped(self.pan);
        let toward = |i: usize| {
            let from_center = at[i] - center[i];
            from_center - (from_center - pan[i]) * ratio
        };
        let target = [toward(0), toward(1)];
        self.zoom = Zoom::Factor(new);
        self.pan = self.clamped(target);
    }

    /// Advances the animation; the frame to paint waits in `pending`.
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(playback) = &mut self.playback else {
            return false;
        };
        if !playback.tick(now) {
            return false;
        }
        self.pending = playback.frame().cloned();
        true
    }

    /// Every texture it may have.
    pub fn textures(&self) -> impl Iterator<Item = ImageId> {
        let pages = self
            .pdf
            .iter()
            .flat_map(|pdf| pdf.pages.values().chain(pdf.strip.pages.values()));
        std::iter::once(self.image).chain(pages.map(|page| page.image))
    }

    pub fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        self.pan = [0.0; 2];
    }
}

/// Draws `view` in `area`, with its size and zoom in a bar under it.
pub fn render(
    p: &mut Painter,
    view: &mut MediaView,
    search: Option<&ViewerSearch>,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let t = *p.tokens();
    if let Some(error) = view.error.clone() {
        view.body = area;
        render_failed(p, ui, hits, area, &error, view.version.is_none());
        return;
    }
    if view.pdf.is_some() {
        pdf::render(p, view, search, ui, hits, area);
        return;
    }
    let bar_h = p.s(22.0).min(area.h);
    let body = Rect::new(area.x, area.y, area.w, area.h - bar_h);
    view.body = body;
    if let Some(image) = view.pending.take()
        && !p.renderer.upload_image(view.image, &image)
    {
        view.error = Some("The image does not fit a texture".to_owned());
        return;
    }
    // Freed to make room, or uploaded to another window's renderer: an
    // animation has its frames at hand, a still image is decoded again.
    if view.natural.is_some() && !p.renderer.has_image(view.image) {
        match view.playback.as_ref().and_then(Playback::frame) {
            Some(frame) => {
                p.renderer.upload_image(view.image, frame);
            }
            None => {
                view.natural = None;
                view.reload = true;
            }
        }
    }
    let Some((width, height)) = view.natural else {
        let size = p.s(ICON_LG);
        let slot = Rect::new(body.x, body.y, body.w, body.h - size * 2.0);
        let muted = rgba(t.text_muted, 1.0);
        widgets::spinner(p, slot, size, muted, body, Instant::now());
        let label = p.styled("Decoding…", design::BODY, None);
        let x = body.x + ((body.w - label.width) * 0.5).floor();
        let y = slot.y + slot.h * 0.5 + size;
        p.emit(&label, x, y, muted, body);
        return;
    };
    let rect = view.image_rect();
    let dark = relative_luminance(p.theme.background) < 0.18;
    let cell = p.s(CHECKER);
    p.out.push_image(
        view.image,
        [rect.x, rect.y],
        [rect.w, rect.h],
        body.clip_array(),
        view.scale() >= SHARP_ZOOM,
        [cell, if dark { 1.0 } else { 0.0 }],
    );
    if let Some(playback) = &mut view.playback {
        playback.painted(Instant::now());
    }
    hits.push(HitRegion {
        id: WidgetId::ViewerImage,
        rect: body,
        cursor: CursorIcon::Grab,
        tooltip: None,
        enabled: true,
    });

    let bar = Rect::new(area.x, body.bottom(), area.w, bar_h);
    p.rect(bar, rgba(t.surface, 1.0), None, 0.0, area);
    let percent = view.scale() * 100.0;
    let weight = view
        .details
        .as_ref()
        .map(|d| format!("{} · ", super::size_label(d.file.size)))
        .unwrap_or_default();
    let text = format!("{width} × {height} px · {weight}{percent:.0}%");
    let label = p.styled(&text, CAPTION, None);
    let x = bar.right() - label.width - p.s(SPACE[4]);
    p.emit_centered_y(&label, x, bar.y, bar.h, rgba(t.text_muted, 1.0), bar);
    if let Some(playback) = &view.playback {
        let name = if playback.playing { "Pause" } else { "Play" };
        super::compact_text(
            p,
            ui,
            hits,
            x - p.s(SPACE[4]),
            bar,
            name,
            false,
            WidgetId::ViewerAction(ViewerAction::PlayPause),
        );
    } else if view.frames_omitted {
        let note = p.styled("First frame only: animation too large", CAPTION, None);
        let x = bar.x + p.s(SPACE[4]);
        p.emit_centered_y(&note, x, bar.y, bar.h, rgba(t.text_muted, 1.0), bar);
    }
}

fn render_failed(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
    error: &str,
    on_disk: bool,
) {
    let bottom = widgets::empty_state(p, body, Icon::AlertCircle, "Cannot open file", error);
    if !on_disk {
        return;
    }
    let label = "Open with system viewer";
    let width = super::button_width(p, label, false);
    let x = body.x + ((body.w - width) * 0.5).floor();
    let y = bottom + p.s(SPACE[5]);
    widgets::button(
        p,
        ui,
        hits,
        x,
        y,
        label,
        None,
        ButtonKind::Primary,
        WidgetId::ViewerAction(ViewerAction::OpenExternal),
        body,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::RasterFormat;

    fn view(natural: (u32, u32)) -> MediaView {
        let mut view = MediaView::new(MediaKind::Raster(RasterFormat::Png), 1);
        view.natural = Some(natural);
        view.body = Rect::new(0.0, 0.0, 400.0, 200.0);
        view
    }

    #[test]
    fn it_opens_filling_the_view() {
        let small = view((100, 50));
        assert_eq!(small.scale(), 4.0);
        assert_eq!(small.image_rect(), Rect::new(0.0, 0.0, 400.0, 200.0));
        // An icon, up to the largest zoom.
        assert_eq!(view((25, 20)).scale(), 10.0);
        assert_eq!(view((2, 2)).scale(), MAX_ZOOM);
        let large = view((1600, 400));
        assert_eq!(large.scale(), 0.25);
        assert_eq!(large.image_rect(), Rect::new(0.0, 50.0, 400.0, 100.0));
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut v = view((800, 400));
        v.set_zoom(Zoom::Factor(1.0));
        let at = [100.0, 50.0];
        let point = |v: &MediaView| {
            let r = v.image_rect();
            [(at[0] - r.x) / v.scale(), (at[1] - r.y) / v.scale()]
        };
        let before = point(&v);
        v.zoom_by(2.0, Some(at));
        assert_eq!(v.scale(), 2.0);
        assert_eq!(point(&v), before);
    }

    #[test]
    fn dragging_stops_at_the_edges() {
        let mut v = view((800, 100));
        v.set_zoom(Zoom::Factor(1.0));
        v.pan_by(1000.0, 1000.0);
        // Wider than the body: up to its edge. Shorter: centered.
        assert_eq!(v.pan, [200.0, 0.0]);
        assert_eq!(v.image_rect().x, 0.0);
    }

    fn playback() -> Playback {
        let frame = DecodedImage {
            width: 1,
            height: 1,
            pixels: vec![0; 4].into(),
        };
        Playback::new(Animation {
            frames: vec![frame.clone(), frame],
            delays: vec![Duration::from_millis(100); 2],
        })
    }

    #[test]
    fn a_hidden_animation_has_no_timer() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut p = playback();
        assert_eq!(p.due(), None, "never painted");
        p.painted(start);
        assert_eq!(p.due(), Some(start + ms(100)));
        assert!(!p.tick(start + ms(99)));
        assert!(p.tick(start + ms(100)));
        // Its tab is hidden: nothing paints, so nothing is due again.
        assert_eq!(p.due(), None);
        assert!(!p.tick(start + ms(10_000)));
        // Shown a little late: the delay counts from when it was due.
        p.painted(start + ms(105));
        assert_eq!(p.due(), Some(start + ms(200)));
    }

    #[test]
    fn pause_stops_the_clock() {
        let start = Instant::now();
        let mut p = playback();
        p.painted(start);
        p.toggle();
        p.painted(start);
        assert_eq!(p.due(), None);
        p.toggle();
        p.painted(start);
        assert!(p.due().is_some());
    }

    #[test]
    fn a_drawing_waits_for_the_zoom_to_settle() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Drawing::default();
        assert_eq!(d.want(0, 1.0, start), (Some(1), None));
        assert_eq!(d.want(0, 1.0, start), (None, None));
        // Zooming: each new scale restarts the wait.
        assert_eq!(d.want(0, 2.0, start), (None, Some(start + ms(100))));
        assert_eq!(
            d.want(0, 3.0, start + ms(50)),
            (None, Some(start + ms(150)))
        );
        assert_eq!(d.want(0, 3.0, start + ms(150)), (Some(2), None));
        // An edited text does not wait.
        assert_eq!(d.want(1, 3.0, start + ms(151)), (Some(3), None));
        d.reset();
        assert_eq!(d.want(1, 3.0, start + ms(152)), (Some(4), None));
    }

    #[test]
    fn zoom_stays_within_its_limits() {
        let mut v = view((100, 100));
        v.zoom_by(1000.0, None);
        assert_eq!(v.scale(), MAX_ZOOM);
        v.zoom_by(0.000_001, None);
        assert_eq!(v.scale(), MIN_ZOOM);
        // Fitted below the minimum: zooming out does not enlarge it.
        let mut huge = view((40_000, 100));
        huge.zoom_by(0.5, None);
        assert_eq!(huge.scale(), 0.01);
    }
}
