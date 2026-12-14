//! PDF (SPEC 23) with the pure-Rust `hayro`: opened, described and drawn page
//! by page on `media-worker`.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::DateTime;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfVersion};
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use super::details::{FileDetails, MediaDetails, PdfDetails};
use super::raster::fitted;
use super::{DecodedImage, MediaContent};

/// Larger files are not read into memory.
const MAX_BYTES: u64 = 512 << 20;

/// Reads the document at `path`. Without one to draw (protected, damaged)
/// the details still come; only a file that cannot be read is an error.
pub fn open(path: &Path) -> Result<(Option<Pdf>, MediaContent, MediaDetails), String> {
    let file = FileDetails::read(path, "application/pdf").map_err(|err| err.to_string())?;
    let mut details = MediaDetails {
        file,
        ..MediaDetails::default()
    };
    let unavailable = |why: &str| MediaContent::Unavailable(why.to_owned());
    if details.file.size > MAX_BYTES {
        return Ok((
            None,
            unavailable("Too large to open (over 512 MB)"),
            details,
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES).read_to_end(&mut bytes))
        .map_err(|err| err.to_string())?;
    let pdf = match Pdf::new(bytes) {
        Ok(pdf) => pdf,
        Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => {
            details.pdf = Some(PdfDetails {
                encrypted: true,
                ..PdfDetails::default()
            });
            return Ok((None, unavailable("Protected PDF"), details));
        }
        Err(err) => return Ok((None, unavailable(&err.to_string()), details)),
    };
    let page_sizes: Arc<[(f32, f32)]> = pdf
        .pages()
        .iter()
        .map(|page| page.render_dimensions())
        .collect();
    let metadata = pdf.metadata();
    let text = |value: &Option<Box<[u8]>>| value.as_deref().and_then(text_string);
    details.pdf = Some(PdfDetails {
        pages: page_sizes.len(),
        version: version_name(pdf.version()).to_owned(),
        title: text(&metadata.title),
        author: text(&metadata.author),
        subject: text(&metadata.subject),
        keywords: text(&metadata.keywords),
        creator: text(&metadata.creator),
        producer: text(&metadata.producer),
        created: metadata.creation_date.as_ref().map(date_text),
        modified: metadata.modification_date.as_ref().map(date_text),
        encrypted: false,
    });
    if page_sizes.is_empty() {
        return Ok((None, unavailable("The document has no pages"), details));
    }
    Ok((Some(pdf), MediaContent::Pdf { page_sizes }, details))
}

/// Draws page `index` at `scale` pixels per point, on white, within
/// `max_side` and `max_bytes`.
pub fn render(
    pdf: &Pdf,
    index: u32,
    scale: f32,
    max_side: u32,
    max_bytes: u64,
) -> Option<DecodedImage> {
    let page = pdf.pages().get(usize::try_from(index).ok()?)?;
    let (width, height) = page.render_dimensions();
    let side = |points: f32| ((points * scale).round() as u32).clamp(1, u32::from(u16::MAX));
    let (w, h) = fitted(side(width), side(height), max_side, max_bytes);
    let pixmap = hayro::render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: w as f32 / width,
            y_scale: h as f32 / height,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    Some(DecodedImage {
        width: u32::from(pixmap.width()),
        height: u32::from(pixmap.height()),
        pixels: pixmap.data_as_u8_slice().into(),
    })
}

/// A PDF text string: UTF-16 with its byte order mark, or else read as
/// Latin-1 (close to `PDFDocEncoding` for what titles hold).
fn text_string(bytes: &[u8]) -> Option<String> {
    let text = match bytes {
        [0xFE, 0xFF, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    let text = text.trim_matches(['\0', ' ']).to_owned();
    (!text.is_empty()).then_some(text)
}

fn date_text(date: &DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        date.year, date.month, date.day, date.hour, date.minute
    )
}

fn version_name(version: PdfVersion) -> &'static str {
    match version {
        PdfVersion::Pdf10 => "1.0",
        PdfVersion::Pdf11 => "1.1",
        PdfVersion::Pdf12 => "1.2",
        PdfVersion::Pdf13 => "1.3",
        PdfVersion::Pdf14 => "1.4",
        PdfVersion::Pdf15 => "1.5",
        PdfVersion::Pdf16 => "1.6",
        PdfVersion::Pdf17 => "1.7",
        PdfVersion::Pdf20 => "2.0",
    }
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
    fn a_document_gives_its_pages_and_metadata() {
        let (pdf, content, details) = open(&sample("pages.pdf")).unwrap();
        assert!(pdf.is_some());
        let MediaContent::Pdf { page_sizes } = content else {
            panic!("no pages");
        };
        assert_eq!(*page_sizes, [(200.0, 100.0); 3]);
        let about = details.pdf.unwrap();
        assert_eq!(about.pages, 3);
        assert_eq!(about.title.as_deref(), Some("Muestra ñ"));
        assert_eq!(about.author.as_deref(), Some("xlr8"));
        assert_eq!(about.created.as_deref(), Some("2024-05-06 07:08"));
        assert!(!about.encrypted);
    }

    #[test]
    fn a_page_is_drawn_on_white_at_its_scale() {
        let (pdf, ..) = open(&sample("sample.pdf")).unwrap();
        let pdf = pdf.unwrap();
        let image = render(&pdf, 0, 2.0, 8192, 1 << 26).unwrap();
        assert_eq!((image.width, image.height), (400, 200));
        assert_eq!(image.pixels[..4], [255, 255, 255, 255]);
        // Some text was drawn.
        assert!(image.pixels.chunks(4).any(|p| p[0] < 128));
        let small = render(&pdf, 0, 100.0, 512, 1 << 26).unwrap();
        assert!(small.width <= 512);
        assert!(render(&pdf, 9, 1.0, 8192, 1 << 26).is_none());
    }

    #[test]
    fn protected_and_damaged_files_keep_their_details() {
        let (pdf, content, details) = open(&sample("locked.pdf")).unwrap();
        assert!(pdf.is_none());
        assert!(matches!(content, MediaContent::Unavailable(why) if why == "Protected PDF"));
        assert!(details.pdf.unwrap().encrypted);
        let (pdf, content, details) = open(&sample("sample.png")).unwrap();
        assert!(pdf.is_none() && matches!(content, MediaContent::Unavailable(_)));
        assert!(details.file.size > 0);
        assert!(open(&sample("missing.pdf")).is_err());
    }
}
