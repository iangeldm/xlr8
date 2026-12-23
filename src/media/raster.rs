//! Raster images (SPEC 23): decoded on `media-worker`, turned upright, shrunk
//! to fit a texture and premultiplied.

use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::{self, FilterType};
use image::{
    AnimationDecoder, DynamicImage, ExtendedColorType, Frames, ImageDecoder, ImageFormat,
    ImageReader, Limits, RgbaImage,
};

use super::details::{self, FileDetails, ImageDetails, MediaDetails};
use super::{Animation, DecodedImage, MediaContent, MediaRead, MediaSource};

/// Larger images are not decoded.
pub const MAX_PIXELS: u64 = 200_000_000;
/// Memory a decoder may take.
const MAX_ALLOC: u64 = 1 << 30;
/// Frames this short or shorter stay [`DEFAULT_DELAY`], as browsers show them.
const MIN_DELAY: Duration = Duration::from_millis(10);
const DEFAULT_DELAY: Duration = Duration::from_millis(100);

/// A reader of `source` that knows its format, by its content and, when that
/// says nothing, by its extension.
fn reader(source: &MediaSource) -> Result<ImageReader<Box<dyn MediaRead>>, String> {
    let mut reader = ImageReader::new(source.open().map_err(|err| err.to_string())?);
    if let Ok(format) = ImageFormat::from_path(source.path()) {
        reader.set_format(format);
    }
    reader.with_guessed_format().map_err(|err| err.to_string())
}

/// Decodes the image in `source`. Its pixels are no wider or taller than
/// `max_side` and take no more than `max_bytes`; the details keep the size of
/// the file. An animation whose frames are over `max_bytes` gives only the
/// first one. `cancelled` turns true when nobody waits for it any more.
/// What cannot be shown still has its details; only a file that cannot be
/// read is an error.
pub fn load(
    source: impl Into<MediaSource>,
    max_side: u32,
    max_bytes: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<(MediaContent, MediaDetails), String> {
    let source = &source.into();
    let format = reader(source)?.format();
    let mime = format.map_or("", |f| f.to_mime_type());
    let mut details = MediaDetails {
        file: FileDetails::read(source, mime).map_err(|err| err.to_string())?,
        ..MediaDetails::default()
    };
    if matches!(
        format,
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Avif)
    ) {
        details.exif = details::exif(source);
    }
    let content = match decode(source, format, max_side, max_bytes, cancelled, &mut details) {
        Ok(content) => content,
        Err(error) => MediaContent::Unavailable(error),
    };
    Ok((content, details))
}

fn decode(
    source: &MediaSource,
    format: Option<ImageFormat>,
    max_side: u32,
    max_bytes: u64,
    cancelled: &dyn Fn() -> bool,
    details: &mut MediaDetails,
) -> Result<MediaContent, String> {
    let text = |err: image::ImageError| err.to_string();
    let mut reader = reader(source)?;
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(text)?;
    let (width, height) = decoder.dimensions();
    let stored = decoder.original_color_type();
    let channels = u16::from(stored.channel_count()).max(1);
    let mut image = ImageDetails {
        width,
        height,
        color: color_name(stored),
        bit_depth: u8::try_from(stored.bits_per_pixel() / channels).unwrap_or(0),
        alpha: decoder.color_type().has_alpha(),
        frames: 1,
        ico_sizes: match format {
            Some(ImageFormat::Ico) => details::ico_sizes(source),
            _ => Vec::new(),
        },
        icc: decoder.icc_profile().ok().flatten().map(|profile| {
            details::icc_name(&profile)
                .unwrap_or_else(|| format!("Embedded ({} bytes)", profile.len()))
        }),
        ..ImageDetails::default()
    };
    // Known even if the pixels turn out to be damaged.
    details.image = Some(image.clone());
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("Too large to decode: {width} × {height} px"));
    }
    // A broken orientation tag is no reason not to show the picture.
    let orientation = decoder.orientation().ok();
    let content = match animation_frames(source, format)? {
        Some(frames) => {
            let (content, omitted) = animate(frames, max_side, max_bytes, cancelled)?;
            image.frames_omitted = omitted;
            content
        }
        None => {
            let mut decoded = DynamicImage::from_decoder(decoder).map_err(text)?;
            if let Some(orientation) = orientation {
                decoded.apply_orientation(orientation);
            }
            let pixels = decoded.into_rgba8();
            (image.width, image.height) = pixels.dimensions();
            MediaContent::Still(frame(pixels, max_side, max_bytes))
        }
    };
    if let MediaContent::Animated(animation) = &content {
        image.frames = u32::try_from(animation.frames.len()).unwrap_or(u32::MAX);
        image.duration = animation.delays.iter().sum();
    }
    details.image = Some(image);
    Ok(content)
}

fn color_name(color: ExtendedColorType) -> String {
    let name = format!("{color:?}");
    let letters = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match letters {
        "L" => "Grayscale".to_owned(),
        "La" => "Grayscale with alpha".to_owned(),
        "Rgb" | "Bgr" => "RGB".to_owned(),
        "Rgba" | "Bgra" => "RGBA".to_owned(),
        "Cmyk" => "CMYK".to_owned(),
        _ => name,
    }
}

/// Decodes only the first frame of the image in `source` (never decoding all
/// frames of an animated GIF/WebP), scaled to fit `max_side` and `max_bytes`.
pub fn load_first_frame(
    source: impl Into<MediaSource>,
    max_side: u32,
    max_bytes: u64,
) -> Result<DecodedImage, String> {
    let text = |err: image::ImageError| err.to_string();
    let mut reader = reader(&source.into())?;
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(text)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("Too large to decode: {width} × {height} px"));
    }
    let orientation = decoder.orientation().ok();
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(text)?;
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    Ok(frame(decoded.into_rgba8(), max_side, max_bytes))
}

/// The pixels of one frame as the renderer takes them.
fn frame(mut pixels: RgbaImage, max_side: u32, max_bytes: u64) -> DecodedImage {
    let (width, height) = pixels.dimensions();
    let (w, h) = fitted(width, height, max_side, max_bytes);
    if (w, h) != (width, height) {
        pixels = imageops::resize(&pixels, w, h, FilterType::Triangle);
    }
    premultiply(&mut pixels);
    DecodedImage {
        width: w,
        height: h,
        pixels: pixels.into_raw().into(),
    }
}

/// The frames of an animated GIF or WebP; `None` for anything else.
fn animation_frames(
    source: &MediaSource,
    format: Option<ImageFormat>,
) -> Result<Option<Frames<'static>>, String> {
    let open = || source.open().map_err(|err| err.to_string());
    let text = |err: image::ImageError| err.to_string();
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_ALLOC);
    Ok(match format {
        Some(ImageFormat::Gif) => {
            let mut decoder = GifDecoder::new(open()?).map_err(text)?;
            decoder.set_limits(limits).map_err(text)?;
            Some(decoder.into_frames())
        }
        Some(ImageFormat::WebP) => {
            let mut decoder = WebPDecoder::new(open()?).map_err(text)?;
            decoder.set_limits(limits).map_err(text)?;
            decoder.has_animation().then(|| decoder.into_frames())
        }
        _ => None,
    })
}

/// Decodes `frames` while they fit `max_bytes`. A single frame is a still
/// image; over the limit only the first is kept, and `true` says so.
fn animate(
    frames: Frames<'_>,
    max_side: u32,
    max_bytes: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<(MediaContent, bool), String> {
    let mut decoded = Vec::new();
    let mut delays = Vec::new();
    let mut bytes = 0;
    let mut omitted = false;
    for next in frames {
        if cancelled() {
            return Err("Cancelled".to_owned());
        }
        let next = match next {
            Ok(next) => next,
            // A truncated file still shows what it has.
            Err(err) if decoded.is_empty() => return Err(err.to_string()),
            Err(_) => break,
        };
        let (numer, denom) = next.delay().numer_denom_ms();
        let delay = Duration::from_millis(u64::from(numer / denom.max(1)));
        let image = frame(next.into_buffer(), max_side, max_bytes);
        bytes += image.byte_len();
        if bytes > max_bytes && !decoded.is_empty() {
            decoded.truncate(1);
            delays.truncate(1);
            omitted = true;
            break;
        }
        decoded.push(image);
        delays.push(if delay <= MIN_DELAY {
            DEFAULT_DELAY
        } else {
            delay
        });
    }
    let content = if decoded.len() > 1 {
        MediaContent::Animated(Animation {
            frames: decoded,
            delays,
        })
    } else {
        match decoded.pop() {
            Some(still) => MediaContent::Still(still),
            None => return Err("The image has no frames".to_owned()),
        }
    };
    Ok((content, omitted))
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
pub(super) fn fitted(width: u32, height: u32, max_side: u32, max_bytes: u64) -> (u32, u32) {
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
    use std::path::Path;

    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name)
    }

    fn still(name: &str, max_side: u32) -> (DecodedImage, MediaDetails) {
        match load(sample(name), max_side, 1 << 20, &|| false).unwrap() {
            (MediaContent::Still(image), details) => (image, details),
            (other, _) => panic!("{name}: {other:?}"),
        }
    }

    fn size(details: &MediaDetails) -> (u32, u32) {
        let image = details.image.as_ref().unwrap();
        (image.width, image.height)
    }

    #[test]
    fn decodes_each_format_premultiplied() {
        for name in ["sample.png", "sample.jpg", "sample.bmp"] {
            let (image, details) = still(name, 8192);
            assert_eq!((image.width, image.height), (4, 3), "{name}");
            assert_eq!(image.pixels.len(), 48, "{name}");
            assert_eq!(size(&details), (4, 3), "{name}");
        }
        // Half-transparent red.
        let (png, _) = still("sample.png", 8192);
        assert_eq!(png.pixels[..4], [128, 0, 0, 128]);
    }

    #[test]
    fn animations_give_every_frame_and_its_delay() {
        for name in ["sample.gif", "sample.webp"] {
            let (content, details) = load(sample(name), 8192, 1 << 20, &|| false).unwrap();
            let MediaContent::Animated(animation) = content else {
                panic!("{name}: not animated");
            };
            assert_eq!(animation.frames.len(), 2, "{name}");
            assert_eq!(animation.delays, [Duration::from_millis(100); 2], "{name}");
            let image = details.image.as_ref().unwrap();
            assert_eq!(image.frames, 2, "{name}");
            assert_eq!(image.duration, Duration::from_millis(200), "{name}");
            assert!(!image.frames_omitted, "{name}");
        }
    }

    #[cfg(feature = "avif")]
    #[test]
    fn avif_decodes_through_dav1d() {
        let (image, details) = still("sample.avif", 8192);
        assert_eq!((image.width, image.height), (4, 3));
        assert_eq!(details.file.mime, "image/avif");
    }

    #[test]
    fn a_large_animation_keeps_its_first_frame() {
        // Room for one frame of 48 bytes, not for two.
        let (content, details) = load(sample("sample.gif"), 8192, 60, &|| false).unwrap();
        assert!(matches!(content, MediaContent::Still(_)));
        assert!(details.image.unwrap().frames_omitted);
    }

    fn unavailable(name: &str, cancelled: bool) -> MediaDetails {
        let (content, details) = load(sample(name), 8192, 1 << 20, &|| cancelled).unwrap();
        assert!(matches!(content, MediaContent::Unavailable(_)), "{name}");
        details
    }

    #[test]
    fn a_closed_tab_stops_the_frames() {
        unavailable("sample.gif", true);
    }

    #[test]
    fn the_details_tell_how_the_file_stores_its_pixels() {
        let (_, details) = still("sample.png", 8192);
        let image = details.image.as_ref().unwrap();
        assert_eq!(
            (image.color.as_str(), image.bit_depth, image.alpha),
            ("RGBA", 8, true)
        );
        assert_eq!(details.file.mime, "image/png");
        assert!(details.file.size > 0);
    }

    #[test]
    fn an_icon_shows_its_largest_size() {
        let (image, _) = still("sample.ico", 8192);
        assert_eq!((image.width, image.height), (32, 32));
    }

    #[test]
    fn the_exif_orientation_turns_it_upright() {
        let (image, details) = still("rotated.jpg", 8192);
        assert_eq!((image.width, image.height), (3, 4));
        assert_eq!(size(&details), (3, 4));
    }

    #[test]
    fn a_small_texture_shrinks_the_pixels_but_not_the_details() {
        let (image, details) = still("sample.png", 2);
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(size(&details), (4, 3));
        assert_eq!(fitted(4000, 2000, 8192, 8_000_000), (2000, 1000));
        assert_eq!(fitted(400, 200, 8192, 1 << 30), (400, 200));
        assert_eq!(fitted(20_000, 10, 8192, 1 << 30), (8192, 4));
    }

    #[test]
    fn a_damaged_file_keeps_its_details() {
        assert!(unavailable("sample.svg", false).file.size > 0);
        assert!(load(sample("missing.png"), 8192, 1 << 20, &|| false).is_err());
    }
}
