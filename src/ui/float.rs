//! Floating panels (SPEC 14): the browser and the Files/Changes explorer
//! can leave their dock and float over the terminal, moved by their header
//! and resized by their edges. Rectangles are kept in logical pixels so
//! they survive scale changes and are saved in `session.json`.

use serde::{Deserialize, Serialize};
use winit::window::CursorIcon;

use super::design::{
    Elevation, ICON_MD, ICON_SM, LABEL_STRONG, SPACE, metric_control_h, radius_lg,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::Painter;

/// Smallest floating panel, logical pixels.
pub const MIN_FLOAT: (f32, f32) = (280.0, 220.0);
/// Width of the resize strip on each edge, logical pixels.
const GRIP: f32 = 6.0;

/// Where a detachable panel lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelMode {
    /// In its dock: the browser on the right, the explorer in the sidebar.
    #[default]
    Docked,
    /// Over the terminal, moved and resized freely.
    Floating,
}

/// A detachable panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelKind {
    /// Files and Changes.
    Explorer,
    Browser,
}

/// A part of a floating panel's frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FloatPart {
    /// Everything not covered by a control: takes the click so it does not
    /// reach the terminal below.
    Body,
    /// The header: drag to move, double click to dock.
    Header,
    Dock,
    Close,
    Resize(Edge),
}

/// Edges grabbed to resize (`left`/`right` × `top`/`bottom`, corners
/// grab two).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Edge {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Edge {
    fn cursor(self) -> CursorIcon {
        match (self.left, self.right, self.top, self.bottom) {
            (true, _, true, _) | (_, true, _, true) => CursorIcon::NwseResize,
            (true, _, _, true) | (_, true, true, _) => CursorIcon::NeswResize,
            (true, _, _, _) | (_, true, _, _) => CursorIcon::EwResize,
            _ => CursorIcon::NsResize,
        }
    }
}

/// A floating rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FloatRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FloatRect {
    pub fn to_px(self, scale: f32) -> Rect {
        Rect::new(
            (self.x * scale).round(),
            (self.y * scale).round(),
            (self.w * scale).round(),
            (self.h * scale).round(),
        )
    }

    /// A panel of `w` × `h` near the right edge of `area` (logical).
    pub fn place_in(area: FloatRect, w: f32, h: f32) -> Self {
        let margin = SPACE[5];
        let w = w.min(area.w - margin * 2.0).max(MIN_FLOAT.0.min(area.w));
        let h = h.min(area.h - margin * 2.0).max(MIN_FLOAT.1.min(area.h));
        Self {
            x: area.x + area.w - w - margin,
            y: area.y + margin,
            w,
            h,
        }
        .clamp_into(area)
    }

    /// Keeps the panel inside `area`, at least [`MIN_FLOAT`] big (or as
    /// big as `area`).
    pub fn clamp_into(self, area: FloatRect) -> Self {
        let w = self.w.max(MIN_FLOAT.0).min(area.w.max(1.0));
        let h = self.h.max(MIN_FLOAT.1).min(area.h.max(1.0));
        let x = self.x.clamp(area.x, (area.x + area.w - w).max(area.x));
        let y = self.y.clamp(area.y, (area.y + area.h - h).max(area.y));
        Self { x, y, w, h }
    }

    /// The panel moved or resized by a pointer delta (logical) from
    /// `start`.
    pub fn dragged(start: Self, op: DragOp, dx: f32, dy: f32, area: FloatRect) -> Self {
        let mut r = start;
        match op {
            DragOp::Move => {
                r.x += dx;
                r.y += dy;
            }
            DragOp::Resize(e) => {
                if e.left {
                    let nx = (start.x + dx).min(start.x + start.w - MIN_FLOAT.0);
                    r.w = start.w + (start.x - nx);
                    r.x = nx;
                }
                if e.right {
                    r.w = (start.w + dx).max(MIN_FLOAT.0);
                }
                if e.top {
                    let ny = (start.y + dy).min(start.y + start.h - MIN_FLOAT.1);
                    r.h = start.h + (start.y - ny);
                    r.y = ny;
                }
                if e.bottom {
                    r.h = (start.h + dy).max(MIN_FLOAT.1);
                }
            }
        }
        r.clamp_into(area)
    }
}

/// What a press on a floating panel's frame does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragOp {
    Move,
    Resize(Edge),
}

/// A move or resize in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatDrag {
    pub kind: PanelKind,
    pub op: DragOp,
    /// Pointer at the press, physical pixels.
    pub origin: [f32; 2],
    pub start: FloatRect,
}

/// Header height of a floating panel (physical).
pub fn header_h(p: &Painter) -> f32 {
    p.s(metric_control_h() + SPACE[3])
}

/// Draws a floating panel's frame (shadowed surface, header with icon,
/// title, dock and close buttons) and its resize edges; returns the content
/// rectangle below the header. The body hit goes first so the content's
/// own hits win, the edges last so they win along the border.
#[allow(clippy::too_many_arguments)]
pub fn render_frame(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    kind: PanelKind,
    rect: Rect,
    icon: Icon,
    title: &str,
    dock_tooltip: &str,
    clip: Rect,
) -> Rect {
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Floating);
    let radius = p.s(radius_lg());
    p.surface(rect, &style, radius, clip);
    push(hits, kind, FloatPart::Body, rect, CursorIcon::Default, None);

    let hh = header_h(p);
    let header = Rect::new(rect.x, rect.y, rect.w, hh.min(rect.h));
    let line = p.hairline();
    p.rect(
        Rect::new(rect.x, header.bottom() - line, rect.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        rect,
    );
    let pad = p.s(SPACE[3]);
    let btn = p.s(metric_control_h()).min(hh);
    let by = header.y + ((hh - btn) * 0.5).floor();
    let close = Rect::new(header.right() - pad - btn, by, btn, btn);
    let dock = Rect::new(close.x - p.s(SPACE[1]) - btn, by, btn, btn);
    push(
        hits,
        kind,
        FloatPart::Header,
        Rect::new(header.x, header.y, (dock.x - header.x).max(0.0), hh),
        CursorIcon::Move,
        None,
    );
    let dock_icon = match kind {
        PanelKind::Browser => Icon::PanelRight,
        PanelKind::Explorer => Icon::PanelLeft,
    };
    for (part, r, ic, tip) in [
        (FloatPart::Dock, dock, dock_icon, dock_tooltip),
        (FloatPart::Close, close, Icon::Close, "Close"),
    ] {
        let id = WidgetId::Float(kind, part);
        let hover = ui.hovered == Some(id);
        if hover {
            let tint = p.fg(0.08);
            p.rect(r, tint, None, p.s(super::design::radius_md()), rect);
        }
        let color = if hover {
            p.fg(1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        let px = p.s(ICON_SM);
        p.icon(ic, r, px, color, rect);
        push(hits, kind, part, r, CursorIcon::Pointer, Some(tip));
    }
    let icon_px = p.s(ICON_MD);
    let ix = header.x + pad;
    p.icon(
        icon,
        Rect::new(ix, header.y, icon_px, hh),
        icon_px,
        rgba(t.text_muted, 1.0),
        rect,
    );
    let tx = ix + icon_px + p.s(SPACE[2]);
    let label = p.styled(
        &title.to_uppercase(),
        LABEL_STRONG,
        Some((dock.x - tx - pad).max(8.0)),
    );
    let fg = rgba(t.text_muted, 1.0);
    p.emit_centered_y(&label, tx, header.y, hh, fg, rect);

    Rect::new(rect.x, header.bottom(), rect.w, (rect.h - hh).max(0.0))
}

/// The resize strips of a floating panel (pushed after its content).
pub fn push_edges(p: &Painter, hits: &mut Vec<HitRegion>, kind: PanelKind, rect: Rect) {
    let g = p.s(GRIP).max(3.0);
    let half = (g * 0.5).floor();
    let edges = [
        (
            Edge {
                left: true,
                right: false,
                top: false,
                bottom: false,
            },
            Rect::new(rect.x - half, rect.y, g, rect.h),
        ),
        (
            Edge {
                left: false,
                right: true,
                top: false,
                bottom: false,
            },
            Rect::new(rect.right() - half, rect.y, g, rect.h),
        ),
        (
            Edge {
                left: false,
                right: false,
                top: true,
                bottom: false,
            },
            Rect::new(rect.x, rect.y - half, rect.w, g),
        ),
        (
            Edge {
                left: false,
                right: false,
                top: false,
                bottom: true,
            },
            Rect::new(rect.x, rect.bottom() - half, rect.w, g),
        ),
        (
            Edge {
                left: true,
                right: false,
                top: true,
                bottom: false,
            },
            Rect::new(rect.x - half, rect.y - half, g * 2.0, g * 2.0),
        ),
        (
            Edge {
                left: false,
                right: true,
                top: true,
                bottom: false,
            },
            Rect::new(rect.right() - g - half, rect.y - half, g * 2.0, g * 2.0),
        ),
        (
            Edge {
                left: true,
                right: false,
                top: false,
                bottom: true,
            },
            Rect::new(rect.x - half, rect.bottom() - g - half, g * 2.0, g * 2.0),
        ),
        (
            Edge {
                left: false,
                right: true,
                top: false,
                bottom: true,
            },
            Rect::new(
                rect.right() - g - half,
                rect.bottom() - g - half,
                g * 2.0,
                g * 2.0,
            ),
        ),
    ];
    for (edge, r) in edges {
        push(hits, kind, FloatPart::Resize(edge), r, edge.cursor(), None);
    }
}

fn push(
    hits: &mut Vec<HitRegion>,
    kind: PanelKind,
    part: FloatPart,
    rect: Rect,
    cursor: CursorIcon,
    tooltip: Option<&str>,
) {
    hits.push(HitRegion {
        id: WidgetId::Float(kind, part),
        rect,
        cursor,
        tooltip: tooltip.map(str::to_owned),
        enabled: true,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: FloatRect = FloatRect {
        x: 0.0,
        y: 40.0,
        w: 1200.0,
        h: 760.0,
    };

    #[test]
    fn placed_near_the_right_and_inside() {
        let r = FloatRect::place_in(AREA, 480.0, 600.0);
        assert_eq!(r.x + r.w, AREA.w - SPACE[5]);
        assert_eq!(r.y, AREA.y + SPACE[5]);
        let tiny = FloatRect::place_in(
            FloatRect {
                x: 0.0,
                y: 0.0,
                w: 200.0,
                h: 100.0,
            },
            480.0,
            600.0,
        );
        assert_eq!((tiny.w, tiny.h), (200.0, 100.0));
    }

    #[test]
    fn moves_stay_inside() {
        let start = FloatRect::place_in(AREA, 400.0, 300.0);
        let moved = FloatRect::dragged(start, DragOp::Move, 5000.0, -5000.0, AREA);
        assert_eq!(moved.x, AREA.w - start.w);
        assert_eq!(moved.y, AREA.y);
    }

    #[test]
    fn resizes_keep_the_minimum() {
        let start = FloatRect {
            x: 300.0,
            y: 100.0,
            w: 400.0,
            h: 300.0,
        };
        let e = Edge {
            left: true,
            right: false,
            top: false,
            bottom: true,
        };
        let r = FloatRect::dragged(start, DragOp::Resize(e), 300.0, 50.0, AREA);
        assert_eq!(r.w, MIN_FLOAT.0);
        assert_eq!(r.x + r.w, 700.0);
        assert_eq!(r.h, 350.0);
        let e = Edge {
            left: false,
            right: true,
            top: true,
            bottom: false,
        };
        let r = FloatRect::dragged(start, DragOp::Resize(e), 100.0, -40.0, AREA);
        assert_eq!((r.x, r.y, r.w, r.h), (300.0, 60.0, 500.0, 340.0));
    }

    #[test]
    fn px_conversion_rounds() {
        let r = FloatRect {
            x: 10.3,
            y: 20.0,
            w: 100.0,
            h: 50.5,
        };
        assert_eq!(r.to_px(1.5), Rect::new(15.0, 30.0, 150.0, 76.0));
    }
}
