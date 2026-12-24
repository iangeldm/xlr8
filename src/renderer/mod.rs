//! GPU renderer: wgpu surface, device and queue, and the instanced cell
//! passes that draw the terminal grid.

mod atlas;
mod cursor;
mod drawing;
mod fonts;
mod grid;
mod image;
mod overlay;
pub mod palette;
mod text_gamma;

pub use self::grid::{
    GridLayout, Highlights, ProjectedRow, ProjectedRowsSnapshot, ViewportInsets, has_damage,
    snapshot_projected_rows,
};

use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use bytemuck::{Pod, Zeroable};
use winit::dpi::PhysicalSize;
use winit::window::Window;

use self::atlas::{AtlasEntry, GlyphAtlas};
use self::cursor::CursorState;
use self::fonts::FontStyle;
pub use self::fonts::{FontParams, FontSet, RasterStats};
use self::grid::{BgInstance, DecoInstance, GlyphInstance, GlyphSource, GridInstances};
use self::image::ImageStore;
pub use self::image::VRAM_BUDGET;
use self::overlay::{BarInstances, Overlay, bar_instances};
pub use self::overlay::{BarStyle, OverlayBar};
use self::palette::Palette;
use crate::bench::FrameStats;
use crate::config::theme::Theme;
use crate::media::{DecodedImage, ImageId};
use crate::ui::primitives::{RectInstance, UiDrawList, UiGlyphInstance};

/// Background pass shader.
const BG_SHADER: &str = include_str!("shaders/bg.wgsl");

/// Glyph pass shader.
const GLYPH_SHADER: &str = include_str!("shaders/glyph.wgsl");

/// Decoration pass shader (underlines, strikethrough).
const DECO_SHADER: &str = include_str!("shaders/deco.wgsl");

/// UI SDF rounded rectangle pass shader.
const UI_RECT_SHADER: &str = include_str!("shaders/ui_rect.wgsl");

/// UI free-positioned glyph pass shader.
const UI_GLYPH_SHADER: &str = include_str!("shaders/ui_glyph.wgsl");

/// Environment variable that forces a present mode: `mailbox`, `fifo` or
/// `immediate`.
const PRESENT_MODE_ENV: &str = "XLR8_PRESENT_MODE";

/// Outcome of a render attempt that the caller must react to.
#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    /// The GPU ran out of memory; the app cannot continue.
    OutOfMemory,
}

/// Cell size and in-cell positions, in physical pixels. All values are
/// whole numbers; positions are measured from the top of the cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    pub underline_pos: f32,
    pub underline_thickness: f32,
    pub strikeout_pos: f32,
}

/// Uniforms shared by the cell passes (`Globals` in the shaders).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Globals {
    /// Surface size in physical pixels.
    screen: [f32; 2],
    /// Cell size in physical pixels.
    cell: [f32; 2],
    /// Grid top-left offset in physical pixels (`[insets.left + padding, insets.top + padding]`).
    origin: [f32; 2],
    /// Block cursor cell (col, row), or `[-1, -1]` without one.
    cursor: [i32; 2],
    /// Glyph color under the block cursor (normalized sRGB).
    cursor_text: [f32; 4],
    /// Grid columns, to map an instance slot back to its cell.
    cols: u32,
    /// Enhanced contrast of the text coverage correction (SPEC 11).
    text_contrast: f32,
    /// Vertical offset of the grid passes, in physical pixels: the fraction
    /// of a line of a smooth scroll (SPEC 12).
    scroll_dy: f32,
    _pad: u32,
    /// Gamma correction ratios of the text coverage correction.
    text_gamma: [f32; 4],
}

/// Render pipelines of the cell passes, with their bind groups and uniforms.
struct Pipelines {
    globals: wgpu::Buffer,
    bg: wgpu::RenderPipeline,
    bg_bind_group: wgpu::BindGroup,
    glyph: wgpu::RenderPipeline,
    /// Uses `bg_bind_group` (globals only).
    deco: wgpu::RenderPipeline,
    /// Uses `bg_bind_group` (globals only).
    ui_rect: wgpu::RenderPipeline,
    /// Uses `glyph_bind_group` (globals + shared atlas).
    ui_glyph: wgpu::RenderPipeline,
    glyph_layout: wgpu::BindGroupLayout,
    glyph_bind_group: wgpu::BindGroup,
}

/// [`GlyphSource`] backed by the real fonts and the GPU atlas.
struct AtlasGlyphs<'a> {
    fonts: &'a mut FontSet,
    atlas: &'a mut GlyphAtlas,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
}

impl GlyphSource for AtlasGlyphs<'_> {
    fn glyph(&mut self, cluster: &str, style: FontStyle) -> Option<AtlasEntry> {
        self.fonts
            .glyph(self.atlas, self.device, self.queue, cluster, style)
    }
}

/// First atlas shape slot of the xlr8 logo's color layers.
const LOGO_SHAPE_BASE: u32 = 0x100;
/// First atlas shape slot of the tool logos' color layers: brand, variant
/// and color in the bits below.
const BRAND_SHAPE_BASE: u32 = 0x10000;
/// First atlas shape slot of the colored file and folder icons (SPEC 18):
/// icon index, variant and color layer in the bits below.
const FILE_ICON_SHAPE_BASE: u32 = 0x40000;
/// First atlas shape slot of the Stats rings: the share in the bits below.
const RING_SHAPE_BASE: u32 = 0x80000;

/// The font, glyph and size (as bits) of an emoji of the interface.
type EmojiKey = (cosmic_text::fontdb::ID, u16, u32);

/// Emoji kept as textures before they are all dropped.
const MAX_EMOJI: usize = 1024;

/// An emoji of the interface, as its font paints it.
#[derive(Debug, Clone, Copy)]
struct Emoji {
    id: ImageId,
    /// Right of the pen and up from the baseline.
    corner: [f32; 2],
    size: [f32; 2],
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    clear_color: wgpu::Color,
    /// Opacity of the window's background (v1.10.0).
    opacity: f32,
    /// The mode that lets the desktop show through, if the driver has one.
    see_through: Option<wgpu::CompositeAlphaMode>,
    /// The mode without transparency.
    opaque_mode: wgpu::CompositeAlphaMode,
    /// Draws the surfaces of a translucent window; created with it.
    backdrop_pipeline: Option<wgpu::RenderPipeline>,
    ui_backdrops: Option<wgpu::Buffer>,
    /// Colors of the active theme.
    palette: Palette,
    fonts: FontSet,
    atlas: GlyphAtlas,
    /// Layers of the logo mark per pixel size: atlas shape slot and color.
    logo_layers: std::collections::HashMap<u16, Vec<(u8, crate::config::theme::Rgb)>>,
    /// Layers of the tool logos per brand, variant and pixel size.
    #[allow(clippy::type_complexity)]
    brand_layers: std::collections::HashMap<(u8, bool, u16), Vec<(u8, crate::config::theme::Rgb)>>,
    /// Layers of the colored file/folder icons per icon, variant and pixel size.
    #[allow(clippy::type_complexity)]
    file_icon_layers:
        std::collections::HashMap<(u8, bool, u16), Vec<(u8, crate::config::theme::Rgb)>>,
    grid: GridInstances,
    pipelines: Pipelines,
    cell: CellMetrics,
    /// Window scale factor.
    scale: f32,
    /// Inner padding on all four sides, in logical pixels (config).
    padding: f32,
    /// Space reserved for chrome bars outside the terminal viewport, in
    /// physical pixels.
    insets: ViewportInsets,
    /// Rebuild every line on the next update (DPI change, atlas reset).
    full_damage: bool,
    cursor: CursorState,
    /// When the cursor blink phase changes next; `None` when not blinking.
    next_blink: Option<Instant>,
    /// GPU adapter, for the bench report.
    adapter: wgpu::AdapterInfo,
    /// Frame times; `Some` only in `--bench`, so normal use pays nothing.
    stats: Option<FrameStats>,
    /// Start of the frame being measured (set in `update_grid`).
    frame_start: Option<Instant>,
    /// Cursor instances, outside `grid` so that the cursor never damages a
    /// line: the block fill (drawn over the grid backgrounds) and up to
    /// [`cursor::MAX_DECO`] strokes (drawn over the glyphs).
    cursor_bg: wgpu::Buffer,
    cursor_deco: wgpu::Buffer,
    /// Scrollbar (and later bell and overlay row), with its own buffer.
    overlay: Overlay,
    overlay_deco: wgpu::Buffer,
    /// Overlay row background (one instance).
    overlay_bg: wgpu::Buffer,
    /// Overlay row glyphs, sized like the grid (`rows * cols` slots) so each
    /// glyph sits in the slot of its cell: the glyph shader derives the cell
    /// from the slot index.
    overlay_glyphs: Option<wgpu::Buffer>,
    /// Overlay row instances built by the last `update_grid`.
    bar: Option<BarInstances>,
    /// Growing vertex buffers for the UI pass (rects and glyphs).
    ui_rects: Option<wgpu::Buffer>,
    ui_glyphs: Option<wgpu::Buffer>,
    ui_images: Option<wgpu::Buffer>,
    /// Textures of the images shown (SPEC 23).
    images: ImageStore,
    /// The emoji of the interface by font, glyph and size; `None` for the
    /// ones their font has no colors for (SPEC 41).
    emoji: std::collections::HashMap<EmojiKey, Option<Emoji>>,
    /// When true (blocks view active), skip the native terminal grid pass so
    /// only projected block rows and UI layers are drawn.
    suppress_native_grid: bool,
    /// Fraction of a line of a smooth scroll, in physical pixels (SPEC 12).
    grid_scroll_dy: f32,
    /// Where a smooth cursor is, relative to its cell, in physical pixels.
    cursor_offset: [f32; 2],
}

impl Renderer {
    /// Creates the surface for `window` and the GPU device. Blocks until the
    /// adapter and device are ready (startup only).
    pub fn new(
        window: Arc<Window>,
        theme: &Theme,
        font: &FontParams,
        padding: f32,
        power_preference: crate::config::GpuPowerPreference,
    ) -> Result<Self, Box<dyn Error>> {
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window)?;
        let wgpu_pref = match power_preference {
            crate::config::GpuPowerPreference::LowPower => wgpu::PowerPreference::LowPower,
            crate::config::GpuPowerPreference::HighPerformance => {
                wgpu::PowerPreference::HighPerformance
            }
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu_pref,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        }))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("xlr8 device"),
                required_limits: wgpu::Limits {
                    // Large images keep more of their pixels (SPEC 23).
                    max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d,
                    ..Default::default()
                },
                ..Default::default()
            }))?;

        let caps = surface.get_capabilities(&adapter);
        let format =
            choose_format(&caps.formats).ok_or("surface reports no supported texture formats")?;
        let requested = std::env::var(PRESENT_MODE_ENV).ok();
        let (present_mode, warning) =
            choose_present_mode(&caps.present_modes, requested.as_deref());
        if let Some(warning) = warning {
            log::warn!("{warning}");
        }
        // Metal calls PostMultiplied what it composites as premultiplied.
        let see_through = [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
        ]
        .into_iter()
        .find(|mode| caps.alpha_modes.contains(mode));
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode: caps
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: Vec::new(),
        };
        surface.configure(&device, &config);
        log::debug!(
            "renderer ready: {} ({:?}), format {format:?}, present mode {present_mode:?}, alpha {:?}",
            adapter.get_info().name,
            adapter.get_info().backend,
            caps.alpha_modes
        );

        let palette = Palette::from(theme);
        let mut grid = GridInstances::new();
        grid.set_palette(palette.clone());
        let mut fonts = FontSet::new(scale, font);
        let cell = fonts.cell_metrics();
        log::debug!(
            "cell size: {}x{} px, baseline {}",
            cell.width,
            cell.height,
            cell.baseline
        );
        let atlas = GlyphAtlas::new(&device);
        let pipelines = Pipelines::new(&device, format, &atlas);
        let cursor_bg = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("xlr8 cursor instance"),
            size: std::mem::size_of::<BgInstance>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cursor_deco = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("xlr8 cursor strokes"),
            size: (cursor::MAX_DECO * std::mem::size_of::<DecoInstance>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let overlay_deco = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("xlr8 overlay strokes"),
            size: (overlay::MAX_DECO * std::mem::size_of::<DecoInstance>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let overlay_bg = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("xlr8 overlay row bg"),
            size: std::mem::size_of::<BgInstance>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            surface,
            device,
            queue,
            clear_color: clear_color(palette.background, format.is_srgb(), 1.0),
            opacity: 1.0,
            see_through,
            opaque_mode: config.alpha_mode,
            backdrop_pipeline: None,
            ui_backdrops: None,
            palette,
            cursor_bg,
            cursor_deco,
            overlay: Overlay::default(),
            overlay_deco,
            overlay_bg,
            overlay_glyphs: None,
            bar: None,
            ui_rects: None,
            ui_glyphs: None,
            ui_images: None,
            images: ImageStore::new(format),
            emoji: std::collections::HashMap::new(),
            suppress_native_grid: false,
            grid_scroll_dy: 0.0,
            cursor_offset: [0.0; 2],
            config,
            fonts,
            atlas,
            logo_layers: std::collections::HashMap::new(),
            brand_layers: std::collections::HashMap::new(),
            file_icon_layers: std::collections::HashMap::new(),
            grid,
            pipelines,
            cell,
            cursor: CursorState::new(),
            next_blink: None,
            adapter: adapter.get_info(),
            stats: None,
            frame_start: None,
            scale,
            padding,
            insets: ViewportInsets::default(),
            full_damage: true,
        })
    }

    /// Mutable access to the font set for UI text shaping.
    // Used by UI builders in Steps 5–7.
    pub fn fonts_mut(&mut self) -> &mut FontSet {
        &mut self.fonts
    }

    /// Rasterizes every glyph of `shaped` into the shared atlas and pushes its
    /// [`UiGlyphInstance`]s into `out` at top-left `pos` (physical pixels).
    // Used by UI builders in Steps 5–7.
    /// Draws a tool logo at `px` (square) with its top-left at `pos`, in
    /// its own colors at `alpha`: the variant for a light (`light`) or dark
    /// background. Its color layers are rasterized once per size into the
    /// atlas.
    #[allow(clippy::too_many_arguments)]
    pub fn emit_brand(
        &mut self,
        brand: crate::ui::brands::Brand,
        light: bool,
        pos: [f32; 2],
        px: f32,
        alpha: f32,
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        let size = px
            .round()
            .clamp(1.0, f32::from(crate::ui::brands::MAX_SIZE)) as u16;
        let slot_key = |slot: u8| {
            BRAND_SHAPE_BASE
                | (u32::from(brand.index()) << 9)
                | (u32::from(light) << 8)
                | u32::from(slot)
        };
        let cache_key = (brand.index(), light, size);
        let cached = self.brand_layers.get(&cache_key).is_some_and(|layers| {
            layers
                .iter()
                .all(|&(slot, _)| self.atlas.get_shape((slot_key(slot), size)).is_some())
        });
        if !cached {
            let mut present = Vec::new();
            for layer in brand.layers(light, size) {
                let bitmap = atlas::GlyphBitmap {
                    width: u32::from(size),
                    height: u32::from(size),
                    left: 0,
                    top: 0,
                    alpha: &layer.mask,
                };
                if self
                    .atlas
                    .insert_shape(
                        &self.device,
                        &self.queue,
                        (slot_key(layer.slot), size),
                        &bitmap,
                    )
                    .is_none()
                {
                    return;
                }
                present.push((layer.slot, layer.color));
            }
            self.sync_atlas_events();
            self.brand_layers.insert(cache_key, present);
        }
        let Some(layers) = self.brand_layers.get(&cache_key) else {
            return;
        };
        let pos = [pos[0].round(), pos[1].round()];
        for &(slot, color) in layers {
            let Some(entry) = self.atlas.get_shape((slot_key(slot), size)) else {
                continue;
            };
            let w = f32::from(entry.size[0]);
            let h = f32::from(entry.size[1]);
            let u0 = f32::from(entry.uv[0]);
            let v0 = f32::from(entry.uv[1]);
            out.push_glyph(UiGlyphInstance {
                pos,
                size: [w, h],
                uv_min: [u0, v0],
                uv_max: [u0 + w, v0 + h],
                color: crate::ui::layout::rgba(color, alpha),
                clip,
            });
        }
    }

    /// Draws a colored file or folder icon at `px` (square, integer pixels)
    /// with its top-left at `pos`, at `alpha`. Its color layers are rasterized
    /// once per size into the glyph atlas (shape slots from
    /// [`FILE_ICON_SHAPE_BASE`]).
    #[allow(clippy::too_many_arguments)]
    pub fn emit_file_icon(
        &mut self,
        icon: crate::ui::files::file_icons::ColorIcon,
        light: bool,
        pos: [f32; 2],
        px: f32,
        alpha: f32,
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        let size =
            px.round()
                .clamp(1.0, f32::from(crate::ui::files::file_icons::MAX_SIZE)) as u16;
        let slot_key = |slot: u8| {
            FILE_ICON_SHAPE_BASE
                | (u32::from(icon.index()) << 9)
                | (u32::from(light) << 8)
                | u32::from(slot)
        };
        let cache_key = (icon.index(), light, size);
        let cached = self.file_icon_layers.get(&cache_key).is_some_and(|layers| {
            layers
                .iter()
                .all(|&(slot, _)| self.atlas.get_shape((slot_key(slot), size)).is_some())
        });
        if !cached {
            let mut present = Vec::new();
            for layer in icon.layers(light, size) {
                let bitmap = atlas::GlyphBitmap {
                    width: u32::from(size),
                    height: u32::from(size),
                    left: 0,
                    top: 0,
                    alpha: &layer.mask,
                };
                if self
                    .atlas
                    .insert_shape(
                        &self.device,
                        &self.queue,
                        (slot_key(layer.slot), size),
                        &bitmap,
                    )
                    .is_none()
                {
                    return;
                }
                present.push((layer.slot, layer.color));
            }
            self.sync_atlas_events();
            self.file_icon_layers.insert(cache_key, present);
        }
        let Some(layers) = self.file_icon_layers.get(&cache_key) else {
            return;
        };
        let pos = [pos[0].round(), pos[1].round()];
        for &(slot, color) in layers {
            let Some(entry) = self.atlas.get_shape((slot_key(slot), size)) else {
                continue;
            };
            let w = f32::from(entry.size[0]);
            let h = f32::from(entry.size[1]);
            let u0 = f32::from(entry.uv[0]);
            let v0 = f32::from(entry.uv[1]);
            out.push_glyph(UiGlyphInstance {
                pos,
                size: [w, h],
                uv_min: [u0, v0],
                uv_max: [u0 + w, v0 + h],
                color: crate::ui::layout::rgba(color, alpha),
                clip,
            });
        }
    }

    /// Draws a ring of `px` (square) with its top-left at `pos`, `share` of
    /// the way round from the top. Each share is rasterized once per size
    /// into the atlas.
    pub fn emit_ring(
        &mut self,
        share: f32,
        pos: [f32; 2],
        px: f32,
        color: [f32; 4],
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        use crate::ui::stats::{RING_MAX, RING_STEPS, ring_mask};
        let size = px.round().clamp(1.0, f32::from(RING_MAX)) as u16;
        let step = (share.clamp(0.0, 1.0) * RING_STEPS as f32).round() as u32;
        if step == 0 {
            return;
        }
        let key = (RING_SHAPE_BASE | step, size);
        let entry = match self.atlas.get_shape(key) {
            Some(entry) => entry,
            None => {
                let mask = ring_mask(size, step as f32 / RING_STEPS as f32);
                let bitmap = atlas::GlyphBitmap {
                    width: u32::from(size),
                    height: u32::from(size),
                    left: 0,
                    top: 0,
                    alpha: &mask,
                };
                let entry = self
                    .atlas
                    .insert_shape(&self.device, &self.queue, key, &bitmap);
                self.sync_atlas_events();
                let Some(entry) = entry else { return };
                entry
            }
        };
        let side = [f32::from(entry.size[0]), f32::from(entry.size[1])];
        let uv = [f32::from(entry.uv[0]), f32::from(entry.uv[1])];
        out.push_glyph(UiGlyphInstance {
            pos: [pos[0].round(), pos[1].round()],
            size: side,
            uv_min: uv,
            uv_max: [uv[0] + side[0], uv[1] + side[1]],
            color,
            clip,
        });
    }

    /// Draws the xlr8 logo at `px` (square) with its top-left at `pos`, at
    /// `alpha`. Its color layers are rasterized once per size into the atlas
    /// (shape slots from [`LOGO_SHAPE_BASE`]).
    pub fn emit_logo(
        &mut self,
        pos: [f32; 2],
        px: f32,
        alpha: f32,
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        let size = px.round().clamp(1.0, f32::from(crate::ui::logo::MAX_SIZE)) as u16;
        let cached = self.logo_layers.get(&size).is_some_and(|layers| {
            layers.iter().all(|&(slot, _)| {
                self.atlas
                    .get_shape((LOGO_SHAPE_BASE + u32::from(slot), size))
                    .is_some()
            })
        });
        if !cached {
            let mut present = Vec::new();
            for layer in crate::ui::logo::layers(size) {
                let bitmap = atlas::GlyphBitmap {
                    width: u32::from(size),
                    height: u32::from(size),
                    left: 0,
                    top: 0,
                    alpha: &layer.mask,
                };
                let key = (LOGO_SHAPE_BASE + u32::from(layer.slot), size);
                if self
                    .atlas
                    .insert_shape(&self.device, &self.queue, key, &bitmap)
                    .is_none()
                {
                    return;
                }
                present.push((layer.slot, layer.color));
            }
            self.sync_atlas_events();
            self.logo_layers.insert(size, present);
        }
        let Some(layers) = self.logo_layers.get(&size) else {
            return;
        };
        let pos = [pos[0].round(), pos[1].round()];
        for &(slot, color) in layers {
            let Some(entry) = self
                .atlas
                .get_shape((LOGO_SHAPE_BASE + u32::from(slot), size))
            else {
                continue;
            };
            let w = f32::from(entry.size[0]);
            let h = f32::from(entry.size[1]);
            let u0 = f32::from(entry.uv[0]);
            let v0 = f32::from(entry.uv[1]);
            out.push_glyph(UiGlyphInstance {
                pos,
                size: [w, h],
                uv_min: [u0, v0],
                uv_max: [u0 + w, v0 + h],
                color: crate::ui::layout::rgba(color, alpha),
                clip,
            });
        }
    }

    /// Draws the icon glyph of `shaped` with its rasterized bitmap (its ink,
    /// not the font's em box) centered in `slot` (`[x, y, w, h]`), on whole
    /// pixels. Icon glyphs do not fill their em box evenly, so centering the
    /// box left icons a pixel or two off inside their button backgrounds.
    pub fn emit_ui_icon(
        &mut self,
        shaped: &crate::ui::text::ShapedText,
        slot: [f32; 4],
        color: [f32; 4],
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        let Some(g) = shaped.glyphs.first() else {
            return;
        };
        let Some(entry) = self.fonts.ui_glyph(
            &mut self.atlas,
            &self.device,
            &self.queue,
            g.font_id,
            g.glyph_id,
            g.size_px,
        ) else {
            return;
        };
        if entry.size[0] == 0 || entry.size[1] == 0 {
            return;
        }
        let w = f32::from(entry.size[0]);
        let h = f32::from(entry.size[1]);
        let x = (slot[0] + (slot[2] - w) * 0.5).round();
        let y = (slot[1] + (slot[3] - h) * 0.5).round();
        let u0 = f32::from(entry.uv[0]);
        let v0 = f32::from(entry.uv[1]);
        out.push_glyph(UiGlyphInstance {
            pos: [x, y],
            size: [w, h],
            uv_min: [u0, v0],
            uv_max: [u0 + w, v0 + h],
            color,
            clip,
        });
    }

    pub fn emit_ui_text(
        &mut self,
        shaped: &crate::ui::text::ShapedText,
        pos: [f32; 2],
        color: [f32; 4],
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        // Whole-pixel origin: with the whole-pixel glyph positions of
        // `ShapedText`, every glyph, its baseline and an icon's box land on
        // the pixel grid (SPEC 11).
        let pos = [pos[0].round(), pos[1].round()];
        for g in shaped.glyphs.iter() {
            if g.emoji && self.emit_emoji(g, pos, color[3], clip, out) {
                continue;
            }
            let Some(entry) = self.fonts.ui_glyph(
                &mut self.atlas,
                &self.device,
                &self.queue,
                g.font_id,
                g.glyph_id,
                g.size_px,
            ) else {
                continue;
            };
            if entry.size[0] == 0 || entry.size[1] == 0 {
                continue;
            }
            let x = (pos[0] + g.x + f32::from(entry.offset[0])).round();
            let y = (pos[1] + g.y - f32::from(entry.offset[1])).round();
            let w = f32::from(entry.size[0]);
            let h = f32::from(entry.size[1]);
            let u0 = f32::from(entry.uv[0]);
            let v0 = f32::from(entry.uv[1]);
            out.push_glyph(UiGlyphInstance {
                pos: [x, y],
                size: [w, h],
                uv_min: [u0, v0],
                uv_max: [u0 + w, v0 + h],
                color,
                clip,
            });
        }
        let events = self.atlas.take_events();
        if events.texture_changed {
            self.pipelines.rebind_atlas(&self.device, &self.atlas);
        }
        if events.reset {
            self.full_damage = true;
        }
    }

    /// Draws an emoji in its own colors. `false` when its font has none: it
    /// draws as any other glyph.
    fn emit_emoji(
        &mut self,
        g: &crate::ui::text::PositionedGlyph,
        pos: [f32; 2],
        alpha: f32,
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) -> bool {
        let key = (g.font_id, g.glyph_id, g.size_px.to_bits());
        let known = match self.emoji.get(&key) {
            // The memory limit of the images may have freed it.
            Some(Some(emoji)) if !self.images.contains(emoji.id) => None,
            known => known.copied(),
        };
        let emoji = known.unwrap_or_else(|| {
            let emoji = self.load_emoji(g);
            self.emoji.insert(key, emoji);
            emoji
        });
        let Some(emoji) = emoji else {
            return false;
        };
        let x = (pos[0] + g.x + emoji.corner[0]).round();
        let y = (pos[1] + g.y - emoji.corner[1]).round();
        out.push_emoji(emoji.id, [x, y], emoji.size, clip, alpha);
        true
    }

    fn load_emoji(&mut self, g: &crate::ui::text::PositionedGlyph) -> Option<Emoji> {
        let (image, corner) = self.fonts.color_glyph(g.font_id, g.glyph_id, g.size_px)?;
        let id = ImageId::next();
        self.upload_image(id, &image).then_some(Emoji {
            id,
            corner,
            size: [image.width as f32, image.height as f32],
        })
    }

    /// Frees the emoji of the interface: their sizes changed, or they are
    /// too many.
    fn clear_emoji(&mut self) {
        for (_, emoji) in self.emoji.drain() {
            if let Some(emoji) = emoji {
                self.images.free(emoji.id);
            }
        }
    }

    /// Size of one terminal cell, in physical pixels.
    pub fn cell(&self) -> CellMetrics {
        self.cell
    }

    /// Inner padding in physical pixels: the configured padding scaled and rounded to
    /// whole pixels so the grid stays pixel-aligned.
    pub fn padding(&self) -> f32 {
        padding_px(self.padding, self.scale)
    }

    /// Window scale factor.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Surface dimensions `(width, height)` in physical pixels.
    pub fn surface_size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    /// Space reserved for chrome bars, in physical pixels.
    pub fn insets(&self) -> ViewportInsets {
        self.insets
    }

    /// Updates the space reserved for chrome bars. Returns whether the insets
    /// changed (the caller then resizes the terminal and PTY).
    // Used by top bar / status bar in subsequent steps.
    pub fn set_insets(&mut self, insets: ViewportInsets) -> bool {
        if insets == self.insets {
            return false;
        }
        self.insets = insets;
        self.full_damage = true;
        true
    }

    /// Cell size and grid offset, for pixel ↔ cell conversion.
    pub fn layout(&self) -> GridLayout {
        let padding = padding_px(self.padding, self.scale);
        GridLayout {
            cell: self.cell,
            origin: [self.insets.left + padding, self.insets.top + padding],
        }
    }

    /// Consumes pending atlas texture/reset events, rebinding the atlas when
    /// the texture was replaced and scheduling full grid damage on reset.
    fn sync_atlas_events(&mut self) {
        let events = self.atlas.take_events();
        if events.texture_changed {
            self.pipelines.rebind_atlas(&self.device, &self.atlas);
        }
        if events.reset {
            self.full_damage = true;
        }
    }

    /// Applies a new window scale factor (DPI change): font size and cell
    /// metrics follow it, the atlas is emptied and every line is rebuilt on
    /// the next update. The caller resizes the terminal and PTY with the new
    /// [`Renderer::cell`] and [`Renderer::padding`].
    pub fn set_scale(&mut self, scale: f32) {
        if scale == self.scale {
            return;
        }
        self.scale = scale;
        self.fonts.set_scale(scale);
        self.cell = self.fonts.cell_metrics();
        self.atlas.clear(&self.device);
        self.logo_layers.clear();
        self.brand_layers.clear();
        self.file_icon_layers.clear();
        self.clear_emoji();
        self.sync_atlas_events();
        self.full_damage = true;
        log::debug!(
            "scale factor {scale}: cell size {}x{} px",
            self.cell.width,
            self.cell.height
        );
    }

    /// Applies new font settings and padding (config reload). Glyphs are
    /// rasterized again (atlas emptied, every line rebuilt). Returns whether
    /// the cell size or padding changed: the caller then resizes the terminal
    /// and PTY with the new [`Renderer::cell`] and [`Renderer::padding`].
    pub fn set_font(&mut self, font: &FontParams, padding: f32) -> bool {
        let mut resized = false;
        if self.fonts.params() != font {
            resized |= self.fonts.set_params(font);
            self.cell = self.fonts.cell_metrics();
            self.atlas.clear(&self.device);
            self.logo_layers.clear();
            self.brand_layers.clear();
            self.file_icon_layers.clear();
            self.clear_emoji();
            self.sync_atlas_events();
            self.full_damage = true;
            log::debug!(
                "font {} px: cell size {}x{} px",
                font.size,
                self.cell.width,
                self.cell.height
            );
        }
        if padding != self.padding {
            self.padding = padding;
            self.full_damage = true;
            resized = true;
        }
        resized
    }

    /// Rebuilds every line on the next update (terminal options changed:
    /// the visible history may have moved).
    pub fn damage_all(&mut self) {
        self.full_damage = true;
    }

    /// Applies a new theme (config reload): palette, clear color and every
    /// line rebuilt.
    pub fn set_theme(&mut self, theme: &Theme) {
        let palette = Palette::from(theme);
        if palette == self.palette {
            return;
        }
        self.clear_color = clear_color(
            palette.background,
            self.config.format.is_srgb(),
            self.opacity,
        );
        self.grid.set_palette(palette.clone());
        self.palette = palette;
        self.full_damage = true;
    }

    /// Makes the window's background `opacity` opaque. Returns the opacity in
    /// use: 1 when the driver cannot composite the window.
    pub fn set_opacity(&mut self, opacity: f32) -> f32 {
        let mode = self.see_through.filter(|_| opacity < 1.0);
        let opacity = if mode.is_some() { opacity } else { 1.0 };
        if opacity == self.opacity {
            return opacity;
        }
        self.opacity = opacity;
        self.clear_color = clear_color(
            self.palette.background,
            self.config.format.is_srgb(),
            opacity,
        );
        let mode = mode.unwrap_or(self.opaque_mode);
        if self.config.alpha_mode != mode {
            self.config.alpha_mode = mode;
            self.surface.configure(&self.device, &self.config);
        }
        if opacity < 1.0 && self.backdrop_pipeline.is_none() {
            self.backdrop_pipeline =
                Some(self.pipelines.backdrop(&self.device, self.config.format));
        }
        opacity
    }

    /// Reconfigures the surface for the new window size. Zero sizes
    /// (minimized window) and unchanged dimensions are ignored.
    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0
            || size.height == 0
            || (size.width == self.config.width && size.height == self.config.height)
        {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Starts recording frame times (`--bench`).
    pub fn enable_stats(&mut self) {
        self.stats = Some(FrameStats::default());
    }

    /// Frame times recorded since [`Renderer::enable_stats`].
    /// First-use glyph rasterizing times (`--bench drawing`).
    pub fn raster_stats(&self) -> RasterStats {
        self.fonts.raster_stats()
    }

    pub fn stats(&self) -> Option<&FrameStats> {
        self.stats.as_ref()
    }

    /// GPU adapter name and graphics backend.
    pub fn adapter(&self) -> (&str, String) {
        (&self.adapter.name, format!("{:?}", self.adapter.backend))
    }

    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.config.present_mode
    }

    /// Keyboard input or PTY output happened: the cursor shows and its blink
    /// restarts.
    pub fn note_activity(&mut self, now: Instant) {
        self.cursor.note_activity(now);
    }

    /// When the next frame is due for the cursor blink, if it blinks.
    pub fn next_blink(&self) -> Option<Instant> {
        self.next_blink
    }

    /// Window focus: an unfocused window shows a hollow block cursor.
    pub fn set_focused(&mut self, focused: bool) {
        self.cursor.set_focused(focused);
    }

    /// Shows, changes or hides the overlay row from the next
    /// [`Renderer::update_grid`].
    pub fn set_bar(&mut self, bar: Option<OverlayBar>) {
        self.overlay.set_bar(bar);
    }

    /// Shows or hides the visual bell flash from the next frame.
    pub fn set_bell(&mut self, on: bool) {
        self.overlay.set_bell(on);
    }

    /// Controls whether the native terminal grid pass is skipped (true in
    /// blocks view; false in `DirectTui` and `Classic` modes).
    /// Moves the grid passes down by `dy` physical pixels (the fraction of
    /// a line of a smooth scroll; `0` at rest).
    pub fn set_grid_scroll(&mut self, dy: f32) {
        self.grid_scroll_dy = dy;
    }

    /// Draws the cursor `offset` physical pixels away from its cell (a
    /// smooth cursor sliding there; `[0, 0]` at rest).
    pub fn set_cursor_offset(&mut self, offset: [f32; 2]) {
        self.cursor_offset = offset;
    }

    /// Cell of the visible cursor, `(col, row)`, after the last
    /// [`Renderer::update_grid`].
    pub fn cursor_cell(&self) -> Option<(usize, usize)> {
        self.cursor.cell()
    }

    pub fn set_suppress_native_grid(&mut self, suppress: bool) {
        self.suppress_native_grid = suppress;
    }

    /// Emits projected terminal rows directly from `term` into `out` (zero-copy
    /// block rendering) using the shared glyph atlas and palette.
    /// Projects terminal cells from a pre-captured [`ProjectedRowsSnapshot`]
    /// into `out` without holding `term.lock()` (SPEC 20).
    pub fn emit_projected_snapshot(
        &mut self,
        snapshot: &ProjectedRowsSnapshot,
        highlights: &Highlights,
        out: &mut UiDrawList,
    ) {
        let mut glyphs = AtlasGlyphs {
            fonts: &mut self.fonts,
            atlas: &mut self.atlas,
            device: &self.device,
            queue: &self.queue,
        };
        grid::emit_projected_snapshot(
            snapshot,
            highlights,
            self.cell,
            &self.palette,
            &mut glyphs,
            out,
        );
        self.sync_atlas_events();
    }

    /// Starts the frame's clock for the benches whose frames draw no grid
    /// (the grid restarts it in [`Renderer::update_grid`]).
    pub fn mark_frame_start(&mut self) {
        if self.stats.is_some() {
            self.frame_start = Some(Instant::now());
        }
    }

    /// Rebuilds the cell instances of the lines `term` reports as damaged
    /// (all of them after a full-damage event) and resets its damage. Call
    /// with the terminal locked, then release the lock before
    /// [`Renderer::render`].
    pub fn update_grid<T: EventListener>(&mut self, term: &mut Term<T>, highlights: &Highlights) {
        if self.stats.is_some() {
            self.frame_start = Some(Instant::now());
        }
        self.cursor.update(term);
        let layout = self.layout();
        let mut glyphs = AtlasGlyphs {
            fonts: &mut self.fonts,
            atlas: &mut self.atlas,
            device: &self.device,
            queue: &self.queue,
        };
        self.grid
            .rebuild(term, highlights, &mut glyphs, layout, self.full_damage);
        self.full_damage = false;

        let events = self.atlas.take_events();
        if events.texture_changed {
            self.pipelines.rebind_atlas(&self.device, &self.atlas);
        }
        if events.reset {
            // Lines built before the reset point at dropped entries.
            let mut glyphs = AtlasGlyphs {
                fonts: &mut self.fonts,
                atlas: &mut self.atlas,
                device: &self.device,
                queue: &self.queue,
            };
            self.grid
                .rebuild(term, highlights, &mut glyphs, layout, true);
            if self.atlas.take_events().texture_changed {
                self.pipelines.rebind_atlas(&self.device, &self.atlas);
            }
        }

        self.bar = self.overlay.bar().map(|bar| {
            let mut glyphs = AtlasGlyphs {
                fonts: &mut self.fonts,
                atlas: &mut self.atlas,
                device: &self.device,
                queue: &self.queue,
            };
            let row = term.screen_lines().saturating_sub(1);
            bar_instances(bar, term.columns(), row, layout, &mut glyphs, &self.palette)
        });
        let events = self.atlas.take_events();
        if events.texture_changed {
            self.pipelines.rebind_atlas(&self.device, &self.atlas);
        }
        if events.reset {
            // Grid lines point at dropped atlas entries: rebuild next frame.
            self.full_damage = true;
        }
    }

    /// Writes the overlay row to its 1-row buffer (`cols` instances). Returns
    /// the glyph range `0..cols` to draw, or `None` without a row.
    fn upload_bar(&mut self) -> Option<std::ops::Range<u32>> {
        let bar = self.bar.as_ref()?;
        let cols = bar.glyphs.len();
        if cols == 0 {
            return None;
        }
        let size = (cols * std::mem::size_of::<GlyphInstance>()) as wgpu::BufferAddress;
        if self
            .overlay_glyphs
            .as_ref()
            .is_none_or(|buf| buf.size() != size)
        {
            self.overlay_glyphs = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("xlr8 overlay row glyphs"),
                size,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let buf = self.overlay_glyphs.as_ref()?;
        self.queue
            .write_buffer(buf, 0, bytemuck::cast_slice(&bar.glyphs));
        self.queue
            .write_buffer(&self.overlay_bg, 0, bytemuck::bytes_of(&bar.bg));
        let end = u32::try_from(cols).ok()?;
        Some(0..end)
    }

    /// Draws one frame, including any UI primitives in `ui` at the end of the
    /// same render pass.
    /// Creates the texture of `id` (SPEC 23); see [`ImageStore::upload`].
    pub fn upload_image(&mut self, id: ImageId, image: &DecodedImage) -> bool {
        self.images.upload(
            &self.device,
            &self.queue,
            &self.pipelines.globals,
            id,
            image,
        )
    }

    pub fn free_image(&mut self, id: ImageId) {
        self.images.free(id);
    }

    pub fn has_image(&self, id: ImageId) -> bool {
        self.images.contains(id)
    }

    /// Longest side an image texture may have, in pixels.
    pub fn max_image_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    /// Video memory the image textures take, in bytes.
    pub fn image_bytes(&self) -> u64 {
        self.images.bytes()
    }

    pub fn render(&mut self, ui: &mut UiDrawList) -> Result<(), RenderError> {
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            Err(wgpu::SurfaceError::OutOfMemory) => return Err(RenderError::OutOfMemory),
            Err(err) => {
                log::warn!("skipping frame: {err}");
                return Ok(());
            }
        };

        self.grid.upload(&self.device, &self.queue);
        log::debug!(
            "rebuilt {} lines, uploaded {} bytes",
            self.grid.last_rebuilt_lines(),
            self.grid.last_uploaded_bytes()
        );
        let layout = self.layout();
        self.next_blink = if self.suppress_native_grid {
            None
        } else {
            self.cursor.tick(Instant::now())
        };
        let mut cursor = self.cursor.instances(layout, self.palette.cursor);
        let sliding = self.cursor_offset != [0.0; 2];
        if sliding {
            cursor.offset(layout, self.cursor_offset);
        }
        if let Some(bg) = &cursor.bg {
            self.queue
                .write_buffer(&self.cursor_bg, 0, bytemuck::bytes_of(bg));
        }
        let overlay_deco = self.overlay.deco(
            self.config.width as f32,
            self.config.height as f32,
            self.insets,
            &self.palette,
        );
        if !overlay_deco.is_empty() {
            self.queue
                .write_buffer(&self.overlay_deco, 0, bytemuck::cast_slice(&overlay_deco));
        }
        if !cursor.deco.is_empty() {
            let deco = cursor::padded_deco(&cursor.deco);
            self.queue
                .write_buffer(&self.cursor_deco, 0, bytemuck::cast_slice(&deco));
        }
        // A block cursor under the overlay row is hidden by it; its glyph
        // color must not leak onto the row's text.
        let block_cell = self
            .cursor
            .block_cell()
            .filter(|_| !sliding)
            .filter(|&(_, row)| self.bar.as_ref().is_none_or(|bar| bar.row != row));
        let bar_slots = self.upload_bar();
        if !ui.rects.is_empty() {
            upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_rects,
                &ui.rects,
                "xlr8 ui rects",
            );
        }
        if !ui.glyphs.is_empty() {
            upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_glyphs,
                &ui.glyphs,
                "xlr8 ui glyphs",
            );
        }
        if !ui.images.is_empty() {
            upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_images,
                &ui.images,
                "xlr8 ui images",
            );
        }
        if !ui.backdrops.is_empty() {
            upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_backdrops,
                &ui.backdrops,
                "xlr8 ui backdrops",
            );
        }
        let backdrops = u32::try_from(ui.backdrops.len()).unwrap_or(0);
        self.images.frame(&ui.image_ids);
        // Taken while the layers borrow the list.
        let image_ids = std::mem::take(&mut ui.image_ids);
        let ui_layers = if ui.is_empty() { &[][..] } else { ui.layers() };
        let globals = globals(
            [self.config.width, self.config.height],
            self.cell,
            layout.origin,
            self.grid.cols(),
            block_cell,
            self.palette.cursor_text,
            self.grid_scroll_dy,
        );
        self.queue
            .write_buffer(&self.pipelines.globals, 0, bytemuck::bytes_of(&globals));

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("xlr8 frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("xlr8 main pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(self.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            #[derive(Clone, Copy, PartialEq, Eq)]
            enum PassPipe {
                Bg,
                Glyph,
                Deco,
                UiRect,
                UiGlyph,
            }
            #[derive(Clone, Copy, PartialEq, Eq)]
            enum PassBg {
                Bg,
                Glyph,
            }
            let mut active_pipe: Option<PassPipe> = None;
            let mut active_bg: Option<PassBg> = None;
            let bind_state = |pass: &mut wgpu::RenderPass<'_>,
                              active_pipe: &mut Option<PassPipe>,
                              active_bg: &mut Option<PassBg>,
                              pipe: PassPipe,
                              bg: PassBg| {
                if *active_pipe != Some(pipe) {
                    let p = match pipe {
                        PassPipe::Bg => &self.pipelines.bg,
                        PassPipe::Glyph => &self.pipelines.glyph,
                        PassPipe::Deco => &self.pipelines.deco,
                        PassPipe::UiRect => &self.pipelines.ui_rect,
                        PassPipe::UiGlyph => &self.pipelines.ui_glyph,
                    };
                    pass.set_pipeline(p);
                    *active_pipe = Some(pipe);
                }
                if *active_bg != Some(bg) {
                    let b = match bg {
                        PassBg::Bg => &self.pipelines.bg_bind_group,
                        PassBg::Glyph => &self.pipelines.glyph_bind_group,
                    };
                    pass.set_bind_group(0, b, &[]);
                    *active_bg = Some(bg);
                }
            };
            if backdrops > 0
                && let (Some(pipeline), Some(buf)) = (&self.backdrop_pipeline, &self.ui_backdrops)
            {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &self.pipelines.bg_bind_group, &[]);
                pass.set_vertex_buffer(0, buf.slice(..));
                pass.draw(0..4, 0..backdrops);
                active_bg = Some(PassBg::Bg);
            }
            if !self.suppress_native_grid {
                // A smooth scroll moves the grid passes by a fraction of a
                // line: keep them inside the terminal viewport. So does a
                // translucent window, whose panels are under the grid.
                let shifted = self.grid_scroll_dy != 0.0 || backdrops > 0;
                if shifted {
                    let (w, h) = (self.config.width, self.config.height);
                    let top = (self.insets.top.round().max(0.0) as u32).min(h);
                    let left = (self.insets.left.round().max(0.0) as u32).min(w);
                    let bottom = (self.insets.bottom.round().max(0.0) as u32).min(h - top);
                    let right = (self.insets.right.round().max(0.0) as u32).min(w - left);
                    pass.set_scissor_rect(left, top, w - left - right, h - top - bottom);
                }
                let instances = u32::try_from(self.grid.len()).unwrap_or(u32::MAX);
                if self.grid.bg_buffer().is_some() || cursor.bg.is_some() {
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::Bg,
                        PassBg::Bg,
                    );
                }
                if let Some(buf) = self.grid.bg_buffer() {
                    pass.set_vertex_buffer(0, buf.slice(..));
                    pass.draw(0..4, 0..instances);
                }
                if cursor.bg.is_some() {
                    pass.set_vertex_buffer(0, self.cursor_bg.slice(..));
                    pass.draw(0..4, 0..1);
                }
                if let Some(buf) = self.grid.glyph_buffer() {
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::Glyph,
                        PassBg::Glyph,
                    );
                    pass.set_vertex_buffer(0, buf.slice(..));
                    pass.draw(0..4, 0..instances);
                }
                if let Some(buf) = self.grid.deco_buffer() {
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::Deco,
                        PassBg::Bg,
                    );
                    pass.set_vertex_buffer(0, buf.slice(..));
                    pass.draw(0..4, 0..instances.saturating_mul(2));
                }
                if !cursor.deco.is_empty() {
                    let strokes = u32::try_from(cursor.deco.len()).unwrap_or(0);
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::Deco,
                        PassBg::Bg,
                    );
                    pass.set_vertex_buffer(0, self.cursor_deco.slice(..));
                    pass.draw(0..4, 0..strokes);
                }
                if !overlay_deco.is_empty() {
                    let count = u32::try_from(overlay_deco.len()).unwrap_or(0);
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::Deco,
                        PassBg::Bg,
                    );
                    pass.set_vertex_buffer(0, self.overlay_deco.slice(..));
                    pass.draw(0..4, 0..count);
                }
                if shifted {
                    pass.set_scissor_rect(0, 0, self.config.width, self.config.height);
                }
            }
            for layer in ui_layers {
                if !layer.rects.is_empty()
                    && let Some(buf) = &self.ui_rects
                {
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::UiRect,
                        PassBg::Bg,
                    );
                    pass.set_vertex_buffer(0, buf.slice(..));
                    pass.draw(0..4, layer.rects.clone());
                }
                if let Some(buf) = &self.ui_images {
                    for i in layer.images.clone() {
                        let id = image_ids.get(i as usize);
                        let Some((pipeline, bind_group)) = id.and_then(|&id| self.images.get(id))
                        else {
                            continue;
                        };
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, bind_group, &[]);
                        pass.set_vertex_buffer(0, buf.slice(..));
                        pass.draw(0..4, i..i + 1);
                        active_pipe = None;
                        active_bg = None;
                    }
                }
                if !layer.glyphs.is_empty()
                    && let Some(buf) = &self.ui_glyphs
                {
                    bind_state(
                        &mut pass,
                        &mut active_pipe,
                        &mut active_bg,
                        PassPipe::UiGlyph,
                        PassBg::Glyph,
                    );
                    pass.set_vertex_buffer(0, buf.slice(..));
                    pass.draw(0..4, layer.glyphs.clone());
                }
            }
            if let (Some(slots), Some(buf)) = (&bar_slots, &self.overlay_glyphs) {
                bind_state(
                    &mut pass,
                    &mut active_pipe,
                    &mut active_bg,
                    PassPipe::Bg,
                    PassBg::Bg,
                );
                pass.set_vertex_buffer(0, self.overlay_bg.slice(..));
                pass.draw(0..4, 0..1);
                bind_state(
                    &mut pass,
                    &mut active_pipe,
                    &mut active_bg,
                    PassPipe::Glyph,
                    PassBg::Glyph,
                );
                pass.set_vertex_buffer(0, buf.slice(..));
                pass.draw(0..4, slots.clone());
            }
        }
        ui.image_ids = image_ids;
        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
        if self.emoji.len() > MAX_EMOJI {
            self.clear_emoji();
        }
        if let (Some(stats), Some(start)) = (&mut self.stats, self.frame_start.take()) {
            stats.push(start.elapsed());
        }
        Ok(())
    }
}

impl Pipelines {
    /// The surfaces of a translucent window: they replace what is under
    /// them, so overlapping ones do not add up.
    fn backdrop(&self, device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("xlr8 ui backdrop layout"),
            entries: &[globals_entry()],
        });
        cell_pipeline(
            device,
            format,
            "xlr8 ui backdrop",
            UI_RECT_SHADER,
            &layout,
            RectInstance::layout(),
            None,
        )
    }

    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, atlas: &GlyphAtlas) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("xlr8 globals"),
            size: std::mem::size_of::<Globals>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_entry = globals_entry();

        let bg_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("xlr8 bg layout"),
            entries: &[globals_entry],
        });
        let bg = cell_pipeline(
            device,
            format,
            "xlr8 bg",
            BG_SHADER,
            &bg_layout,
            BgInstance::layout(),
            None,
        );
        let bg_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("xlr8 bg bind group"),
            layout: &bg_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });

        let glyph_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("xlr8 glyph layout"),
            entries: &[
                globals_entry,
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let glyph = cell_pipeline(
            device,
            format,
            "xlr8 glyph",
            GLYPH_SHADER,
            &glyph_layout,
            GlyphInstance::layout(),
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let glyph_bind_group = glyph_bind_group(device, &glyph_layout, &globals, atlas);
        // Decorations only read the globals, like the background pass.
        let deco = cell_pipeline(
            device,
            format,
            "xlr8 deco",
            DECO_SHADER,
            &bg_layout,
            DecoInstance::layout(),
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let ui_rect = cell_pipeline(
            device,
            format,
            "xlr8 ui rect",
            UI_RECT_SHADER,
            &bg_layout,
            RectInstance::layout(),
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let ui_glyph = cell_pipeline(
            device,
            format,
            "xlr8 ui glyph",
            UI_GLYPH_SHADER,
            &glyph_layout,
            UiGlyphInstance::layout(),
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        Self {
            globals,
            bg,
            bg_bind_group,
            glyph,
            glyph_layout,
            glyph_bind_group,
            deco,
            ui_rect,
            ui_glyph,
        }
    }

    /// Points the glyph pass at the current atlas texture (after it grew).
    fn rebind_atlas(&mut self, device: &wgpu::Device, atlas: &GlyphAtlas) {
        self.glyph_bind_group = glyph_bind_group(device, &self.glyph_layout, &self.globals, atlas);
    }
}

/// Binding 0 of every pass: the uniforms in [`Globals`].
fn globals_entry() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Uploads `items` into a growing GPU vertex buffer, reallocating only when
/// the buffer is too small.
fn upload_growing<I: Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buf: &mut Option<wgpu::Buffer>,
    items: &[I],
    label: &str,
) {
    let bytes: &[u8] = bytemuck::cast_slice(items);
    let needed = bytes.len() as wgpu::BufferAddress;
    if needed == 0 {
        return;
    }
    if buf.as_ref().is_none_or(|b| b.size() < needed) {
        let cap = needed.next_power_of_two().max(1024);
        *buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: cap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    if let Some(buf) = buf.as_ref() {
        queue.write_buffer(buf, 0, bytes);
    }
}

/// Instanced quad pipeline (triangle strip of 4 vertices per instance).
fn cell_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    label: &str,
    source: &str,
    bind_group_layout: &wgpu::BindGroupLayout,
    instance_layout: wgpu::VertexBufferLayout<'_>,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[bind_group_layout],
        push_constant_ranges: &[],
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[instance_layout],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    })
}

/// Uniform values for one frame. The glyph under a block cursor is drawn in
/// `cursor_text`.
fn globals(
    screen: [u32; 2],
    cell: CellMetrics,
    origin: [f32; 2],
    cols: usize,
    block_cursor: Option<(usize, usize)>,
    cursor_text: [u8; 4],
    scroll_dy: f32,
) -> Globals {
    let to_i32 = |v: usize| i32::try_from(v).unwrap_or(i32::MAX);
    Globals {
        screen: [screen[0] as f32, screen[1] as f32],
        cell: [cell.width, cell.height],
        origin,
        cursor: block_cursor.map_or([-1, -1], |(col, row)| [to_i32(col), to_i32(row)]),
        cursor_text: cursor_text.map(|c| f32::from(c) / 255.0),
        cols: u32::try_from(cols).unwrap_or(u32::MAX).max(1),
        text_contrast: text_gamma::TEXT_ENHANCED_CONTRAST,
        scroll_dy,
        _pad: 0,
        text_gamma: text_gamma::gamma_ratios(text_gamma::TEXT_GAMMA),
    }
}

/// Bind group of the glyph pass; rebuilt whenever the atlas texture changes.
fn glyph_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    atlas: &GlyphAtlas,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("xlr8 glyph bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(atlas.view()),
            },
        ],
    })
}

/// Surface format: a non-sRGB 8-bit format if available, so text blends in
/// gamma space like native rasterizers. Falls back to the first format.
fn choose_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm};
    formats
        .iter()
        .copied()
        .find(|f| matches!(f, Bgra8Unorm | Rgba8Unorm))
        .or_else(|| formats.iter().copied().find(|f| !f.is_srgb()))
        .or_else(|| formats.first().copied())
}

/// Picks the present mode: `Mailbox` if supported, else `Fifo`. `requested`
/// (the value of `XLR8_PRESENT_MODE`) forces `mailbox`, `fifo` or
/// `immediate`; an unknown or unsupported value is ignored and returned as a
/// warning message.
fn choose_present_mode(
    supported: &[wgpu::PresentMode],
    requested: Option<&str>,
) -> (wgpu::PresentMode, Option<String>) {
    use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
    let default = if supported.contains(&Mailbox) {
        Mailbox
    } else {
        Fifo
    };
    let Some(requested) = requested.map(str::trim).filter(|r| !r.is_empty()) else {
        return (default, None);
    };
    let forced = match requested.to_ascii_lowercase().as_str() {
        "mailbox" => Some(Mailbox),
        "fifo" => Some(Fifo),
        "immediate" => Some(Immediate),
        _ => None,
    };
    match forced {
        Some(mode) if supported.contains(&mode) => (mode, None),
        Some(mode) => (
            default,
            Some(format!(
                "{PRESENT_MODE_ENV}={requested}: {mode:?} is not supported, using {default:?}"
            )),
        ),
        None => (
            default,
            Some(format!(
                "{PRESENT_MODE_ENV}={requested}: unknown value (expected mailbox, fifo or immediate), using {default:?}"
            )),
        ),
    }
}

/// `padding` (logical pixels) in physical pixels for `scale`, rounded to whole
/// pixels.
fn padding_px(padding: f32, scale: f32) -> f32 {
    (padding * scale).round()
}

/// Clear color for the theme background `rgb` at `opacity`, premultiplied.
fn clear_color(rgb: [u8; 3], srgb_surface: bool, opacity: f32) -> wgpu::Color {
    let color = wgpu_color(rgb.map(|c| f64::from(c) / 255.0), srgb_surface);
    let a = f64::from(opacity);
    wgpu::Color {
        r: color.r * a,
        g: color.g * a,
        b: color.b * a,
        a,
    }
}

/// Converts sRGB components to a clear/uniform color. sRGB surfaces expect
/// linear values, so the components are linearized in that case.
fn wgpu_color(srgb: [f64; 3], srgb_surface: bool) -> wgpu::Color {
    let c = if srgb_surface {
        srgb.map(srgb_to_linear)
    } else {
        srgb
    };
    wgpu::Color {
        r: c[0],
        g: c[1],
        b: c[2],
        a: 1.0,
    }
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use wgpu::PresentMode::{AutoNoVsync, Fifo, FifoRelaxed, Immediate, Mailbox};
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8UnormSrgb, Rgba16Float};

    #[test]
    fn present_mode_prefers_mailbox_then_fifo() {
        assert_eq!(
            choose_present_mode(&[Fifo, Mailbox, Immediate], None),
            (Mailbox, None)
        );
        assert_eq!(
            choose_present_mode(&[Fifo, FifoRelaxed], None),
            (Fifo, None)
        );
        assert_eq!(
            choose_present_mode(&[Fifo, Mailbox], Some("")),
            (Mailbox, None)
        );
    }

    #[test]
    fn present_mode_override_is_honored_when_supported() {
        let supported = [Fifo, Mailbox, Immediate];
        assert_eq!(choose_present_mode(&supported, Some("fifo")), (Fifo, None));
        assert_eq!(
            choose_present_mode(&supported, Some(" Immediate ")),
            (Immediate, None)
        );
        assert_eq!(choose_present_mode(&[Fifo], Some("FIFO")), (Fifo, None));
    }

    #[test]
    fn present_mode_override_falls_back_with_warning() {
        let (mode, warning) = choose_present_mode(&[Fifo, Mailbox], Some("immediate"));
        assert_eq!(mode, Mailbox);
        assert!(warning.is_some());
        let (mode, warning) = choose_present_mode(&[Fifo, AutoNoVsync], Some("vsync"));
        assert_eq!(mode, Fifo);
        assert!(warning.is_some());
    }

    #[test]
    fn format_prefers_non_srgb() {
        assert_eq!(
            choose_format(&[Bgra8UnormSrgb, Bgra8Unorm]),
            Some(Bgra8Unorm)
        );
        assert_eq!(
            choose_format(&[Rgba8UnormSrgb, Rgba16Float]),
            Some(Rgba16Float)
        );
        assert_eq!(choose_format(&[Bgra8UnormSrgb]), Some(Bgra8UnormSrgb));
        assert_eq!(choose_format(&[]), None);
    }

    #[test]
    fn padding_scales_and_rounds() {
        assert_eq!(padding_px(4.0, 1.0), 4.0);
        assert_eq!(padding_px(4.0, 1.5), 6.0);
        assert_eq!(padding_px(4.0, 1.25), 5.0);
    }

    #[test]
    fn globals_mark_cursor_cell() {
        let cell = CellMetrics {
            width: 9.0,
            height: 18.0,
            baseline: 14.0,
            underline_pos: 16.0,
            underline_thickness: 1.0,
            strikeout_pos: 10.0,
        };
        let g = globals([800, 600], cell, [4.0, 38.0], 80, Some((3, 2)), [0; 4], 7.0);
        assert_eq!(g.cursor, [3, 2]);
        assert_eq!(g.cols, 80);
        assert_eq!(g.cell, [9.0, 18.0]);
        assert_eq!(g.origin, [4.0, 38.0]);
        assert_eq!(g.scroll_dy, 7.0);
        assert_eq!(
            globals([800, 600], cell, [4.0, 4.0], 0, None, [0; 4], 0.0).cursor,
            [-1, -1]
        );
        assert_eq!(std::mem::size_of::<Globals>(), 80);
        let g = globals([800, 600], cell, [4.0, 4.0], 80, None, [0; 4], 0.0);
        assert_eq!(g.text_contrast, 0.5);
        assert_eq!(g.text_gamma, text_gamma::gamma_ratios(1.8));
    }
}
