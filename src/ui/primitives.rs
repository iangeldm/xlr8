//! GPU UI primitives: instanced SDF rounded rectangles, free-positioned
//! glyphs sharing the terminal's glyph atlas, and textured images.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};

use crate::media::ImageId;

/// One SDF rounded rectangle with optional border, drop shadow, and clip rect.
/// All coordinates and radii are in physical pixels.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct RectInstance {
    /// Top-left corner in physical pixels.
    pub pos: [f32; 2],
    /// Width and height in physical pixels.
    pub size: [f32; 2],
    /// Fill color (normalized sRGB RGBA).
    pub color: [f32; 4],
    /// Border color (normalized sRGB RGBA).
    pub border_color: [f32; 4],
    /// Clip rectangle `[x, y, w, h]` in physical pixels (`w <= 0` or `h <= 0`
    /// disables clipping).
    pub clip: [f32; 4],
    /// Corner radii `[top-left, top-right, bottom-right, bottom-left]`, in
    /// physical pixels.
    pub radius: [f32; 4],
    /// Border thickness in physical pixels.
    pub border_width: f32,
    /// Soft shadow blur radius in physical pixels (`0.0` disables blur).
    pub shadow_blur: f32,
    /// Shadow offset `[dx, dy]` in physical pixels.
    pub shadow_offset: [f32; 2],
    /// Shadow color (normalized sRGB RGBA).
    pub shadow_color: [f32; 4],
}

impl RectInstance {
    // `border_width`, `shadow_blur` and `shadow_offset` are packed into a
    // single `Float32x4` attribute at location 6 (`stroke_shadow`).
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
        0 => Float32x2,
        1 => Float32x2,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }

    /// Solid axis-aligned rectangle without radius, border, shadow or clip.
    // Used by chrome bars and widgets in subsequent steps.
    pub fn solid(pos: [f32; 2], size: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            pos,
            size,
            color,
            border_color: [0.0; 4],
            clip: [0.0; 4],
            radius: [0.0; 4],
            border_width: 0.0,
            shadow_blur: 0.0,
            shadow_offset: [0.0; 2],
            shadow_color: [0.0; 4],
        }
    }
}

/// One free-positioned UI glyph sampling the shared `R8Unorm` glyph atlas.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct UiGlyphInstance {
    /// Top-left corner in physical pixels.
    pub pos: [f32; 2],
    /// Width and height in physical pixels.
    pub size: [f32; 2],
    /// Atlas texel coordinates (top-left).
    pub uv_min: [f32; 2],
    /// Atlas texel coordinates (bottom-right).
    pub uv_max: [f32; 2],
    /// Glyph tint color (normalized sRGB RGBA).
    pub color: [f32; 4],
    /// Clip rectangle `[x, y, w, h]` in physical pixels (`w <= 0` or `h <= 0`
    /// disables clipping).
    pub clip: [f32; 4],
}

impl UiGlyphInstance {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x2,
        1 => Float32x2,
        2 => Float32x2,
        3 => Float32x2,
        4 => Float32x4,
        5 => Float32x4,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One textured quad (SPEC 23). Its texture is named apart, in
/// [`UiDrawList::image_ids`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct ImageInstance {
    /// Top-left corner in physical pixels.
    pub pos: [f32; 2],
    /// Width and height in physical pixels.
    pub size: [f32; 2],
    /// Clip rectangle `[x, y, w, h]` in physical pixels (`w <= 0` or `h <= 0`
    /// disables clipping).
    pub clip: [f32; 4],
    /// `[alpha, nearest, checker, dark]`: opacity, `1.0` to sample without
    /// filtering, and the side and tone of the checkerboard behind what is
    /// transparent (`0.0` for none). `[alpha, 2.0, x, y]` for an emoji: its
    /// corner in the texture it shares.
    pub params: [f32; 4],
}

impl ImageInstance {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x2,
        1 => Float32x2,
        2 => Float32x4,
        3 => Float32x4,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One z-ordered layer in [`UiDrawList`]: its rects are drawn before its
/// glyphs, and later layers paint over earlier ones (e.g. chrome → toasts →
/// tooltips).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiLayer {
    pub rects: Range<u32>,
    pub glyphs: Range<u32>,
    /// Between the rects and the glyphs. A picture has a layer of its own
    /// (see [`UiDrawList::push_image`]); emoji do not.
    pub images: Range<u32>,
}

/// Primitives emitted for one UI frame, uploaded in two flat vertex buffers
/// and drawn layer by layer.
#[derive(Debug, Default)]
pub struct UiDrawList {
    /// The window's own surfaces while it is translucent (v1.10.0): drawn
    /// first, replacing what is under them, with premultiplied colors.
    pub backdrops: Vec<RectInstance>,
    pub rects: Vec<RectInstance>,
    pub glyphs: Vec<UiGlyphInstance>,
    pub images: Vec<ImageInstance>,
    /// The texture of each of `images`, at the same index.
    pub image_ids: Vec<ImageId>,
    /// Glyphs placed since the last `clear`, without the copied ones.
    built_glyphs: usize,
    layers: Vec<UiLayer>,
    layer_rect_start: u32,
    layer_glyph_start: u32,
    layer_image_start: u32,
}

impl UiDrawList {
    // Used when App reuses a UiDrawList across frames.
    pub fn clear(&mut self) {
        self.backdrops.clear();
        self.rects.clear();
        self.glyphs.clear();
        self.images.clear();
        self.image_ids.clear();
        self.built_glyphs = 0;
        self.layers.clear();
        self.layer_rect_start = 0;
        self.layer_glyph_start = 0;
        self.layer_image_start = 0;
    }

    /// A surface of the window itself: opaque, or `opacity` of the desktop
    /// behind it when the window is translucent.
    pub fn push_surface(&mut self, mut rect: RectInstance, opacity: f32) {
        if opacity >= 1.0 {
            self.push_rect(rect);
            return;
        }
        for color in [&mut rect.color, &mut rect.border_color] {
            *color = color.map(|c| c * opacity);
        }
        self.backdrops.push(snap_rect(rect));
    }

    // Used by chrome bars, toasts and tooltips.
    /// Pushes `rect` aligned to physical pixels (see [`snap_rect`]).
    pub fn push_rect(&mut self, rect: RectInstance) {
        self.rects.push(snap_rect(rect));
    }

    // Used by UI text and icons.
    pub fn push_glyph(&mut self, glyph: UiGlyphInstance) {
        self.built_glyphs += 1;
        self.glyphs.push(glyph);
    }

    pub fn built_glyphs(&self) -> usize {
        self.built_glyphs
    }

    /// Draws the texture `id` at `pos`, over everything pushed before and
    /// under everything pushed after. `clip` as in [`RectInstance::clip`];
    /// `nearest` shows the pixels as squares; `checker` is the side of a
    /// square of the background and `1.0` for its dark tones.
    pub fn push_image(
        &mut self,
        id: ImageId,
        pos: [f32; 2],
        size: [f32; 2],
        clip: [f32; 4],
        nearest: bool,
        checker: [f32; 2],
    ) {
        let rect = snap_rect(RectInstance::solid(pos, size, [0.0; 4]));
        self.finish_layer();
        self.images.push(ImageInstance {
            pos: rect.pos,
            size: rect.size,
            clip,
            params: [1.0, f32::from(u8::from(nearest)), checker[0], checker[1]],
        });
        self.image_ids.push(id);
        self.finish_layer();
    }

    /// Draws an emoji in the layer of the text it is part of, so a line full
    /// of them is still one layer. `origin` is its corner in the texture
    /// `sheet`, which it shares with others.
    pub fn push_emoji(
        &mut self,
        sheet: ImageId,
        origin: [u32; 2],
        pos: [f32; 2],
        size: [f32; 2],
        clip: [f32; 4],
        alpha: f32,
    ) {
        self.images.push(ImageInstance {
            pos,
            size,
            clip,
            params: [alpha, 2.0, origin[0] as f32, origin[1] as f32],
        });
        self.image_ids.push(sheet);
    }

    /// Closes the current z-layer so subsequent rects draw on top of the
    /// glyphs emitted so far.
    // Used when separating chrome, toasts and tooltips.
    pub fn finish_layer(&mut self) {
        let rect_end = u32::try_from(self.rects.len()).unwrap_or(u32::MAX);
        let glyph_end = u32::try_from(self.glyphs.len()).unwrap_or(u32::MAX);
        let image_end = u32::try_from(self.images.len()).unwrap_or(u32::MAX);
        if rect_end > self.layer_rect_start
            || glyph_end > self.layer_glyph_start
            || image_end > self.layer_image_start
        {
            self.layers.push(UiLayer {
                rects: self.layer_rect_start..rect_end,
                glyphs: self.layer_glyph_start..glyph_end,
                images: self.layer_image_start..image_end,
            });
            self.layer_rect_start = rect_end;
            self.layer_glyph_start = glyph_end;
            self.layer_image_start = image_end;
        }
    }

    /// Pushes the surface of something floating over content already drawn:
    /// in a new layer, so no earlier glyph shows through it (SPEC 22).
    pub fn push_floating(&mut self, rect: RectInstance) {
        self.finish_layer();
        self.push_rect(rect);
    }

    /// Finalizes any trailing primitives and returns the layers in draw order.
    pub fn layers(&mut self) -> &[UiLayer] {
        self.finish_layer();
        &self.layers
    }

    pub fn is_empty(&self) -> bool {
        self.backdrops.is_empty()
            && self.rects.is_empty()
            && self.glyphs.is_empty()
            && self.images.is_empty()
    }

    /// Closes the current layer and returns where the next primitives
    /// start, for [`UiDrawList::transform`] and [`UiDrawList::snapshot`].
    pub fn mark(&mut self) -> DrawMark {
        self.finish_layer();
        DrawMark {
            backdrops: self.backdrops.len(),
            layer: self.layers.len(),
            rects: self.rects.len(),
            glyphs: self.glyphs.len(),
            images: self.images.len(),
        }
    }

    /// Fades (`alpha` multiplies every color) and moves down by `dy`
    /// everything drawn between `from` and `to`: an overlay's entrance.
    pub fn transform(&mut self, from: DrawMark, to: DrawMark, alpha: f32, dy: f32) {
        for r in &mut self.rects[from.rects..to.rects] {
            fade_rect(r, alpha, dy);
        }
        for g in &mut self.glyphs[from.glyphs..to.glyphs] {
            fade_glyph(g, alpha, dy);
        }
        for i in &mut self.images[from.images..to.images] {
            fade_image(i, alpha, dy);
        }
    }

    /// Draws the primitives between `from` and `to` again on top, faded
    /// and moved by `(dx, dy)`, and hides the originals: an item being
    /// dragged (v0.17.0).
    pub fn lift(&mut self, from: DrawMark, to: DrawMark, alpha: f32, dx: f32, dy: f32) {
        let snapshot = self.snapshot(from, to);
        for r in &mut self.rects[from.rects..to.rects] {
            fade_rect(r, 0.0, 0.0);
        }
        for g in &mut self.glyphs[from.glyphs..to.glyphs] {
            fade_glyph(g, 0.0, 0.0);
        }
        for i in &mut self.images[from.images..to.images] {
            fade_image(i, 0.0, 0.0);
        }
        self.finish_layer();
        for (rects, glyphs, images) in &snapshot.layers {
            for r in rects {
                let mut r = *r;
                fade_rect(&mut r, alpha, dy);
                r.pos[0] += dx;
                shift_clip_x(&mut r.clip, dx);
                self.rects.push(r);
            }
            for g in glyphs {
                let mut g = *g;
                fade_glyph(&mut g, alpha, dy);
                g.pos[0] += dx;
                shift_clip_x(&mut g.clip, dx);
                self.glyphs.push(g);
            }
            for &(id, mut i) in images {
                fade_image(&mut i, alpha, dy);
                i.pos[0] += dx;
                shift_clip_x(&mut i.clip, dx);
                self.images.push(i);
                self.image_ids.push(id);
            }
            self.finish_layer();
        }
    }

    /// Draws again what `other` has between `from` and `to`.
    pub fn repeat(&mut self, other: &UiDrawList, from: DrawMark, to: DrawMark) {
        self.finish_layer();
        let backdrops = other.backdrops.get(from.backdrops..to.backdrops);
        self.backdrops
            .extend_from_slice(backdrops.unwrap_or_default());
        for layer in other.layers.get(from.layer..to.layer).unwrap_or_default() {
            let range = |r: &Range<u32>| r.start as usize..r.end as usize;
            self.rects
                .extend_from_slice(&other.rects[range(&layer.rects)]);
            self.glyphs
                .extend_from_slice(&other.glyphs[range(&layer.glyphs)]);
            self.images
                .extend_from_slice(&other.images[range(&layer.images)]);
            self.image_ids
                .extend_from_slice(&other.image_ids[range(&layer.images)]);
            self.finish_layer();
        }
    }

    /// Copy of the layers drawn between `from` and `to`.
    pub fn snapshot(&self, from: DrawMark, to: DrawMark) -> DrawSnapshot {
        let layers = self.layers[from.layer..to.layer]
            .iter()
            .map(|l| {
                (
                    self.rects[l.rects.start as usize..l.rects.end as usize].to_vec(),
                    self.glyphs[l.glyphs.start as usize..l.glyphs.end as usize].to_vec(),
                    (l.images.start as usize..l.images.end as usize)
                        .map(|i| (self.image_ids[i], self.images[i]))
                        .collect(),
                )
            })
            .collect();
        DrawSnapshot { layers }
    }
}

/// Position in a [`UiDrawList`] (see [`UiDrawList::mark`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrawMark {
    backdrops: usize,
    layer: usize,
    rects: usize,
    glyphs: usize,
    images: usize,
}

impl DrawMark {
    /// The layers before it.
    pub fn layer(self) -> usize {
        self.layer
    }
}

type SnapshotLayer = (
    Vec<RectInstance>,
    Vec<UiGlyphInstance>,
    Vec<(ImageId, ImageInstance)>,
);

/// Primitives copied out of a [`UiDrawList`], layer by layer.
#[derive(Debug, Clone, Default)]
pub struct DrawSnapshot {
    layers: Vec<SnapshotLayer>,
}

fn shift_clip_x(clip: &mut [f32; 4], dx: f32) {
    if clip[2] > 0.0 && clip[3] > 0.0 {
        clip[0] += dx;
    }
}

fn shift_clip(clip: &mut [f32; 4], dy: f32) {
    if clip[2] > 0.0 && clip[3] > 0.0 {
        clip[1] += dy;
    }
}

fn fade_rect(r: &mut RectInstance, alpha: f32, dy: f32) {
    r.color[3] *= alpha;
    r.border_color[3] *= alpha;
    r.shadow_color[3] *= alpha;
    r.pos[1] += dy;
    shift_clip(&mut r.clip, dy);
}

fn fade_glyph(g: &mut UiGlyphInstance, alpha: f32, dy: f32) {
    g.color[3] *= alpha;
    g.pos[1] += dy;
    shift_clip(&mut g.clip, dy);
}

fn fade_image(i: &mut ImageInstance, alpha: f32, dy: f32) {
    i.params[0] *= alpha;
    i.pos[1] += dy;
    shift_clip(&mut i.clip, dy);
}

/// Aligns `rect` to physical pixels (SPEC 11): its edges round to whole
/// pixels (`x0 = round(x)`, `x1 = round(x + w)`, same in y) and a non-zero
/// border to at least 1 px, so straight edges draw fully opaque at any
/// scale. Radii, shadow blur and shadow offset are kept.
pub fn snap_rect(mut rect: RectInstance) -> RectInstance {
    let [x, y] = rect.pos;
    let [w, h] = rect.size;
    let (x0, y0) = (x.round(), y.round());
    rect.pos = [x0, y0];
    rect.size = [(x + w).round() - x0, (y + h).round() - y0];
    if rect.border_width > 0.0 {
        rect.border_width = rect.border_width.round().max(1.0);
    }
    rect
}

#[cfg(test)]
mod tests {
    fn glyph(y: f32) -> UiGlyphInstance {
        UiGlyphInstance {
            pos: [0.0, y],
            size: [1.0, 1.0],
            uv_min: [0.0; 2],
            uv_max: [1.0; 2],
            color: [1.0; 4],
            clip: [0.0, 0.0, 10.0, 10.0],
        }
    }

    #[test]
    fn marks_transform_only_their_range_and_snapshots_copy_it() {
        let mut list = UiDrawList::default();
        list.push_rect(RectInstance::solid([0.0, 0.0], [4.0, 4.0], [1.0; 4]));
        let from = list.mark();
        list.push_rect(RectInstance::solid([0.0, 10.0], [4.0, 4.0], [1.0; 4]));
        list.push_glyph(glyph(10.0));
        let to = list.mark();
        list.push_rect(RectInstance::solid([0.0, 20.0], [4.0, 4.0], [1.0; 4]));

        list.transform(from, to, 0.5, 4.0);
        assert_eq!(list.rects[0].color[3], 1.0);
        assert_eq!(list.rects[1].color[3], 0.5);
        assert_eq!(list.rects[1].pos[1], 14.0);
        assert_eq!(list.glyphs[0].pos[1], 14.0);
        assert_eq!(list.glyphs[0].clip[1], 4.0);
        assert_eq!(list.rects[2].color[3], 1.0);

        let snap = list.snapshot(from, to);
        let (rects, glyphs, images) = &snap.layers[0];
        assert_eq!((rects.len(), glyphs.len(), images.len()), (1, 1, 0));
        assert_eq!(rects[0].color[3], 0.5);
    }

    use super::*;

    #[test]
    fn rects_snap_to_whole_pixels() {
        let mut rect = RectInstance::solid([10.4, 3.6], [20.3, 1.25], [1.0; 4]);
        rect.border_width = 0.6;
        rect.radius = [4.5; 4];
        rect.shadow_blur = 2.5;
        rect.shadow_offset = [0.5, 1.5];
        let s = snap_rect(rect);
        assert_eq!(s.pos, [10.0, 4.0]);
        // Right edge round(30.7) = 31, bottom edge round(4.85) = 5.
        assert_eq!(s.size, [21.0, 1.0]);
        assert_eq!(s.border_width, 1.0);
        assert_eq!(s.radius, [4.5; 4]);
        assert_eq!((s.shadow_blur, s.shadow_offset), (2.5, [0.5, 1.5]));
        for v in s.pos.into_iter().chain(s.size) {
            assert_eq!(v, v.round());
        }
        // No border stays without one; thick borders round.
        let mut plain = RectInstance::solid([0.0; 2], [5.0; 2], [1.0; 4]);
        assert_eq!(snap_rect(plain).border_width, 0.0);
        plain.border_width = 1.6;
        assert_eq!(snap_rect(plain).border_width, 2.0);
    }

    #[test]
    fn neighbouring_rects_share_edges_at_fractional_scales() {
        // Two rects laid side by side at scale 1.25: no gap, no overlap.
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let a = snap_rect(RectInstance::solid(
                [3.0 * scale, 0.0],
                [7.0 * scale, 1.0],
                [1.0; 4],
            ));
            let b = snap_rect(RectInstance::solid(
                [10.0 * scale, 0.0],
                [5.0 * scale, 1.0],
                [1.0; 4],
            ));
            assert_eq!(a.pos[0] + a.size[0], b.pos[0], "{scale}");
        }
    }

    #[test]
    fn pushed_rects_are_snapped() {
        let mut list = UiDrawList::default();
        list.push_rect(RectInstance::solid([0.5, 0.25], [9.3, 9.3], [1.0; 4]));
        assert_eq!(list.rects[0].pos, [1.0, 0.0]);
    }

    #[test]
    fn rect_instance_layout_matches_pod_size() {
        assert_eq!(std::mem::size_of::<RectInstance>(), 112);
        let layout = RectInstance::layout();
        assert_eq!(layout.array_stride, 112);
        assert_eq!(layout.attributes.len(), 8);
        assert_eq!(layout.attributes[0].offset, 0);
        assert_eq!(layout.attributes[1].offset, 8);
        assert_eq!(layout.attributes[2].offset, 16);
        assert_eq!(layout.attributes[3].offset, 32);
        assert_eq!(layout.attributes[4].offset, 48);
        assert_eq!(layout.attributes[5].offset, 64);
        assert_eq!(layout.attributes[6].offset, 80);
        assert_eq!(layout.attributes[7].offset, 96);
    }

    #[test]
    fn ui_glyph_instance_layout_matches_pod_size() {
        assert_eq!(std::mem::size_of::<UiGlyphInstance>(), 64);
        let layout = UiGlyphInstance::layout();
        assert_eq!(layout.array_stride, 64);
        assert_eq!(layout.attributes.len(), 6);
        assert_eq!(layout.attributes[0].offset, 0);
        assert_eq!(layout.attributes[1].offset, 8);
        assert_eq!(layout.attributes[2].offset, 16);
        assert_eq!(layout.attributes[3].offset, 24);
        assert_eq!(layout.attributes[4].offset, 32);
        assert_eq!(layout.attributes[5].offset, 48);
    }

    #[test]
    fn floating_surface_covers_the_glyphs_drawn_before_it() {
        let mut list = UiDrawList::default();
        // The code: its glyphs are already in the list.
        list.push_glyph(UiGlyphInstance::zeroed());
        list.push_floating(RectInstance::solid([0.0, 0.0], [10.0, 10.0], [1.0; 4]));
        let layers = list.layers();
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].glyphs, 0..1);
        assert_eq!(layers[1].rects, 0..1);
    }

    #[test]
    fn draw_list_splits_z_layers() {
        let mut list = UiDrawList::default();
        assert!(list.is_empty());

        list.push_rect(RectInstance::solid([0.0, 0.0], [100.0, 30.0], [1.0; 4]));
        list.push_glyph(UiGlyphInstance::zeroed());
        list.finish_layer();

        list.push_rect(RectInstance::solid([10.0, 10.0], [50.0, 20.0], [0.5; 4]));
        list.push_glyph(UiGlyphInstance::zeroed());
        list.push_glyph(UiGlyphInstance::zeroed());

        let layers = list.layers();
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].rects, 0..1);
        assert_eq!(layers[0].glyphs, 0..1);
        assert_eq!(layers[1].rects, 1..2);
        assert_eq!(layers[1].glyphs, 1..3);

        list.clear();
        assert!(list.is_empty());
        assert!(list.layers().is_empty());
    }

    #[test]
    fn emoji_stay_in_the_layer_of_their_text() {
        let mut list = UiDrawList::default();
        list.push_rect(RectInstance::solid([0.0; 2], [9.0; 2], [1.0; 4]));
        list.push_emoji(ImageId(7), [3, 5], [1.0; 2], [4.0; 2], [0.0; 4], 0.5);
        list.push_emoji(ImageId(7), [3, 5], [5.0; 2], [4.0; 2], [0.0; 4], 0.5);
        assert_eq!(list.images[0].params, [0.5, 2.0, 3.0, 5.0]);
        let layers = list.layers();
        assert_eq!(layers.len(), 1);
        assert_eq!(
            (layers[0].rects.clone(), layers[0].images.clone()),
            (0..1, 0..2)
        );
    }

    #[test]
    fn an_image_paints_between_what_is_around_it() {
        let mut list = UiDrawList::default();
        list.push_rect(RectInstance::solid([0.0; 2], [9.0; 2], [1.0; 4]));
        let from = list.mark();
        list.push_image(ImageId(7), [1.4, 1.6], [4.0; 2], [0.0; 4], true, [0.0; 2]);
        list.push_rect(RectInstance::solid([0.0; 2], [2.0; 2], [1.0; 4]));
        let to = list.mark();
        assert_eq!(list.images[0].pos, [1.0, 2.0]);
        assert_eq!(list.images[0].params, [1.0, 1.0, 0.0, 0.0]);

        list.transform(from, to, 0.5, 3.0);
        assert_eq!(list.images[0].params[0], 0.5);
        assert_eq!(list.images[0].pos[1], 5.0);

        let snapshot = list.snapshot(from, to);
        assert_eq!(snapshot.layers[0].2[0].0, ImageId(7));

        let layers = list.layers();
        assert_eq!(layers.len(), 3);
        assert_eq!((layers[0].rects.clone(), layers[0].images.len()), (0..1, 0));
        assert_eq!((layers[1].images.clone(), layers[1].rects.len()), (0..1, 0));
        assert_eq!(layers[2].rects, 1..2);
    }
}
