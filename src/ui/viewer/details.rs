//! The details panel of the media viewer (SPEC 23): labels and values beside
//! the image, each one copyable.

use std::time::{SystemTime, UNIX_EPOCH};

use winit::window::CursorIcon;

use crate::localtime::local_offset_secs;
use crate::media::details::MediaDetails;
use crate::ui::design::{CAPTION, LABEL, LABEL_STRONG, SPACE};
use crate::ui::files::panel::group_thousands;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::{self, Painter};

/// Width of the panel, in logical pixels.
pub const WIDTH: f32 = 260.0;
/// Shown for what `media-worker` has not sent yet.
const PENDING: &str = "…";

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Title of the group it belongs to.
    pub section: &'static str,
    pub label: &'static str,
    pub value: String,
    /// «Open in map»: only opened on request.
    pub map: Option<String>,
}

/// The state of the panel in one file window.
#[derive(Debug)]
pub struct Panel {
    pub open: bool,
    pub scroll: f32,
    pub selected: Option<u16>,
    /// Where it is painted, empty while closed.
    pub rect: Rect,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: true,
            scroll: 0.0,
            selected: None,
            rect: Rect::default(),
        }
    }
}

/// The rows about a file, `name` and `relative` known before the details.
/// `page` is the size in points of the PDF page being read.
pub fn rows(
    name: &str,
    relative: &str,
    details: Option<&MediaDetails>,
    page: Option<(f32, f32)>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut add = |section, label, value: String| {
        rows.push(Row {
            section,
            label,
            value,
            map: None,
        });
    };
    add("File", "Name", name.to_owned());
    add("File", "Path", relative.to_owned());
    let Some(details) = details else {
        for label in ["Size", "Modified", "Format"] {
            add("File", label, PENDING.to_owned());
        }
        return rows;
    };
    let file = &details.file;
    add("File", "Size", size_text(file.size));
    if let Some(at) = file.modified {
        add("File", "Modified", date_text(at));
    }
    if let Some(at) = file.created {
        add("File", "Created", date_text(at));
    }
    if !file.mime.is_empty() {
        add(
            "File",
            "Format",
            format!("{} · {}", format_name(file.mime), file.mime),
        );
    }
    if let Some(image) = &details.image {
        let (w, h) = (image.width, image.height);
        add("Image", "Dimensions", format!("{w} × {h} px"));
        let megapixels = f64::from(w) * f64::from(h) / 1e6;
        add("Image", "Megapixels", format!("{megapixels:.1} MP"));
        if let Some(ratio) = aspect_ratio(w, h) {
            add("Image", "Aspect ratio", ratio);
        }
        if !image.color.is_empty() {
            add("Image", "Color type", image.color.clone());
            if image.bit_depth > 0 {
                add(
                    "Image",
                    "Bit depth",
                    format!("{} bits per channel", image.bit_depth),
                );
            }
            let alpha = if image.alpha { "Yes" } else { "No" };
            add("Image", "Alpha channel", alpha.to_owned());
        }
        if image.frames_omitted {
            add(
                "Image",
                "Animation",
                "Too large: first frame only".to_owned(),
            );
        } else if image.frames > 1 {
            add("Image", "Frames", image.frames.to_string());
            let seconds = image.duration.as_secs_f64();
            add("Image", "Duration", format!("{seconds:.2} s"));
        }
        if !image.ico_sizes.is_empty() {
            let sizes: Vec<_> = image
                .ico_sizes
                .iter()
                .map(|(w, h)| format!("{w}×{h}"))
                .collect();
            add("Image", "Sizes", sizes.join(", "));
        }
        if let Some(profile) = &image.icc {
            add("Image", "Color profile", profile.clone());
        }
    }
    if let Some(pdf) = &details.pdf {
        if pdf.encrypted {
            add("PDF", "Encrypted", "Yes, with a password".to_owned());
        } else {
            add("PDF", "Pages", group_thousands(pdf.pages));
            if let Some(size) = page {
                add("PDF", "Page size", page_size(size));
            }
            add("PDF", "Version", pdf.version.clone());
            for (label, value) in [
                ("Title", &pdf.title),
                ("Author", &pdf.author),
                ("Subject", &pdf.subject),
                ("Keywords", &pdf.keywords),
                ("Creator", &pdf.creator),
                ("Producer", &pdf.producer),
                ("Created", &pdf.created),
                ("Modified", &pdf.modified),
            ] {
                if let Some(value) = value {
                    add("PDF", label, value.clone());
                }
            }
            add("PDF", "Encrypted", "No".to_owned());
        }
    }
    if let Some(svg) = &details.svg {
        for (label, value) in [
            ("viewBox", &svg.view_box),
            ("Width", &svg.width),
            ("Height", &svg.height),
        ] {
            if let Some(value) = value {
                add("SVG", label, value.clone());
            }
        }
        add("SVG", "Elements", group_thousands(svg.elements));
    }
    if let Some(exif) = &details.exif {
        let camera = [&exif.make, &exif.model]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if !camera.is_empty() {
            add("Camera", "Camera", camera);
        }
        for (label, value) in [
            ("Lens", &exif.lens),
            ("Taken", &exif.taken),
            ("Exposure", &exif.exposure),
            ("Aperture", &exif.f_number),
            ("ISO", &exif.iso),
            ("Focal length", &exif.focal),
            ("Orientation", &exif.orientation),
        ] {
            if let Some(value) = value {
                add("Camera", label, value.clone());
            }
        }
        if let Some((latitude, longitude)) = exif.gps {
            rows.push(Row {
                section: "Camera",
                label: "GPS",
                value: format!("{latitude:.6}, {longitude:.6}"),
                map: Some(format!(
                    "https://www.openstreetmap.org/?mlat={latitude:.6}&mlon={longitude:.6}"
                )),
            });
        }
    }
    rows
}

/// Points (1/72 inch) as millimeters and inches.
fn page_size((width, height): (f32, f32)) -> String {
    let mm = |points: f32| points / 72.0 * 25.4;
    format!(
        "{:.0} × {:.0} mm ({:.2} × {:.2} in)",
        mm(width),
        mm(height),
        width / 72.0,
        height / 72.0
    )
}

fn size_text(bytes: u64) -> String {
    let exact = group_thousands(usize::try_from(bytes).unwrap_or(usize::MAX));
    format!("{} ({exact} bytes)", super::size_label(bytes))
}

fn format_name(mime: &str) -> String {
    let kind = mime.rsplit('/').next().unwrap_or(mime);
    let kind = kind.split('+').next().unwrap_or(kind);
    kind.trim_start_matches("x-")
        .trim_start_matches("vnd.microsoft.")
        .to_ascii_uppercase()
}

/// «4:3», or «1.50:1» when the whole numbers say nothing.
fn aspect_ratio(width: u32, height: u32) -> Option<String> {
    if width == 0 || height == 0 {
        return None;
    }
    let (mut a, mut b) = (width, height);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (w, h) = (width / a, height / a);
    Some(if w.max(h) <= 64 {
        format!("{w}:{h}")
    } else {
        format!("{:.2}:1", f64::from(width) / f64::from(height))
    })
}

/// Local date and time, to the minute.
fn date_text(at: SystemTime) -> String {
    let secs = at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    civil(secs + i64::from(local_offset_secs(at)))
}

/// `YYYY-MM-DD HH:MM` of a number of seconds since 1970 (Howard Hinnant's
/// `civil_from_days`).
fn civil(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        of_day / 3600,
        of_day % 3600 / 60
    )
}

/// Draws the panel in `panel.rect`.
pub fn render(
    p: &mut Painter,
    panel: &mut Panel,
    rows: &[Row],
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let area = panel.rect;
    p.rect(area, rgba(t.surface, 1.0), None, 0.0, area);
    let line = p.hairline();
    p.rect(
        Rect::new(area.x, area.y, line, area.h),
        rgba(t.border, 1.0),
        None,
        0.0,
        area,
    );
    let pad = p.s(SPACE[4]);
    let row_h = p.s(36.0);
    let title_h = p.s(30.0);
    let button = p.s(22.0);
    let sections = rows
        .iter()
        .enumerate()
        .filter(|(i, row)| *i == 0 || rows[i - 1].section != row.section)
        .count();
    let content = sections as f32 * title_h + rows.len() as f32 * row_h + pad;
    panel.scroll = panel.scroll.clamp(0.0, (content - area.h).max(0.0));
    let mut y = area.y - panel.scroll;
    let text_w = (area.w - pad * 2.0 - button - p.s(SPACE[2])).max(0.0);
    let mut section = "";
    for (i, row) in rows.iter().enumerate() {
        let index = u16::try_from(i).unwrap_or(u16::MAX);
        if row.section != section {
            section = row.section;
            let title = p.styled(section, LABEL_STRONG, Some(text_w));
            let color = p.fg(1.0);
            p.emit_centered_y(&title, area.x + pad, y, title_h, color, area);
            y += title_h;
        }
        let rect = Rect::new(area.x + line, y, area.w - line, row_h);
        y += row_h;
        // Only what shows is painted and clickable.
        if rect.intersect(area).is_empty() {
            continue;
        }
        if panel.selected == Some(index) {
            p.rect(rect, rgba(t.accent_soft, 1.0), None, 0.0, area);
        }
        hits.push(HitRegion {
            id: WidgetId::DetailRow(index),
            rect: rect.intersect(area),
            cursor: CursorIcon::Default,
            tooltip: Some(row.value.clone()),
            enabled: true,
        });
        let label = p.styled(row.label, CAPTION, Some(text_w));
        let value = p.styled(&row.value, LABEL, Some(text_w));
        let x = area.x + pad;
        let top = rect.y + p.s(SPACE[2]);
        p.emit(&label, x, top, rgba(t.text_muted, 1.0), area);
        let color = p.fg(1.0);
        p.emit(&value, x, top + label.height, color, area);
        let copy = Rect::new(
            area.right() - pad - button,
            rect.y + ((row_h - button) * 0.5).floor(),
            button,
            button,
        );
        let mut tool = |p: &mut Painter, slot: Rect, icon, id, tip: &str| {
            if slot.intersect(area).is_empty() {
                return;
            }
            let size = p.s(14.0);
            widgets::bar_button(
                p,
                ui,
                hits,
                slot,
                icon,
                size,
                id,
                false,
                Some(tip.to_owned()),
                area,
            );
        };
        tool(
            p,
            copy,
            Icon::Copy,
            WidgetId::DetailCopy(index),
            "Copy value",
        );
        if row.map.is_some() {
            let map = Rect::new(copy.x - button, copy.y, button, button);
            tool(
                p,
                map,
                Icon::ExternalLink,
                WidgetId::DetailMap(index),
                "Open in map",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::media::details::{ExifDetails, FileDetails, ImageDetails};

    fn value<'a>(rows: &'a [Row], label: &str) -> Option<&'a str> {
        rows.iter()
            .find(|r| r.label == label)
            .map(|r| r.value.as_str())
    }

    #[test]
    fn before_the_worker_answers_only_the_name_is_known() {
        let rows = rows("a.png", "img/a.png", None, None);
        assert_eq!(value(&rows, "Name"), Some("a.png"));
        assert_eq!(value(&rows, "Path"), Some("img/a.png"));
        assert_eq!(value(&rows, "Size"), Some("…"));
    }

    #[test]
    fn an_image_lists_its_file_its_pixels_and_its_camera() {
        let details = MediaDetails {
            file: FileDetails {
                size: 2_048,
                mime: "image/jpeg",
                ..FileDetails::default()
            },
            image: Some(ImageDetails {
                width: 4000,
                height: 3000,
                color: "RGB".to_owned(),
                bit_depth: 8,
                frames: 1,
                duration: Duration::ZERO,
                ..ImageDetails::default()
            }),
            exif: Some(ExifDetails {
                make: Some("Xlr8Cam".to_owned()),
                model: Some("One".to_owned()),
                gps: Some((-12.5, 77.0)),
                ..ExifDetails::default()
            }),
            svg: None,
            pdf: None,
        };
        let rows = rows("a.jpg", "a.jpg", Some(&details), None);
        assert_eq!(value(&rows, "Format"), Some("JPEG · image/jpeg"));
        assert_eq!(value(&rows, "Dimensions"), Some("4000 × 3000 px"));
        assert_eq!(value(&rows, "Megapixels"), Some("12.0 MP"));
        assert_eq!(value(&rows, "Aspect ratio"), Some("4:3"));
        assert_eq!(value(&rows, "Alpha channel"), Some("No"));
        assert_eq!(value(&rows, "Frames"), None);
        assert_eq!(value(&rows, "Camera"), Some("Xlr8Cam One"));
        let gps = rows.iter().find(|r| r.label == "GPS").unwrap();
        assert_eq!(
            gps.map.as_deref(),
            Some("https://www.openstreetmap.org/?mlat=-12.500000&mlon=77.000000")
        );
    }

    #[test]
    fn dates_and_ratios_read_well() {
        assert_eq!(civil(0), "1970-01-01 00:00");
        assert_eq!(civil(1_709_210_096), "2024-02-29 12:34");
        assert_eq!(aspect_ratio(1920, 1080).as_deref(), Some("16:9"));
        assert_eq!(aspect_ratio(1000, 667).as_deref(), Some("1.50:1"));
        assert_eq!(aspect_ratio(0, 3), None);
        assert_eq!(page_size((595.0, 842.0)), "210 × 297 mm (8.26 × 11.69 in)");
    }
}
