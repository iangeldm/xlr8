//! Font family picker of the settings screen (SPEC 10): a dropdown with a
//! text filter over the installed monospace families, `System default`
//! (`null`) first. The list uses the UI font; only the highlighted (or
//! hovered) family is drawn in its own font, in one sample line, so opening
//! the picker never rasterizes hundreds of fonts.

use serde_json::Value;
use winit::window::CursorIcon;

use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState};
use crate::ui::text::UiFont;

use super::Painter;
use super::controls::{ControlPart, LineEdit, part};
#[allow(unused_imports)]
use crate::ui::design::*;

/// First option of the picker: `font.family = null`.
pub const SYSTEM_DEFAULT: &str = "System default";
/// Sample line drawn in the previewed family.
pub const SAMPLE: &str = "0O 1lI {} [] => fn main() -> 42";
const VISIBLE_ROWS: usize = 10;

/// The open picker.
#[derive(Debug, Clone, PartialEq)]
pub struct FontPicker {
    /// `FIELDS` index of `font.family`.
    pub field: u16,
    pub filter: LineEdit,
    /// Highlighted row in the filtered options.
    pub highlighted: usize,
    /// First visible row.
    pub first: usize,
    /// Control the picker hangs from (last frame).
    pub anchor: Rect,
    /// Whole popup (last frame), for click-outside and the wheel.
    pub rect: Rect,
    /// Family set when the picker opened (`None` = system default).
    current: Option<String>,
}

impl FontPicker {
    pub fn new(field: u16, anchor: Rect, current: Option<&str>) -> Self {
        Self {
            field,
            filter: LineEdit {
                text: String::new(),
                cursor: 0,
                all_selected: false,
            },
            highlighted: 0,
            first: 0,
            anchor,
            rect: Rect::default(),
            current: current.map(str::to_owned),
        }
    }

    /// Highlights the current family once the list is known.
    pub fn locate(&mut self, families: &[String]) {
        let options = self.options(families);
        if let Some(i) = options.iter().position(|o| {
            o.as_deref().map(str::to_lowercase) == self.current.as_deref().map(str::to_lowercase)
        }) {
            self.highlighted = i;
            self.reveal(options.len());
        }
    }

    /// Filtered options: `None` is `System default` (kept while it matches
    /// the filter), then the families containing the filter text,
    /// case-insensitively.
    pub fn options(&self, families: &[String]) -> Vec<Option<String>> {
        let query = self.filter.text.trim().to_lowercase();
        let default = query.is_empty() || SYSTEM_DEFAULT.to_lowercase().contains(&query);
        default
            .then_some(None)
            .into_iter()
            .chain(
                families
                    .iter()
                    .filter(|f| query.is_empty() || f.to_lowercase().contains(&query))
                    .map(|f| Some(f.clone())),
            )
            .collect()
    }

    /// The filter changed: back to the first match.
    pub fn filter_changed(&mut self) {
        self.highlighted = 0;
        self.first = 0;
    }

    /// Moves the highlight by `delta` rows among `n` options.
    pub fn move_by(&mut self, delta: isize, n: usize) {
        if n == 0 {
            self.highlighted = 0;
            return;
        }
        self.highlighted = (self.highlighted as isize + delta).clamp(0, n as isize - 1) as usize;
        self.reveal(n);
    }

    /// Scrolls the list by `rows` without moving the highlight.
    pub fn scroll(&mut self, rows: isize, n: usize) -> bool {
        let max_first = n.saturating_sub(VISIBLE_ROWS);
        let next = (self.first as isize + rows).clamp(0, max_first as isize) as usize;
        let moved = next != self.first;
        self.first = next;
        moved
    }

    /// Keeps the highlighted row inside the visible window.
    fn reveal(&mut self, n: usize) {
        if self.highlighted < self.first {
            self.first = self.highlighted;
        } else if self.highlighted >= self.first + VISIBLE_ROWS {
            self.first = self.highlighted + 1 - VISIBLE_ROWS;
        }
        self.first = self.first.min(n.saturating_sub(VISIBLE_ROWS));
    }
}

/// JSON value of an option.
pub fn option_value(option: Option<&str>) -> Value {
    option.map_or(Value::Null, |f| Value::String(f.to_owned()))
}

/// Draws the open picker on top of the page.
pub fn draw_font_picker(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    picker: &mut FontPicker,
    families: &[String],
    bounds: Rect,
) {
    let theme = p.theme;
    p.out.finish_layer();
    let options = picker.options(families);
    let pad = p.s(SPACE[3]);
    let filter_h = p.s(metric_input_h());
    let row_h = p.s(metric_row_compact_h());
    let preview_h = p.s(SPACE[7] + SPACE[5] + SPACE[2]);
    let rows = options.len().clamp(1, VISIBLE_ROWS);
    let w = picker.anchor.w.max(p.s(FONT_PICKER_MIN_W)).min(bounds.w);
    let h = pad * 3.0 + filter_h + row_h * rows as f32 + preview_h;
    let below = picker.anchor.bottom() + p.s(SPACE[2]);
    let y = if below + h <= bounds.bottom() {
        below
    } else {
        (picker.anchor.y - p.s(SPACE[2]) - h).max(bounds.y)
    };
    let x = (picker.anchor.right() - w).max(bounds.x);
    let popup = Rect::new(x, y, w, h);
    picker.rect = popup;
    let style = p.design.elevation(Elevation::Floating);
    let radius = p.s(radius_lg());
    p.surface(popup, &style, radius, bounds);
    // Whole popup first: clicks on its padding stay inside.
    hits.push(HitRegion {
        id: part(picker.field, ControlPart::Filter),
        rect: popup,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });

    // Filter field.
    let filter = Rect::new(popup.x + pad, popup.y + pad, popup.w - pad * 2.0, filter_h);
    let edge = rgba(theme.ui.accent, 1.0);
    let r = p.s(radius_md());
    p.rect(filter, rgba(theme.background, 1.0), Some(edge), r, popup);
    let inner_x = filter.x + p.s(SPACE[3]);
    let (label, color) = if picker.filter.text.is_empty() {
        ("Filter fonts", rgba(theme.ui.text_muted, 1.0))
    } else {
        (picker.filter.text.as_str(), rgba(theme.foreground, 1.0))
    };
    let t = p.styled(label, BODY, Some(filter.w - p.s(SPACE[5])));
    let ty = filter.y + ((filter.h - t.height) * 0.5).floor();
    p.emit(&t, inner_x, ty, color, filter);
    let caret_x = if picker.filter.text.is_empty() {
        0.0
    } else {
        p.styled(&picker.filter.text[..picker.filter.cursor], BODY, None)
            .width
    };
    let caret_w = p.s(BORDER_HAIRLINE).max(1.0);
    p.rect(
        Rect::new(inner_x + caret_x, ty, caret_w, t.height),
        rgba(theme.cursor, 1.0),
        None,
        0.0,
        filter,
    );

    // Options.
    let list = Rect::new(
        popup.x + pad,
        filter.bottom() + pad,
        popup.w - pad * 2.0,
        row_h * rows as f32,
    );
    let mut previewed = options.get(picker.highlighted).cloned().flatten();
    if options.is_empty() {
        let t = p.styled("No matching fonts", BODY, None);
        p.emit(
            &t,
            list.x + p.s(SPACE[3]),
            list.y + ((row_h - t.height) * 0.5).floor(),
            rgba(theme.ui.text_muted, 1.0),
            list,
        );
    }
    for (row, i) in (picker.first..options.len()).take(rows).enumerate() {
        let rect = Rect::new(list.x, list.y + row as f32 * row_h, list.w, row_h);
        let id = part(picker.field, ControlPart::Option(i as u16));
        let hovered = ui.hovered == Some(id);
        if hovered {
            previewed = options[i].clone();
        }
        if i == picker.highlighted || hovered {
            let rr = p.s(radius_md());
            p.rect(rect, rgba(theme.ui.accent, 0.18), None, rr, list);
        }
        let name = options[i].as_deref().unwrap_or(SYSTEM_DEFAULT);
        let t = p.styled(name, BODY, Some(rect.w - p.s(SPACE[5])));
        p.emit(
            &t,
            rect.x + p.s(SPACE[3]),
            rect.y + ((rect.h - t.height) * 0.5).floor(),
            rgba(theme.foreground, 1.0),
            list,
        );
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
    }

    // Preview of one family only, in its own font.
    let preview = Rect::new(
        popup.x + pad,
        list.bottom() + pad,
        popup.w - pad * 2.0,
        preview_h,
    );
    p.rect(
        Rect::new(
            preview.x,
            preview.y,
            preview.w,
            p.s(BORDER_HAIRLINE).max(1.0),
        ),
        rgba(theme.ui.border, 1.0),
        None,
        0.0,
        popup,
    );
    let family = previewed.as_deref();
    if p.renderer.fonts_mut().set_preview_family(family) {
        p.text_cache.forget_font(UiFont::Preview);
    }
    let caption = p.styled(family.unwrap_or(SYSTEM_DEFAULT), CAPTION, Some(preview.w));
    p.emit(
        &caption,
        preview.x + p.s(SPACE[2]),
        preview.y + p.s(SPACE[3]),
        rgba(theme.ui.text_muted, 1.0),
        preview,
    );
    let sample_t = p.text(
        SAMPLE,
        UiFont::Preview,
        15.0,
        400,
        Some(preview.w - p.s(SPACE[3])),
    );
    p.emit(
        &sample_t,
        preview.x + p.s(SPACE[2]),
        preview.y + p.s(SPACE[3]) + caption.height + p.s(SPACE[2]),
        rgba(theme.foreground, 1.0),
        preview,
    );
    p.out.finish_layer();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fams() -> Vec<String> {
        ["Cascadia Mono", "Fira Code", "Iosevka", "JetBrains Mono"]
            .map(str::to_owned)
            .to_vec()
    }

    #[test]
    fn system_default_comes_first_and_filter_matches_substrings() {
        let mut p = FontPicker::new(1, Rect::default(), None);
        let all = p.options(&fams());
        assert_eq!(all.len(), 5);
        assert_eq!(all[0], None);
        p.filter.insert_str("MONO");
        p.filter_changed();
        assert_eq!(
            p.options(&fams()),
            [
                Some("Cascadia Mono".to_owned()),
                Some("JetBrains Mono".to_owned())
            ]
        );
        p.filter = LineEdit::new("system");
        assert_eq!(p.options(&fams()), [None]);
        assert_eq!(option_value(None), Value::Null);
        assert_eq!(option_value(Some("Iosevka")), Value::from("Iosevka"));
    }

    #[test]
    fn current_family_is_highlighted_and_kept_visible() {
        let many: Vec<String> = (0..30).map(|i| format!("Font {i:02}")).collect();
        let mut p = FontPicker::new(1, Rect::default(), Some("font 20"));
        p.locate(&many);
        assert_eq!(p.highlighted, 21, "after System default");
        assert!(p.first <= 21 && 21 < p.first + VISIBLE_ROWS);
        p.move_by(-100, 31);
        assert_eq!((p.highlighted, p.first), (0, 0));
        assert!(p.scroll(50, 31));
        assert_eq!(p.first, 31 - VISIBLE_ROWS);
        assert!(!p.scroll(1, 31));
    }
}
