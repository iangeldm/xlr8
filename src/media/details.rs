//! What the details panel shows about a media file (SPEC 23), read on
//! `media-worker`.

use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use exif::{In, Tag, Value};
use resvg::usvg::roxmltree;

use super::MediaSource;

/// What every media file has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileDetails {
    pub name: String,
    pub path: PathBuf,
    /// Bytes on disk.
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Not every system gives it.
    pub created: Option<SystemTime>,
    pub mime: &'static str,
}

impl FileDetails {
    pub fn read(source: &MediaSource, mime: &'static str) -> std::io::Result<Self> {
        let path = source.path();
        let mut details = Self {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            mime,
            ..Self::default()
        };
        match source {
            MediaSource::File(path) => {
                let meta = std::fs::metadata(path)?;
                details.size = meta.len();
                details.modified = meta.modified().ok();
                details.created = meta.created().ok();
            }
            MediaSource::Memory { bytes, .. } => details.size = bytes.len() as u64,
        }
        Ok(details)
    }
}

/// An image in its file, upright.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageDetails {
    pub width: u32,
    pub height: u32,
    /// How the file stores its pixels («RGBA», «Grayscale»…).
    pub color: String,
    /// Bits per channel; `0` when unknown.
    pub bit_depth: u8,
    pub alpha: bool,
    /// Frames of an animation, `1` for a still image.
    pub frames: u32,
    /// One turn of the animation.
    pub duration: Duration,
    /// The animation is too large: only its first frame shows.
    pub frames_omitted: bool,
    /// The sizes an icon file holds.
    pub ico_sizes: Vec<(u32, u32)>,
    /// The embedded color profile.
    pub icc: Option<String>,
}

/// What the camera wrote, already formatted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExifDetails {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub taken: Option<String>,
    pub exposure: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal: Option<String>,
    pub orientation: Option<String>,
    /// Latitude and longitude in decimal degrees.
    pub gps: Option<(f64, f64)>,
}

/// What the root of an SVG declares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SvgDetails {
    pub view_box: Option<String>,
    pub width: Option<String>,
    pub height: Option<String>,
    pub elements: usize,
}

/// A PDF document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PdfDetails {
    pub pages: usize,
    pub version: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    /// Locked with a password: nothing else is known.
    pub encrypted: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaDetails {
    pub file: FileDetails,
    pub image: Option<ImageDetails>,
    pub exif: Option<ExifDetails>,
    pub svg: Option<SvgDetails>,
    pub pdf: Option<PdfDetails>,
}

/// The EXIF of `source`, if it has any the panel shows.
pub fn exif(source: impl Into<MediaSource>) -> Option<ExifDetails> {
    let mut reader = source.into().open().ok()?;
    let exif = exif::Reader::new().read_from_container(&mut reader).ok()?;
    let field = |tag| exif.get_field(tag, In::PRIMARY);
    let trimmed = |text: String| {
        let text = text.trim_matches(['\0', ' ']).to_owned();
        (!text.is_empty()).then_some(text)
    };
    // Text as written: `display_value` would quote it.
    let text = |tag| match &field(tag)?.value {
        Value::Ascii(parts) => trimmed(String::from_utf8_lossy(parts.first()?).into_owned()),
        _ => None,
    };
    let shown = |tag| trimmed(field(tag)?.display_value().with_unit(&exif).to_string());
    let degrees = |tag, reference, negative: &str| {
        let Value::Rational(parts) = &field(tag)?.value else {
            return None;
        };
        let [d, m, s] = parts.get(..3)? else {
            return None;
        };
        let value = d.to_f64() + m.to_f64() / 60.0 + s.to_f64() / 3600.0;
        let sign = if text(reference)? == negative {
            -1.0
        } else {
            1.0
        };
        value.is_finite().then_some(sign * value)
    };
    let details = ExifDetails {
        make: text(Tag::Make),
        model: text(Tag::Model),
        lens: text(Tag::LensModel),
        taken: shown(Tag::DateTimeOriginal),
        exposure: shown(Tag::ExposureTime),
        f_number: shown(Tag::FNumber),
        iso: shown(Tag::PhotographicSensitivity),
        focal: shown(Tag::FocalLength),
        orientation: field(Tag::Orientation)
            .and_then(|f| f.value.get_uint(0))
            .and_then(orientation_name),
        gps: degrees(Tag::GPSLatitude, Tag::GPSLatitudeRef, "S").zip(degrees(
            Tag::GPSLongitude,
            Tag::GPSLongitudeRef,
            "W",
        )),
    };
    (details != ExifDetails::default()).then_some(details)
}

fn orientation_name(value: u32) -> Option<String> {
    let name = match value {
        1 => "Normal",
        2 => "Mirrored horizontally",
        3 => "Rotated 180°",
        4 => "Mirrored vertically",
        5 => "Mirrored, rotated 270°",
        6 => "Rotated 90°",
        7 => "Mirrored, rotated 90°",
        8 => "Rotated 270°",
        _ => return None,
    };
    Some(name.to_owned())
}

/// The sizes listed in the directory of an icon file, smallest first.
pub fn ico_sizes(source: impl Into<MediaSource>) -> Vec<(u32, u32)> {
    let mut head = Vec::new();
    // At most 256 entries of 16 bytes after the 6 of the header.
    if source
        .into()
        .open()
        .and_then(|f| f.take(6 + 256 * 16).read_to_end(&mut head))
        .is_err()
    {
        return Vec::new();
    }
    let count = head
        .get(4..6)
        .map_or(0, |n| u16::from_le_bytes([n[0], n[1]]));
    // A side of 0 means 256.
    let side = |v: u8| if v == 0 { 256 } else { u32::from(v) };
    let mut sizes: Vec<_> = head
        .get(6..)
        .unwrap_or_default()
        .as_chunks::<16>()
        .0
        .iter()
        .take(usize::from(count))
        .map(|entry| (side(entry[0]), side(entry[1])))
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    sizes
}

/// The name of an ICC profile (its `desc` tag, either version).
pub fn icc_name(profile: &[u8]) -> Option<String> {
    let number = |bytes: &[u8], at: usize| {
        let four = bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes(four.try_into().ok()?) as usize)
    };
    let count = number(profile, 128)?.min(256);
    let entry = (0..count)
        .map(|i| 132 + i * 12)
        .find(|&at| profile.get(at..at + 4) == Some(b"desc"))?;
    let tag = profile.get(number(profile, entry + 4)?..)?;
    let name = match tag.get(..4)? {
        // Version 2: a length and that many ASCII bytes.
        b"desc" => {
            let length = number(tag, 8)?;
            String::from_utf8_lossy(tag.get(12..length.checked_add(12)?)?).into_owned()
        }
        // Version 4: the first of its UTF-16 translations.
        b"mluc" => {
            let (length, offset) = (number(tag, 20)?, number(tag, 24)?);
            let units: Vec<u16> = tag
                .get(offset..offset.checked_add(length)?)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };
    let name = name.trim_matches(['\0', ' ']).to_owned();
    (!name.is_empty()).then_some(name)
}

/// What the XML of an SVG declares.
pub fn svg(source: &str) -> Option<SvgDetails> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(source, options).ok()?;
    let root = document.root_element();
    let attribute = |name| root.attribute(name).map(str::to_owned);
    Some(SvgDetails {
        view_box: attribute("viewBox"),
        width: attribute("width"),
        height: attribute("height"),
        elements: document.descendants().filter(|n| n.is_element()).count(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name)
    }

    #[test]
    fn a_photo_tells_its_camera_and_where_it_was() {
        let exif = exif(sample("exif.jpg")).unwrap();
        assert_eq!(exif.make.as_deref(), Some("Xlr8Cam"));
        assert_eq!(exif.model.as_deref(), Some("Model One"));
        assert_eq!(exif.lens.as_deref(), Some("Prime 24"));
        assert_eq!(exif.taken.as_deref(), Some("2024-05-06 07:08:09"));
        assert_eq!(exif.exposure.as_deref(), Some("1/125 s"));
        assert_eq!(exif.f_number.as_deref(), Some("f/2.8"));
        assert_eq!(exif.iso.as_deref(), Some("400"));
        assert_eq!(exif.focal.as_deref(), Some("24 mm"));
        assert_eq!(exif.orientation.as_deref(), Some("Normal"));
        assert_eq!(exif.gps, Some((-12.5, -77.25)));
        assert_eq!(super::exif(sample("sample.png")), None);
    }

    #[test]
    fn an_icon_lists_its_sizes() {
        assert_eq!(ico_sizes(sample("sample.ico")), [(16, 16), (32, 32)]);
    }

    #[test]
    fn a_color_profile_is_named_in_both_versions() {
        let profile = |tag: &[u8]| {
            let mut bytes = vec![0; 128];
            bytes.extend(1u32.to_be_bytes());
            bytes.extend(b"desc");
            bytes.extend(144u32.to_be_bytes());
            bytes.extend((tag.len() as u32).to_be_bytes());
            bytes.extend(tag);
            bytes
        };
        let v2 = [&b"desc\0\0\0\0\0\0\0\x05"[..], b"sRGB\0"].concat();
        assert_eq!(icc_name(&profile(&v2)).as_deref(), Some("sRGB"));
        let mut v4 = b"mluc\0\0\0\0".to_vec();
        for n in [1u32, 12] {
            v4.extend(n.to_be_bytes());
        }
        v4.extend(b"enUS");
        for n in [4u32, 28] {
            v4.extend(n.to_be_bytes());
        }
        v4.extend([0, b'P', 0, b'3']);
        assert_eq!(icc_name(&profile(&v4)).as_deref(), Some("P3"));
        assert_eq!(icc_name(b"short"), None);
        assert_eq!(icc_name(&profile(b"desc")), None);
    }

    #[test]
    fn an_svg_tells_what_its_root_declares() {
        let source = std::fs::read_to_string(sample("sample.svg")).unwrap();
        let details = svg(&source).unwrap();
        assert_eq!(details.view_box.as_deref(), Some("0 0 4 3"));
        assert_eq!(details.width.as_deref(), Some("4"));
        assert_eq!(details.elements, 2);
        assert_eq!(svg("<svg"), None);
    }
}
