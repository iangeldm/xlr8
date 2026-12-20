//! The mosaic (v0.17.0): the terminals (and file or diff windows) shown
//! side by side, tiled automatically like a tiling window manager. Each
//! window is a rounded card with a hairline border, a gap between cards
//! and a header (logo, title, maximize, close); the focused one has an
//! `accent` border. The tiling goes by columns: 1 window fills the area,
//! 2 sit side by side, 3 are one tall and two stacked, 4 a 2×2 grid, and so
//! on (`⌈√n⌉` columns, the extra rows in the last columns). Column widths
//! and row heights follow weights the gutters between them change.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use winit::window::CursorIcon;

use crate::config::MosaicConfig;
use crate::event::TabId;

use super::brands::Brand;
use super::design::{ICON_SM, LABEL, LABEL_STRONG, SPACE, StateAlpha, radius_lg, radius_md};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::{self, Painter};

/// Opacity of the grey (`text_muted`) border of the focused window and of
/// the slot a dragged window drops into.
const FOCUS_ALPHA: f32 = 0.55;

// `layout.mosaic`: written by the event loop when the configuration loads.
static GAP_BITS: AtomicU32 = AtomicU32::new(6.0f32.to_bits());
static HEADERS: AtomicBool = AtomicBool::new(true);
static FOCUS_BORDER: AtomicBool = AtomicBool::new(true);
/// Narrowest strip a gutter answers to, logical pixels (with a small gap).
const GUTTER_HIT: f32 = 6.0;

pub fn set_style(style: MosaicConfig) {
    GAP_BITS.store(style.gap.to_bits(), Ordering::Relaxed);
    HEADERS.store(style.pane_headers, Ordering::Relaxed);
    FOCUS_BORDER.store(style.focus_border, Ordering::Relaxed);
}

/// Gap between two windows, logical pixels.
pub fn gap() -> f32 {
    f32::from_bits(GAP_BITS.load(Ordering::Relaxed))
}

/// Height of a window's header, logical pixels; 0 when headers are hidden.
pub fn header_h() -> f32 {
    if HEADERS.load(Ordering::Relaxed) {
        HEADER_H
    } else {
        0.0
    }
}
/// Height of a window's header, logical pixels.
pub const HEADER_H: f32 = 30.0;
/// Narrowest column and lowest row a gutter drag leaves, as a weight.
const MIN_WEIGHT: f32 = 0.15;

/// A part of a window of the mosaic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanePart {
    /// The header: a press focuses, a drag moves the window.
    Header,
    /// The content of a window that is not focused: a press focuses it.
    Body,
    Maximize,
    Close,
    /// Into a window of its own, or back into the main one (v0.19.0).
    Detach,
}

/// A gutter between columns (`row: None`) or between two rows of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Gutter {
    pub col: u8,
    pub row: Option<u8>,
}

/// A window placed by [`layout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneRect {
    pub id: TabId,
    /// The card.
    pub frame: Rect,
    /// Under the header, inside the border.
    pub content: Rect,
}

/// The weights of an automatically tiled group (SPEC 35: each group has its
/// own).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AutoWeights {
    /// One per column; reset when the number of columns changes.
    pub cols: Vec<f32>,
    /// One per row of each column.
    pub rows: Vec<Vec<f32>>,
}

/// How a group is arranged.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupLayout {
    Auto(AutoWeights),
}

impl Default for GroupLayout {
    fn default() -> Self {
        Self::Auto(AutoWeights::default())
    }
}

/// Weights and last layout of the mosaic.
#[derive(Debug, Default, Clone)]
pub struct MosaicState {
    /// How each group is arranged, by its id; a group not in the map is
    /// tiled automatically with equal weights.
    pub layouts: HashMap<u64, GroupLayout>,
    /// The windows drawn last frame, in order.
    pub panes: Vec<PaneRect>,
    /// The gutters of the last frame (physical rectangles).
    pub gutters: Vec<(Gutter, Rect)>,
    /// The area the windows were tiled in last frame.
    pub area: Rect,
    /// Sessions (groups) in maximized mode (SPEC 27): each one shows its
    /// active window alone. Not saved with the session.
    pub maximized_groups: HashSet<u64>,
    /// The app has the focus (a press between the windows): the keyboard
    /// goes to no terminal and `close_tab` closes the last opened one.
    pub app_focus: bool,
}

/// Rows per column for `n` windows.
pub fn columns(n: usize) -> Vec<usize> {
    if n == 0 {
        return Vec::new();
    }
    let cols = (n as f32).sqrt().ceil() as usize;
    let base = n / cols;
    let extra = n % cols;
    // The extra rows go to the last columns (the first stays tallest).
    (0..cols)
        .map(|c| base + usize::from(c >= cols - extra))
        .collect()
}

impl AutoWeights {
    /// Weights matching `shape` (kept when the shape did not change).
    fn fit(&mut self, shape: &[usize]) {
        if self.cols.len() != shape.len() {
            self.cols = vec![1.0; shape.len()];
        }
        if self.rows.len() != shape.len() || self.rows.iter().zip(shape).any(|(w, &n)| w.len() != n)
        {
            self.rows = shape.iter().map(|&n| vec![1.0; n]).collect();
        }
    }
}

impl MosaicState {
    /// The weights of `group`, made to fit `shape`.
    fn weights(&mut self, group: u64, shape: &[usize]) -> &mut AutoWeights {
        let GroupLayout::Auto(weights) = self.layouts.entry(group).or_default();
        weights.fit(shape);
        weights
    }

    /// Moves the gutter `g` of `group` to physical `pos` (x for a column
    /// gutter, y for a row gutter): the two sides share their weight anew.
    pub fn drag_gutter(&mut self, group: u64, g: Gutter, pos: f32, gap: f32) {
        let area = self.area;
        let col = usize::from(g.col);
        let Some(GroupLayout::Auto(weights)) = self.layouts.get_mut(&group) else {
            return;
        };
        match g.row {
            None => {
                let Some(pair) = weights.cols.get(col..col + 2) else {
                    return;
                };
                let total: f32 = weights.cols.iter().sum();
                let n = weights.cols.len() as f32;
                let usable = (area.w - gap * (n - 1.0)).max(1.0);
                let before: f32 = weights.cols[..col].iter().sum();
                let left_x = area.x + usable * before / total + gap * col as f32;
                let pair_sum = pair[0] + pair[1];
                let pair_px = usable * pair_sum / total;
                let t = ((pos - left_x - gap * 0.5) / pair_px).clamp(0.0, 1.0);
                let a = (pair_sum * t).clamp(MIN_WEIGHT, pair_sum - MIN_WEIGHT);
                weights.cols[col] = a;
                weights.cols[col + 1] = pair_sum - a;
            }
            Some(row) => {
                let row = usize::from(row);
                let Some(rows) = weights.rows.get_mut(col) else {
                    return;
                };
                if row + 1 >= rows.len() {
                    return;
                }
                let total: f32 = rows.iter().sum();
                let n = rows.len() as f32;
                let usable = (area.h - gap * (n - 1.0)).max(1.0);
                let before: f32 = rows[..row].iter().sum();
                let top_y = area.y + usable * before / total + gap * row as f32;
                let pair_sum = rows[row] + rows[row + 1];
                let pair_px = usable * pair_sum / total;
                let t = ((pos - top_y - gap * 0.5) / pair_px).clamp(0.0, 1.0);
                let a = (pair_sum * t).clamp(MIN_WEIGHT, pair_sum - MIN_WEIGHT);
                rows[row] = a;
                rows[row + 1] = pair_sum - a;
            }
        }
    }

    /// Turns the maximized mode of `group` on or off.
    pub fn toggle_maximize(&mut self, group: u64) {
        if !self.maximized_groups.remove(&group) {
            self.maximized_groups.insert(group);
        }
    }

    /// The focus of `group` moved from `previous` to `now`: with `restore`
    /// (`layout.maximize_on_switch`), another window ends the mode.
    pub fn focus_moved(&mut self, group: u64, previous: Option<TabId>, now: TabId, restore: bool) {
        if restore && previous.is_some_and(|p| p != now) {
            self.maximized_groups.remove(&group);
        }
    }

    /// Ends the mode of the groups left with fewer than two of `windows`
    /// (`(id, group)` of the main window's tabs).
    pub fn prune_maximized(&mut self, windows: &[(TabId, u64)]) {
        self.maximized_groups
            .retain(|group| windows.iter().filter(|(_, g)| g == group).count() > 1);
    }

    /// The windows shown of `windows` when `group` is the active one and
    /// `active` its focused window: all of the group, or only `active` while
    /// the group is maximized.
    pub fn shown(&self, windows: &[(TabId, u64)], group: u64, active: TabId) -> Vec<TabId> {
        if self.maximized_groups.contains(&group) && windows.contains(&(active, group)) {
            return vec![active];
        }
        windows
            .iter()
            .filter(|(_, g)| *g == group)
            .map(|(id, _)| *id)
            .collect()
    }

    /// The window under the point, if any.
    pub fn pane_at(&self, x: f32, y: f32) -> Option<TabId> {
        self.panes
            .iter()
            .find(|p| p.frame.contains(x, y))
            .map(|p| p.id)
    }

    /// The slot whose center is nearest to `(x, y)`: where a dragged
    /// window whose center is there drops.
    pub fn nearest_slot(&self, x: f32, y: f32) -> Option<usize> {
        self.panes
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let d = |r: &Rect| {
                    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                    (cx - x).powi(2) + (cy - y).powi(2)
                };
                d(&a.1.frame).total_cmp(&d(&b.1.frame))
            })
            .map(|(i, _)| i)
    }
}

/// Tiles `ids`, the windows of `group`, in `area` (physical pixels): `gap`
/// between windows and a header of `headers[i]` in window `i` (0 for a file
/// or diff window, whose viewer bar is its header). Updates the group's
/// weights and the gutters.
pub fn layout(
    state: &mut MosaicState,
    group: u64,
    area: Rect,
    ids: &[TabId],
    gap: f32,
    headers: &[f32],
    border: f32,
) -> Vec<PaneRect> {
    state.area = area;
    state.gutters.clear();
    let shape = columns(ids.len());
    let weights = state.weights(group, &shape).clone();
    let mut out = Vec::with_capacity(ids.len());
    if ids.is_empty() || area.is_empty() {
        return out;
    }
    let cols = shape.len() as f32;
    let col_total: f32 = weights.cols.iter().sum();
    let usable_w = (area.w - gap * (cols - 1.0)).max(0.0);
    let mut x = area.x;
    let mut next = ids.iter();
    for (c, &rows) in shape.iter().enumerate() {
        let w = if c + 1 == shape.len() {
            (area.right() - x).max(0.0)
        } else {
            (usable_w * weights.cols[c] / col_total).round()
        };
        let row_weights = &weights.rows[c];
        let row_total: f32 = row_weights.iter().sum();
        let usable_h = (area.h - gap * (rows as f32 - 1.0)).max(0.0);
        let mut y = area.y;
        for (r, weight) in row_weights.iter().enumerate() {
            let h = if r + 1 == rows {
                (area.bottom() - y).max(0.0)
            } else {
                (usable_h * weight / row_total).round()
            };
            let Some(&id) = next.next() else {
                break;
            };
            let header = headers.get(out.len()).copied().unwrap_or(0.0).max(border);
            let frame = Rect::new(x, y, w, h);
            let content = Rect::new(
                frame.x + border,
                frame.y + header,
                (frame.w - border * 2.0).max(0.0),
                (frame.h - header - border).max(0.0),
            );
            out.push(PaneRect { id, frame, content });
            if r + 1 < rows {
                state.gutters.push((
                    Gutter {
                        col: c as u8,
                        row: Some(r as u8),
                    },
                    Rect::new(x, y + h, w, gap),
                ));
            }
            y += h + gap;
        }
        if c + 1 < shape.len() {
            state.gutters.push((
                Gutter {
                    col: c as u8,
                    row: None,
                },
                Rect::new(x + w, area.y, gap, area.h),
            ));
        }
        x += w + gap;
    }
    out
}

/// What a window's header shows.
pub struct PaneItem<'a> {
    pub id: TabId,
    pub title: &'a str,
    pub icon: Icon,
    pub brand: Option<Brand>,
    pub focused: bool,
    /// Several windows show: maximize is offered (restore when maximized).
    pub can_maximize: bool,
    pub maximized: bool,
    /// No header (a file or diff window): only the border.
    pub bare: bool,
    /// The detach button: `Some(false)` moves the window to one of its
    /// own, `Some(true)` brings it back (v0.19.0).
    pub detach: Option<bool>,
}

/// The parts of `area` that no rectangle of `holes` covers.
pub fn uncovered(area: Rect, holes: &[Rect]) -> Vec<Rect> {
    let mut parts = vec![area];
    for hole in holes {
        let mut next = Vec::with_capacity(parts.len() + 3);
        for part in parts {
            let cut = part.intersect(*hole);
            if cut.is_empty() {
                next.push(part);
                continue;
            }
            let above = Rect::new(part.x, part.y, part.w, cut.y - part.y);
            let below = Rect::new(part.x, cut.bottom(), part.w, part.bottom() - cut.bottom());
            let left = Rect::new(part.x, cut.y, cut.x - part.x, cut.h);
            let right = Rect::new(cut.right(), cut.y, part.right() - cut.right(), cut.h);
            next.extend(
                [above, below, left, right]
                    .into_iter()
                    .filter(|r| !r.is_empty()),
            );
        }
        parts = next;
    }
    parts
}

/// Paints the surface behind the windows (SPEC 27): `chrome` on everything
/// of `area` outside `frames`, and on what their rounded corners leave out.
/// The frames themselves keep the grid background.
pub fn render_backdrop(p: &mut Painter, area: Rect, frames: &[Rect]) {
    let chrome = rgba(p.tokens().chrome, 1.0);
    for part in uncovered(area, frames) {
        p.base(part, chrome, area);
    }
    let radius = p.s(radius_lg());
    // Translucent, the corners keep the background: the ring would add to it.
    if radius <= 0.0 || crate::ui::design::window_opacity() < 1.0 {
        return;
    }
    // A ring around each frame, wide enough to reach its corners, clipped
    // to the corner squares.
    let reach = (radius * 0.5).ceil();
    for frame in frames {
        let ring = Rect::new(
            frame.x - reach,
            frame.y - reach,
            frame.w + reach * 2.0,
            frame.h + reach * 2.0,
        );
        for (x, y) in [
            (frame.x, frame.y),
            (frame.right() - radius, frame.y),
            (frame.x, frame.bottom() - radius),
            (frame.right() - radius, frame.bottom() - radius),
        ] {
            let corner = Rect::new(x, y, radius, radius).intersect(area);
            if !corner.is_empty() {
                p.ring(ring, chrome, reach, radius + reach, corner);
            }
        }
    }
}

/// Draws the card of a window at `frame`: the border (only when focused)
/// and the header, and registers its hit regions (the header,
/// maximize, close; `body` covers the content of a window that is not
/// focused so a press there focuses it).
pub fn render_frame(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    item: &PaneItem<'_>,
    frame: Rect,
    clip: Rect,
) {
    // The frames of the windows keep their lines.
    p.lines = true;
    let t = *p.tokens();
    let radius = p.s(radius_lg());
    let header_h = p.s(HEADER_H);
    // Every window has a hairline; the focused one a lighter gray.
    let edge = if item.focused && FOCUS_BORDER.load(Ordering::Relaxed) {
        p.selected_edge()
    } else {
        rgba(t.border, 1.0)
    };
    p.rect(frame, [0.0; 4], Some(edge), radius, clip);
    if item.bare {
        // A file or diff window: its viewer bar is the header.
        if !item.focused {
            hits.push(HitRegion {
                id: WidgetId::Pane(item.id, PanePart::Body),
                rect: frame.intersect(clip),
                cursor: CursorIcon::Default,
                tooltip: None,
                enabled: true,
            });
        }
        return;
    }
    let header = Rect::new(frame.x, frame.y, frame.w, header_h.min(frame.h));
    // A hairline under the header.
    let line = p.hairline();
    p.rect(
        Rect::new(
            header.x + line,
            header.bottom() - line,
            (header.w - line * 2.0).max(0.0),
            line,
        ),
        rgba(t.border, 1.0),
        None,
        0.0,
        clip,
    );
    hits.push(HitRegion {
        id: WidgetId::Pane(item.id, PanePart::Header),
        rect: header.intersect(clip),
        cursor: CursorIcon::Grab,
        tooltip: None,
        enabled: true,
    });
    if !item.focused {
        let body = Rect::new(
            frame.x,
            header.bottom(),
            frame.w,
            (frame.bottom() - header.bottom()).max(0.0),
        );
        hits.push(HitRegion {
            id: WidgetId::Pane(item.id, PanePart::Body),
            rect: body.intersect(clip),
            cursor: CursorIcon::Default,
            tooltip: None,
            enabled: true,
        });
    }
    let pad = p.s(SPACE[3]);
    let icon_px = p.s(ICON_SM);
    let btn = (header.h - p.s(SPACE[3])).max(1.0);
    let by = header.y + ((header.h - btn) * 0.5).floor();
    let mut right = header.right() - p.s(SPACE[2]);
    let mut button = |p: &mut Painter, icon: Icon, part: PanePart, tip: &str| {
        right -= btn;
        let r = Rect::new(right, by, btn, btn);
        right -= p.s(SPACE[1]);
        widgets::bar_button(
            p,
            ui,
            hits,
            r,
            icon,
            icon_px,
            WidgetId::Pane(item.id, part),
            false,
            Some(tip.to_owned()),
            clip,
        );
    };
    button(p, Icon::Close, PanePart::Close, "Close");
    match item.detach {
        Some(true) => button(
            p,
            Icon::PictureInPicture,
            PanePart::Detach,
            "Return to the main window",
        ),
        Some(false) => button(
            p,
            Icon::PictureInPicture,
            PanePart::Detach,
            "Open in a new window",
        ),
        None => {}
    }
    if item.can_maximize || item.maximized {
        let tip = if item.maximized {
            "Restore"
        } else {
            "Maximize"
        };
        let icon = if item.maximized {
            Icon::Restore
        } else {
            Icon::Maximize
        };
        button(p, icon, PanePart::Maximize, tip);
    }
    let slot = Rect::new(header.x + pad, header.y, icon_px, header.h);
    match item.brand {
        Some(brand) => {
            let a = if item.focused { 1.0 } else { 0.8 };
            p.brand(brand, slot, icon_px, a, clip);
        }
        None => {
            let c = if item.focused {
                p.fg(0.9)
            } else {
                rgba(t.text_muted, 1.0)
            };
            p.icon(item.icon, slot, icon_px, c, clip);
        }
    }
    let x = slot.right() + p.s(SPACE[2]);
    let w = (right - x - p.s(SPACE[2])).max(0.0);
    if w > 4.0 {
        let style = if item.focused { LABEL_STRONG } else { LABEL };
        let shaped = p.styled(item.title, style, Some(w));
        let fg = if item.focused {
            p.fg(1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.emit_centered_y(
            &shaped,
            x,
            header.y,
            header.h,
            fg,
            Rect::new(x, header.y, w, header.h).intersect(clip),
        );
    }
}

/// Registers the gutters (a drag resizes); the one under the pointer is
/// drawn by [`super::widgets::resize_handle`].
pub fn push_gutters(p: &Painter, hits: &mut Vec<HitRegion>, state: &MosaicState) {
    for (i, (g, rect)) in state.gutters.iter().enumerate() {
        let id = WidgetId::MosaicGutter(i as u16);
        // Wide enough to grab even with no gap between the windows.
        let grow = (p.s(GUTTER_HIT) - rect.w.min(rect.h)).max(0.0) * 0.5;
        let grab = match g.row {
            None => Rect::new(rect.x - grow, rect.y, rect.w + grow * 2.0, rect.h),
            Some(_) => Rect::new(rect.x, rect.y - grow, rect.w, rect.h + grow * 2.0),
        };
        hits.push(HitRegion {
            id,
            rect: grab,
            cursor: match g.row {
                None => CursorIcon::ColResize,
                Some(_) => CursorIcon::RowResize,
            },
            tooltip: None,
            enabled: true,
        });
    }
}

/// Tint of the slot a dragged window will drop into.
pub fn render_drop_slot(p: &mut Painter, slot: Rect, clip: Rect) {
    let t = *p.tokens();
    let radius = p.s(radius_md());
    let fill = p.fg(StateAlpha::HOVER * 0.4);
    p.rect(
        slot,
        fill,
        Some(rgba(t.text_muted, FOCUS_ALPHA)),
        radius,
        clip,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximized_mode_is_per_session_and_follows_its_active_window() {
        let windows = [
            (TabId(1), 1),
            (TabId(2), 1),
            (TabId(3), 1),
            (TabId(4), 2),
            (TabId(5), 2),
        ];
        let mut state = MosaicState::default();
        state.toggle_maximize(1);
        assert_eq!(state.shown(&windows, 1, TabId(1)), [TabId(1)]);
        // Another window of the session shows maximized.
        assert_eq!(state.shown(&windows, 1, TabId(2)), [TabId(2)]);
        // The other session keeps its mosaic, and the first one its mode.
        assert_eq!(state.shown(&windows, 2, TabId(4)), [TabId(4), TabId(5)]);
        assert_eq!(state.shown(&windows, 1, TabId(3)), [TabId(3)]);
        state.toggle_maximize(1);
        assert_eq!(
            state.shown(&windows, 1, TabId(3)),
            [TabId(1), TabId(2), TabId(3)]
        );
    }

    #[test]
    fn restore_on_switch_ends_the_mode_only_on_another_window() {
        let mut state = MosaicState::default();
        state.toggle_maximize(1);
        state.focus_moved(1, Some(TabId(1)), TabId(2), false);
        state.focus_moved(1, Some(TabId(2)), TabId(2), true);
        state.focus_moved(1, None, TabId(3), true);
        assert!(state.maximized_groups.contains(&1));
        state.focus_moved(1, Some(TabId(2)), TabId(3), true);
        assert!(state.maximized_groups.is_empty());
    }

    #[test]
    fn maximized_mode_ends_with_a_single_window_or_none() {
        let mut state = MosaicState::default();
        state.toggle_maximize(1);
        state.toggle_maximize(2);
        state.prune_maximized(&[(TabId(1), 1), (TabId(2), 1), (TabId(4), 2)]);
        assert_eq!(state.maximized_groups, HashSet::from([1]));
        state.prune_maximized(&[(TabId(1), 1)]);
        assert!(state.maximized_groups.is_empty());
        // A second window later shows the mosaic.
        let windows = [(TabId(1), 1), (TabId(6), 1)];
        assert_eq!(state.shown(&windows, 1, TabId(6)), [TabId(1), TabId(6)]);
    }

    #[test]
    fn uncovered_area_is_everything_outside_the_windows() {
        let area = Rect::new(0.0, 0.0, 100.0, 50.0);
        let holes = [
            Rect::new(5.0, 5.0, 40.0, 40.0),
            Rect::new(55.0, 5.0, 40.0, 40.0),
        ];
        let parts = uncovered(area, &holes);
        let painted: f32 = parts.iter().map(|r| r.w * r.h).sum();
        assert_eq!(painted, 100.0 * 50.0 - 2.0 * 40.0 * 40.0);
        for part in &parts {
            assert!(
                holes.iter().all(|h| part.intersect(*h).is_empty()),
                "{part:?}"
            );
        }
        assert_eq!(uncovered(area, &[]), [area]);
        assert!(uncovered(area, &[area]).is_empty());
    }

    fn ids(n: u64) -> Vec<TabId> {
        (1..=n).map(TabId).collect()
    }

    #[test]
    fn columns_follow_the_square_root() {
        assert_eq!(columns(0), Vec::<usize>::new());
        assert_eq!(columns(1), [1]);
        assert_eq!(columns(2), [1, 1]);
        assert_eq!(columns(3), [1, 2]);
        assert_eq!(columns(4), [2, 2]);
        assert_eq!(columns(5), [1, 2, 2]);
        assert_eq!(columns(7), [2, 2, 3]);
    }

    #[test]
    fn layout_fills_the_area_with_gaps() {
        let mut state = MosaicState::default();
        let area = Rect::new(0.0, 0.0, 1006.0, 600.0);
        let panes = layout(&mut state, 0, area, &ids(3), 6.0, &[30.0; 3], 1.0);
        assert_eq!(panes.len(), 3);
        assert_eq!(panes[0].frame, Rect::new(0.0, 0.0, 500.0, 600.0));
        assert_eq!(panes[1].frame.x, 506.0);
        assert_eq!(panes[1].frame.right(), 1006.0);
        assert_eq!(panes[2].frame.bottom(), 600.0);
        assert_eq!(panes[1].frame.bottom() + 6.0, panes[2].frame.y);
        assert_eq!(panes[0].content.y, 30.0);
        // One gutter between the columns, one between the stacked rows.
        assert_eq!(state.gutters.len(), 2);
    }

    #[test]
    fn each_group_keeps_its_own_weights() {
        let mut state = MosaicState::default();
        let area = Rect::new(0.0, 0.0, 1006.0, 600.0);
        layout(&mut state, 1, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        layout(&mut state, 2, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        state.drag_gutter(1, Gutter { col: 0, row: None }, 303.0, 6.0);
        let first = layout(&mut state, 1, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        let second = layout(&mut state, 2, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        assert!((first[0].frame.w - 300.0).abs() <= 1.0);
        assert_eq!(second[0].frame.w, 500.0);
    }

    #[test]
    fn gutters_move_the_weights_within_bounds() {
        let mut state = MosaicState::default();
        let area = Rect::new(0.0, 0.0, 1006.0, 600.0);
        layout(&mut state, 0, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        let g = Gutter { col: 0, row: None };
        state.drag_gutter(0, g, 303.0, 6.0);
        let panes = layout(&mut state, 0, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        assert!((panes[0].frame.w - 300.0).abs() <= 1.0, "{:?}", panes[0]);
        state.drag_gutter(0, g, 0.0, 6.0);
        let GroupLayout::Auto(weights) = &state.layouts[&0];
        assert!(weights.cols[0] >= MIN_WEIGHT);
        assert!((weights.cols.iter().sum::<f32>() - 2.0).abs() < 1e-4);
    }

    #[test]
    fn panes_and_slots_are_found() {
        let mut state = MosaicState::default();
        let area = Rect::new(0.0, 0.0, 1006.0, 600.0);
        state.panes = layout(&mut state, 0, area, &ids(2), 6.0, &[30.0; 2], 1.0);
        assert_eq!(state.pane_at(10.0, 10.0), Some(TabId(1)));
        assert_eq!(state.pane_at(503.0, 10.0), None);
        assert_eq!(state.nearest_slot(900.0, 300.0), Some(1));
    }
}
