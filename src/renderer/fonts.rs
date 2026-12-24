//! Font discovery and cell metrics, on top of `cosmic-text` (fontdb + fallback)
//! and `swash`.

use std::borrow::{Borrow, Cow};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmic_text::fontdb::{self, Family, Query, Stretch, Style, Weight};
use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, FontSystem, Metrics, Shaping, SwashCache, SwashContent,
    SwashImage,
};
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform};

use super::CellMetrics;
use super::atlas::{AtlasEntry, GlyphAtlas, GlyphBitmap};
use super::drawing::{self, DrawMetrics};
use crate::config::FontConfig;
use crate::media::DecodedImage;

/// Font settings from `config.json`: family, size in logical pixels (scaled
/// by the window scale factor), line height and weights.
#[derive(Debug, Clone, PartialEq)]
pub struct FontParams {
    /// `None`: the platform default ([`PREFERRED_FAMILIES`], then fontdb's
    /// monospace family).
    pub family: Option<String>,
    pub size: f32,
    /// Multiple of the font size.
    pub line_height: f32,
    pub weight: u16,
    pub bold_weight: u16,
    /// Draw box drawing, block, mosaic, Braille and Powerline characters in
    /// code instead of taking them from the font.
    pub builtin_box_drawing: bool,
}

impl Default for FontParams {
    fn default() -> Self {
        Self::from(&FontConfig::default())
    }
}

impl From<&FontConfig> for FontParams {
    fn from(font: &FontConfig) -> Self {
        Self {
            family: font.family.clone(),
            size: font.size,
            line_height: font.line_height,
            weight: font.weight,
            bold_weight: font.bold_weight,
            builtin_box_drawing: font.builtin_box_drawing,
        }
    }
}

/// Primary font families, in order of preference. When none is installed,
/// fontdb's default monospace family is used if installed, else the first
/// installed [`MONOSPACE_FALLBACKS`] entry, else any monospaced face.
#[cfg(windows)]
const PREFERRED_FAMILIES: &[&str] = &["Cascadia Mono", "Consolas"];
#[cfg(target_os = "macos")]
const PREFERRED_FAMILIES: &[&str] = &["Menlo"];
#[cfg(not(any(windows, target_os = "macos")))]
const PREFERRED_FAMILIES: &[&str] = &[];

/// Common monospace families tried when fontdb's default monospace family
/// is not installed: cosmic-text names "Noto Sans Mono" on Linux whether or
/// not it exists, and every glyph would then fall back to another family.
const MONOSPACE_FALLBACKS: &[&str] = &["DejaVu Sans Mono", "Liberation Mono", "Ubuntu Mono"];

/// Count and total time of first-use glyph rasterizing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RasterTotals {
    pub count: u64,
    pub total: Duration,
}

impl RasterTotals {
    fn add(&mut self, elapsed: Duration) {
        self.count += 1;
        self.total += elapsed;
    }

    /// Mean time in microseconds (0 without samples).
    pub fn mean_us(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.total.as_secs_f64() * 1e6 / self.count as f64
        }
    }
}

/// First-use rasterizing times of grid glyphs (`--bench drawing`, SPEC 11):
/// classification, rasterizing and atlas upload, measured only on a miss.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RasterStats {
    /// Built-in drawing characters.
    pub builtin: RasterTotals,
    /// Font glyphs (single and composed).
    pub font: RasterTotals,
}

/// Fonts, glyph rasterizer cache and the resolved primary family.
pub struct FontSet {
    system: FontSystem,
    swash: SwashCache,
    /// Font settings in use.
    params: FontParams,
    /// Resolved primary family.
    family: String,
    /// Window scale factor.
    scale: f32,
    /// `params.size * scale`, in physical pixels.
    size_px: f32,
    /// Fallback cache: which font and glyph(s) draw each cluster.
    lookup: HashMap<ClusterKey, ClusterGlyphs>,
    /// Drawing measures and baseline of the current cell, computed on first
    /// use and dropped with `lookup`.
    draw_metrics: Option<(DrawMetrics, i32)>,
    /// First-use rasterizing times.
    raster: RasterStats,
    /// swash scaler state for synthetic bold, which `SwashCache` cannot do.
    scale_ctx: ScaleContext,
    /// Installed monospace families, listed the first time the font picker
    /// opens and kept until the next start (SPEC 10).
    monospace: Option<Arc<[String]>>,
    /// Family of [`crate::ui::text::UiFont::Preview`] text (font picker
    /// sample line); `None` uses the primary family.
    preview_family: Option<String>,
}

/// A matched face at or above this weight (or `bold_weight`, if lower) counts
/// as bold: below it, bold text is emboldened synthetically.
const BOLD_WEIGHT: u16 = 600;

/// Skew of synthetic italic, matching cosmic-text's `FAKE_ITALIC`.
const SYNTHETIC_ITALIC_DEGREES: f32 = 14.0;

/// Synthetic bold stroke growth, as a fraction of the font size.
const EMBOLDEN_FACTOR: f32 = 0.04;

/// Synthetic bold strength in pixels for `size_px` (0.6 px at 15 px).
fn embolden_strength(size_px: f32) -> f32 {
    (size_px * EMBOLDEN_FACTOR).max(0.5)
}

#[derive(Debug, Hash, Eq, PartialEq, Clone, Copy)]
pub enum FontStyle {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

impl FontStyle {
    /// Style for SGR bold (1) and italic (3).
    pub fn new(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Self::Regular,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (true, true) => Self::BoldItalic,
        }
    }

    fn is_bold(self) -> bool {
        matches!(self, Self::Bold | Self::BoldItalic)
    }

    fn is_italic(self) -> bool {
        matches!(self, Self::Italic | Self::BoldItalic)
    }
}

/// Text of one grid cell (base character + zero-width characters) in one
/// style.
#[derive(Debug, Hash, Eq, PartialEq, Clone)]
pub struct ClusterKey {
    text: Box<str>,
    style: FontStyle,
}

/// One rasterized glyph: font face, glyph, style and size.
#[derive(Debug, Hash, Eq, PartialEq, Clone, Copy)]
pub struct GlyphKey {
    font_id: fontdb::ID,
    glyph_id: u16,
    style: FontStyle,
    /// Synthetic bold or italic is applied (the face lacks the real one).
    synthetic: bool,
    /// `size_px.to_bits()`.
    size_bits: u32,
}

/// One built-in drawing character (SPEC 11) at one cell size. Style is not
/// part of the key: bold and italic draw the same bitmap.
#[derive(Debug, Hash, Eq, PartialEq, Clone, Copy)]
pub struct BuiltinKey {
    ch: char,
    width: u16,
    height: u16,
    light: u8,
}

impl BuiltinKey {
    fn new(ch: char, m: &DrawMetrics) -> Self {
        let clamp16 = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        Self {
            ch,
            width: clamp16(m.width),
            height: clamp16(m.height),
            light: u8::try_from(m.light).unwrap_or(u8::MAX),
        }
    }
}

/// How a cluster is drawn, as cached in [`FontSet`]'s lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClusterGlyphs {
    /// No installed font has it: the cell draws no glyph.
    Missing,
    /// One glyph, cached in the atlas by its [`GlyphKey`].
    Single(GlyphKey),
    /// Several glyphs (base + combining marks), composed into one bitmap and
    /// cached in the atlas by the cluster itself.
    Composed,
    /// Drawn by [`drawing::rasterize`], cached by [`BuiltinKey`].
    Builtin(BuiltinKey),
}

/// Borrowed form of [`ClusterKey`], so the fallback cache can be queried
/// with a `&str` without allocating.
pub trait ClusterRef {
    fn text(&self) -> &str;
    fn style(&self) -> FontStyle;
}

impl ClusterRef for ClusterKey {
    fn text(&self) -> &str {
        &self.text
    }

    fn style(&self) -> FontStyle {
        self.style
    }
}

impl ClusterRef for (&str, FontStyle) {
    fn text(&self) -> &str {
        self.0
    }

    fn style(&self) -> FontStyle {
        self.1
    }
}

impl<'a> Borrow<dyn ClusterRef + 'a> for ClusterKey {
    fn borrow(&self) -> &(dyn ClusterRef + 'a) {
        self
    }
}

// Hashes the same fields in the same order as the derived `Hash` of
// `ClusterKey` (`text`, then `style`), as `Borrow` requires.
impl Hash for dyn ClusterRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text().hash(state);
        self.style().hash(state);
    }
}

impl PartialEq for dyn ClusterRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text() && self.style() == other.style()
    }
}

impl Eq for dyn ClusterRef + '_ {}

/// Face metrics in font units, as read from the primary face.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FaceMetrics {
    units_per_em: f32,
    /// Advance width of `'0'`.
    advance: f32,
    ascent: f32,
    descent: f32,
    /// Baseline to top of the underline (negative: below the baseline).
    underline_offset: f32,
    /// Baseline to top of the strikeout (positive: above the baseline).
    strikeout_offset: f32,
    stroke_size: f32,
}

impl FontSet {
    /// Loads the system fonts and resolves the primary family. Blocking
    /// (font scan); call at startup only.
    pub fn new(scale: f32, params: &FontParams) -> Self {
        let mut system = FontSystem::new();
        system
            .db_mut()
            .load_font_data(crate::ui::icons::LUCIDE_TTF.to_vec());
        let family = resolve_family(system.db(), params.family.as_deref());
        log::debug!("font: {family}");
        Self {
            system,
            swash: SwashCache::new(),
            family,
            scale,
            size_px: params.size * scale,
            params: params.clone(),
            lookup: HashMap::new(),
            draw_metrics: None,
            raster: RasterStats::default(),
            scale_ctx: ScaleContext::new(),
            monospace: None,
            preview_family: None,
        }
    }

    /// Installed monospace families, sorted and without duplicates. Walks
    /// the already-loaded font database once; later calls are free.
    pub fn monospace_families(&mut self) -> Arc<[String]> {
        let db = self.system.db();
        Arc::clone(
            self.monospace
                .get_or_insert_with(|| monospace_families_in(db).into()),
        )
    }

    /// Family used by `UiFont::Preview` text. Returns whether it changed
    /// (the caller then forgets the cached preview text).
    pub fn set_preview_family(&mut self, family: Option<&str>) -> bool {
        if self.preview_family.as_deref() == family {
            return false;
        }
        self.preview_family = family.map(str::to_owned);
        true
    }

    /// Family of `UiFont::Preview` text: the preview family, else the
    /// primary one.
    pub fn preview_family(&self) -> &str {
        self.preview_family.as_deref().unwrap_or(&self.family)
    }

    /// Switches to the font size of window scale `scale`. Cached glyph
    /// choices are dropped; the caller empties the atlas.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.size_px = self.params.size * scale;
        self.lookup.clear();
        self.draw_metrics = None;
    }

    /// First-use rasterizing times since startup.
    pub fn raster_stats(&self) -> RasterStats {
        self.raster
    }

    /// Font settings in use.
    pub fn params(&self) -> &FontParams {
        &self.params
    }

    /// Resolved primary monospace family name.
    pub fn primary_family(&self) -> &str {
        &self.family
    }

    /// Mutable access to the underlying `cosmic-text` [`FontSystem`] for UI
    /// text shaping.
    pub fn font_system_mut(&mut self) -> &mut FontSystem {
        &mut self.system
    }

    /// Looks up or rasterizes one UI/icon glyph into `atlas` at `size_px`.
    // Called by Renderer::emit_ui_text in Steps 5–7.
    pub fn ui_glyph(
        &mut self,
        atlas: &mut GlyphAtlas,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        font_id: fontdb::ID,
        glyph_id: u16,
        size_px: f32,
    ) -> Option<AtlasEntry> {
        let key = GlyphKey {
            font_id,
            glyph_id,
            style: FontStyle::Regular,
            synthetic: false,
            size_bits: size_px.to_bits(),
        };
        if let Some(entry) = atlas.get(&key) {
            return Some(entry);
        }
        let (cache_key, _, _) = CacheKey::new(
            font_id,
            glyph_id,
            size_px,
            (0.0, 0.0),
            CacheKeyFlags::empty(),
        );
        let image = self.swash.get_image_uncached(&mut self.system, cache_key)?;
        let alpha = alpha_mask(image.content, &image.data);
        atlas.insert(
            device,
            queue,
            key,
            &GlyphBitmap {
                width: image.placement.width,
                height: image.placement.height,
                left: image.placement.left,
                top: image.placement.top,
                alpha: &alpha,
            },
        )
    }

    /// A glyph with colors of its own, an emoji, as premultiplied pixels, and
    /// where they go: right of the pen and up from the baseline. `None` if
    /// the face has only its shape.
    pub fn color_glyph(
        &mut self,
        font_id: fontdb::ID,
        glyph_id: u16,
        size_px: f32,
    ) -> Option<(DecodedImage, [f32; 2])> {
        let flags = CacheKeyFlags::empty();
        let (key, _, _) = CacheKey::new(font_id, glyph_id, size_px, (0.0, 0.0), flags);
        let image = self.swash.get_image_uncached(&mut self.system, key)?;
        let (width, height) = (image.placement.width, image.placement.height);
        let corner = [image.placement.left as f32, image.placement.top as f32];
        (image.content == SwashContent::Color && width > 0 && height > 0).then(|| {
            let image = DecodedImage {
                width,
                height,
                pixels: image.data.into(),
            };
            (image, corner)
        })
    }

    /// Switches to new font settings without scanning the installed fonts
    /// again (fonts installed after startup need a restart). Cached glyph
    /// choices are dropped; the caller empties the atlas. Returns whether the
    /// cell metrics changed.
    pub fn set_params(&mut self, params: &FontParams) -> bool {
        if *params == self.params {
            return false;
        }
        let before = self.cell_metrics();
        if params.family != self.params.family {
            self.family = resolve_family(self.system.db(), params.family.as_deref());
            log::debug!("font: {}", self.family);
        }
        self.params = params.clone();
        self.size_px = params.size * self.scale;
        self.lookup.clear();
        self.draw_metrics = None;
        self.cell_metrics() != before
    }

    /// Atlas entry for `cluster` in `style`, rasterizing and uploading it on
    /// first use. `None` if no font has the glyph or the atlas is full.
    pub fn glyph(
        &mut self,
        atlas: &mut GlyphAtlas,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cluster: &str,
        style: FontStyle,
    ) -> Option<AtlasEntry> {
        let query: &dyn ClusterRef = &(cluster, style);
        // Timing starts only on a miss: cache hits never read the clock.
        let mut first_use = None;
        let glyphs = match self.lookup.get(query) {
            Some(glyphs) => *glyphs,
            None => {
                first_use = Some(Instant::now());
                let glyphs = self.classify(cluster, style);
                if glyphs == ClusterGlyphs::Missing {
                    log::debug!("no font has a glyph for {cluster:?}");
                }
                self.lookup.insert(
                    ClusterKey {
                        text: cluster.into(),
                        style,
                    },
                    glyphs,
                );
                glyphs
            }
        };
        let entry = match glyphs {
            ClusterGlyphs::Missing => return None,
            ClusterGlyphs::Single(key) => match atlas.get(&key) {
                Some(entry) => return Some(entry),
                None => {
                    let start = first_use.unwrap_or_else(Instant::now);
                    let entry = self.rasterize(atlas, device, queue, key);
                    self.raster.font.add(start.elapsed());
                    entry
                }
            },
            ClusterGlyphs::Composed => match atlas.get_cluster(query) {
                Some(entry) => return Some(entry),
                None => {
                    let start = first_use.unwrap_or_else(Instant::now);
                    let entry = self.compose(atlas, device, queue, cluster, style);
                    self.raster.font.add(start.elapsed());
                    entry
                }
            },
            ClusterGlyphs::Builtin(key) => match atlas.get_builtin(&key) {
                Some(entry) => return Some(entry),
                None => {
                    let start = first_use.unwrap_or_else(Instant::now);
                    let entry = self.draw_builtin(atlas, device, queue, key);
                    self.raster.builtin.add(start.elapsed());
                    entry
                }
            },
        };
        if entry.is_none() {
            log::warn!("{cluster:?} not drawn: no room in the glyph atlas");
        }
        entry
    }

    /// Shapes `cluster` with cosmic-text's font fallback. Returns each glyph
    /// with its pen position in whole pixels (x right, y down, origin on the
    /// baseline); glyphs no font has (`.notdef`) are dropped.
    fn shape(&mut self, cluster: &str, style: FontStyle) -> Vec<(GlyphKey, i32, i32)> {
        let family = self.family.clone();
        let attrs = Attrs::new()
            .family(Family::Name(&family))
            .weight(Weight(if style.is_bold() {
                self.params.bold_weight
            } else {
                self.params.weight
            }))
            .style(if style.is_italic() {
                Style::Italic
            } else {
                Style::Normal
            });
        let mut glyphs = self.shape_with(cluster, &attrs);
        // The family has no face of this style (a variable font has one):
        // fontdb then matches another family by weight, often proportional.
        // Shape with the regular face and synthesize the style (SPEC 12).
        if style != FontStyle::Regular && glyphs.iter().any(|(id, ..)| !self.in_family(*id)) {
            let regular = attrs
                .weight(Weight(self.params.weight))
                .style(Style::Normal);
            let plain = self.shape_with(cluster, &regular);
            if !plain.is_empty() && plain.iter().all(|(id, ..)| self.in_family(*id)) {
                glyphs = plain;
            }
        }
        glyphs
            .into_iter()
            .map(|(font_id, glyph_id, x, y)| {
                let (fake_bold, fake_italic) = self.synthetic(font_id, style);
                let key = GlyphKey {
                    font_id,
                    glyph_id,
                    style,
                    synthetic: fake_bold || fake_italic,
                    size_bits: self.size_px.to_bits(),
                };
                (key, x, y)
            })
            .collect()
    }

    /// Glyphs of `cluster` shaped with `attrs`: `(font, glyph, x, y)`.
    fn shape_with(&mut self, cluster: &str, attrs: &Attrs<'_>) -> Vec<(fontdb::ID, u16, i32, i32)> {
        let mut buffer = Buffer::new_empty(Metrics::new(self.size_px, self.size_px));
        buffer.set_text(&mut self.system, cluster, attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .filter(|glyph| glyph.glyph_id != 0)
            .map(|glyph| {
                let physical = glyph.physical((0.0, 0.0), 1.0);
                (glyph.font_id, glyph.glyph_id, physical.x, physical.y)
            })
            .collect()
    }

    /// Whether face `id` belongs to the terminal family.
    fn in_family(&self, id: fontdb::ID) -> bool {
        self.system.db().face(id).is_some_and(|face| {
            face.families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&self.family))
        })
    }

    /// Whether `cluster` draws as nothing, one glyph, or several glyphs
    /// (base + combining marks) that must be composed into one bitmap.
    fn classify(&mut self, cluster: &str, style: FontStyle) -> ClusterGlyphs {
        if self.params.builtin_box_drawing
            && let Some(c) = single_builtin(cluster)
        {
            return ClusterGlyphs::Builtin(BuiltinKey::new(c, &self.draw_metrics().0));
        }
        match self.shape(cluster, style).as_slice() {
            [] => ClusterGlyphs::Missing,
            [(key, _, _)] => ClusterGlyphs::Single(*key),
            _ => ClusterGlyphs::Composed,
        }
    }

    /// Whether `style` needs synthetic bold / italic on face `font_id`.
    fn synthetic(&self, font_id: fontdb::ID, style: FontStyle) -> (bool, bool) {
        let Some(face) = self.system.db().face(font_id) else {
            return (false, false);
        };
        (
            style.is_bold() && face.weight.0 < self.params.bold_weight.min(BOLD_WEIGHT),
            style.is_italic() && face.style == Style::Normal,
        )
    }

    /// Rasterizes one glyph, applying synthetic bold / italic when the face
    /// lacks the real style.
    fn render(&mut self, key: GlyphKey) -> Option<SwashImage> {
        let (fake_bold, fake_italic) = self.synthetic(key.font_id, key.style);
        if fake_bold {
            // SwashCache can skew but not embolden: render with swash directly.
            let font = self.system.get_font(key.font_id)?;
            let mut scaler = self
                .scale_ctx
                .builder(font.as_swash())
                .size(self.size_px)
                .hint(true)
                .build();
            Render::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ])
            .format(Format::Alpha)
            .embolden(embolden_strength(self.size_px))
            .transform(fake_italic.then(|| {
                Transform::skew(
                    Angle::from_degrees(SYNTHETIC_ITALIC_DEGREES),
                    Angle::from_degrees(0.0),
                )
            }))
            .render(&mut scaler, key.glyph_id)
        } else {
            let flags = if fake_italic {
                CacheKeyFlags::FAKE_ITALIC
            } else {
                CacheKeyFlags::empty()
            };
            let (cache_key, _, _) =
                CacheKey::new(key.font_id, key.glyph_id, self.size_px, (0.0, 0.0), flags);
            self.swash.get_image_uncached(&mut self.system, cache_key)
        }
    }

    fn rasterize(
        &mut self,
        atlas: &mut GlyphAtlas,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: GlyphKey,
    ) -> Option<AtlasEntry> {
        let image = self.render(key)?;
        let alpha = alpha_mask(image.content, &image.data);
        atlas.insert(
            device,
            queue,
            key,
            &GlyphBitmap {
                width: image.placement.width,
                height: image.placement.height,
                left: image.placement.left,
                top: image.placement.top,
                alpha: &alpha,
            },
        )
    }

    /// Drawing measures and baseline of the current cell.
    fn draw_metrics(&mut self) -> (DrawMetrics, i32) {
        if let Some(m) = self.draw_metrics {
            return m;
        }
        let cell = self.cell_metrics();
        let m = (DrawMetrics::from_cell(&cell), cell.baseline as i32);
        self.draw_metrics = Some(m);
        m
    }

    /// Draws a built-in character sized to the cell and uploads it, placed
    /// at the top-left corner of the cell (`top` = baseline). A character
    /// without ink takes no atlas space.
    fn draw_builtin(
        &mut self,
        atlas: &mut GlyphAtlas,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: BuiltinKey,
    ) -> Option<AtlasEntry> {
        let (m, baseline) = self.draw_metrics();
        let canvas = drawing::rasterize(key.ch, &m)?;
        let (width, height) = if canvas.is_blank() {
            (0, 0)
        } else {
            (canvas.width, canvas.height)
        };
        atlas.insert_builtin(
            device,
            queue,
            key,
            &GlyphBitmap {
                width,
                height,
                left: 0,
                top: baseline,
                alpha: &canvas.coverage,
            },
        )
    }

    /// Rasterizes every glyph of a multi-glyph cluster (base + combining
    /// marks) and merges them into one atlas entry for the cell.
    fn compose(
        &mut self,
        atlas: &mut GlyphAtlas,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cluster: &str,
        style: FontStyle,
    ) -> Option<AtlasEntry> {
        let mut parts = Vec::new();
        for (key, x, y) in self.shape(cluster, style) {
            let Some(image) = self.render(key) else {
                continue;
            };
            parts.push(Part {
                x: x + image.placement.left,
                y: y - image.placement.top,
                width: image.placement.width,
                height: image.placement.height,
                alpha: alpha_mask(image.content, &image.data).into_owned(),
            });
        }
        let composed = composite(&parts);
        atlas.insert_cluster(
            device,
            queue,
            ClusterKey {
                text: cluster.into(),
                style,
            },
            &GlyphBitmap {
                width: composed.width,
                height: composed.height,
                left: composed.left,
                top: composed.top,
                alpha: &composed.alpha,
            },
        )
    }

    /// Integer cell metrics of the primary face at the current size.
    pub fn cell_metrics(&mut self) -> CellMetrics {
        let face = self.face_metrics().unwrap_or_else(|| {
            log::warn!("no regular face for {}, using default metrics", self.family);
            DEFAULT_FACE_METRICS
        });
        cell_metrics(face, self.size_px, self.params.line_height)
    }

    fn face_metrics(&mut self) -> Option<FaceMetrics> {
        let id = self.system.db().query(&Query {
            families: &[Family::Name(&self.family)],
            weight: Weight(self.params.weight),
            stretch: Stretch::Normal,
            style: Style::Normal,
        })?;
        let font = self.system.get_font(id)?;
        let swash = font.as_swash();
        let metrics = swash.metrics(&[]);
        let glyph = swash.charmap().map('0');
        let advance = swash.glyph_metrics(&[]).advance_width(glyph);
        (metrics.units_per_em > 0 && advance > 0.0).then_some(FaceMetrics {
            units_per_em: f32::from(metrics.units_per_em),
            advance,
            ascent: metrics.ascent,
            descent: metrics.descent,
            underline_offset: metrics.underline_offset,
            strikeout_offset: metrics.strikeout_offset,
            stroke_size: metrics.stroke_size,
        })
    }
}

/// The character of `cluster` when it is exactly one built-in drawing
/// character (no combining marks).
fn single_builtin(cluster: &str) -> Option<char> {
    let mut chars = cluster.chars();
    let c = chars.next()?;
    (chars.next().is_none() && drawing::is_builtin(c)).then_some(c)
}

/// Metrics used when the primary face cannot be read (per 1000 units/em).
const DEFAULT_FACE_METRICS: FaceMetrics = FaceMetrics {
    units_per_em: 1000.0,
    advance: 600.0,
    ascent: 800.0,
    descent: 200.0,
    underline_offset: -100.0,
    strikeout_offset: 250.0,
    stroke_size: 50.0,
};

/// One glyph bitmap placed relative to the pen (x right, y down from the
/// baseline), before composing.
struct Part {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

/// Several glyph bitmaps merged into one, placed like a swash image: `left`
/// from the pen, `top` above the baseline.
#[derive(Debug, PartialEq)]
struct Composed {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

/// Merges `parts` into their bounding box, keeping the strongest coverage
/// where they overlap.
fn composite(parts: &[Part]) -> Composed {
    let drawn = || parts.iter().filter(|p| p.width > 0 && p.height > 0);
    let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
        drawn().map(|p| p.x).min(),
        drawn().map(|p| p.y).min(),
        drawn().map(|p| p.x + p.width as i32).max(),
        drawn().map(|p| p.y + p.height as i32).max(),
    ) else {
        return Composed {
            left: 0,
            top: 0,
            width: 0,
            height: 0,
            alpha: Vec::new(),
        };
    };
    let width = (x1 - x0) as u32;
    let height = (y1 - y0) as u32;
    let mut alpha = vec![0u8; width as usize * height as usize];
    for part in drawn() {
        let dx = (part.x - x0) as usize;
        let dy = (part.y - y0) as usize;
        for row in 0..part.height as usize {
            let src = &part.alpha[row * part.width as usize..][..part.width as usize];
            let dst = &mut alpha[(dy + row) * width as usize + dx..][..part.width as usize];
            for (d, s) in dst.iter_mut().zip(src) {
                *d = (*d).max(*s);
            }
        }
    }
    Composed {
        left: x0,
        top: -y0,
        width,
        height,
        alpha,
    }
}

/// Coverage bytes of a swash image. Color bitmaps (emoji) keep only their
/// alpha channel, so they draw as a mask tinted with the foreground color.
fn alpha_mask(content: SwashContent, data: &[u8]) -> Cow<'_, [u8]> {
    match content {
        SwashContent::Mask => Cow::Borrowed(data),
        SwashContent::Color => Cow::Owned(data.as_chunks::<4>().0.iter().map(|px| px[3]).collect()),
        // RGB coverage: keep the strongest channel.
        SwashContent::SubpixelMask => Cow::Owned(
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|px| px[0].max(px[1]).max(px[2]))
                .collect(),
        ),
    }
}

/// Families of `db` with a monospaced face (English name), sorted without
/// regard to case and without duplicates. The embedded icon font is left out.
pub fn monospace_families_in(db: &fontdb::Database) -> Vec<String> {
    let mut names: Vec<String> = db
        .faces()
        .filter(|face| face.monospaced)
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .filter(|name| !name.is_empty() && name != crate::ui::icons::ICON_FAMILY)
        .collect();
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Primary family: `requested` when installed (with its installed spelling),
/// else the first installed [`PREFERRED_FAMILIES`] entry, else fontdb's
/// monospace family.
fn resolve_family(db: &fontdb::Database, requested: Option<&str>) -> String {
    let installed = |name: &str| -> Option<String> {
        db.faces().find_map(|face| {
            face.families
                .iter()
                .find(|(family, _)| family.eq_ignore_ascii_case(name))
                .map(|(family, _)| family.clone())
        })
    };
    if let Some(name) = requested {
        if let Some(family) = installed(name) {
            return family;
        }
        log::warn!("font: family {name:?} is not installed; using the platform default");
    }
    let default = db.family_name(&Family::Monospace).to_owned();
    let fallback = if installed(&default).is_some() {
        default
    } else {
        MONOSPACE_FALLBACKS
            .iter()
            .find_map(|name| installed(name))
            .or_else(|| {
                db.faces()
                    .find(|face| face.monospaced)
                    .and_then(|face| face.families.first())
                    .map(|(family, _)| family.clone())
            })
            .unwrap_or(default)
    };
    pick_family(
        |name| installed(name).is_some(),
        PREFERRED_FAMILIES,
        fallback,
    )
}

/// First preferred family that `installed` reports, else `fallback`.
fn pick_family(installed: impl Fn(&str) -> bool, preferred: &[&str], fallback: String) -> String {
    preferred
        .iter()
        .find(|name| installed(name))
        .map_or(fallback, |name| (*name).to_owned())
}

/// Integer cell metrics, in physical pixels: `width = round(advance of '0')`,
/// `height = round(size_px * line_height)`, baseline centered vertically. Positions
/// are measured from the top of the cell.
fn cell_metrics(face: FaceMetrics, size_px: f32, line_height: f32) -> CellMetrics {
    let scale = size_px / face.units_per_em;
    let width = (face.advance * scale).round().max(1.0);
    let height = (size_px * line_height).round().max(1.0);
    let ascent = face.ascent * scale;
    let descent = face.descent.abs() * scale;
    let baseline = ((height - (ascent + descent)) / 2.0 + ascent).round();
    let thickness = (face.stroke_size * scale).round().max(1.0);
    let underline_pos = (baseline - face.underline_offset * scale)
        .round()
        .clamp(0.0, height - thickness);
    let strikeout_offset = if face.strikeout_offset > 0.0 {
        face.strikeout_offset * scale
    } else {
        ascent * 0.3
    };
    let strikeout_pos = (baseline - strikeout_offset)
        .round()
        .clamp(0.0, height - thickness);
    CellMetrics {
        width,
        height,
        baseline,
        underline_pos,
        underline_thickness: thickness,
        strikeout_pos,
    }
}

#[cfg(test)]
mod tests {
    fn face(names: &[&str], monospaced: bool) -> fontdb::FaceInfo {
        fontdb::FaceInfo {
            id: fontdb::ID::dummy(),
            source: fontdb::Source::Binary(std::sync::Arc::new(Vec::<u8>::new())),
            index: 0,
            families: names
                .iter()
                .map(|n| ((*n).to_owned(), fontdb::Language::English_UnitedStates))
                .collect(),
            post_script_name: String::new(),
            style: Style::Normal,
            weight: Weight::NORMAL,
            stretch: Stretch::Normal,
            monospaced,
        }
    }

    #[test]
    fn monospace_families_are_sorted_and_deduplicated() {
        let mut db = fontdb::Database::new();
        for info in [
            face(&["Iosevka"], true),
            face(&["Iosevka"], true), // bold face of the same family
            face(&["cascadia Mono"], true),
            face(&["Arial"], false),
            face(&["Cascadia Mono"], true),
            face(&["Fira Code", "Fira Code Localized"], true),
            face(&[crate::ui::icons::ICON_FAMILY], true),
            face(&[], true),
        ] {
            db.push_face_info(info);
        }
        let names = monospace_families_in(&db);
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names[0].eq_ignore_ascii_case("cascadia mono"));
        assert_eq!(&names[1..], ["Fira Code", "Iosevka"]);
    }

    use super::*;

    #[test]
    fn metrics_are_integers_with_centered_baseline() {
        // 2048 units/em, '0' advance 1200 (≈ Cascadia Mono), 15 px at 100 %.
        let face = FaceMetrics {
            units_per_em: 2048.0,
            advance: 1200.0,
            ascent: 1900.0,
            descent: 480.0,
            underline_offset: -260.0,
            strikeout_offset: 550.0,
            stroke_size: 100.0,
        };
        let cell = cell_metrics(face, 15.0, 1.2);
        assert_eq!(cell.width, 9.0); // 8.79
        assert_eq!(cell.height, 18.0);
        // ascent 13.92 + descent 3.52 = 17.43 → (18 - 17.43) / 2 + 13.92
        assert_eq!(cell.baseline, 14.0);
        assert_eq!(cell.underline_thickness, 1.0);
        assert_eq!(cell.underline_pos, 16.0); // 14 + 1.9
        assert_eq!(cell.strikeout_pos, 10.0); // 14 - 4.03
        for v in [cell.width, cell.height, cell.baseline, cell.underline_pos] {
            assert_eq!(v, v.round());
        }
    }

    #[test]
    fn metrics_scale_with_size() {
        let cell = cell_metrics(DEFAULT_FACE_METRICS, 22.5, 1.2);
        assert_eq!(cell.width, 14.0); // 13.5 rounds away from zero
        assert_eq!(cell.height, 27.0);
        assert!(cell.underline_pos + cell.underline_thickness <= cell.height);
    }

    #[test]
    fn line_height_sets_cell_height() {
        // 20 px font: 1.0 → 20 px rows, 1.5 → 30 px; width is unaffected.
        let tight = cell_metrics(DEFAULT_FACE_METRICS, 20.0, 1.0);
        let loose = cell_metrics(DEFAULT_FACE_METRICS, 20.0, 1.5);
        assert_eq!(tight.height, 20.0);
        assert_eq!(loose.height, 30.0);
        assert_eq!(tight.width, loose.width);
        // The glyph stays centered: extra height goes half above, half below.
        assert_eq!(loose.baseline - tight.baseline, 5.0);
        for cell in [tight, loose] {
            assert!(cell.underline_pos + cell.underline_thickness <= cell.height);
            assert!(cell.baseline <= cell.height);
        }
    }

    #[test]
    fn default_font_params_match_v0_19_0() {
        let p = FontParams::default();
        assert_eq!(p.family, None);
        assert_eq!((p.size, p.line_height), (17.0, 1.3));
        assert_eq!((p.weight, p.bold_weight), (400, 700));
    }

    #[test]
    fn light_stroke_follows_font_and_scale() {
        // Default face metrics, 15 px: 1 px at scale 1.0, 2 px at 2.0.
        for (scale, light) in [(1.0, 1), (2.0, 2)] {
            let cell = cell_metrics(DEFAULT_FACE_METRICS, 15.0 * scale, 1.2);
            assert_eq!(DrawMetrics::from_cell(&cell).light, light, "{scale}");
        }
    }

    #[test]
    fn underline_stays_inside_cell() {
        let face = FaceMetrics {
            underline_offset: -900.0,
            ..DEFAULT_FACE_METRICS
        };
        let cell = cell_metrics(face, 15.0, 1.2);
        assert_eq!(cell.underline_pos, cell.height - cell.underline_thickness);
    }

    #[test]
    fn cluster_lookup_by_str_matches_owned_key() {
        let mut lookup: HashMap<ClusterKey, u32> = HashMap::new();
        lookup.insert(
            ClusterKey {
                text: "e\u{301}".into(),
                style: FontStyle::Bold,
            },
            7,
        );
        let hit: &dyn ClusterRef = &("e\u{301}", FontStyle::Bold);
        let other_style: &dyn ClusterRef = &("e\u{301}", FontStyle::Regular);
        let other_text: &dyn ClusterRef = &("e", FontStyle::Bold);
        assert_eq!(lookup.get(hit), Some(&7));
        assert_eq!(lookup.get(other_style), None);
        assert_eq!(lookup.get(other_text), None);
    }

    #[test]
    fn glyph_key_distinguishes_style_and_size() {
        let key = GlyphKey {
            font_id: fontdb::ID::dummy(),
            glyph_id: 42,
            style: FontStyle::Regular,
            synthetic: false,
            size_bits: 15.0f32.to_bits(),
        };
        let mut set = std::collections::HashSet::new();
        set.insert(key);
        assert!(set.contains(&key));
        assert!(!set.contains(&GlyphKey {
            style: FontStyle::Italic,
            synthetic: true,
            ..key
        }));
        assert!(!set.contains(&GlyphKey {
            size_bits: 22.5f32.to_bits(),
            ..key
        }));
        assert!(!set.contains(&GlyphKey {
            glyph_id: 43,
            ..key
        }));
    }

    /// A bold or italic cell keeps the terminal family even when it has
    /// only one face (a variable font): the style is synthesized instead of
    /// falling back to a proportional font (SPEC 12).
    #[test]
    fn styles_stay_in_the_family() {
        let mut f = FontSet::new(1.0, &FontParams::default());
        let family = f.family.clone();
        for style in [FontStyle::Bold, FontStyle::Italic, FontStyle::BoldItalic] {
            for c in ["l", "a", "m"] {
                let glyphs = f.shape(c, style);
                let Some((key, _, _)) = glyphs.first() else {
                    continue;
                };
                assert!(f.in_family(key.font_id), "{c} {style:?} left {family}");
            }
        }
    }

    #[test]
    fn composite_merges_base_and_mark() {
        // Base 2x2 at the pen, 2 px tall above the baseline; a 1x1 mark 3 px
        // above the baseline, one pixel right.
        let parts = [
            Part {
                x: 0,
                y: -2,
                width: 2,
                height: 2,
                alpha: vec![10, 20, 30, 40],
            },
            Part {
                x: 1,
                y: -3,
                width: 1,
                height: 1,
                alpha: vec![255],
            },
        ];
        assert_eq!(
            composite(&parts),
            Composed {
                left: 0,
                top: 3,
                width: 2,
                height: 3,
                alpha: vec![0, 255, 10, 20, 30, 40],
            }
        );
    }

    #[test]
    fn composite_of_nothing_is_empty() {
        let empty = Part {
            x: 5,
            y: 5,
            width: 0,
            height: 0,
            alpha: Vec::new(),
        };
        assert_eq!(composite(&[empty]).width, 0);
    }

    #[test]
    fn color_bitmaps_keep_alpha_only() {
        let rgba = [10, 20, 30, 40, 50, 60, 70, 80];
        assert_eq!(&*alpha_mask(SwashContent::Color, &rgba), &[40, 80]);
        assert_eq!(&*alpha_mask(SwashContent::Mask, &[1, 2, 3]), &[1, 2, 3]);
        assert_eq!(
            &*alpha_mask(SwashContent::SubpixelMask, &[1, 9, 3, 0]),
            &[9]
        );
    }

    #[test]
    fn raster_mean_in_microseconds() {
        let mut t = RasterTotals::default();
        assert_eq!(t.mean_us(), 0.0);
        t.add(Duration::from_micros(10));
        t.add(Duration::from_micros(30));
        assert_eq!(t.count, 2);
        assert!((t.mean_us() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn builtin_is_a_single_drawing_character() {
        assert_eq!(single_builtin("█"), Some('█'));
        assert_eq!(single_builtin("█\u{301}"), None);
        assert_eq!(single_builtin("a"), None);
        assert_eq!(single_builtin(""), None);
    }

    #[test]
    fn builtin_key_ignores_style() {
        // The key has no style: `─` in bold shares the regular atlas entry.
        let m = DrawMetrics::new(9, 18, 1);
        let mut lookup = HashMap::new();
        for style in [FontStyle::Regular, FontStyle::Bold, FontStyle::BoldItalic] {
            lookup.insert(
                ClusterKey {
                    text: "█".into(),
                    style,
                },
                ClusterGlyphs::Builtin(BuiltinKey::new('█', &m)),
            );
        }
        let first = lookup.values().next().copied();
        assert!(lookup.values().all(|&g| Some(g) == first));
        assert_ne!(
            BuiltinKey::new('█', &m),
            BuiltinKey::new('█', &DrawMetrics::new(9, 23, 1))
        );
    }

    #[test]
    fn style_from_bold_and_italic() {
        assert_eq!(FontStyle::new(false, false), FontStyle::Regular);
        assert_eq!(FontStyle::new(true, false), FontStyle::Bold);
        assert_eq!(FontStyle::new(false, true), FontStyle::Italic);
        assert_eq!(FontStyle::new(true, true), FontStyle::BoldItalic);
        assert!(FontStyle::BoldItalic.is_bold() && FontStyle::BoldItalic.is_italic());
    }

    #[test]
    fn embolden_scales_with_size() {
        assert!((embolden_strength(15.0) - 0.6).abs() < 1e-6);
        assert!((embolden_strength(22.5) - 0.9).abs() < 1e-6);
        assert_eq!(embolden_strength(5.0), 0.5);
    }

    #[test]
    fn family_prefers_first_installed() {
        let installed = |name: &str| name == "Consolas";
        assert_eq!(
            pick_family(installed, &["Cascadia Mono", "Consolas"], "mono".into()),
            "Consolas"
        );
        assert_eq!(
            pick_family(|_| false, &["Cascadia Mono"], "mono".into()),
            "mono"
        );
        assert_eq!(pick_family(|_| true, &[], "mono".into()), "mono");
    }
}
