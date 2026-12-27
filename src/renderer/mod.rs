//! GPU renderer: wgpu surface, device and queue, and the instanced cell
//! passes that draw the terminal grid.

mod atlas;
mod cursor;
mod damage;
mod drawing;
mod emoji;
mod fonts;
mod gpu_time;
mod grid;
mod image;
mod overlay;
pub mod palette;
mod text_gamma;

pub use self::grid::{
    DrawnRows, GridLayout, Highlights, ProjectedRow, ProjectedRowsSnapshot, ViewportInsets,
    has_damage, snapshot_projected_rows,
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
use self::damage::{Area, Changes};
use self::fonts::FontStyle;
pub use self::fonts::{FontParams, FontSet, RasterStats};
use self::grid::{BgInstance, DecoInstance, GlyphInstance, GlyphSource, GridInstances};
use self::image::ImageStore;
pub use self::image::VRAM_BUDGET;
use self::overlay::{BarInstances, Overlay, bar_instances};
pub use self::overlay::{BarStyle, OverlayBar};
use self::palette::Palette;
use crate::bench::{FrameStats, RssStep};
use crate::config::theme::Theme;
use crate::media::{DecodedImage, ImageId};
use crate::ui::primitives::{RectInstance, UiDrawList, UiGlyphInstance, UiLayer};
use crate::ui::surface::LastFrame;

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

/// Video memory asked for at once, in bytes.
const GPU_BLOCK: u64 = 16 * 1024 * 1024;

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

/// Emoji kept in textures before they are all dropped.
const MAX_EMOJI: usize = 1024;

/// What the frames drawn so far took, for `--bench interact` (SPEC 43).
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameWork {
    /// Glyphs placed again: the interface's and the cells' of the grid.
    pub glyphs: u64,
    /// Bytes sent to the GPU's buffers.
    pub uploaded_bytes: u64,
}

/// More of the window than this is painted straight to it, whole.
const SCENE_PART: f32 = 0.75;

/// The last frame, to paint over it only what changes.
struct Scene {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Its glyphs, and the color under everything.
    glyph_gen: u64,
    clear: wgpu::Color,
}

pub struct Renderer {
    /// `None` until something small changes, while the window is
    /// translucent, and minimized.
    scene: Option<Scene>,
    /// The frame the buffers of the interface have, and the one of `scene`.
    drawn: Option<u64>,
    /// The uniforms the GPU has.
    globals: Option<Globals>,
    /// The native grid of that frame, beyond its cells.
    drawn_native: Vec<u8>,
    /// The overlay row of that frame, empty without one, and where it was.
    drawn_bar: (Vec<u8>, Option<Area>),
    /// The texture of an image changed since that frame.
    images_changed: bool,
    /// An opaque rectangle under each part of the window painted again.
    scene_clear: Option<wgpu::Buffer>,
    /// `Some` only in `--bench interact`.
    gpu_timer: Option<gpu_time::GpuTimer>,
    work: FrameWork,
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
    /// Layers of the colored icons (the logo, the tools and the file types)
    /// by first atlas shape and pixel size: slot and color.
    #[allow(clippy::type_complexity)]
    icon_layers: std::collections::HashMap<(u32, u16), Vec<(u8, crate::config::theme::Rgb)>>,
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
    /// The atlas was emptied while a frame was built: what it had drawn
    /// before points at nothing, so another frame follows it.
    glyphs_dropped: bool,
    /// Changes when what was drawn before may point to other glyphs.
    glyph_gen: u64,
    /// Changes with it, and with the theme.
    look_gen: u64,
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
    /// The emoji of the interface and their textures (SPEC 41).
    emoji: emoji::EmojiStore,
    /// When true (blocks view active), skip the native terminal grid pass so
    /// only projected block rows and UI layers are drawn.
    suppress_native_grid: bool,
    /// Fraction of a line of a smooth scroll, in physical pixels (SPEC 12).
    grid_scroll_dy: f32,
    /// Where a smooth cursor is, relative to its cell, in physical pixels.
    cursor_offset: [f32; 2],
}

/// The whole pixels an icon of `px` takes, up to `max`.
fn icon_size(px: f32, max: u16) -> u16 {
    px.round().clamp(1.0, f32::from(max)) as u16
}

/// The mask of an icon that fills its square of `size`.
fn square_mask(size: u16, alpha: &[u8]) -> atlas::GlyphBitmap<'_> {
    atlas::GlyphBitmap {
        width: u32::from(size),
        height: u32::from(size),
        left: 0,
        top: 0,
        alpha,
    }
}

/// `entry` of the atlas with its corner at `pos`, pixel by pixel.
fn glyph_quad(
    entry: &atlas::AtlasEntry,
    pos: [f32; 2],
    color: [f32; 4],
    clip: [f32; 4],
) -> UiGlyphInstance {
    let size = entry.size.map(f32::from);
    let uv = entry.uv.map(f32::from);
    UiGlyphInstance {
        pos,
        size,
        uv_min: uv,
        uv_max: [uv[0] + size[0], uv[1] + size[1]],
        color,
        clip,
    }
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
        time_gpu: bool,
    ) -> Result<Self, Box<dyn Error>> {
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        crate::bench::note_rss(RssStep::GpuInstance);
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
        // Only `--bench interact` asks for them (SPEC 43).
        let timestamps = if time_gpu {
            adapter.features()
                & (wgpu::Features::TIMESTAMP_QUERY
                    | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
        } else {
            wgpu::Features::empty()
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("xlr8 device"),
                required_features: timestamps,
                required_limits: wgpu::Limits {
                    // Large images keep more of their pixels (SPEC 23).
                    max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d,
                    ..Default::default()
                },
                // Blocks the size of a terminal, not of a game: half the memory at
                // rest. `MemoryUsage` saves as much, but the slowest keys take longer
                // (SPEC 43).
                memory_hints: wgpu::MemoryHints::Manual {
                    suballocated_device_memory_block_size: GPU_BLOCK..2 * GPU_BLOCK,
                },
                ..Default::default()
            }))?;

        crate::bench::note_rss(RssStep::GpuDevice);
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | (caps.usages & wgpu::TextureUsages::COPY_DST),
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
        crate::bench::note_rss(RssStep::Fonts);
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
            gpu_timer: gpu_time::GpuTimer::new(&device, &queue),
            scene: None,
            drawn: None,
            globals: None,
            drawn_native: Vec::new(),
            drawn_bar: (Vec::new(), None),
            images_changed: false,
            scene_clear: None,
            work: FrameWork::default(),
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
            emoji: emoji::EmojiStore::default(),
            suppress_native_grid: false,
            grid_scroll_dy: 0.0,
            cursor_offset: [0.0; 2],
            config,
            fonts,
            atlas,
            icon_layers: std::collections::HashMap::new(),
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
            glyph_gen: 0,
            look_gen: 0,
            glyphs_dropped: false,
        })
    }

    /// Mutable access to the font set for UI text shaping.
    // Used by UI builders in Steps 5–7.
    pub fn fonts_mut(&mut self) -> &mut FontSet {
        &mut self.fonts
    }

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
        let shape = BRAND_SHAPE_BASE | (u32::from(brand.index()) << 9) | (u32::from(light) << 8);
        let size = icon_size(px, crate::ui::brands::MAX_SIZE);
        let layers = || brand.layers(light, size);
        self.emit_layers(shape, size, layers, pos, alpha, clip, out);
    }

    /// Draws the color layers of an icon, rasterized once per size into the
    /// atlas shapes that start at `shape`.
    #[allow(clippy::too_many_arguments)]
    fn emit_layers(
        &mut self,
        shape: u32,
        size: u16,
        layers: impl FnOnce() -> Vec<crate::ui::logo::Layer>,
        pos: [f32; 2],
        alpha: f32,
        clip: [f32; 4],
        out: &mut UiDrawList,
    ) {
        let key = |slot: u8| (shape | u32::from(slot), size);
        let cached = self.icon_layers.get(&(shape, size)).is_some_and(|layers| {
            layers
                .iter()
                .all(|&(slot, _)| self.atlas.get_shape(key(slot)).is_some())
        });
        if !cached {
            let mut present = Vec::new();
            for layer in layers() {
                let bitmap = square_mask(size, &layer.mask);
                if self
                    .atlas
                    .insert_shape(&self.device, &self.queue, key(layer.slot), &bitmap)
                    .is_none()
                {
                    return;
                }
                present.push((layer.slot, layer.color));
            }
            self.sync_atlas_events();
            self.icon_layers.insert((shape, size), present);
        }
        let Some(layers) = self.icon_layers.get(&(shape, size)) else {
            return;
        };
        let pos = [pos[0].round(), pos[1].round()];
        for &(slot, color) in layers {
            if let Some(entry) = self.atlas.get_shape(key(slot)) {
                let color = crate::ui::layout::rgba(color, alpha);
                out.push_glyph(glyph_quad(&entry, pos, color, clip));
            }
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
        let shape = FILE_ICON_SHAPE_BASE | (u32::from(icon.index()) << 9) | (u32::from(light) << 8);
        let size = icon_size(px, crate::ui::files::file_icons::MAX_SIZE);
        let layers = || icon.layers(light, size);
        self.emit_layers(shape, size, layers, pos, alpha, clip, out);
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
        let size = icon_size(px, RING_MAX);
        let step = (share.clamp(0.0, 1.0) * RING_STEPS as f32).round() as u32;
        if step == 0 {
            return;
        }
        let key = (RING_SHAPE_BASE | step, size);
        let entry = match self.atlas.get_shape(key) {
            Some(entry) => entry,
            None => {
                let mask = ring_mask(size, step as f32 / RING_STEPS as f32);
                let bitmap = square_mask(size, &mask);
                let entry = self
                    .atlas
                    .insert_shape(&self.device, &self.queue, key, &bitmap);
                self.sync_atlas_events();
                let Some(entry) = entry else { return };
                entry
            }
        };
        let pos = [pos[0].round(), pos[1].round()];
        out.push_glyph(glyph_quad(&entry, pos, color, clip));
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
        let size = icon_size(px, crate::ui::logo::MAX_SIZE);
        let layers = || crate::ui::logo::layers(size);
        self.emit_layers(LOGO_SHAPE_BASE, size, layers, pos, alpha, clip, out);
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
        out.push_glyph(glyph_quad(&entry, [x, y], color, clip));
    }

    /// Rasterizes every glyph of `shaped` into the shared atlas and pushes its
    /// [`UiGlyphInstance`]s into `out` at top-left `pos` (physical pixels).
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
            // Whole pixels, as all they are made of.
            let x = pos[0] + g.x + f32::from(entry.offset[0]);
            let y = pos[1] + g.y - f32::from(entry.offset[1]);
            out.push_glyph(glyph_quad(&entry, [x, y], color, clip));
        }
        self.sync_atlas_events();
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
        let known = match self.emoji.known.get(&key) {
            // The memory limit of the images may have freed it.
            Some(Some(emoji)) if !self.images.contains(emoji.sheet) => None,
            known => known.copied(),
        };
        let emoji = known.unwrap_or_else(|| {
            let emoji = self.load_emoji(g);
            self.emoji.known.insert(key, emoji);
            emoji
        });
        let Some(emoji) = emoji else {
            return false;
        };
        let x = (pos[0] + g.x + emoji.corner[0]).round();
        let y = (pos[1] + g.y - emoji.corner[1]).round();
        out.push_emoji(emoji.sheet, emoji.origin, [x, y], emoji.size, clip, alpha);
        true
    }

    fn load_emoji(&mut self, g: &crate::ui::text::PositionedGlyph) -> Option<emoji::Emoji> {
        let (image, corner) = self.fonts.color_glyph(g.font_id, g.glyph_id, g.size_px)?;
        self.emoji.keep_sheets(|id| self.images.contains(id));
        let place = self.emoji.place(image.width, image.height);
        let (sheet, origin) = place.or_else(|| {
            let id = ImageId::next();
            let blank = emoji::blank_sheet(&image);
            if !self.upload_image(id, &blank) {
                return None;
            }
            self.emoji.add_sheet(id, blank.width, blank.height);
            self.emoji.place(image.width, image.height)
        })?;
        self.images.write_part(&self.queue, sheet, origin, &image);
        Some(emoji::Emoji {
            sheet,
            origin,
            corner,
            size: [image.width as f32, image.height as f32],
        })
    }

    /// Frees the emoji of the interface: their sizes changed, or they are
    /// too many.
    fn clear_emoji(&mut self) {
        for sheet in self.emoji.clear() {
            self.images.free(sheet);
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
            self.glyphs_dropped = true;
        }
        if events.reset || events.texture_changed {
            self.glyph_gen += 1;
            self.look_gen += 1;
        }
    }

    /// Another number: nothing drawn in an earlier frame can be repeated.
    pub fn glyph_gen(&self) -> u64 {
        self.glyph_gen
    }

    /// Everything is rasterized again, in its new size.
    fn forget_glyphs(&mut self) {
        self.atlas.clear(&self.device);
        self.icon_layers.clear();
        self.clear_emoji();
        self.glyph_gen += 1;
        self.look_gen += 1;
        self.sync_atlas_events();
        self.full_damage = true;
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
        self.forget_glyphs();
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
            self.forget_glyphs();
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
        self.look_gen += 1;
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
        if (size.width, size.height) != (self.config.width, self.config.height) {
            self.scene = None;
        }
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

    pub fn work(&self) -> FrameWork {
        self.work
    }

    /// GPU time of the frames since the last call; `None` without
    /// timestamps. Waits for the GPU.
    pub fn take_gpu_ms(&mut self) -> Option<f64> {
        let timer = self.gpu_timer.as_mut()?;
        Some(timer.take_ms(&self.device))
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

    /// With `repeat`, draws what `drawn` has if the `rows` of `term` are
    /// still the same. Otherwise returns them, for [`Self::emit_rows`]
    /// without the lock.
    pub fn repeat_or_snapshot<T: EventListener>(
        &self,
        drawn: &mut Option<Box<DrawnRows>>,
        repeat: bool,
        term: &Term<T>,
        rows: &[ProjectedRow],
        lines_to_history: u64,
        out: &mut UiDrawList,
    ) -> Option<ProjectedRowsSnapshot> {
        let look = (self.cell, self.look_gen);
        if let Some(last) = drawn.as_ref().filter(|_| repeat)
            && last.repeat(term, rows, lines_to_history, look, out)
        {
            return None;
        }
        *drawn = None;
        Some(snapshot_projected_rows(term, rows, lines_to_history))
    }

    /// Draws `snapshot`. With `keep`, and nothing highlighted, `drawn` can
    /// repeat it.
    pub fn emit_rows(
        &mut self,
        snapshot: ProjectedRowsSnapshot,
        highlights: &Highlights,
        drawn: &mut Option<Box<DrawnRows>>,
        keep: bool,
        out: &mut UiDrawList,
    ) {
        let from = (out.rects.len(), out.glyphs.len());
        self.emit_projected_snapshot(&snapshot, highlights, out);
        if keep && *highlights == Highlights::default() {
            let look = (self.cell, self.look_gen);
            *drawn = Some(Box::new(DrawnRows::new(snapshot, look, out, from)));
        }
    }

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

        self.work.glyphs += (self.grid.last_rebuilt_lines() * term.columns()) as u64;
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
            self.glyphs_dropped = true;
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

    /// Creates the texture of `id` (SPEC 23); see [`ImageStore::upload`].
    pub fn upload_image(&mut self, id: ImageId, image: &DecodedImage) -> bool {
        self.images_changed = true;
        self.images.upload(
            &self.device,
            &self.queue,
            &self.pipelines.globals,
            id,
            image,
        )
    }

    pub fn free_image(&mut self, id: ImageId) {
        self.images_changed = true;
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

    /// Draws one frame, including any UI primitives in `ui` at the end of the
    /// same render pass.
    ///
    /// Only what differs from `last` is sent to the GPU, and painted if it is
    /// a small part of the window.
    pub fn render(&mut self, ui: &mut UiDrawList, last: LastFrame<'_>) -> Result<(), RenderError> {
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
        if std::mem::take(&mut self.glyphs_dropped) {
            self.next_blink = Some(Instant::now());
        }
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
        // The blocks view stops updating the grid when the row goes.
        if self.overlay.bar().is_none() {
            self.bar = None;
        }
        let bar_slots = self.upload_bar();
        let mut changes = match self.drawn {
            Some(drawn) if drawn + 1 == last.number => Changes::between(last.list, ui, &last.cuts),
            _ => Changes::all(ui),
        };
        self.drawn = Some(last.number);
        let mut sent = self.grid.last_uploaded_bytes();
        if !ui.rects.is_empty() {
            sent += upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_rects,
                &ui.rects,
                changes.rects.clone(),
                "xlr8 ui rects",
            );
        }
        if !ui.glyphs.is_empty() {
            sent += upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_glyphs,
                &ui.glyphs,
                changes.glyphs.clone(),
                "xlr8 ui glyphs",
            );
        }
        if !ui.images.is_empty() {
            sent += upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_images,
                &ui.images,
                changes.images.clone(),
                "xlr8 ui images",
            );
        }
        if !ui.backdrops.is_empty() {
            sent += upload_growing(
                &self.device,
                &self.queue,
                &mut self.ui_backdrops,
                &ui.backdrops,
                0..ui.backdrops.len(),
                "xlr8 ui backdrops",
            );
        }
        self.work.glyphs += ui.built_glyphs() as u64;
        self.work.uploaded_bytes += sent as u64;
        let backdrops = u32::try_from(ui.backdrops.len()).unwrap_or(0);
        self.images.frame(&ui.image_ids);
        // Taken while the layers borrow the list.
        let image_ids = std::mem::take(&mut ui.image_ids);
        let ui_layers = if ui.is_empty() { &[][..] } else { ui.layers() };
        let ui_layers = joined_layers(ui_layers);
        let globals = globals(
            [self.config.width, self.config.height],
            self.cell,
            layout.origin,
            self.grid.cols(),
            block_cell,
            self.palette.cursor_text,
            self.grid_scroll_dy,
        );
        let sent_globals = self.globals.replace(globals);
        if sent_globals.is_none_or(|sent| bytemuck::bytes_of(&sent) != bytemuck::bytes_of(&globals))
        {
            self.queue
                .write_buffer(&self.pipelines.globals, 0, bytemuck::bytes_of(&globals));
        }

        // The grid is not in the lists: any change of it is all of it.
        let mut native = Vec::new();
        if !self.suppress_native_grid {
            native.extend_from_slice(bytemuck::bytes_of(&globals));
            for edge in [
                self.insets.top,
                self.insets.right,
                self.insets.bottom,
                self.insets.left,
            ] {
                native.extend_from_slice(&edge.to_ne_bytes());
            }
            if let Some(bg) = &cursor.bg {
                native.extend_from_slice(bytemuck::bytes_of(bg));
            }
            native.extend_from_slice(bytemuck::cast_slice(&cursor.deco));
            native.extend_from_slice(bytemuck::cast_slice(&overlay_deco));
        }
        // Nor is the overlay row, which the blocks view draws too.
        let mut bar = Vec::new();
        if let Some(row) = &self.bar {
            bar.extend_from_slice(bytemuck::bytes_of(&row.bg));
            bar.extend_from_slice(bytemuck::cast_slice(&row.glyphs));
        }
        // It may be under the grid, over the input editor.
        let bar_area = self.bar.as_ref().map(|row| {
            let [w, h] = globals.cell;
            let y = layout.origin[1] + row.row as f32 * h;
            Area::new(layout.origin[0], y, row.glyphs.len() as f32 * w, h)
        });
        let native_len = native.len();
        let moved = native != self.drawn_native || self.grid.last_uploaded_bytes() > 0;
        if native_len != self.drawn_native.len()
            && (native_len == 0 || self.drawn_native.is_empty())
        {
            // The grid comes or goes.
            changes.areas = None;
        } else if native_len > 0 && moved {
            let (w, h) = (self.config.width as f32, self.config.height as f32);
            let grid = Area::new(
                self.insets.left,
                self.insets.top,
                w - self.insets.left - self.insets.right,
                h - self.insets.top - self.insets.bottom,
            );
            if let Some(areas) = &mut changes.areas {
                areas.push(grid);
            }
        }
        self.drawn_native = native;
        if bar != self.drawn_bar.0 || bar_area != self.drawn_bar.1 {
            if let Some(areas) = &mut changes.areas {
                areas.extend(bar_area.into_iter().chain(self.drawn_bar.1));
            }
            self.drawn_bar = (bar, bar_area);
        }
        if std::mem::take(&mut self.images_changed) {
            changes.areas = None;
        }
        let parts = self.scene_parts(changes.areas, backdrops > 0);
        // An older scene is painted whole, once.
        let over = parts.as_ref().filter(|_| self.scene_is_current());
        if parts.is_none() {
            // The next small change starts from a new one.
            if let Some(scene) = &mut self.scene {
                scene.glyph_gen = u64::MAX;
            }
        } else {
            self.refresh_scene(over.map(Vec::as_slice));
        }
        let to_scene = parts.as_ref().and(self.scene.as_ref());

        let frame_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let view = to_scene.map_or(&frame_view, |scene| &scene.view);
        let whole = [[0, 0, self.config.width, self.config.height]];
        let painted = over.map_or(&whole[..], Vec::as_slice);
        let repaints = over.is_some();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("xlr8 frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("xlr8 main pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if repaints {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(self.clear_color)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: self.gpu_timer.as_ref().map(gpu_time::GpuTimer::writes),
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
            for (part, &bounds) in (0u32..).zip(painted) {
                if repaints {
                    let [x, y, w, h] = bounds;
                    pass.set_scissor_rect(x, y, w, h);
                    if let Some(buf) = &self.scene_clear {
                        bind_state(
                            &mut pass,
                            &mut active_pipe,
                            &mut active_bg,
                            PassPipe::UiRect,
                            PassBg::Bg,
                        );
                        pass.set_vertex_buffer(0, buf.slice(..));
                        pass.draw(0..4, part..part + 1);
                    }
                }
                if backdrops > 0
                    && let (Some(pipeline), Some(buf)) =
                        (&self.backdrop_pipeline, &self.ui_backdrops)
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
                        let grid = [left, top, w - left - right, h - top - bottom];
                        let [x, y, w, h] = overlap(grid, bounds);
                        pass.set_scissor_rect(x, y, w, h);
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
                        let [x, y, w, h] = bounds;
                        pass.set_scissor_rect(x, y, w, h);
                    }
                }
                for layer in &ui_layers {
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
                        let mut next = layer.images.start;
                        let ids =
                            image_ids.get(layer.images.start as usize..layer.images.end as usize);
                        // Neighbors of one texture, the emoji of a text, draw at once.
                        for run in ids.unwrap_or_default().chunk_by(|a, b| a == b) {
                            let instances = next..next + run.len() as u32;
                            next = instances.end;
                            let Some((pipeline, bind_group)) = self.images.get(run[0]) else {
                                continue;
                            };
                            pass.set_pipeline(pipeline);
                            pass.set_bind_group(0, bind_group, &[]);
                            pass.set_vertex_buffer(0, buf.slice(..));
                            pass.draw(0..4, instances);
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
        }
        ui.image_ids = image_ids;
        if let Some(scene) = to_scene {
            encoder.copy_texture_to_texture(
                scene.texture.as_image_copy(),
                frame.texture.as_image_copy(),
                scene.texture.size(),
            );
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer.end(&mut encoder);
            timer.resolve(&self.device, &mut encoder);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        if let Some(timer) = &mut self.gpu_timer {
            timer.submitted();
        }
        frame.present();
        if self.emoji.known.len() > MAX_EMOJI {
            self.glyph_gen += 1;
            self.look_gen += 1;
            self.clear_emoji();
        }
        if let (Some(stats), Some(start)) = (&mut self.stats, self.frame_start.take()) {
            stats.push(start.elapsed());
        }
        Ok(())
    }
}

impl Renderer {
    /// The pixels to paint of a frame that changes `areas`; `None` to paint
    /// it whole on the window.
    fn scene_parts(&self, areas: Option<Vec<Area>>, backdrops: bool) -> Option<Vec<[u32; 4]>> {
        let copies = self.config.usage.contains(wgpu::TextureUsages::COPY_DST);
        if !copies || backdrops || self.opacity < 1.0 || self.config.format.is_srgb() {
            return None;
        }
        let size = [self.config.width, self.config.height];
        let pixels = |[_, _, w, h]: [u32; 4]| u64::from(w) * u64::from(h);
        let mut parts: Vec<[u32; 4]> = Vec::new();
        let changed = areas?.into_iter().map(|a| a.pixels(size));
        for part in changed.filter(|&p| pixels(p) > 0) {
            // Each part goes through every layer: side by side they are one,
            // and so is what another one has already.
            let mut all = part;
            parts.retain(|&p| {
                let both = around(all, p);
                let apart = pixels(both) > (pixels(all) + pixels(p)) * 11 / 10;
                if !apart {
                    all = both;
                }
                apart
            });
            parts.push(all);
        }
        let share = parts.iter().map(|&p| pixels(p)).sum::<u64>() as f32;
        let window = pixels([0, 0, size[0], size[1]]) as f32;
        (share <= window * SCENE_PART).then_some(parts)
    }

    fn scene_is_current(&self) -> bool {
        let current = |s: &Scene| s.glyph_gen == self.glyph_gen && s.clear == self.clear_color;
        self.scene.as_ref().is_some_and(current)
    }

    /// Readies the scene to be painted, all of it or only `over`.
    fn refresh_scene(&mut self, over: Option<&[[u32; 4]]>) {
        if let Some(parts) = over {
            let c = self.clear_color;
            // A pixel more on each side, so that its edge is outside.
            let clear = |part: &[u32; 4]| {
                let [x, y, w, h] = part.map(|v| v as f32);
                RectInstance::solid(
                    [x - 1.0, y - 1.0],
                    [w + 2.0, h + 2.0],
                    [c.r as f32, c.g as f32, c.b as f32, 1.0],
                )
            };
            let clear: Vec<_> = parts.iter().map(clear).collect();
            upload_growing(
                &self.device,
                &self.queue,
                &mut self.scene_clear,
                &clear,
                0..clear.len(),
                "xlr8 scene clear",
            );
            return;
        }
        if self.scene.is_none() {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("xlr8 scene"),
                size: wgpu::Extent3d {
                    width: self.config.width,
                    height: self.config.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            self.scene = Some(Scene {
                view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
                texture,
                glyph_gen: 0,
                clear: self.clear_color,
            });
        }
        if let Some(scene) = &mut self.scene {
            scene.glyph_gen = self.glyph_gen;
            scene.clear = self.clear_color;
        }
    }

    /// The pixels of the scene, if the last frame went to it.
    #[cfg(test)]
    pub fn read_scene(&self) -> Option<Vec<u8>> {
        let scene = self.scene.as_ref().filter(|_| self.scene_is_current())?;
        let size = scene.texture.size();
        let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * size.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            scene.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::Wait).ok()?;
        let bytes = buffer.slice(..).get_mapped_range();
        let rows = bytes.chunks(row as usize);
        Some(
            rows.flat_map(|r| &r[..size.width as usize * 4])
                .copied()
                .collect(),
        )
    }

    /// Gives back the memory of the last frame, for a window nobody sees: the
    /// next one is painted whole.
    pub fn drop_scene(&mut self) {
        self.scene = None;
    }
}

/// `layers` with the ones that paint the same together: a draw for each kind
/// of a layer costs more than its instances.
fn joined_layers(layers: &[UiLayer]) -> Vec<UiLayer> {
    let mut out: Vec<UiLayer> = Vec::with_capacity(layers.len());
    for layer in layers {
        if let Some(last) = out.last_mut() {
            // Rects, then images, then glyphs, one after another.
            let in_order = (layer.rects.is_empty()
                || last.images.is_empty() && last.glyphs.is_empty())
                && (layer.images.is_empty() || last.glyphs.is_empty());
            let follows = last.rects.end == layer.rects.start
                && last.images.end == layer.images.start
                && last.glyphs.end == layer.glyphs.start;
            if in_order && follows {
                last.rects.end = layer.rects.end;
                last.images.end = layer.images.end;
                last.glyphs.end = layer.glyphs.end;
                continue;
            }
        }
        out.push(layer.clone());
    }
    out
}

/// The smallest rectangle with `a` and `b` inside, each `[x, y, w, h]`.
fn around(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    let right = (a[0] + a[2]).max(b[0] + b[2]);
    let bottom = (a[1] + a[3]).max(b[1] + b[3]);
    [x, y, right - x, bottom - y]
}

/// The pixels in both `a` and `b`, each `[x, y, w, h]`.
fn overlap(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [x, y, right.saturating_sub(x), bottom.saturating_sub(y)]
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

/// Uploads the `changed` part of `items` into a growing GPU vertex buffer
/// that has the rest, reallocating only when the buffer is too small, and
/// then with all of them. Returns the bytes sent.
fn upload_growing<I: Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buf: &mut Option<wgpu::Buffer>,
    items: &[I],
    mut changed: std::ops::Range<usize>,
    label: &str,
) -> usize {
    let bytes: &[u8] = bytemuck::cast_slice(items);
    let needed = bytes.len() as wgpu::BufferAddress;
    if needed == 0 {
        return 0;
    }
    if buf.as_ref().is_none_or(|b| b.size() < needed) {
        let cap = needed.next_power_of_two().max(1024);
        *buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: cap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        changed = 0..items.len();
    }
    let size = std::mem::size_of::<I>();
    let sent = &bytes[changed.start * size..changed.end * size];
    if let Some(buf) = buf.as_ref().filter(|_| !sent.is_empty()) {
        queue.write_buffer(buf, (changed.start * size) as wgpu::BufferAddress, sent);
    }
    sent.len()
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
    fn layers_are_joined_only_if_they_paint_in_the_same_order() {
        let layer = |rects, images, glyphs| UiLayer {
            rects,
            images,
            glyphs,
        };
        let joined = joined_layers(&[
            layer(0..2, 0..0, 0..0),
            layer(2..3, 0..0, 0..4),
            layer(3..3, 0..0, 4..6),
            // Its rects go over those glyphs.
            layer(3..5, 0..1, 6..6),
            // An image over glyphs.
            layer(5..5, 1..1, 6..7),
            layer(5..5, 1..2, 7..7),
        ]);
        let expected = [
            layer(0..3, 0..0, 0..6),
            layer(3..5, 0..1, 6..7),
            layer(5..5, 1..2, 7..7),
        ];
        assert_eq!(joined, expected);
    }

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
