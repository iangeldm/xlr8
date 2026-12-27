//! GPU time of the frames, for `--bench interact` (SPEC 43). Nothing here
//! exists in a normal run.

use std::sync::mpsc::{Receiver, Sender, channel};

/// Start and end of the pass.
const STAMPS: u32 = 2;
const BYTES: wgpu::BufferAddress = 16;

/// Times each frame with timestamps.
pub struct GpuTimer {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    /// Nanoseconds of a tick.
    period: f64,
    /// Read and unmapped: ready for another frame.
    free: Vec<wgpu::Buffer>,
    /// The one the frame being encoded copies to.
    current: Option<wgpu::Buffer>,
    done: (Sender<Option<wgpu::Buffer>>, Receiver<Option<wgpu::Buffer>>),
    total_ms: f64,
    /// The device takes timestamps out of a pass.
    after_pass: bool,
}

impl GpuTimer {
    /// `None` when `device` was made without timestamps.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        Some(Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("xlr8 frame time"),
                ty: wgpu::QueryType::Timestamp,
                count: STAMPS,
            }),
            resolved: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("xlr8 frame time"),
                size: BYTES,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            period: f64::from(queue.get_timestamp_period()),
            free: Vec::new(),
            current: None,
            done: channel(),
            total_ms: 0.0,
            after_pass: device
                .features()
                .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
        })
    }

    pub fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: (!self.after_pass).then_some(1),
        }
    }

    /// After the copy to the window, which counts too.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.after_pass {
            encoder.write_timestamp(&self.set, 1);
        }
    }

    /// After the frame: copies its timestamps to a buffer the CPU can read.
    pub fn resolve(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) {
        self.collect();
        let buffer = self.free.pop().unwrap_or_else(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("xlr8 frame time read"),
                size: BYTES,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        encoder.resolve_query_set(&self.set, 0..STAMPS, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &buffer, 0, BYTES);
        self.current = Some(buffer);
    }

    /// After the submit.
    pub fn submitted(&mut self) {
        let Some(buffer) = self.current.take() else {
            return;
        };
        let done = self.done.0.clone();
        let mapped = buffer.clone();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = done.send(result.is_ok().then_some(mapped));
            });
    }

    fn collect(&mut self) {
        while let Ok(done) = self.done.1.try_recv() {
            let Some(buffer) = done else {
                continue;
            };
            let stamps: [u64; 2] =
                bytemuck::pod_read_unaligned(&buffer.slice(..).get_mapped_range());
            buffer.unmap();
            let ticks = stamps[1].saturating_sub(stamps[0]);
            self.total_ms += ticks as f64 * self.period / 1e6;
            self.free.push(buffer);
        }
    }

    /// The time since the last call, once the GPU ends what it has.
    pub fn take_ms(&mut self, device: &wgpu::Device) -> f64 {
        if let Err(err) = device.poll(wgpu::PollType::Wait) {
            log::warn!("bench: the GPU did not end its frames: {err}");
        }
        self.collect();
        std::mem::take(&mut self.total_ms)
    }
}
