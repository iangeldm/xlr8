//! Textured quads for images (SPEC 23): the textures, the video memory they
//! may take and the pipeline that draws them. Nothing is created on the GPU
//! until the first upload.

use std::collections::HashMap;

use crate::media::{DecodedImage, ImageId};
use crate::ui::primitives::ImageInstance;

const SHADER: &str = include_str!("shaders/image.wgsl");

/// Video memory all image textures may take.
pub const VRAM_BUDGET: u64 = 256 << 20;

#[derive(Debug, Clone, Copy)]
struct Entry {
    bytes: u64,
    /// Last frame that drew it.
    seen: u64,
}

/// Accounting of the texture budget, without the GPU.
#[derive(Debug)]
struct Budget {
    limit: u64,
    used: u64,
    frame: u64,
    entries: HashMap<ImageId, Entry>,
}

impl Budget {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            used: 0,
            frame: 0,
            entries: HashMap::new(),
        }
    }

    /// Adds `id` as drawn in the current frame and returns what has to be
    /// freed to fit: hidden images only, the least recently drawn first.
    /// What is on screen stays, even over the limit.
    fn insert(&mut self, id: ImageId, bytes: u64) -> Vec<ImageId> {
        self.remove(id);
        let seen = self.frame;
        self.entries.insert(id, Entry { bytes, seen });
        self.used += bytes;
        self.evict()
    }

    fn remove(&mut self, id: ImageId) {
        if let Some(entry) = self.entries.remove(&id) {
            self.used -= entry.bytes;
        }
    }

    /// Starts a frame that draws `visible`.
    fn draw(&mut self, visible: &[ImageId]) {
        self.frame += 1;
        for run in visible.chunk_by(|a, b| a == b) {
            if let Some(entry) = self.entries.get_mut(&run[0]) {
                entry.seen = self.frame;
            }
        }
    }

    fn evict(&mut self) -> Vec<ImageId> {
        let mut freed = Vec::new();
        while self.used > self.limit {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, e)| e.seen < self.frame)
                .min_by_key(|(id, e)| (e.seen, id.0))
                .map(|(id, _)| *id);
            let Some(id) = oldest else { break };
            self.remove(id);
            freed.push(id);
        }
        freed
    }
}

struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    smooth: wgpu::Sampler,
    sharp: wgpu::Sampler,
}

impl Pipeline {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let texture = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("xlr8 image layout"),
            entries: &[super::globals_entry(), texture, sampler(2), sampler(3)],
        });
        let pipeline = super::cell_pipeline(
            device,
            format,
            "xlr8 image",
            SHADER,
            &layout,
            ImageInstance::layout(),
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );
        let filtered = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("xlr8 image sampler"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        Self {
            pipeline,
            layout,
            smooth: filtered(wgpu::FilterMode::Linear),
            sharp: filtered(wgpu::FilterMode::Nearest),
        }
    }
}

struct Texture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// The image textures of one renderer.
pub struct ImageStore {
    format: wgpu::TextureFormat,
    pipeline: Option<Pipeline>,
    textures: HashMap<ImageId, Texture>,
    budget: Budget,
}

impl ImageStore {
    /// `format` is the render target's.
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            format,
            pipeline: None,
            textures: HashMap::new(),
            budget: Budget::new(VRAM_BUDGET),
        }
    }

    /// Creates the texture of `id`, replacing any it had, and frees hidden
    /// ones over the budget. `false` when the pixels do not match the size
    /// or the size does not fit a texture.
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals: &wgpu::Buffer,
        id: ImageId,
        image: &DecodedImage,
    ) -> bool {
        let max = device.limits().max_texture_dimension_2d;
        let fits = |side| side > 0 && side <= max;
        if !fits(image.width)
            || !fits(image.height)
            || image.pixels.len() as u64 != image.byte_len()
        {
            log::warn!(
                "image {}x{} does not fit a texture (max side {max})",
                image.width,
                image.height
            );
            return false;
        }
        let size = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let write = |texture: &wgpu::Texture| {
            queue.write_texture(
                texture.as_image_copy(),
                &image.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(image.width * 4),
                    rows_per_image: None,
                },
                size,
            );
        };
        // The next frame of an animation: only the pixels change.
        if let Some(old) = self.textures.get(&id)
            && old.texture.size() == size
        {
            write(&old.texture);
            return true;
        }
        // The pixels are sRGB encoded: on a non-sRGB target (the usual one)
        // they pass through, on an sRGB one the sampler decodes them.
        let format = if self.format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("xlr8 image"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        write(&texture);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let pipeline = self
            .pipeline
            .get_or_insert_with(|| Pipeline::new(device, self.format));
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("xlr8 image bind group"),
            layout: &pipeline.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&pipeline.smooth),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&pipeline.sharp),
                },
            ],
        });
        self.textures.insert(
            id,
            Texture {
                texture,
                bind_group,
            },
        );
        for freed in self.budget.insert(id, image.byte_len()) {
            self.textures.remove(&freed);
        }
        true
    }

    /// Writes `image` over a part of the texture of `id`, which it must fit.
    pub fn write_part(
        &self,
        queue: &wgpu::Queue,
        id: ImageId,
        origin: [u32; 2],
        image: &DecodedImage,
    ) {
        let Some(texture) = self.textures.get(&id) else {
            return;
        };
        let [x, y] = origin;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..texture.texture.as_image_copy()
            },
            &image.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn free(&mut self, id: ImageId) {
        self.textures.remove(&id);
        self.budget.remove(id);
    }

    /// `false` once freed, by hand or by the budget: upload it again.
    pub fn contains(&self, id: ImageId) -> bool {
        self.textures.contains_key(&id)
    }

    /// Video memory the textures take, in bytes.
    pub fn bytes(&self) -> u64 {
        self.budget.used
    }

    /// Marks what this frame draws as visible.
    pub fn frame(&mut self, visible: &[ImageId]) {
        self.budget.draw(visible);
    }

    /// The pipeline and bind group to draw `id` with, if it has a texture.
    pub fn get(&self, id: ImageId) -> Option<(&wgpu::RenderPipeline, &wgpu::BindGroup)> {
        Some((
            &self.pipeline.as_ref()?.pipeline,
            &self.textures.get(&id)?.bind_group,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: ImageId = ImageId(1);
    const B: ImageId = ImageId(2);
    const C: ImageId = ImageId(3);
    const D: ImageId = ImageId(4);

    #[test]
    fn hidden_images_leave_the_least_recently_drawn_first() {
        let mut budget = Budget::new(100);
        assert!(budget.insert(A, 40).is_empty());
        assert!(budget.insert(B, 40).is_empty());
        budget.draw(&[B]);
        budget.draw(&[A]);
        budget.draw(&[]);
        // `B` was drawn before `A`: it goes first, and it is enough.
        assert_eq!(budget.insert(C, 40), vec![B]);
        assert_eq!(budget.used, 80);
        budget.draw(&[C]);
        assert_eq!(budget.insert(D, 90), vec![A]);
        assert_eq!(budget.used, 130);
    }

    #[test]
    fn what_is_on_screen_stays_even_over_the_limit() {
        let mut budget = Budget::new(100);
        budget.insert(A, 80);
        budget.draw(&[A]);
        assert!(budget.insert(B, 80).is_empty());
        assert_eq!(budget.used, 160);
    }

    #[test]
    fn removing_and_replacing_keep_the_total() {
        let mut budget = Budget::new(100);
        budget.insert(A, 30);
        budget.insert(A, 50);
        budget.insert(B, 10);
        assert_eq!(budget.used, 60);
        budget.remove(A);
        budget.remove(A);
        assert_eq!(budget.used, 10);
    }

    /// Draws one image off screen and reads the pixels back:
    /// `cargo test draws_on_the_gpu -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn draws_on_the_gpu() {
        use wgpu::util::DeviceExt;

        const SIDE: u32 = 64;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let globals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[SIDE as f32, SIDE as f32, 0.0, 0.0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mut store = ImageStore::new(format);
        // Half-transparent red, premultiplied.
        let image = DecodedImage {
            width: 1,
            height: 1,
            pixels: vec![128, 0, 0, 128].into(),
        };
        assert!(store.upload(&device, &queue, &globals, A, &image));
        let short = DecodedImage {
            width: 2,
            ..image.clone()
        };
        assert!(!store.upload(&device, &queue, &globals, B, &short));
        let quad = ImageInstance {
            pos: [8.0, 8.0],
            size: [32.0, 32.0],
            clip: [0.0, 0.0, 24.0, 64.0],
            params: [1.0, 0.0, 0.0, 0.0],
        };
        let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&quad),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let size = wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIDE * SIDE * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLUE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let (pipeline, bind_group) = store.get(A).unwrap();
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_vertex_buffer(0, instances.slice(..));
            pass.draw(0..4, 0..1);
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIDE * 4),
                    rows_per_image: None,
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::Wait).unwrap();
        let data = readback.slice(..).get_mapped_range();
        let at = |x: u32, y: u32| {
            let i = ((y * SIDE + x) * 4) as usize;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        let blue = [0, 0, 255, 255];
        assert_eq!(at(4, 4), blue, "outside the quad");
        assert_eq!(at(30, 16), blue, "clipped away");
        let [r, g, b, a] = at(16, 16);
        assert!(r.abs_diff(128) <= 1 && g == 0 && b.abs_diff(127) <= 1 && a == 255);
    }
}
