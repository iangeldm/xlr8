//! A generic level 3 confirmation dialog (SPEC 17): title, message, an
//! optional warning line, an optional `Don't ask again` box and up to four
//! buttons, the first one the default (`Enter`) drawn rightmost. The
//! Source Control panel uses it for discards and later for the other
//! questions of the spec (smart commit, checkout, force push…).

use winit::window::CursorIcon;

use super::design::{
    BODY, Elevation, ICON_SM, LABEL, MIN_DIALOG_W, SPACE, TITLE, metric_control_h, radius_lg,
    radius_sm,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::{self, ButtonKind, Painter};

/// Id of the `Don't ask again` box in [`WidgetId::ConfirmButton`].
pub const DONT_ASK: u8 = 254;
/// Id of the dialog's surface (clicks on it do nothing).
pub const SURFACE: u8 = u8::MAX;

const DIALOG_W: f32 = 440.0;

/// One button: its label and style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogButton {
    pub label: String,
    pub kind: ButtonKind,
}

impl DialogButton {
    pub fn new(label: impl Into<String>, kind: ButtonKind) -> Self {
        Self {
            label: label.into(),
            kind,
        }
    }
}

/// The dialog's content and state; `purpose` says what answering does.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmDialog<T> {
    pub title: String,
    /// Its lines, each on its own in the dialog.
    pub message: Option<String>,
    /// A line in the warning color under the message.
    pub warning: Option<String>,
    /// `buttons[0]` is the default (`Enter`), drawn rightmost.
    pub buttons: Vec<DialogButton>,
    /// The button `Esc` presses.
    pub cancel: u8,
    /// `Some`: the box is shown, with its state.
    pub dont_ask: Option<bool>,
    pub purpose: T,
}

impl<T> ConfirmDialog<T> {
    /// Toggles `Don't ask again` (when shown).
    pub fn toggle_dont_ask(&mut self) {
        if let Some(v) = &mut self.dont_ask {
            *v = !*v;
        }
    }

    pub fn dont_ask(&self) -> bool {
        self.dont_ask == Some(true)
    }
}

/// Draws `dialog` centered in `viewport` over a scrim.
pub fn render<T>(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    viewport: Rect,
    dialog: &ConfirmDialog<T>,
) {
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Overlay);
    if let Some(scrim) = style.scrim {
        p.rect(viewport, scrim, None, 0.0, viewport);
    }
    let pad = p.s(SPACE[6]);
    let w = p
        .s(DIALOG_W)
        .min((viewport.w - p.s(SPACE[7])).max(p.s(MIN_DIALOG_W)));
    let inner_w = (w - pad * 2.0).max(0.0);
    let title = p.styled(&dialog.title, TITLE, Some(inner_w));
    let message: Vec<_> = dialog
        .message
        .iter()
        .flat_map(|m| m.lines())
        .map(|line| p.styled(line, BODY, Some(inner_w)))
        .collect();
    let message_h: f32 = message.iter().map(|m| m.height).sum();
    let warning = dialog
        .warning
        .as_ref()
        .map(|m| p.styled(m, BODY, Some(inner_w)));
    let check_h = if dialog.dont_ask.is_some() {
        p.s(metric_control_h())
    } else {
        0.0
    };
    let buttons_h = p.s(metric_control_h());
    let gap = p.s(SPACE[4]);
    let h = pad * 2.0
        + title.height
        + if message.is_empty() {
            0.0
        } else {
            gap + message_h
        }
        + warning.as_ref().map_or(0.0, |m| gap + m.height)
        + if check_h > 0.0 { gap + check_h } else { 0.0 }
        + gap
        + buttons_h;
    let modal = Rect::new(
        (viewport.x + (viewport.w - w) * 0.5).round(),
        (viewport.y + (viewport.h - h) * 0.5).round(),
        w,
        h,
    );
    // Clicks on the dialog's surface do nothing.
    hits.push(HitRegion {
        id: WidgetId::ConfirmButton(SURFACE),
        rect: modal,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });
    p.surface(modal, &style, p.s(radius_lg()), viewport);

    let x = modal.x + pad;
    let mut y = modal.y + pad;
    let fg = p.fg(1.0);
    p.emit(&title, x, y, fg, modal);
    y += title.height;
    if !message.is_empty() {
        y += gap;
    }
    for line in &message {
        p.emit(line, x, y, rgba(t.text_muted, 1.0), modal);
        y += line.height;
    }
    if let Some(warning) = &warning {
        y += gap;
        p.emit(warning, x, y, rgba(t.warning, 1.0), modal);
        y += warning.height;
    }

    if let Some(checked) = dialog.dont_ask {
        y += gap;
        let box_px = p.s(ICON_SM + 2.0);
        let box_rect = Rect::new(x, y + (check_h - box_px) * 0.5, box_px, box_px);
        let radius = p.s(radius_sm());
        if checked {
            p.rect(box_rect, rgba(t.accent, 1.0), None, radius, modal);
            p.icon(
                Icon::Check,
                box_rect,
                p.s(ICON_SM),
                rgba(t.on_accent, 1.0),
                modal,
            );
        } else {
            p.rect(
                box_rect,
                [0.0; 4],
                Some(rgba(t.text_muted, 1.0)),
                radius,
                modal,
            );
        }
        let label = p.styled("Don't ask again", LABEL, None);
        let label_x = box_rect.right() + p.s(SPACE[3]);
        p.emit_centered_y(&label, label_x, y, check_h, fg, modal);
        hits.push(HitRegion {
            id: WidgetId::ConfirmButton(DONT_ASK),
            rect: Rect::new(x, y, label_x + label.width - x, check_h),
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        y += check_h;
    }
    y += gap;

    // Right to left: the default first.
    let mut right = modal.right() - pad;
    for (i, button) in dialog.buttons.iter().enumerate().take(4) {
        let bw = button_width(p, &button.label);
        right -= bw;
        widgets::button(
            p,
            ui,
            hits,
            right,
            y,
            &button.label,
            None,
            button.kind,
            WidgetId::ConfirmButton(i as u8),
            modal,
        );
        right -= p.s(SPACE[3]);
    }
}

fn button_width(p: &mut Painter, label: &str) -> f32 {
    let shaped = p.styled(label, LABEL, None);
    (shaped.width + p.s(SPACE[4]) * 2.0).ceil()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dont_ask_toggles_only_when_shown() {
        let mut d = ConfirmDialog {
            title: "t".to_owned(),
            message: None,
            warning: None,
            buttons: vec![DialogButton::new("OK", ButtonKind::Primary)],
            cancel: 0,
            dont_ask: None,
            purpose: (),
        };
        d.toggle_dont_ask();
        assert!(!d.dont_ask());
        d.dont_ask = Some(false);
        d.toggle_dont_ask();
        assert!(d.dont_ask());
    }
}
