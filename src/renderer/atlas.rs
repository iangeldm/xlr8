//! GPU glyph atlas: one `R8Unorm` texture packed with `etagere`.
//!
//! Entries are addressed in whole pixels, so their UVs stay valid when the
//! texture grows: growing copies the old texture into the top-left corner of
//! one twice as large, without rasterizing anything again.

use etagere::{BucketedAtlasAllocator, size2};

use super::fonts::{BuiltinKey, ClusterKey, ClusterRef, GlyphKey};
use crate::fast_hash::FastMap;

/// Side of the atlas texture when created.
pub const INITIAL_SIZE: u32 = 1024;

/// Largest atlas side xlr8 ever asks for (4096×4096 = 16 MiB R8Unorm).
const MAX_SIZE: u32 = 4096;

/// Empty pixels kept between packed glyphs so sampling never bleeds.
const GUTTER: i32 = 1;

/// Where a glyph lives in the atlas and how to place it, in pixels.
///
/// `offset` is the bitmap's left edge relative to the pen position and its
/// top edge above the baseline (swash placement). An entry with zero `size`
/// has no bitmap (spaces) and draws nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AtlasEntry {
    pub uv: [u16; 2],
    pub size: [u16; 2],
    pub offset: [i16; 2],
    /// Built-in drawing character (SPEC 11): drawn without the text
    /// coverage correction.
    pub builtin: bool,
}

/// Alpha-mask bitmap of one rasterized glyph.
pub struct GlyphBitmap<'a> {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    /// `width * height` coverage bytes, row-major.
    pub alpha: &'a [u8],
}

/// What happened to the atlas since the renderer last asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AtlasEvents {
    /// The texture was replaced (grown): bind groups must be rebuilt.
    pub texture_changed: bool,
    /// Every entry was dropped (limit reached): every line must be rebuilt.
    pub reset: bool,
}

pub struct GlyphAtlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: u32,
    max_size: u32,
    packer: BucketedAtlasAllocator,
    entries: FastMap<GlyphKey, AtlasEntry>,
    /// Composed clusters (base + combining marks), which have no single
    /// [`GlyphKey`].
    clusters: FastMap<ClusterKey, AtlasEntry>,
    /// Built-in drawing characters (SPEC 11), one per cell size.
    builtins: FastMap<BuiltinKey, AtlasEntry>,
    /// Vector shapes (the session avatar logos, SPEC 12): `(shape, px)`.
    shapes: FastMap<(u32, u16), AtlasEntry>,
    events: AtlasEvents,
}

impl GlyphAtlas {
    pub fn new(device: &wgpu::Device) -> Self {
        let max_size = MAX_SIZE.min(device.limits().max_texture_dimension_2d);
        let size = INITIAL_SIZE.min(max_size);
        let texture = create_texture(device, size);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            size,
            max_size,
            packer: BucketedAtlasAllocator::new(size2(side(size), side(size))),
            entries: FastMap::default(),
            clusters: FastMap::default(),
            builtins: FastMap::default(),
            shapes: FastMap::default(),
            events: AtlasEvents::default(),
        }
    }

    /// Forgets every entry and frees all space. If the atlas grew beyond
    /// [`INITIAL_SIZE`], shrinks the GPU texture back to `INITIAL_SIZE` to
    /// release VRAM and marks `texture_changed` so bind groups are rebuilt.
    pub fn clear(&mut self, device: &wgpu::Device) {
        let initial = INITIAL_SIZE.min(self.max_size);
        if self.size > initial {
            let texture = create_texture(device, initial);
            self.view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.texture = texture;
            self.size = initial;
            self.packer = BucketedAtlasAllocator::new(size2(side(initial), side(initial)));
            self.events.texture_changed = true;
            log::debug!("glyph atlas shrunk back to {initial}x{initial}");
        } else {
            self.packer.clear();
        }
        self.entries.clear();
        self.clusters.clear();
        self.builtins.clear();
        self.shapes.clear();
    }

    /// Texture view for the glyph pass bind group.
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Returns and clears the growth/reset events since the last call.
    pub fn take_events(&mut self) -> AtlasEvents {
        std::mem::take(&mut self.events)
    }

    pub fn get(&self, key: &GlyphKey) -> Option<AtlasEntry> {
        self.entries.get(key).copied()
    }

    /// Entry of a composed cluster (base + combining marks).
    pub fn get_cluster(&self, key: &dyn ClusterRef) -> Option<AtlasEntry> {
        self.clusters.get(key).copied()
    }

    /// Entry of a built-in drawing character.
    pub fn get_builtin(&self, key: &BuiltinKey) -> Option<AtlasEntry> {
        self.builtins.get(key).copied()
    }

    /// Entry of a vector shape at a pixel size.
    pub fn get_shape(&self, key: (u32, u16)) -> Option<AtlasEntry> {
        self.shapes.get(&key).copied()
    }

    /// Like [`GlyphAtlas::insert`], for a vector shape.
    pub fn insert_shape(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: (u32, u16),
        bitmap: &GlyphBitmap<'_>,
    ) -> Option<AtlasEntry> {
        let entry = self.pack(device, queue, bitmap)?;
        self.shapes.insert(key, entry);
        Some(entry)
    }

    /// Like [`GlyphAtlas::insert`], for a built-in drawing character.
    pub fn insert_builtin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: BuiltinKey,
        bitmap: &GlyphBitmap<'_>,
    ) -> Option<AtlasEntry> {
        let entry = AtlasEntry {
            builtin: true,
            ..self.pack(device, queue, bitmap)?
        };
        self.builtins.insert(key, entry);
        Some(entry)
    }

    /// Packs and uploads `bitmap` under `key`, growing or resetting the atlas
    /// when it is full. `None` only if the bitmap cannot fit even in an
    /// empty atlas.
    pub fn insert(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: GlyphKey,
        bitmap: &GlyphBitmap<'_>,
    ) -> Option<AtlasEntry> {
        let entry = self.pack(device, queue, bitmap)?;
        self.entries.insert(key, entry);
        Some(entry)
    }

    /// Like [`GlyphAtlas::insert`], for a composed cluster.
    pub fn insert_cluster(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: ClusterKey,
        bitmap: &GlyphBitmap<'_>,
    ) -> Option<AtlasEntry> {
        let entry = self.pack(device, queue, bitmap)?;
        self.clusters.insert(key, entry);
        Some(entry)
    }

    /// Allocates space for `bitmap` and uploads it. Empty bitmaps take no
    /// space. When full, the atlas doubles up to `max_size`; at the limit it
    /// is emptied (reported through [`GlyphAtlas::take_events`]).
    fn pack(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bitmap: &GlyphBitmap<'_>,
    ) -> Option<AtlasEntry> {
        let offset = [clamp_i16(bitmap.left), clamp_i16(bitmap.top)];
        if bitmap.width == 0 || bitmap.height == 0 {
            return Some(AtlasEntry {
                offset,
                ..AtlasEntry::default()
            });
        }
        let (w, h) = (
            u16::try_from(bitmap.width).ok()?,
            u16::try_from(bitmap.height).ok()?,
        );
        let request = size2(i32::from(w) + GUTTER, i32::from(h) + GUTTER);
        let alloc = loop {
            if let Some(alloc) = self.packer.allocate(request) {
                break alloc;
            }
            match next_size(self.size, self.max_size) {
                Some(size) => self.grow(device, queue, size),
                None if self.entries.is_empty()
                    && self.clusters.is_empty()
                    && self.builtins.is_empty()
                    && self.shapes.is_empty() =>
                {
                    log::warn!("glyph of {}x{} px does not fit in the atlas", w, h);
                    return None;
                }
                None => {
                    log::warn!("glyph atlas full at {0}x{0}, clearing it", self.size);
                    self.clear(device);
                    self.events.reset = true;
                }
            }
        };
        let origin = alloc.rectangle.min;
        let (x, y) = (u16::try_from(origin.x).ok()?, u16::try_from(origin.y).ok()?);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: u32::from(x),
                    y: u32::from(y),
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bitmap.alpha,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bitmap.width),
                rows_per_image: Some(bitmap.height),
            },
            wgpu::Extent3d {
                width: bitmap.width,
                height: bitmap.height,
                depth_or_array_layers: 1,
            },
        );
        Some(AtlasEntry {
            uv: [x, y],
            size: [w, h],
            offset,
            builtin: false,
        })
    }

    /// Replaces the texture with one of side `size`, copying the old one into
    /// its top-left corner, and extends the packer. Existing entries keep
    /// their UVs.
    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: u32) {
        let texture = create_texture(device, size);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("xlr8 atlas grow"),
        });
        // Pending `write_texture` calls on the old texture run before this
        // submission, so the copy includes them.
        encoder.copy_texture_to_texture(
            self.texture.as_image_copy(),
            texture.as_image_copy(),
            wgpu::Extent3d {
                width: self.size,
                height: self.size,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        log::debug!("glyph atlas grown to {size}x{size}");
        self.view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.texture = texture;
        self.size = size;
        self.packer.grow(size2(side(size), side(size)));
        self.events.texture_changed = true;
    }
}

/// Side after growing a full atlas of side `size`: double, capped at `max`.
/// `None` when it is already at `max` (the atlas must be reset instead).
pub fn next_size(size: u32, max: u32) -> Option<u32> {
    (size < max).then(|| size.saturating_mul(2).min(max))
}

fn create_texture(device: &wgpu::Device, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("xlr8 glyph atlas"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn side(size: u32) -> i32 {
    i32::try_from(size).unwrap_or(i32::MAX)
}

fn clamp_i16(v: i32) -> i16 {
    i16::try_from(v).unwrap_or(if v < 0 { i16::MIN } else { i16::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_size_doubles_up_to_the_limit() {
        assert_eq!(next_size(1024, 8192), Some(2048));
        assert_eq!(next_size(4096, 8192), Some(8192));
        assert_eq!(next_size(8192, 8192), None);
        // Devices with a 4096 limit start at 1024 and stop at 4096.
        assert_eq!(next_size(2048, 4096), Some(4096));
        assert_eq!(next_size(4096, 4096), None);
        // A limit that is not a power of two caps the last step.
        assert_eq!(next_size(4096, 6000), Some(6000));
    }

    #[test]
    fn packer_grows_without_moving_existing_glyphs() {
        let mut packer = BucketedAtlasAllocator::new(size2(256, 256));
        let mut old = Vec::new();
        while let Some(alloc) = packer.allocate(size2(20, 20)) {
            old.push(alloc.rectangle);
        }
        packer.grow(size2(512, 512));
        // New glyphs go to the added space and never overlap the old ones,
        // whose rectangles (and UVs) are untouched.
        for _ in 0..50 {
            let new = packer
                .allocate(size2(20, 20))
                .expect("room after growing")
                .rectangle;
            assert!(old.iter().all(|r| !r.intersects(&new)));
        }
    }
}
