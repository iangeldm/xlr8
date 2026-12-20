//! The modal of the utilities (SPEC 35): an input, a live result and the
//! buttons to copy it or put it in place of the selection. It exists only
//! while it is open: its input and its result are never saved.

use winit::window::CursorIcon;

use super::design::{
    CAPTION, Elevation, ICON_SM, LABEL, MIN_DIALOG_W, PALETTE_W, SPACE, TypeStyle,
    metric_control_h, metric_input_h, radius_lg, radius_md,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::settings::controls::LineEdit;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::UiFont;
use super::widgets::{self, ButtonKind, Painter};
use crate::editor::InputEditor;
use crate::event::TabId;
use crate::utilities::{Output, UtilityKind};

/// Lines of the input and of each result that show.
const INPUT_LINES: usize = 6;
const VALUE_LINES: usize = 6;

/// Where the input came from, for **Replace Selection**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSource {
    pub tab: TabId,
    /// The selection that was taken, to know it did not change.
    pub original: String,
    /// The input editor of a terminal, else the buffer of a file.
    pub input_editor: bool,
}

/// What of the modal has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilityFocus {
    Input,
    Pattern,
}

/// A part of the modal a press can land on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UtilityPart {
    Input,
    Pattern,
    /// The `i`, `m` or `s` option of **Test Regex**.
    Flag(u8),
    /// The copy button of a result row.
    Copy(u8),
    New,
    ReplaceSelection,
}

#[derive(Debug)]
pub struct UtilityState {
    pub kind: UtilityKind,
    pub input: InputEditor,
    /// The expression of **Test Regex**.
    pub pattern: LineEdit,
    /// `i`, `m` and `s`.
    pub flags: [bool; 3],
    pub focus: UtilityFocus,
    /// Answers of an older input are dropped.
    pub generation: u64,
    pub output: Result<Output, String>,
    pub source: Option<SelectionSource>,
    pub modal_rect: Rect,
}

impl UtilityState {
    pub fn new(kind: UtilityKind) -> Self {
        let mut pattern = LineEdit::new("");
        pattern.all_selected = false;
        Self {
            kind,
            input: InputEditor::new(),
            pattern,
            flags: [false; 3],
            focus: UtilityFocus::Input,
            generation: 0,
            output: Ok(Output::default()),
            source: None,
            modal_rect: Rect::default(),
        }
    }

    /// Whether the input is something to type: **Generate UUID** has none.
    pub fn has_input(&self) -> bool {
        self.kind != UtilityKind::Uuid
    }

    pub fn is_regex(&self) -> bool {
        self.kind == UtilityKind::TestRegex
    }

    /// The text **Copy** takes: the first value of the result.
    pub fn copy_text(&self, row: usize) -> Option<String> {
        self.output
            .as_ref()
            .ok()?
            .rows
            .get(row)
            .map(|r| r.value.clone())
    }
}

/// The characters of `text` before byte `at`.
fn chars_before(text: &str, at: usize) -> usize {
    text.get(..at.min(text.len()))
        .map_or(0, |t| t.chars().count())
}

/// Draws the modal; returns its rectangle.
pub fn render(
    p: &mut Painter,
    state: &mut UtilityState,
    ui: &UiState,
    viewport: Rect,
    hits: &mut Vec<HitRegion>,
) -> Rect {
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Overlay);
    if let Some(scrim) = style.scrim {
        p.rect(viewport, scrim, None, 0.0, viewport);
    }
    let margin = p.s(SPACE[7]);
    let pad = p.s(SPACE[5]);
    let gap = p.s(SPACE[3]);
    let modal_w = p
        .s(PALETTE_W)
        .min((viewport.w - margin).max(p.s(MIN_DIALOG_W)));
    let width = modal_w - pad * 2.0;
    let mono = TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let line_h = p.s(CAPTION.line() + 2.0);
    let char_w = p.styled("0", mono, None).width.max(1.0);
    let title_h = p.s(metric_input_h() + SPACE[3]);
    let field_h = p.s(metric_control_h());
    let label_h = p.s(CAPTION.line() + SPACE[1]);

    // The rows of the result, each cut to what shows.
    let mut rows: Vec<(&str, Vec<String>)> = Vec::new();
    let error = match &state.output {
        Ok(out) => {
            for row in &out.rows {
                let mut lines = Vec::new();
                for line in row.value.lines().take(VALUE_LINES) {
                    let wrapped = wrap(line, (width / char_w) as usize - 4);
                    lines.extend(wrapped);
                }
                if lines.is_empty() {
                    lines.push(String::new());
                }
                lines.truncate(VALUE_LINES);
                rows.push((row.label, lines));
            }
            None
        }
        Err(message) => Some(message.clone()),
    };
    let rows_h: f32 = rows
        .iter()
        .map(|(_, lines)| label_h + lines.len() as f32 * line_h + gap)
        .sum();
    let error_h = if error.is_some() { label_h + gap } else { 0.0 };
    let pattern_h = if state.is_regex() {
        label_h + field_h + gap
    } else {
        0.0
    };
    let input_lines = state.input.line_count().clamp(1, INPUT_LINES);
    let input_h = if state.has_input() {
        label_h + input_lines as f32 * line_h + p.s(SPACE[3]) + gap
    } else {
        0.0
    };
    let foot_h = field_h + gap;
    let modal_h = (title_h + pattern_h + input_h + rows_h + error_h + foot_h + pad)
        .min((viewport.h - margin).max(p.s(MIN_DIALOG_W)));
    let modal = Rect::new(
        (viewport.x + (viewport.w - modal_w) * 0.5).round(),
        (viewport.y + (viewport.h - modal_h) * 0.3)
            .max(viewport.y)
            .round(),
        modal_w,
        modal_h,
    );
    state.modal_rect = modal;
    let radius = p.s(radius_lg());
    p.surface(modal, &style, radius, viewport);
    let title = p.styled(state.kind.title(), LABEL, Some(width));
    p.emit_centered_y(&title, modal.x + pad, modal.y, title_h, p.fg(1.0), modal);
    let mut y = modal.y + title_h;
    let x = modal.x + pad;
    let muted = rgba(t.text_muted, 1.0);

    if state.is_regex() {
        let label = p.styled("Pattern", CAPTION, Some(width));
        p.emit(&label, x, y, muted, modal);
        let chips = 3.0 * field_h + gap * 2.0;
        let rect = Rect::new(x, y + label_h, (width - chips - gap).max(0.0), field_h);
        let focused = state.focus == UtilityFocus::Pattern;
        widgets::field_box(p, rect, focused, state.output.is_err(), modal);
        let view = focused.then(|| state.pattern.view());
        widgets::field_text(
            p,
            rect,
            &state.pattern.text,
            view,
            "Regex",
            UiFont::Mono,
            modal,
        );
        hits.push(HitRegion {
            id: WidgetId::Utility(UtilityPart::Pattern),
            rect,
            cursor: CursorIcon::Text,
            tooltip: None,
            enabled: true,
        });
        for (i, name) in ["i", "m", "s"].into_iter().enumerate() {
            let chip = Rect::new(
                rect.right() + gap + i as f32 * (field_h + gap),
                rect.y,
                field_h,
                field_h,
            );
            let on = state.flags[i];
            let id = WidgetId::Utility(UtilityPart::Flag(i as u8));
            if on {
                p.rect(
                    chip,
                    rgba(t.accent_soft, 1.0),
                    None,
                    p.s(radius_md()),
                    modal,
                );
            } else if let Some(tint) = widgets::Interaction::of(ui, id).tint(&t) {
                p.rect(chip, tint, None, p.s(radius_md()), modal);
            }
            let shaped = p.styled(name, CAPTION, None);
            let color = widgets::state_color(p, ui.hovered == Some(id), on);
            p.emit_centered_y(
                &shaped,
                chip.x + ((chip.w - shaped.width) * 0.5).floor(),
                chip.y,
                chip.h,
                color,
                modal,
            );
            hits.push(HitRegion {
                id,
                rect: chip,
                cursor: CursorIcon::Pointer,
                tooltip: Some(["Ignore case", "Multi line", "Dot matches new line"][i].to_owned()),
                enabled: true,
            });
        }
        y += pattern_h;
    }

    if state.has_input() {
        let label = p.styled("Input", CAPTION, Some(width));
        p.emit(&label, x, y, muted, modal);
        let box_h = input_lines as f32 * line_h + p.s(SPACE[3]);
        let rect = Rect::new(x, y + label_h, width, box_h);
        let focused = state.focus == UtilityFocus::Input;
        widgets::field_box(p, rect, focused, false, modal);
        let inner = Rect::new(
            rect.x + p.s(SPACE[3]),
            rect.y + p.s(SPACE[2]),
            rect.w - p.s(SPACE[3]) * 2.0,
            box_h,
        );
        let clip = rect.intersect(modal);
        let (cursor_line, cursor_col) = state.input.cursor_line_col();
        let first = cursor_line.saturating_sub(input_lines - 1);
        let text = state.input.text().to_owned();
        let highlights = state
            .output
            .as_ref()
            .map(|o| o.highlights.clone())
            .unwrap_or_default();
        let mut offset = 0;
        for (n, line) in text.split('\n').enumerate() {
            let line_start = offset;
            offset += line.len() + 1;
            if n < first || n >= first + input_lines {
                continue;
            }
            let ly = inner.y + (n - first) as f32 * line_h;
            for range in &highlights {
                let (a, b) = (
                    range.start.max(line_start),
                    range.end.min(line_start + line.len()),
                );
                if a < b {
                    let from = chars_before(line, a - line_start) as f32 * char_w;
                    let to = chars_before(line, b - line_start) as f32 * char_w;
                    p.rect(
                        Rect::new(inner.x + from, ly, to - from, line_h),
                        rgba(t.warning, 0.3),
                        None,
                        0.0,
                        clip,
                    );
                }
            }
            let shaped = p.styled(line, mono, None);
            p.emit_centered_y(&shaped, inner.x, ly, line_h, p.fg(1.0), clip);
            if focused && n == cursor_line {
                let cx = inner.x + chars_before(line, cursor_col) as f32 * char_w;
                p.rect(
                    Rect::new(cx, ly, p.hairline().max(1.0), line_h),
                    rgba(p.theme.cursor, 1.0),
                    None,
                    0.0,
                    clip,
                );
            }
        }
        hits.push(HitRegion {
            id: WidgetId::Utility(UtilityPart::Input),
            rect,
            cursor: CursorIcon::Text,
            tooltip: None,
            enabled: true,
        });
        y += input_h;
    }

    if let Some(message) = &error {
        let shaped = p.styled(message, CAPTION, Some(width));
        p.emit(&shaped, x, y, rgba(t.error, 1.0), modal);
        y += error_h;
    }
    for (i, (label, lines)) in rows.iter().enumerate() {
        let name = p.styled(label, CAPTION, Some(width));
        p.emit(&name, x, y, muted, modal);
        let copy = Rect::new(modal.right() - pad - label_h, y, label_h, label_h);
        widgets::bar_button(
            p,
            ui,
            hits,
            copy,
            Icon::Copy,
            p.s(ICON_SM),
            WidgetId::Utility(UtilityPart::Copy(i as u8)),
            false,
            Some("Copy".to_owned()),
            modal,
        );
        y += label_h;
        for line in lines {
            let shaped = p.styled(line, mono, Some(width));
            p.emit_centered_y(&shaped, x, y, line_h, p.fg(0.95), modal);
            y += line_h;
        }
        y += gap;
    }

    // Buttons and the keys.
    let mut bx = x;
    if state.kind == UtilityKind::Uuid {
        let r = widgets::button(
            p,
            ui,
            hits,
            bx,
            y,
            "New",
            Some(Icon::Refresh),
            ButtonKind::Secondary,
            WidgetId::Utility(UtilityPart::New),
            modal,
        );
        bx = r.right() + gap;
    }
    if state.source.is_some() {
        let r = widgets::button(
            p,
            ui,
            hits,
            bx,
            y,
            "Replace Selection",
            None,
            ButtonKind::Primary,
            WidgetId::Utility(UtilityPart::ReplaceSelection),
            modal,
        );
        bx = r.right() + gap;
    }
    let hint = p.styled(
        "Ctrl+Enter: copy  \u{b7}  Esc: close",
        CAPTION,
        Some((modal.right() - pad - bx).max(8.0)),
    );
    p.emit_centered_y(&hint, bx, y, field_h, muted, modal);
    modal
}

/// `text` cut into lines of at most `width` characters.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars.chunks(width).map(|c| c.iter().collect()).collect()
}
