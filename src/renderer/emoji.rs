//! The emoji of the interface (SPEC 41), packed in shared textures: a screen
//! full of them draws in one call instead of one per emoji.

use std::collections::HashMap;

use cosmic_text::fontdb;
use etagere::{BucketedAtlasAllocator, size2};

use crate::media::{DecodedImage, ImageId};

/// The font, glyph and size (as bits) of an emoji.
pub type EmojiKey = (fontdb::ID, u16, u32);

/// Side of a sheet, in pixels: 1 MiB of video memory, some 500 emoji of the
/// usual sizes.
pub const SHEET_SIDE: u32 = 512;

/// An emoji as its font paints it, in a sheet.
#[derive(Debug, Clone, Copy)]
pub struct Emoji {
    /// The texture of its sheet.
    pub sheet: ImageId,
    /// Its top-left corner in the sheet.
    pub origin: [u32; 2],
    /// Right of the pen and up from the baseline.
    pub corner: [f32; 2],
    pub size: [f32; 2],
}

struct Sheet {
    id: ImageId,
    packer: BucketedAtlasAllocator,
}

/// The emoji known and the sheets they are in.
#[derive(Default)]
pub struct EmojiStore {
    /// `None` for the ones their font has no colors for.
    pub known: HashMap<EmojiKey, Option<Emoji>>,
    sheets: Vec<Sheet>,
}

impl EmojiStore {
    /// Forgets the sheets whose texture is gone.
    pub fn keep_sheets(&mut self, exists: impl Fn(ImageId) -> bool) {
        self.sheets.retain(|sheet| exists(sheet.id));
    }

    /// Room for an emoji of `width` × `height` in the newest sheet.
    pub fn place(&mut self, width: u32, height: u32) -> Option<(ImageId, [u32; 2])> {
        let sheet = self.sheets.last_mut()?;
        let side = |px: u32| i32::try_from(px).ok();
        let room = sheet.packer.allocate(size2(side(width)?, side(height)?))?;
        let min = room.rectangle.min;
        let origin = [u32::try_from(min.x).ok()?, u32::try_from(min.y).ok()?];
        Some((sheet.id, origin))
    }

    /// Starts a sheet on the texture `id`, `width` × `height` pixels.
    pub fn add_sheet(&mut self, id: ImageId, width: u32, height: u32) {
        let side = |px: u32| i32::try_from(px).unwrap_or(i32::MAX);
        let packer = BucketedAtlasAllocator::new(size2(side(width), side(height)));
        self.sheets.push(Sheet { id, packer });
    }

    /// Forgets everything; returns the textures to free.
    pub fn clear(&mut self) -> Vec<ImageId> {
        self.known.clear();
        self.sheets.drain(..).map(|sheet| sheet.id).collect()
    }
}

/// An empty sheet that fits `image`, larger than [`SHEET_SIDE`] only for an
/// emoji that is.
pub fn blank_sheet(image: &DecodedImage) -> DecodedImage {
    let (width, height) = (image.width.max(SHEET_SIDE), image.height.max(SHEET_SIDE));
    DecodedImage {
        width,
        height,
        pixels: vec![0; width as usize * height as usize * 4].into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_share_a_sheet_without_overlapping() {
        let mut store = EmojiStore::default();
        assert!(store.place(20, 20).is_none(), "no sheet yet");
        store.add_sheet(ImageId(1), SHEET_SIDE, SHEET_SIDE);
        let mut placed: Vec<[u32; 2]> = Vec::new();
        while let Some((id, [x, y])) = store.place(24, 20) {
            assert_eq!(id, ImageId(1));
            assert!(x + 24 <= SHEET_SIDE && y + 20 <= SHEET_SIDE);
            for [ox, oy] in &placed {
                assert!(x.abs_diff(*ox) >= 24 || y.abs_diff(*oy) >= 20);
            }
            placed.push([x, y]);
        }
        assert!(placed.len() > 200, "{}", placed.len());
        store.add_sheet(ImageId(2), SHEET_SIDE, SHEET_SIDE);
        assert_eq!(store.place(24, 20).map(|p| p.0), Some(ImageId(2)));
        // The memory limit freed the second one.
        store.keep_sheets(|id| id == ImageId(1));
        assert!(store.place(24, 20).is_none());
        assert_eq!(store.clear(), [ImageId(1)]);
    }

    #[test]
    fn a_sheet_fits_an_emoji_larger_than_it() {
        let image = |width, height| DecodedImage {
            width,
            height,
            pixels: Vec::new().into(),
        };
        let sheet = blank_sheet(&image(600, 20));
        assert_eq!((sheet.width, sheet.height), (600, SHEET_SIDE));
        assert_eq!(sheet.pixels.len() as u64, sheet.byte_len());
    }
}
