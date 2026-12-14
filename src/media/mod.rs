//! Images, SVG and PDF shown in the file window (SPEC 23).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Opaque texture handle owned by the renderer (SPEC 23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

impl ImageId {
    /// A handle no other image of this process has.
    #[allow(dead_code)] // The image viewer, SPEC 23 step 4.
    pub fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A decoded frame, ready for `write_texture` (RGBA8, premultiplied).
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

impl DecodedImage {
    /// Bytes of its pixels, and of its texture.
    pub fn byte_len(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 4
    }
}
