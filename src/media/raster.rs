//! Raster images (SPEC 23): decoded on `media-worker`, turned upright, shrunk
//! to fit a texture and premultiplied.

use std::path::Path;

use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};

use super::DecodedImage;
use super::details::{FileDetails, ImageDetails, MediaDetails};

/// Larger images are not decoded.
pub const MAX_PIXELS: u64 = 200_000_000;
/// Memory a decoder may take.
const MAX_ALLOC: u64 = 1 << 30;

/// Decodes the image at `path`. Its pixels are no wider or taller than
/// `max_side` and take no more than `max_bytes`; the details keep the size of
/// the file. An animation gives its first frame.
pub fn load(
    path: &Path,
    max_side: u32,
    max_bytes: u64,
) -> Result<(DecodedImage, MediaDetails), String> {
    let text = |err: image::ImageError| err.to_string();
    let meta = std::fs::metadata(path).map_err(|err| err.to_string())?;
    let mut reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|err| err.to_string())?;
    let format = reader.format();
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(text)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("Too large to decode: {width} × {height} px"));
    }
    // A broken orientation tag is no reason not to show the picture.
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(text)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let mut pixels = image.into_rgba8();
    let (width, height) = pixels.dimensions();
    premultiply(&mut pixels);
    let (w, h) = fitted(width, height, max_side, max_bytes);
    if (w, h) != (width, height) {
        pixels = imageops::resize(&pixels, w, h, FilterType::Triangle);
    }
    let decoded = DecodedImage {
        width: w,
        height: h,
        pixels: pixels.into_raw().into(),
    };
    let details = MediaDetails {
        file: FileDetails {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            size: meta.len(),
            modified: meta.modified().ok(),
            created: meta.created().ok(),
            mime: format.map_or("", |f| f.to_mime_type()),
        },
        image: Some(ImageDetails { width, height }),
    };
    Ok((decoded, details))
}

fn premultiply(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        if alpha < 255 {
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
}

/// `width` × `height` scaled down, keeping its shape, until no side is over
/// `max_side` and its RGBA pixels fit `max_bytes`.
fn fitted(width: u32, height: u32, max_side: u32, max_bytes: u64) -> (u32, u32) {
    let (w, h) = (f64::from(width), f64::from(height));
    let by_side = f64::from(max_side) / w.max(h);
    let by_bytes = (max_bytes as f64 / (w * h * 4.0)).sqrt();
    let scale = by_side.min(by_bytes);
    if scale >= 1.0 {
        return (width, height);
    }
    let side = |v: f64| ((v * scale).floor() as u32).max(1);
    (side(w), side(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name)
    }

    #[test]
    fn decodes_each_format_premultiplied() {
        for name in [
            "sample.png",
            "sample.jpg",
            "sample.gif",
            "sample.webp",
            "sample.bmp",
        ] {
            let (image, details) = load(&sample(name), 8192, 1 << 20).unwrap();
            assert_eq!((image.width, image.height), (4, 3), "{name}");
            assert_eq!(image.pixels.len(), 48, "{name}");
            assert_eq!(
                details.image,
                Some(ImageDetails {
                    width: 4,
                    height: 3
                }),
                "{name}"
            );
        }
        // Half-transparent red.
        let (png, _) = load(&sample("sample.png"), 8192, 1 << 20).unwrap();
        assert_eq!(png.pixels[..4], [128, 0, 0, 128]);
    }

    #[test]
    fn an_icon_shows_its_largest_size() {
        let (image, _) = load(&sample("sample.ico"), 8192, 1 << 20).unwrap();
        assert_eq!((image.width, image.height), (32, 32));
    }

    #[test]
    fn the_exif_orientation_turns_it_upright() {
        let (image, details) = load(&sample("rotated.jpg"), 8192, 1 << 20).unwrap();
        assert_eq!((image.width, image.height), (3, 4));
        assert_eq!(details.image.map(|i| i.width), Some(3));
    }

    #[test]
    fn a_small_texture_shrinks_the_pixels_but_not_the_details() {
        let (image, details) = load(&sample("sample.png"), 2, 1 << 20).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(details.image.map(|i| i.width), Some(4));
        assert_eq!(fitted(4000, 2000, 8192, 8_000_000), (2000, 1000));
        assert_eq!(fitted(400, 200, 8192, 1 << 30), (400, 200));
        assert_eq!(fitted(20_000, 10, 8192, 1 << 30), (8192, 4));
    }

    #[test]
    fn a_damaged_file_says_why() {
        assert!(load(&sample("sample.svg"), 8192, 1 << 20).is_err());
        assert!(load(&sample("missing.png"), 8192, 1 << 20).is_err());
    }
}
