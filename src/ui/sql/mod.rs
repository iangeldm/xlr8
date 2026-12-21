//! The SQL client's interface (SPEC 37): the panel's connections and schema
//! tree, the query window, its results and the password dialog. Nothing here
//! exists until the client is opened.

pub mod dialog;
pub mod grid;
pub mod panel;
pub mod window;

use winit::window::CursorIcon;

use super::design::{CAPTION_STRONG, SPACE, radius_sm};
use super::layout::{Rect, rgba};
use super::state::{HitRegion, WidgetId};
use super::widgets::Painter;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SqlWidget {
    // The panel.
    NewConnection,
    Filter,
    Row(u16),
    RowMenu(u16),
    Retry(u16),
    // The window.
    ConnectionSelect,
    Run,
    RunAll,
    Cancel,
    Unlock,
    History,
    SaveConnection,
    Reconnect,
    Export,
    ExportCancel,
    OpenFolder,
    Splitter,
    HistoryRow(u16),
    HistorySearch,
    /// The results, anywhere.
    Grid,
    /// The right edge of a column's header.
    ColumnEdge(u16),
    // The password dialog.
    PasswordField,
    PasswordOk,
    PasswordCancel,
}

/// A clickable area with the pointer cursor.
pub fn hit(hits: &mut Vec<HitRegion>, widget: SqlWidget, rect: Rect) {
    region(hits, widget, rect, CursorIcon::Pointer);
}

pub fn region(hits: &mut Vec<HitRegion>, widget: SqlWidget, rect: Rect, cursor: CursorIcon) {
    if rect.w > 0.0 && rect.h > 0.0 {
        hits.push(HitRegion {
            id: WidgetId::Sql(widget),
            rect,
            cursor,
            tooltip: None,
            enabled: true,
        });
    }
}

/// The badge of a production connection: red, or amber while it can write.
/// Returns its width.
pub fn production_badge(p: &mut Painter, x: f32, y: f32, h: f32, writes: bool, clip: Rect) -> f32 {
    let t = *p.tokens();
    let (label, color) = if writes {
        ("PROD \u{b7} WRITES ON", t.warning)
    } else {
        ("PROD", t.error)
    };
    let shaped = p.styled(label, CAPTION_STRONG, None);
    let pad = p.s(SPACE[2]);
    let height = (shaped.height + p.s(SPACE[1]) * 2.0).min(h);
    let rect = Rect::new(
        x,
        y + ((h - height) * 0.5).floor(),
        shaped.width + pad * 2.0,
        height,
    );
    let radius = p.s(radius_sm());
    p.rect(
        rect,
        rgba(color, 0.18),
        Some(rgba(color, 1.0)),
        radius,
        clip,
    );
    p.emit_centered_y(&shaped, x + pad, rect.y, rect.h, rgba(color, 1.0), clip);
    rect.w
}
