//! `Close xlr8?` (SPEC 14): the level 3 dialog of `session.confirm_close`,
//! with `Close` (primary), `Cancel` and `Don't ask again`.

use winit::window::CursorIcon;

use super::design::{
    BODY, Elevation, ICON_SM, LABEL, MIN_DIALOG_W, SPACE, TITLE, metric_control_h, radius_lg,
    radius_sm,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::{self, ButtonKind, Painter};
use crate::event::TabId;

/// `Close` (also `Enter`).
pub const CLOSE: u8 = 0;
/// `Cancel` (also `Esc`).
pub const CANCEL: u8 = 1;
/// The `Don't ask again` box (also `Space`).
pub const DONT_ASK: u8 = 2;

const DIALOG_W: f32 = 420.0;

/// What the dialog closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTarget {
    Window,
    Tab(TabId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseDialog {
    pub target: CloseTarget,
    /// Busy tabs (processes stopped with Ctrl+C).
    pub busy: usize,
    pub dont_ask: bool,
}

impl CloseDialog {
    pub fn title(&self) -> &'static str {
        match self.target {
            CloseTarget::Window => "Close xlr8?",
            CloseTarget::Tab(_) => "Close this tab?",
        }
    }

    /// `N processes are running and will be stopped with Ctrl+C.`
    pub fn message(&self) -> Option<String> {
        match self.busy {
            0 => None,
            1 => Some("1 process is running and will be stopped with Ctrl+C.".to_owned()),
            n => Some(format!(
                "{n} processes are running and will be stopped with Ctrl+C."
            )),
        }
    }
}

pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    viewport: Rect,
    dialog: &CloseDialog,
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
    let title = p.styled(dialog.title(), TITLE, Some(inner_w));
    let message = dialog.message().map(|m| p.styled(&m, BODY, Some(inner_w)));
    let check_h = p.s(metric_control_h());
    let buttons_h = p.s(metric_control_h());
    let gap = p.s(SPACE[4]);
    let h = pad * 2.0
        + title.height
        + message.as_ref().map_or(0.0, |m| gap + m.height)
        + gap
        + check_h
        + gap
        + buttons_h;
    let modal = Rect::new(
        (viewport.x + (viewport.w - w) * 0.5).round(),
        (viewport.y + (viewport.h - h) * 0.5).round(),
        w,
        h,
    );
    p.surface(modal, &style, p.s(radius_lg()), viewport);

    let x = modal.x + pad;
    let mut y = modal.y + pad;
    let fg = p.fg(1.0);
    p.emit(&title, x, y, fg, modal);
    y += title.height;
    if let Some(message) = &message {
        y += gap;
        p.emit(message, x, y, rgba(t.text_muted, 1.0), modal);
        y += message.height;
    }

    // `Don't ask again`.
    y += gap;
    let box_px = p.s(ICON_SM + 2.0);
    let box_rect = Rect::new(x, y + (check_h - box_px) * 0.5, box_px, box_px);
    let radius = p.s(radius_sm());
    if dialog.dont_ask {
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
        id: WidgetId::CloseDialogButton(DONT_ASK),
        rect: Rect::new(x, y, label_x + label.width - x, check_h),
        cursor: CursorIcon::Pointer,
        tooltip: None,
        enabled: true,
    });
    y += check_h + gap;

    // `Cancel` and `Close`, right-aligned; `Close` is the primary action.
    let close_w = button_width(p, "Close");
    let cancel_w = button_width(p, "Cancel");
    let right = modal.right() - pad;
    let close_x = right - close_w;
    let cancel_x = close_x - p.s(SPACE[3]) - cancel_w;
    widgets::button(
        p,
        ui,
        hits,
        cancel_x,
        y,
        "Cancel",
        None,
        ButtonKind::Secondary,
        WidgetId::CloseDialogButton(CANCEL),
        modal,
    );
    widgets::button(
        p,
        ui,
        hits,
        close_x,
        y,
        "Close",
        None,
        ButtonKind::Primary,
        WidgetId::CloseDialogButton(CLOSE),
        modal,
    );
    // Clicks on the dialog's surface do nothing.
    hits.insert(
        0,
        HitRegion {
            id: WidgetId::CloseDialogButton(u8::MAX),
            rect: modal,
            cursor: CursorIcon::Default,
            tooltip: None,
            enabled: true,
        },
    );
}

fn button_width(p: &mut Painter, label: &str) -> f32 {
    let shaped = p.styled(label, LABEL, None);
    (shaped.width + p.s(SPACE[4]) * 2.0).ceil()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        let mut d = CloseDialog {
            target: CloseTarget::Window,
            busy: 2,
            dont_ask: false,
        };
        assert_eq!(d.title(), "Close xlr8?");
        assert_eq!(
            d.message().as_deref(),
            Some("2 processes are running and will be stopped with Ctrl+C.")
        );
        d.busy = 0;
        assert_eq!(d.message(), None);
        d.target = CloseTarget::Tab(TabId(3));
        d.busy = 1;
        assert_eq!(d.title(), "Close this tab?");
        assert_eq!(
            d.message().as_deref(),
            Some("1 process is running and will be stopped with Ctrl+C.")
        );
    }
}
