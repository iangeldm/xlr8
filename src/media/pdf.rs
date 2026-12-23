//! PDF (SPEC 23) with the pure-Rust `hayro`: opened, described and drawn page
//! by page on `media-worker`.

use std::io::Read;
use std::sync::Arc;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Point, Rect};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::object::DateTime;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfVersion};
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use super::details::{FileDetails, MediaDetails, PdfDetails};
use super::raster::fitted;
use super::{DecodedImage, MediaContent, MediaSource, TextRun};

/// Larger files are not read into memory.
const MAX_BYTES: u64 = 512 << 20;

/// An opened PDF document held on `media-worker` until its tab closes.
pub struct OpenedPdf {
    pub pdf: Pdf,
}

impl OpenedPdf {
    pub fn new(pdf: Pdf) -> Self {
        Self { pdf }
    }
}

/// Reads the document in `source`. Without one to draw (protected, damaged)
/// the details still come; only a file that cannot be read is an error.
pub fn open(
    source: impl Into<MediaSource>,
) -> Result<(Option<OpenedPdf>, MediaContent, MediaDetails), String> {
    let source = source.into();
    let file = FileDetails::read(&source, "application/pdf").map_err(|err| err.to_string())?;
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
    source
        .open()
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
    Ok((
        Some(OpenedPdf::new(pdf)),
        MediaContent::Pdf { page_sizes },
        details,
    ))
}

/// Draws page `index` at `scale` pixels per point, on white, within
/// `max_side` and `max_bytes`, reusing the document's `RenderCache`.
pub fn render(
    opened: &OpenedPdf,
    index: u32,
    scale: f32,
    max_side: u32,
    max_bytes: u64,
) -> Option<DecodedImage> {
    let page = opened.pdf.pages().get(usize::try_from(index).ok()?)?;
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
    let width = u32::from(pixmap.width());
    let height = u32::from(pixmap.height());
    Some(DecodedImage {
        width,
        height,
        pixels: pixmap.data_as_u8_slice().into(),
    })
}

/// The text of page `index`, compacted into word/span runs with the blanks
/// between words and lines that PDF leaves out. Rectangles are in points from
/// the top left.
pub fn text(opened: &OpenedPdf, index: u32) -> Vec<TextRun> {
    let Some(page) = usize::try_from(index)
        .ok()
        .and_then(|i| opened.pdf.pages().get(i))
    else {
        return Vec::new();
    };
    let (width, height) = page.render_dimensions();
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        &cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut collected = Collector::default();
    interpret_page(page, &mut context, &mut collected);
    collected.runs
}

/// Takes the glyphs of a page and ignores what else it draws.
#[derive(Default)]
struct Collector {
    runs: Vec<TextRun>,
    /// Where the last glyph ended and its baseline.
    last: Option<(f32, f32)>,
}

impl Collector {
    fn add(&mut self, text: String, rect: [f32; 4], baseline: f32) {
        let [x, y, w, h] = rect;
        let mut merged = false;
        if let Some((end, line)) = self.last {
            let same_line = (baseline - line).abs() <= h * 0.5;
            let blank = if !same_line {
                Some("\n")
            } else if x - end > h * 0.2 || end - x > h * 2.0 {
                Some(" ")
            } else {
                None
            };
            let spaced = text.trim().is_empty()
                || self.runs.last().is_some_and(|r| r.text.trim().is_empty());
            if let Some(blank) = blank.filter(|&b| b == "\n" || !spaced) {
                self.runs.push(TextRun {
                    text: blank.to_owned(),
                    rect: [end, y, 0.0, h],
                });
            } else if same_line
                && blank.is_none()
                && !spaced
                && let Some(prev) = self.runs.last_mut()
                && prev.rect[2] > 0.0
                && x >= prev.rect[0] - h * 0.25
            {
                // Compact contiguous non-whitespace glyphs on the same line
                // into a single word/span run (SPEC 25).
                let right = (prev.rect[0] + prev.rect[2]).max(x + w);
                let bottom = (prev.rect[1] + prev.rect[3]).max(y + h);
                prev.rect[0] = prev.rect[0].min(x);
                prev.rect[1] = prev.rect[1].min(y);
                prev.rect[2] = right - prev.rect[0];
                prev.rect[3] = bottom - prev.rect[1];
                prev.text.push_str(&text);
                merged = true;
            }
        }
        self.last = Some((x + w, baseline));
        if !merged {
            self.runs.push(TextRun { text, rect });
        }
    }
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            let advance = match &**glyph {
                Glyph::Outline(outline) => outline.advance_width(),
                Glyph::Type3(type3) => type3.advance_width(),
            };
            let advance = f64::from(advance.filter(|a| *a > 0.0).unwrap_or(500.0));
            // Glyph space: 1000 units to the em, upwards.
            let to_page: Affine = props.transform * glyph.transform();
            let corners = [
                Point::new(0.0, -200.0),
                Point::new(advance, -200.0),
                Point::new(0.0, 800.0),
                Point::new(advance, 800.0),
            ]
            .map(|p| to_page * p);
            let bounds = corners
                .iter()
                .fold(Rect::from_points(corners[0], corners[0]), |r, &p| {
                    r.union_pt(p)
                });
            let rect = [
                bounds.x0 as f32,
                bounds.y0 as f32,
                bounds.width() as f32,
                bounds.height() as f32,
            ];
            if rect.iter().all(|v| v.is_finite()) {
                self.add(text, rect, (to_page * Point::ZERO).y as f32);
            }
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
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
    use std::path::Path;

    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name)
    }

    #[test]
    fn a_document_gives_its_pages_and_metadata() {
        let (pdf, content, details) = open(sample("pages.pdf")).unwrap();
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
        let (pdf, ..) = open(sample("sample.pdf")).unwrap();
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
    fn the_text_of_a_page_has_words_and_places() {
        let (pdf, ..) = open(sample("sample.pdf")).unwrap();
        let runs = text(&pdf.unwrap(), 0);
        let all: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(all, "Hello xlr8");
        // 24 pt at (20, 40) from the bottom of a page 100 pt tall, compacted by word.
        assert_eq!(runs[0].text, "Hello");
        let [x, y, w, h] = runs[0].rect;
        assert!((x - 20.0).abs() < 0.5 && (h - 24.0).abs() < 0.5, "{x} {h}");
        assert!(y > 35.0 && y < 45.0 && w > 40.0 && w < 80.0, "{y} {w}");
    }

    #[test]
    fn protected_and_damaged_files_keep_their_details() {
        let (pdf, content, details) = open(sample("locked.pdf")).unwrap();
        assert!(pdf.is_none());
        assert!(matches!(content, MediaContent::Unavailable(why) if why == "Protected PDF"));
        assert!(details.pdf.unwrap().encrypted);
        let (pdf, content, details) = open(sample("sample.png")).unwrap();
        assert!(pdf.is_none() && matches!(content, MediaContent::Unavailable(_)));
        assert!(details.file.size > 0);
        assert!(open(sample("missing.pdf")).is_err());
    }
}
