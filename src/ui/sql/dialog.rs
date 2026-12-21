//! The masked password dialog (SPEC 37). The typed text is wiped with it.

use winit::window::CursorIcon;

use crate::ui::design::{BODY_MEDIUM, CAPTION, SPACE, metric_control_h, radius_lg};
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::controls::LineEdit;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::{SqlWidget, region};

/// Who waits for the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waiting {
    /// A window's run: all statements, or the one at the cursor.
    Run { window: u64, all: bool },
    /// The schema tree, on the level it was loading.
    Schema {
        connection: String,
        path: crate::sql::engine::SchemaPath,
    },
}

#[derive(Debug)]
pub struct PasswordDialog {
    pub title: String,
    pub connection: String,
    pub waiting: Waiting,
    pub edit: LineEdit,
}

impl PasswordDialog {
    pub fn new(title: String, connection: String, waiting: Waiting) -> Self {
        Self {
            title,
            connection,
            waiting,
            edit: LineEdit::new(""),
        }
    }
}

impl Drop for PasswordDialog {
    fn drop(&mut self) {
        // Zeroes the buffer before the allocation is freed.
        let bytes = std::mem::take(&mut self.edit.text).into_bytes();
        drop(crate::sql::secret::SecretBytes::new(bytes));
    }
}

/// Centered over `window`.
pub fn draw(
    p: &mut Painter,
    dialog: &PasswordDialog,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    window: Rect,
) {
    let t = *p.tokens();
    let pad = p.s(SPACE[5]);
    let gap = p.s(SPACE[3]);
    let control = p.s(metric_control_h());
    let w = p.s(360.0).min(window.w - pad * 2.0);
    let title = p.styled(&dialog.title, BODY_MEDIUM, Some(w - pad * 2.0));
    let hint = p.styled(
        "It is kept in memory only while the connection is in use.",
        CAPTION,
        Some(w - pad * 2.0),
    );
    let h = pad * 2.0 + title.height + hint.height + control * 2.0 + gap * 3.0;
    let card = Rect::new(
        window.x + ((window.w - w) * 0.5).floor(),
        window.y + ((window.h - h) * 0.4).floor(),
        w,
        h,
    );
    p.out.finish_layer();
    p.rect(
        window,
        rgba(crate::ui::design::BLACK, 0.35),
        None,
        0.0,
        window,
    );
    let radius = p.s(radius_lg());
    p.rect(
        card,
        rgba(t.surface_elevated, 1.0),
        Some(rgba(t.border, 1.0)),
        radius,
        window,
    );
    let mut y = card.y + pad;
    p.emit(&title, card.x + pad, y, rgba(p.theme.foreground, 1.0), card);
    y += title.height + gap * 0.5;
    p.emit(&hint, card.x + pad, y, rgba(t.text_muted, 1.0), card);
    y += hint.height + gap;
    let field = Rect::new(card.x + pad, y, w - pad * 2.0, control);
    let dots = "\u{2022}".repeat(dialog.edit.text.chars().count());
    let typed = dialog
        .edit
        .text
        .get(..dialog.edit.cursor)
        .unwrap_or_default();
    let view = widgets::EditView {
        text: &dots,
        cursor: typed.chars().count() * '\u{2022}'.len_utf8(),
        all_selected: dialog.edit.all_selected,
    };
    widgets::field_box(p, field, true, false, card);
    widgets::field_text(p, field, "", Some(view), "Password", UiFont::Mono, card);
    region(hits, SqlWidget::PasswordField, field, CursorIcon::Text);
    y += control + gap;
    let button = p.s(96.0);
    let ok = Rect::new(card.right() - pad - button, y, button, control);
    let cancel = Rect::new(ok.x - gap - button, y, button, control);
    for (rect, label, kind, widget) in [
        (
            cancel,
            "Cancel",
            ButtonKind::Secondary,
            SqlWidget::PasswordCancel,
        ),
        (ok, "Connect", ButtonKind::Primary, SqlWidget::PasswordOk),
    ] {
        widgets::button_in_rect(
            p,
            ui,
            hits,
            rect,
            label,
            kind,
            WidgetId::Sql(widget),
            None,
            card,
        );
    }
}
