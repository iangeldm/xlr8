//! The palette of a color of the code editor (SPEC 40): a square of saturation
//! and brightness, the hue, the opacity and the text it writes, live, in the
//! file. A `var()` shows its value and where it is defined instead.

use winit::window::CursorIcon;

use super::super::design::{
    CAPTION, CAPTION_MONO, Elevation, MONO, SPACE, metric_row_compact_h, radius_md,
};
use super::super::layout::{Rect, rgba};
use super::super::settings::color_picker::{hsv_to_rgb, rgb_to_hsv};
use super::super::state::{HitRegion, UiState, WidgetId};
use super::super::widgets::{Painter, focus_ring};
use super::code::column_of_byte_tab;
use super::swatches::{self, checkers};
use super::{FileView, ViewerParams};
use crate::config::theme::Rgb;
use crate::files::code_buffer::CursorPos;
use crate::files::color_text::{Notation, Written};
use crate::files::colors::{ColorFormat, ColorSpan};
use crate::lsp::protocol::{LspPosition, LspRange};
use crate::lsp::utf16::byte_col_to_utf16;

/// How far from the palette and its color the pointer may go.
const REACH: f32 = 16.0;

/// The parts of the palette the pointer and the keyboard use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorPart {
    Square,
    Hue,
    Alpha,
    /// The text: a click changes its format.
    Text,
    /// The definition of a variable.
    Definition,
    /// Everything else, so that a click there does not reach the code.
    Card,
}

/// What a color only the server knows is written as.
#[derive(Debug, Default)]
struct ServerSide {
    is_asking: bool,
    /// The color or the format changed: ask (again).
    wants: bool,
    /// Which of its texts, with the ones it last sent.
    index: usize,
    texts: Vec<String>,
}

#[derive(Debug)]
pub struct ColorPopup {
    line: usize,
    start: usize,
    end: usize,
    /// The version of the text the popup knows; any other closes it.
    version: u64,
    original: String,
    first: [f32; 4],
    hsv: [f32; 3],
    alpha: f32,
    /// The square or the hue moved: `hsv` counts, not `first`.
    is_moved: bool,
    written: Written,
    notation: Notation,
    /// CSS reads this text: OKLCH is offered.
    css: bool,
    /// The last undo step is the popup's.
    is_edited: bool,
    server: Option<ServerSide>,
    /// Value and line of the definition of a `var()`.
    variable: Option<(String, usize)>,
    /// The keyboard's control.
    focus: Option<ColorPart>,
    pub drag: Option<ColorPart>,
    /// The pointer got near: going away closes it.
    was_near: bool,
    rect: Rect,
    anchor: Rect,
    tracks: [Rect; 3],
}

impl ColorPopup {
    fn color(&self) -> [f32; 4] {
        if !self.is_moved {
            let [r, g, b, _] = self.first;
            return [r, g, b, self.alpha];
        }
        let Rgb(r, g, b) = hsv_to_rgb(self.hsv);
        let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
        [r, g, b, self.alpha]
    }

    /// The text of the color as it is now.
    fn text(&self) -> String {
        let is_same = !self.is_moved && self.alpha == self.first[3];
        if self.notation != self.written.notation {
            return Written::usual(self.notation).write(self.color());
        }
        if is_same {
            self.original.clone()
        } else {
            self.written.write(self.color())
        }
    }

    fn is_near(&self, [x, y]: [f32; 2], reach: f32) -> bool {
        let near = |r: Rect| {
            Rect::new(
                r.x - reach,
                r.y - reach,
                r.w + reach * 2.0,
                r.h + reach * 2.0,
            )
            .contains(x, y)
        };
        near(self.rect) || near(self.anchor)
    }

    fn put(&mut self, part: ColorPart, x: f32, y: f32) {
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        match part {
            ColorPart::Square => {
                self.hsv[1] = x;
                self.hsv[2] = 1.0 - y;
                self.is_moved = true;
            }
            ColorPart::Hue => {
                self.hsv[0] = x * 360.0;
                self.is_moved = true;
            }
            ColorPart::Alpha => self.alpha = (x * 100.0).round() / 100.0,
            _ => return,
        }
        self.want_server();
    }

    fn want_server(&mut self) {
        if let Some(server) = &mut self.server {
            server.wants = true;
        }
    }
}

impl FileView {
    /// The color drawn at `(x, y)`: its line, and whether it is its swatch.
    pub fn color_at(
        &self,
        [x, y]: [f32; 2],
        top: f32,
        tab: usize,
    ) -> Option<(usize, ColorSpan, bool)> {
        let l = self.layout;
        if !self.shows_swatches() || !l.body.contains(x, y) || x < l.text.x || l.char_w <= 0.0 {
            return None;
        }
        let line = self.cursor_pos_at(x, y, top, tab)?.line;
        let row = ((y - l.body.y) / l.line_h + top).floor().max(0.0) as usize;
        let col = ((x - l.text.x + self.scroll_x) / l.char_w).floor() as usize;
        let text = self.line_str(line);
        self.colors_on(line).into_iter().find_map(|color| {
            let from = column_of_byte_tab(text, color.start as usize, tab);
            let to = column_of_byte_tab(text, color.end as usize, tab);
            let (first_row, first) = self.place_of(line, from);
            if row == first_row && (first.saturating_sub(swatches::COLUMNS)..first).contains(&col) {
                return Some((line, color, true));
            }
            let (last_row, last) = self.place_of(line, to.saturating_sub(1));
            let is_in = (first_row..=last_row).contains(&row)
                && (row > first_row || col >= first)
                && (row < last_row || col <= last);
            is_in.then_some((line, color, false))
        })
    }

    /// Opens the palette of `color`, or what a variable is.
    pub fn open_color(&mut self, line: usize, color: ColorSpan, by_keyboard: bool) {
        let Some(buf) = &self.buffer else {
            return;
        };
        let (start, end) = (color.start as usize, color.end as usize);
        let Some(original) = buf.line(line).get(start..end) else {
            return;
        };
        let variable = (color.format == ColorFormat::Variable)
            .then(|| self.definition_of(original, line))
            .flatten();
        let [r, g, b, alpha] = color.rgba;
        let byte = |c: f32| (c * 255.0).round() as u8;
        let written = Written::read(original, color.format);
        self.color_popup = Some(ColorPopup {
            line,
            start,
            end,
            version: buf.version,
            original: original.to_owned(),
            first: color.rgba,
            hsv: rgb_to_hsv(Rgb(byte(r), byte(g), byte(b))),
            alpha,
            is_moved: false,
            notation: written.notation,
            written,
            css: self.reads_css(line, start),
            is_edited: false,
            server: (color.format == ColorFormat::Server).then(ServerSide::default),
            variable,
            focus: by_keyboard.then_some(ColorPart::Square),
            drag: None,
            was_near: !by_keyboard,
            rect: Rect::default(),
            anchor: Rect::default(),
            tracks: [Rect::default(); 3],
        });
        self.lsp_hover = None;
        self.completion = None;
    }

    /// The popup, unless the text changed under it.
    pub fn live_color(&mut self) -> Option<&mut ColorPopup> {
        let version = self.buffer.as_ref()?.version;
        self.color_popup.take_if(|popup| popup.version != version);
        self.color_popup.as_mut()
    }

    /// Whether the pointer at `pos` keeps the popup open.
    pub fn color_stays(&mut self, pos: [f32; 2], scale: f32) -> bool {
        self.live_color().is_some_and(|popup| {
            let is_near = popup.is_near(pos, REACH * scale);
            popup.was_near |= is_near;
            // Not drawn yet: there is nowhere to be near.
            is_near || !popup.was_near || popup.drag.is_some() || popup.rect.w == 0.0
        })
    }

    /// A press on `part`. Returns the line it changed.
    pub fn color_press(&mut self, part: ColorPart, pos: [f32; 2]) -> Option<usize> {
        let popup = self.live_color()?;
        popup.focus = None;
        match part {
            ColorPart::Text => self.next_notation(),
            ColorPart::Square | ColorPart::Hue | ColorPart::Alpha => {
                popup.drag = Some(part);
                self.color_drag(pos)
            }
            ColorPart::Definition | ColorPart::Card => None,
        }
    }

    /// The pointer moved with a control pressed.
    pub fn color_drag(&mut self, [x, y]: [f32; 2]) -> Option<usize> {
        let popup = self.live_color()?;
        let part = popup.drag?;
        let track = popup.tracks[match part {
            ColorPart::Square => 0,
            ColorPart::Hue => 1,
            _ => 2,
        }];
        let at = |v: f32, from: f32, len: f32| (v - from) / len.max(1.0);
        popup.put(part, at(x, track.x, track.w), at(y, track.y, track.h));
        self.write_color()
    }

    /// An arrow key on the control with the keyboard; `step` is 1 or 10.
    pub fn color_arrow(&mut self, dx: i8, dy: i8, step: f32) -> Option<usize> {
        let popup = self.live_color()?;
        let part = *popup.focus.get_or_insert(ColorPart::Square);
        let by = |d: i8| f32::from(d) * step / 100.0;
        match part {
            ColorPart::Text => return self.next_notation(),
            ColorPart::Square => {
                let [_, s, v] = popup.hsv;
                popup.put(part, s + by(dx), 1.0 - v + by(dy));
            }
            ColorPart::Hue => {
                let degrees = popup.hsv[0] + f32::from(dx - dy) * step;
                popup.put(part, degrees.clamp(0.0, 359.0) / 360.0, 0.0);
            }
            _ => popup.put(part, popup.alpha + by(dx - dy), 0.0),
        }
        self.write_color()
    }

    /// `Tab` and `Shift+Tab`.
    pub fn color_focus(&mut self, back: bool) {
        const ORDER: [ColorPart; 4] = [
            ColorPart::Square,
            ColorPart::Hue,
            ColorPart::Alpha,
            ColorPart::Text,
        ];
        if let Some(popup) = self.live_color() {
            let at = ORDER.iter().position(|&part| Some(part) == popup.focus);
            let to = match (at, back) {
                (None, _) => 0,
                (Some(i), false) => (i + 1) % ORDER.len(),
                (Some(i), true) => (i + ORDER.len() - 1) % ORDER.len(),
            };
            popup.focus = Some(ORDER[to]);
        }
    }

    fn next_notation(&mut self) -> Option<usize> {
        let popup = self.live_color()?;
        if let Some(server) = &mut popup.server {
            server.index += 1;
            server.wants = true;
        } else {
            popup.notation = popup.notation.next(popup.css);
        }
        self.write_color()
    }

    /// Closes the popup and takes its change back. Returns the changed line.
    pub fn cancel_color(&mut self) -> Option<usize> {
        self.live_color()?;
        let popup = self.color_popup.take()?;
        popup
            .is_edited
            .then(|| self.buffer.as_mut()?.undo())
            .flatten()
    }

    /// Where the variable of the popup is, and the line that defines it.
    pub fn color_definition(&mut self) -> Option<(CursorPos, usize)> {
        let popup = self.live_color()?;
        let at = CursorPos::new(popup.line, popup.start);
        Some((at, popup.variable.as_ref()?.1))
    }

    /// Writes the color of the popup in the text; the server's colors wait for
    /// its answer.
    fn write_color(&mut self) -> Option<usize> {
        let popup = self.live_color()?;
        if popup.server.is_some() || popup.variable.is_some() {
            return None;
        }
        let text = popup.text();
        self.replace_color(&text)
    }

    /// Everything the popup does is one undo step: the last change goes away
    /// before the next one.
    fn replace_color(&mut self, text: &str) -> Option<usize> {
        let (popup, buf) = (self.color_popup.as_mut()?, self.buffer.as_mut()?);
        let line = popup.line;
        if buf.line(line).get(popup.start..popup.end) == Some(text) {
            return None;
        }
        if std::mem::take(&mut popup.is_edited) {
            buf.undo();
        }
        if text != popup.original {
            let at = |col| CursorPos::new(line, col);
            let end = popup.start + popup.original.len();
            buf.replace_elsewhere(at(popup.start), at(end), text);
            popup.is_edited = true;
        }
        popup.end = popup.start + text.len();
        popup.version = buf.version;
        Some(line)
    }

    /// What to ask the server to write the color of the popup.
    pub fn take_color_ask(&mut self) -> Option<(LspRange, [f32; 4])> {
        let popup = self.live_color()?;
        let color = popup.color();
        let (line, start, end) = (popup.line, popup.start, popup.end);
        let server = popup.server.as_mut()?;
        if server.is_asking || !std::mem::take(&mut server.wants) {
            return None;
        }
        server.is_asking = true;
        let text = self.line_str(line);
        let at = |col| LspPosition {
            line: line as u32,
            character: byte_col_to_utf16(text, col),
        };
        let range = LspRange {
            start: at(start),
            end: at(end),
        };
        Some((range, color))
    }

    /// The texts of the server for the color of the popup.
    pub fn set_color_texts(&mut self, texts: Vec<String>) -> Option<usize> {
        let server = self.live_color()?.server.as_mut()?;
        server.is_asking = false;
        server.texts = texts;
        let text = server
            .texts
            .get(server.index % server.texts.len().max(1))?
            .clone();
        self.replace_color(&text)
    }
}

/// The height of the square: in a low pane it gives way, so that the bars and
/// the text under it are always in reach.
fn square_height(usual: f32, room: f32) -> f32 {
    room.floor().clamp(usual * 0.25, usual)
}

/// Draws the popup of the view, if it has one.
pub(super) fn render(
    p: &mut Painter,
    view: &mut FileView,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    if view.live_color().is_none() {
        return;
    }
    let Some(mut popup) = view.color_popup.take() else {
        return;
    };
    let tab = usize::from(params.tab_size.clamp(1, 8));
    let (line_h, char_w) = (view.layout.line_h.max(1.0), view.layout.char_w.max(1.0));
    let text = view.line_str(popup.line);
    let current = text.get(popup.start..popup.end).unwrap_or("").to_owned();
    let from = column_of_byte_tab(text, popup.start, tab);
    let width = column_of_byte_tab(text, popup.end, tab).saturating_sub(from);
    let (row, col) = view.place_of(popup.line, from);
    let x = view.layout.text.x + col as f32 * char_w - view.scroll_x;
    let y = body.y + (row as f32 - params.top.max(0.0)) * line_h;
    let mark = swatches::COLUMNS as f32 * char_w;
    popup.anchor = Rect::new(x - mark, y, mark + width as f32 * char_w, line_h);

    let pad = p.s(SPACE[3]);
    let gap = p.s(SPACE[2]);
    let row_h = p.s(metric_row_compact_h());
    let bar_h = p.s(12.0);
    let rest_h = bar_h * 2.0 + row_h + gap * 3.0 + pad * 2.0;
    let square_h = square_height(p.s(120.0), body.h - rest_h);
    let definition = popup.variable.as_ref().map(|(value, line)| {
        let value = p.styled(value, MONO, None);
        let link = p.styled(&format!("Defined at line {}", line + 1), CAPTION, None);
        (value, link)
    });
    let (w, h) = match &definition {
        Some((value, link)) => {
            let text_w = (row_h + value.width).max(link.width);
            (text_w.min(p.s(360.0)) + pad * 2.0, row_h * 2.0 + pad * 2.0)
        }
        None => (p.s(228.0), square_h + rest_h),
    };
    let space = p.s(SPACE[1]);
    let top = if y + line_h + space + h <= body.bottom() {
        y + line_h + space
    } else if y - space - h >= body.y {
        y - space - h
    } else {
        (body.bottom() - h).max(body.y)
    };
    let left = (x - mark).clamp(
        body.x + space,
        (body.right() - w - space).max(body.x + space),
    );
    let rect = Rect::new(left.floor(), top.floor(), w.ceil(), h.ceil());
    popup.rect = rect;
    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(radius_md()), body);
    let clip = rect.intersect(body);
    let mut hit = |part: ColorPart, rect: Rect, cursor: CursorIcon| {
        hits.push(HitRegion {
            id: WidgetId::EditorColor(part),
            rect: rect.intersect(body),
            cursor,
            tooltip: None,
            enabled: true,
        });
    };
    hit(ColorPart::Card, rect, CursorIcon::Default);

    let inner = Rect::new(rect.x + pad, rect.y + pad, rect.w - pad * 2.0, 0.0);
    let t = *p.tokens();
    if let Some((value, link)) = definition {
        let side = p.s(14.0);
        let chip = Rect::new(inner.x, inner.y + (row_h - side) * 0.5, side, side);
        draw_chip(p, chip, popup.first, clip);
        let fg = p.fg(0.95);
        p.emit_centered_y(&value, inner.x + row_h, inner.y, row_h, fg, clip);
        let row = Rect::new(inner.x, inner.y + row_h, link.width, row_h);
        let is_hovered = ui.hovered == Some(WidgetId::EditorColor(ColorPart::Definition));
        let accent = rgba(t.accent, if is_hovered { 1.0 } else { 0.85 });
        p.emit_centered_y(&link, row.x, row.y, row_h, accent, clip);
        hit(ColorPart::Definition, row, CursorIcon::Pointer);
        view.color_popup = Some(popup);
        return;
    }

    let [hue, sat, val] = popup.hsv;
    let color = popup.color();
    let square = Rect::new(inner.x, inner.y, inner.w, square_h);
    let hue_bar = Rect::new(inner.x, square.bottom() + gap, inner.w, bar_h);
    let alpha_bar = Rect::new(inner.x, hue_bar.bottom() + gap, inner.w, bar_h);
    popup.tracks = [square, hue_bar, alpha_bar];

    let cell = p.s(4.0).max(2.0);
    let steps = |len: f32| (len / cell).ceil().max(1.0) as usize;
    let (cols, rows) = (steps(square.w), steps(square.h));
    for r in 0..rows {
        for c in 0..cols {
            let (cx, cy) = (c as f32 * cell, r as f32 * cell);
            let s = c as f32 / (cols - 1).max(1) as f32;
            let v = 1.0 - r as f32 / (rows - 1).max(1) as f32;
            let at = Rect::new(
                square.x + cx,
                square.y + cy,
                cell.min(square.w - cx),
                cell.min(square.h - cy),
            );
            p.rect(at, rgba(hsv_to_rgb([hue, s, v]), 1.0), None, 0.0, clip);
        }
    }
    checkers(p, alpha_bar, 0.0, clip);
    let solid = [color[0], color[1], color[2]];
    let count = steps(inner.w);
    for c in 0..count {
        let cx = c as f32 * cell;
        let (w, part) = (cell.min(inner.w - cx), c as f32 / (count - 1).max(1) as f32);
        let at = |bar: Rect| Rect::new(bar.x + cx, bar.y, w, bar.h);
        let shade = rgba(hsv_to_rgb([part * 359.0, 1.0, 1.0]), 1.0);
        p.rect(at(hue_bar), shade, None, 0.0, clip);
        let faded = [solid[0], solid[1], solid[2], part];
        p.rect(at(alpha_bar), faded, None, 0.0, clip);
    }
    let knob = p.s(12.0);
    let mut draw_knob = |x: f32, y: f32, fill: [f32; 4]| {
        for (grow, edge) in [(p.s(1.0), [0.0, 0.0, 0.0, 0.6]), (0.0, [1.0; 4])] {
            let side = knob + grow * 2.0;
            let at = Rect::new(x - side * 0.5, y - side * 0.5, side, side);
            p.rect(at, fill, Some(edge), side * 0.5, clip);
        }
    };
    let opaque = [solid[0], solid[1], solid[2], 1.0];
    draw_knob(
        square.x + sat * square.w,
        square.y + (1.0 - val) * square.h,
        opaque,
    );
    let pure = rgba(hsv_to_rgb([hue, 1.0, 1.0]), 1.0);
    draw_knob(
        hue_bar.x + hue / 360.0 * hue_bar.w,
        hue_bar.y + bar_h * 0.5,
        pure,
    );
    draw_knob(
        alpha_bar.x + popup.alpha * alpha_bar.w,
        alpha_bar.y + bar_h * 0.5,
        opaque,
    );

    // The original beside the new one, and the text.
    let y = alpha_bar.bottom() + gap;
    let chip = Rect::new(
        inner.x,
        y + p.s(SPACE[1]),
        p.s(22.0),
        row_h - p.s(SPACE[1]) * 2.0,
    );
    draw_chip(p, chip, popup.first, clip);
    draw_chip(
        p,
        Rect::new(chip.right(), chip.y, chip.w, chip.h),
        color,
        clip,
    );
    let text_x = chip.right() + chip.w + gap;
    let field = Rect::new(text_x, y, (inner.right() - text_x).max(0.0), row_h);
    let is_hovered = ui.hovered == Some(WidgetId::EditorColor(ColorPart::Text));
    let fill = rgba(t.fill, if is_hovered { 1.0 } else { 0.6 });
    p.rect(field, fill, None, p.s(radius_md()), clip);
    let label = p.styled(&current, CAPTION_MONO, None);
    let fg = p.fg(0.95);
    let field_clip = field.intersect(clip);
    p.emit_centered_y(&label, field.x + gap, field.y, row_h, fg, field_clip);

    let half = knob * 0.5;
    let grab = |r: Rect| Rect::new(r.x - half, r.y - gap * 0.5, r.w + knob, r.h + gap);
    hit(ColorPart::Square, square, CursorIcon::Crosshair);
    hit(ColorPart::Hue, grab(hue_bar), CursorIcon::Pointer);
    hit(ColorPart::Alpha, grab(alpha_bar), CursorIcon::Pointer);
    hit(ColorPart::Text, field, CursorIcon::Pointer);
    if let Some(focus) = popup.focus {
        let (at, radius) = match focus {
            ColorPart::Square => (square, 0.0),
            ColorPart::Hue => (hue_bar, 0.0),
            ColorPart::Alpha => (alpha_bar, 0.0),
            _ => (field, p.s(radius_md())),
        };
        focus_ring(p, at, radius, clip);
    }
    view.color_popup = Some(popup);
}

fn draw_chip(p: &mut Painter, rect: Rect, color: [f32; 4], clip: Rect) {
    checkers(p, rect, color[3], clip);
    let edge = rgba(p.theme.foreground, 0.45);
    p.rect(rect, color, Some(edge), 0.0, clip);
}

#[cfg(test)]
mod tests {
    use super::super::swatches::tests::view;
    use super::*;

    fn open(file: &str, text: &str, line: usize) -> FileView {
        let mut v = view(file, text);
        let color = v.colors_on(line)[0];
        v.open_color(line, color, true);
        v
    }

    fn line(v: &FileView, i: usize) -> &str {
        v.buffer.as_ref().unwrap().line(i)
    }

    #[test]
    fn a_low_pane_makes_the_square_lower() {
        assert_eq!(square_height(120.0, 400.0), 120.0);
        assert_eq!(square_height(240.0, 130.5), 130.0);
        assert_eq!(square_height(240.0, -20.0), 60.0);
    }

    #[test]
    fn a_whole_visit_is_one_undo_step() {
        let mut v = open("a.css", "b {}\na { color: #fff; }", 1);
        assert_eq!(v.color_arrow(0, 1, 10.0), Some(1));
        assert_eq!(line(&v, 1), "a { color: #e6e6e6; }");
        for _ in 0..3 {
            v.color_arrow(0, 1, 10.0);
        }
        assert_eq!(line(&v, 1), "a { color: #999; }");
        let buf = v.buffer.as_mut().unwrap();
        assert_eq!(buf.cursor, CursorPos::new(0, 0), "the cursor stays");
        buf.undo();
        assert_eq!(line(&v, 1), "a { color: #fff; }");
        assert!(!v.buffer.as_ref().unwrap().is_dirty());
        assert!(v.live_color().is_none(), "the text changed under it");
    }

    #[test]
    fn escape_takes_it_back_and_a_cursor_after_it_moves() {
        let mut v = open("a.css", "a { color: #fff; }", 0);
        let end = CursorPos::new(0, 18);
        v.buffer.as_mut().unwrap().set_cursor(end, false);
        v.color_focus(false);
        v.color_focus(false);
        v.color_arrow(-1, 0, 10.0);
        assert_eq!(line(&v, 0), "a { color: #ffffffe6; }");
        assert_eq!(v.buffer.as_ref().unwrap().cursor.byte_col, 23);
        assert_eq!(v.cancel_color(), Some(0));
        assert_eq!(line(&v, 0), "a { color: #fff; }");
        assert_eq!(v.buffer.as_ref().unwrap().cursor, end);
        assert!(v.color_popup.is_none());
        assert_eq!(v.cancel_color(), None);
    }

    #[test]
    fn the_text_goes_through_the_formats_and_back() {
        let formats = |file: &str, text: &str| {
            let mut v = open(file, text, 0);
            v.color_focus(true);
            let mut seen = Vec::new();
            for _ in 0..4 {
                v.color_arrow(1, 0, 1.0);
                let popup = v.color_popup.as_ref().unwrap();
                seen.push(line(&v, 0)[popup.start..popup.end].to_owned());
            }
            seen
        };
        assert_eq!(
            formats("a.css", "a { color: #F00 }"),
            [
                "rgb(255, 0, 0)",
                "hsl(0, 100%, 50%)",
                "oklch(62.8% 0.2577 29.2)",
                "#F00"
            ]
        );
        assert_eq!(formats("a.ts", "const a = '#F00'")[2], "#F00");
        for text in ["<p style=\"color: #F00\">", "<p style={{ color: '#F00' }}>"] {
            assert!(formats("a.tsx", text)[2].starts_with("oklch("), "{text}");
        }
    }

    #[test]
    fn out_of_srgb_only_changes_when_it_is_edited() {
        let text = "a { color: color(display-p3 0 1 0); }";
        let mut v = open("a.css", text, 0);
        assert_eq!(v.write_color(), None);
        assert_eq!(line(&v, 0), text);
        v.color_arrow(-1, 0, 10.0);
        assert!(line(&v, 0).starts_with("a { color: oklch("));
    }

    #[test]
    fn a_variable_shows_its_definition() {
        let mut v = view("a.css", ":root {\n --a: #f00;\n}\na { color: var(--a) }");
        let lines: Vec<String> = (0..4).map(|i| v.line_str(i).to_owned()).collect();
        let lines = lines.iter().map(String::as_str);
        let vars = crate::files::colors::CssVariables::read(lines);
        v.set_css_variables(&std::sync::Arc::new(vars));
        let color = v.colors_on(3)[0];
        v.open_color(3, color, false);
        assert_eq!(v.color_definition(), Some((CursorPos::new(3, 11), 1)));
        let value = v.color_popup.as_ref().unwrap().variable.clone();
        assert_eq!(value.unwrap().0, "#f00");
        assert_eq!(v.color_arrow(1, 0, 1.0), None, "nothing to edit");
    }

    #[test]
    fn a_server_color_is_written_by_the_server() {
        let mut v = view("a.css", "a { @apply bg-x }");
        let at = |character| LspPosition { line: 0, character };
        let range = LspRange {
            start: at(11),
            end: at(15),
        };
        v.set_server_colors(&[(range, [1.0, 0.0, 0.0, 1.0])]);
        let color = v.colors_on(0)[0];
        v.open_color(0, color, true);
        assert!(v.take_color_ask().is_none(), "nothing changed");
        assert_eq!(v.color_arrow(0, 1, 10.0), None);
        let (asked, rgba) = v.take_color_ask().expect("asked");
        assert_eq!((asked, rgba[0]), (range, 230.0 / 255.0));
        v.color_arrow(0, 1, 10.0);
        assert!(v.take_color_ask().is_none(), "one at a time");
        assert_eq!(v.set_color_texts(vec!["bg-[#e60000]".into()]), Some(0));
        assert_eq!(line(&v, 0), "a { @apply bg-[#e60000] }");
        let (asked, _) = v.take_color_ask().expect("the newer color");
        assert_eq!(asked.end, at(23));
        assert_eq!(v.set_color_texts(Vec::new()), None);
    }

    #[test]
    fn the_pointer_going_away_closes_it() {
        let mut v = open("a.css", "a { color: #fff }", 0);
        let popup = v.color_popup.as_mut().unwrap();
        popup.rect = Rect::new(100.0, 100.0, 50.0, 50.0);
        popup.anchor = Rect::new(100.0, 80.0, 30.0, 16.0);
        assert!(v.color_stays([500.0, 500.0], 1.0), "opened by the keyboard");
        assert!(v.color_stays([110.0, 98.0], 1.0));
        assert!(!v.color_stays([500.0, 500.0], 1.0));
        v.color_popup.as_mut().unwrap().drag = Some(ColorPart::Hue);
        assert!(v.color_stays([500.0, 500.0], 1.0), "while dragging");
    }
}
