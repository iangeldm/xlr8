//! The Graph section of the Source Control panel (SPEC 17): the commit
//! history at the bottom of the panel, resizable by its top edge, with a
//! bar (scope Current/All, Fetch, Pull, Push, Refresh) and virtualized
//! rows: lanes with orthogonal rounded connectors, the commit's dot, ref
//! badges, subject, author and age. Pages load as the scroll nears the end.

use std::time::Instant;

use winit::window::CursorIcon;

use crate::scm::graph::{
    CommitFile, EdgeKind, GraphPage, GraphRow, GraphScope, LaneState, RefBadge,
};
use crate::ui::design::{
    CAPTION, ICON_SM, LABEL, LABEL_STRONG, SPACE, StateAlpha, metric_control_h,
    metric_row_compact_h, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::{self, Painter};

/// Default height of the section, logical pixels.
pub const DEFAULT_HEIGHT: f32 = 240.0;
/// Smallest height while open.
pub const MIN_HEIGHT: f32 = 96.0;
/// Width of one lane, logical pixels.
const LANE_W: f32 = 12.0;
/// Rows from the end that ask for the next page.
const PREFETCH_ROWS: usize = 30;

/// A button of the Graph bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GraphButton {
    Scope(GraphScope),
    Fetch,
    Pull,
    Push,
    Refresh,
    /// The section's title: folds it.
    Fold,
}

/// The section's state between frames (in memory only).
#[derive(Debug, Clone)]
pub struct GraphState {
    pub scope: GraphScope,
    pub rows: Vec<GraphRow>,
    /// Lanes open after the loaded rows (for the next page).
    pub lanes: LaneState,
    pub has_more: bool,
    /// The page request in flight (its `scm-worker` id).
    pub loading: Option<u64>,
    /// It is the first page again: it takes the place of the loaded rows.
    pub reloading: bool,
    /// Height while open, logical pixels.
    pub height: f32,
    pub collapsed: bool,
    pub scroll_y: f32,
    pub max_scroll: f32,
    pub list_rect: Rect,
    pub row_h: f32,
    /// The section's whole rectangle last frame.
    pub rect: Rect,
    /// The commit whose files are shown under it.
    pub expanded: Option<String>,
    /// Files of the commits listed so far, by hash.
    pub files: std::collections::HashMap<String, Vec<CommitFile>>,
}

/// A row of the list: a commit, or a file of the expanded commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphItem {
    Commit(usize),
    File(usize, usize),
}

impl GraphState {
    /// The rows shown: each commit, the expanded one followed by its files
    /// (once listed).
    pub fn items(&self) -> Vec<GraphItem> {
        let mut items = Vec::with_capacity(self.rows.len() + 8);
        for (i, row) in self.rows.iter().enumerate() {
            items.push(GraphItem::Commit(i));
            if self.expanded.as_deref() == Some(row.hash.as_str())
                && let Some(files) = self.files.get(&row.hash)
            {
                items.extend((0..files.len()).map(|j| GraphItem::File(i, j)));
            }
        }
        items
    }
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            scope: GraphScope::Current,
            rows: Vec::new(),
            lanes: LaneState::default(),
            has_more: false,
            loading: None,
            reloading: false,
            height: DEFAULT_HEIGHT,
            collapsed: false,
            scroll_y: 0.0,
            max_scroll: 0.0,
            list_rect: Rect::default(),
            row_h: 0.0,
            rect: Rect::default(),
            expanded: None,
            files: std::collections::HashMap::new(),
        }
    }
}

impl GraphState {
    /// Drops the loaded rows (a new scope, or the repo changed).
    pub fn reset(&mut self) {
        self.rows.clear();
        self.expanded = None;
        self.files.clear();
        self.lanes = LaneState::default();
        self.has_more = false;
        self.loading = None;
        self.reloading = false;
        self.scroll_y = 0.0;
    }

    /// The page asked for arrived.
    pub fn take_page(&mut self, page: GraphPage, lanes: LaneState) {
        self.loading = None;
        if std::mem::take(&mut self.reloading) {
            self.rows = page.rows;
            // The files of a commit never change.
            let rows = &self.rows;
            let listed = |hash: &String| rows.iter().any(|r| r.hash == *hash);
            self.files.retain(|hash, _| listed(hash));
            self.expanded.take_if(|hash| !listed(hash));
        } else {
            self.rows.extend(page.rows);
        }
        self.lanes = lanes;
        self.has_more = page.has_more;
    }

    pub fn scroll_by(&mut self, delta_px: f32) -> bool {
        let next = (self.scroll_y + delta_px).clamp(0.0, self.max_scroll);
        if (next - self.scroll_y).abs() < 0.5 {
            return false;
        }
        self.scroll_y = next;
        true
    }

    /// Whether the scroll is near the end of the loaded rows and another
    /// page exists (and none is loading).
    pub fn wants_more(&self) -> bool {
        if !self.has_more || self.loading.is_some() || self.collapsed {
            return false;
        }
        if self.row_h <= 0.0 {
            return false;
        }
        let last_visible = ((self.scroll_y + self.list_rect.h) / self.row_h).ceil() as usize;
        last_visible + PREFETCH_ROWS >= self.rows.len()
    }

    /// The height the section takes in a panel area `avail` tall (logical
    /// header height `header_h`).
    pub fn wanted_height(&self, avail: f32, header_h: f32, scale: f32) -> f32 {
        if self.collapsed {
            return header_h;
        }
        let max = (avail * 0.75).max(header_h);
        (self.height * scale).clamp((MIN_HEIGHT * scale).min(max), max)
    }
}

/// A lane's color: the ANSI palette in turn.
fn lane_color(p: &Painter, lane: u16) -> [f32; 4] {
    const ORDER: [usize; 6] = [4, 5, 6, 2, 3, 1];
    let ansi = p.theme.ansi.to_array();
    rgba(ansi[ORDER[usize::from(lane) % ORDER.len()]], 1.0)
}

/// A quarter circle of radius `r` (stroke `w`) as the rounded corner of an
/// orthogonal connector: the outline of a rounded square clipped to the
/// quadrant `(dx, dy)` (`-1`/`1`) around `(cx, cy)`.
#[allow(clippy::too_many_arguments)]
fn corner(
    p: &mut Painter,
    cx: f32,
    cy: f32,
    r: f32,
    w: f32,
    dx: f32,
    dy: f32,
    color: [f32; 4],
    clip: Rect,
) {
    // The circle's center sits inside the turn.
    let center_x = cx + dx * r;
    let center_y = cy + dy * r;
    let square = Rect::new(
        center_x - r - w * 0.5,
        center_y - r - w * 0.5,
        2.0 * r + w,
        2.0 * r + w,
    );
    let quad = Rect::new(
        if dx > 0.0 { center_x - r - w } else { center_x },
        if dy > 0.0 { center_y - r - w } else { center_y },
        r + w,
        r + w,
    );
    p.rect(
        square,
        [0.0; 4],
        Some(color),
        r + w * 0.5,
        quad.intersect(clip),
    );
}

/// Draws the lanes and edges of `row` in `cell` (its graph column).
fn paint_lanes(p: &mut Painter, row: &GraphRow, cell: Rect, clip: Rect) {
    let lane_w = p.s(LANE_W);
    let w = p.s(1.5).max(1.0);
    let r = (lane_w * 0.5).floor().max(2.0);
    let x_of = |lane: u16| cell.x + (f32::from(lane) + 0.5) * lane_w;
    let top = cell.y;
    let mid = cell.y + cell.h * 0.5;
    let bottom = cell.bottom();
    let vline = |p: &mut Painter, x: f32, y0: f32, y1: f32, color| {
        if y1 > y0 {
            p.rect(
                Rect::new(x - w * 0.5, y0, w, y1 - y0),
                color,
                None,
                0.0,
                clip,
            );
        }
    };
    let hline = |p: &mut Painter, x0: f32, x1: f32, y: f32, color| {
        let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        if b > a {
            p.rect(Rect::new(a, y - w * 0.5, b - a, w), color, None, 0.0, clip);
        }
    };
    let dot_x = x_of(row.lane);
    for e in &row.edges {
        let (xf, xt) = (x_of(e.from_lane), x_of(e.to_lane));
        match e.kind {
            EdgeKind::Straight => {
                let color = lane_color(p, e.from_lane);
                vline(p, xf, top, bottom, color);
            }
            EdgeKind::MergeIn => {
                let color = lane_color(p, e.from_lane);
                if e.from_lane == e.to_lane {
                    vline(p, xf, top, mid, color);
                } else {
                    // Down the child's lane, a turn, across to the dot.
                    let dir = if xt > xf { 1.0 } else { -1.0 };
                    vline(p, xf, top, mid - r, color);
                    corner(p, xf, mid - r, r, w, dir, 0.0, color, clip);
                    hline(p, xf + dir * r, xt, mid, color);
                }
            }
            EdgeKind::BranchOut => {
                let color = lane_color(p, e.to_lane);
                if e.from_lane == e.to_lane {
                    vline(p, xf, mid, bottom, color);
                } else {
                    // Across from the dot, a turn, down the parent's lane.
                    let dir = if xt > xf { 1.0 } else { -1.0 };
                    hline(p, xf, xt - dir * r, mid, color);
                    corner(p, xt - dir * r, mid, r, w, 0.0, 1.0, color, clip);
                    vline(p, xt, mid + r, bottom, color);
                }
            }
        }
    }
    // The commit's dot (a ring for merges).
    let d = p.s(7.0).max(5.0);
    let dot = Rect::new(dot_x - d * 0.5, mid - d * 0.5, d, d);
    let color = lane_color(p, row.lane);
    if row.parents.len() > 1 {
        let bg = rgba(p.theme.background, 1.0);
        p.rect(dot, bg, Some(color), d * 0.5, clip);
    } else {
        p.rect(dot, color, None, d * 0.5, clip);
    }
}

/// A badge: its text in a pill, styled by kind. Returns its width.
fn badge(p: &mut Painter, badge: &RefBadge, x: f32, row: Rect, max_w: f32, clip: Rect) -> f32 {
    let t = *p.tokens();
    let (text, fill, border, fg) = match badge {
        RefBadge::Head => (
            "HEAD".to_owned(),
            rgba(t.accent, 1.0),
            None,
            rgba(t.on_accent, 1.0),
        ),
        RefBadge::LocalBranch(n) => (n.clone(), rgba(t.accent_soft, 1.0), None, p.fg(0.95)),
        RefBadge::RemoteBranch(n) => (
            n.clone(),
            [0.0; 4],
            Some(rgba(t.border, 1.0)),
            rgba(t.text_muted, 1.0),
        ),
        RefBadge::Tag(n) => (n.clone(), p.fg(StateAlpha::SELECTED), None, p.fg(0.9)),
    };
    let icon_px = p.s(ICON_SM) * 0.8;
    let tag = matches!(badge, RefBadge::Tag(_));
    let pad = p.s(SPACE[1]);
    let shaped = p.styled(&text, CAPTION, Some((max_w - pad * 2.0).max(0.0)));
    let w = (shaped.width + pad * 2.0 + if tag { icon_px + pad } else { 0.0 }).ceil();
    let h = p.s(CAPTION.line()) + p.s(2.0);
    let pill = Rect::new(x, row.y + ((row.h - h) * 0.5).floor(), w, h);
    p.rect(pill, fill, border, p.s(4.0), clip);
    let mut tx = pill.x + pad;
    if tag {
        p.icon(
            Icon::History,
            Rect::new(tx, pill.y, icon_px, pill.h),
            icon_px,
            fg,
            clip,
        );
        tx += icon_px + pad;
    }
    p.emit_centered_y(&shaped, tx, pill.y, pill.h, fg, clip);
    w
}

/// A file of the expanded commit: the lanes that go on below the commit,
/// then the file's icon, name, folder and `+N −M`.
#[allow(clippy::too_many_arguments)]
fn file_row(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    commit: &GraphRow,
    file: &CommitFile,
    at: (usize, usize),
    rect: Rect,
    cell: Rect,
    list: Rect,
    now: Instant,
) {
    let t = *p.tokens();
    let clip = rect.intersect(list);
    let id = WidgetId::ScmGraphFile(
        u32::try_from(at.0).unwrap_or(u32::MAX),
        u32::try_from(at.1).unwrap_or(u32::MAX),
    );
    hits.push(HitRegion {
        id,
        rect: clip,
        cursor: CursorIcon::Pointer,
        tooltip: Some(match &file.old_path {
            Some(old) => format!("{old} \u{2192} {}", file.path),
            None => file.path.clone(),
        }),
        enabled: true,
    });
    let hover = ui_state.hover_t(id, now);
    if hover > 0.001 {
        let tint = p.hover_fill(hover);
        p.rect(rect, tint, None, p.s(radius_md()), list);
    }
    // The lanes leaving the commit downwards keep going through its files.
    let lane_w = p.s(LANE_W);
    let w = p.s(1.5).max(1.0);
    let mut lanes: Vec<u16> = commit
        .edges
        .iter()
        .filter(|e| e.kind != EdgeKind::MergeIn)
        .map(|e| e.to_lane)
        .collect();
    lanes.sort_unstable();
    lanes.dedup();
    for lane in lanes {
        let x = cell.x + (f32::from(lane) + 0.5) * lane_w;
        let color = lane_color(p, lane);
        p.rect(
            Rect::new(x - w * 0.5, rect.y, w, rect.h),
            color,
            None,
            0.0,
            clip,
        );
    }
    let icon_px = p.s(ICON_SM);
    let (dir, name) = file
        .path
        .rsplit_once('/')
        .unwrap_or(("", file.path.as_str()));
    let x = cell.right() + p.s(SPACE[3]);
    p.file_icon(
        crate::ui::files::file_icons::file_icon(name),
        Rect::new(x, rect.y, icon_px, rect.h),
        icon_px,
        1.0,
        clip,
    );
    let mut right = rect.right() - p.s(SPACE[2]);
    let (plus, minus) = match file.stat {
        Some((a, d)) => (
            (a > 0).then(|| format!("+{a}")),
            (d > 0).then(|| format!("\u{2212}{d}")),
        ),
        None => (Some("binary".to_owned()), None),
    };
    for (text, color) in [(minus, t.git_deleted), (plus, t.git_added)] {
        if let Some(text) = text {
            let shaped = p.styled(&text, CAPTION, None);
            right -= shaped.width.ceil();
            p.emit_centered_y(&shaped, right, rect.y, rect.h, rgba(color, 1.0), clip);
            right -= p.s(SPACE[1]);
        }
    }
    let name_x = x + icon_px + p.s(SPACE[2]);
    let avail = (right - p.s(SPACE[2]) - name_x).max(0.0);
    if avail > 4.0 {
        let shaped = p.styled(name, LABEL, Some(avail));
        let fg = p.fg(0.9);
        p.emit_centered_y(&shaped, name_x, rect.y, rect.h, fg, clip);
        let dir_x = name_x + shaped.width + p.s(SPACE[2]);
        if !dir.is_empty() && right - dir_x > p.s(SPACE[5]) {
            let d = p.styled(dir, CAPTION, Some(right - dir_x));
            p.emit_centered_y(&d, dir_x, rect.y, rect.h, rgba(t.text_muted, 1.0), clip);
        }
    }
}

/// The tooltip of a commit: full hash, author and email, absolute date and
/// the whole message.
pub fn commit_tooltip(row: &GraphRow, offset_secs: i32) -> String {
    let date = crate::localtime::date_string(row.time, offset_secs);
    let time = crate::localtime::time_string(row.time, offset_secs);
    let mut text = format!(
        "{}\n{} <{}>\n{date} {time}\n\n{}",
        row.hash, row.author, row.email, row.subject
    );
    if !row.body.is_empty() {
        text.push_str("\n\n");
        text.push_str(&row.body);
    }
    text
}

/// Draws the section in `rect` (its top edge resizes it).
#[allow(clippy::too_many_arguments)]
pub fn render_graph(
    p: &mut Painter,
    state: &mut GraphState,
    ui_state: &UiState,
    rect: Rect,
    busy_sync: bool,
    now: Instant,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    state.rect = rect;
    state.list_rect = Rect::default();
    state.row_h = p.s(metric_row_compact_h());
    if rect.h <= 0.0 {
        return;
    }
    // The top edge: a hairline and the resize handle.
    let line = p.hairline();
    p.rect(
        Rect::new(rect.x, rect.y, rect.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        rect,
    );
    if !state.collapsed {
        let grip = p.s(SPACE[2]);
        hits.push(HitRegion {
            id: WidgetId::ScmGraphResize,
            rect: Rect::new(rect.x, rect.y - grip * 0.5, rect.w, grip),
            cursor: CursorIcon::RowResize,
            tooltip: None,
            enabled: true,
        });
    }

    // The bar.
    let pad = p.s(SPACE[2]);
    let bar = Rect::new(
        rect.x + pad,
        rect.y + line,
        (rect.w - pad * 2.0).max(0.0),
        p.s(metric_control_h()),
    );
    let icon_px = p.s(ICON_SM);
    let btn = bar.h;
    let mut right = bar.right();
    for (button, icon, tip) in [
        (GraphButton::Refresh, Icon::RotateCw, "Refresh Graph"),
        (GraphButton::Push, Icon::Upload, "Push"),
        (GraphButton::Pull, Icon::Download, "Pull"),
        (GraphButton::Fetch, Icon::ArrowDown, "Fetch"),
    ] {
        right -= btn;
        let slot = Rect::new(right, bar.y, btn, btn);
        if busy_sync && button != GraphButton::Refresh {
            continue;
        }
        widgets::bar_button(
            p,
            ui_state,
            hits,
            slot,
            icon,
            icon_px,
            WidgetId::ScmGraphButton(button),
            false,
            Some(tip.to_owned()),
            rect,
        );
    }
    // Scope: Current | All.
    for scope in [GraphScope::All, GraphScope::Current] {
        let label = match scope {
            GraphScope::Current => "Current",
            GraphScope::All => "All",
        };
        let shaped = p.styled(label, CAPTION, None);
        let w = (shaped.width + p.s(SPACE[2]) * 2.0).ceil();
        right -= w + p.s(SPACE[1]);
        let slot = Rect::new(right, bar.y + p.s(SPACE[1]), w, bar.h - p.s(SPACE[1]) * 2.0);
        let id = WidgetId::ScmGraphButton(GraphButton::Scope(scope));
        let selected = state.scope == scope;
        if selected {
            p.rect(slot, rgba(t.accent_soft, 1.0), None, p.s(radius_md()), rect);
        } else if ui_state.hovered == Some(id) {
            let tint = p.hover_fill(1.0);
            p.rect(slot, tint, None, p.s(radius_md()), rect);
        }
        let color = if selected {
            p.fg(1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.emit_centered_y(&shaped, slot.x + p.s(SPACE[2]), slot.y, slot.h, color, rect);
        hits.push(HitRegion {
            id,
            rect: slot,
            cursor: CursorIcon::Pointer,
            tooltip: Some(match scope {
                GraphScope::Current => "The current branch and its upstream".to_owned(),
                GraphScope::All => "Every branch and tag".to_owned(),
            }),
            enabled: true,
        });
    }
    // Title (folds the section).
    let fold_id = WidgetId::ScmGraphButton(GraphButton::Fold);
    let title_rect = Rect::new(
        bar.x,
        bar.y,
        (right - bar.x - p.s(SPACE[1])).max(0.0),
        bar.h,
    );
    hits.push(HitRegion {
        id: fold_id,
        rect: title_rect,
        cursor: CursorIcon::Pointer,
        tooltip: None,
        enabled: true,
    });
    let chevron = if state.collapsed {
        Icon::ChevronRight
    } else {
        Icon::ChevronDown
    };
    let slot = Rect::new(bar.x + p.s(SPACE[1]), bar.y, icon_px, bar.h);
    p.icon(chevron, slot, icon_px, rgba(t.text_muted, 1.0), rect);
    let title = p.styled(
        "GRAPH",
        LABEL_STRONG,
        Some((title_rect.right() - slot.right()).max(0.0)),
    );
    let fg = rgba(t.text_muted, 1.0);
    p.emit_centered_y(&title, slot.right() + p.s(SPACE[1]), bar.y, bar.h, fg, rect);
    if state.collapsed {
        return;
    }

    let list = Rect::new(
        rect.x,
        bar.bottom(),
        rect.w,
        (rect.bottom() - bar.bottom()).max(0.0),
    );
    state.list_rect = list;
    if state.rows.is_empty() {
        if state.loading.is_some() {
            widgets::spinner(
                p,
                Rect::new(list.x, list.y, list.w, p.s(metric_control_h()) * 2.0),
                icon_px,
                rgba(t.text_muted, 1.0),
                list,
                now,
            );
        } else {
            let shaped = p.styled("No commits yet", CAPTION, None);
            p.emit_centered_y(
                &shaped,
                list.x + pad * 2.0,
                list.y,
                p.s(metric_control_h()),
                rgba(t.text_muted, 1.0),
                list,
            );
        }
        return;
    }
    let row_h = state.row_h;
    let extra = usize::from(state.has_more);
    let items = state.items();
    state.max_scroll = ((items.len() + extra) as f32 * row_h - list.h).max(0.0);
    state.scroll_y = state.scroll_y.clamp(0.0, state.max_scroll);
    let first = (state.scroll_y / row_h).floor() as usize;
    let visible = (list.h / row_h).ceil() as usize + 1;
    // The lane column is as wide as the widest visible row needs.
    let lanes = state
        .rows
        .iter()
        .skip(first)
        .take(visible)
        .map(|r| {
            r.edges
                .iter()
                .map(|e| e.from_lane.max(e.to_lane))
                .chain(std::iter::once(r.lane))
                .max()
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0);
    let graph_w = (f32::from(lanes) + 1.0) * p.s(LANE_W);
    let offset = crate::localtime::cached_offset_secs();
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    for (slot, item) in items.iter().enumerate().skip(first).take(visible) {
        let rect_row = Rect::new(
            list.x + pad,
            list.y + slot as f32 * row_h - state.scroll_y,
            (list.w - pad * 2.0).max(0.0),
            row_h,
        );
        let clip = rect_row.intersect(list);
        if clip.is_empty() {
            continue;
        }
        let i = match *item {
            GraphItem::Commit(i) => i,
            GraphItem::File(i, j) => {
                let Some(row) = state.rows.get(i) else {
                    continue;
                };
                let Some(file) = state.files.get(&row.hash).and_then(|f| f.get(j)) else {
                    continue;
                };
                let cell = Rect::new(rect_row.x, rect_row.y, graph_w, row_h);
                file_row(
                    p,
                    ui_state,
                    hits,
                    row,
                    file,
                    (i, j),
                    rect_row,
                    cell,
                    list,
                    now,
                );
                continue;
            }
        };
        let Some(row) = state.rows.get(i) else {
            continue;
        };
        let expanded = state.expanded.as_deref() == Some(row.hash.as_str());
        if expanded {
            p.rect(
                rect_row,
                rgba(t.accent_soft, 0.6),
                None,
                p.s(radius_md()),
                list,
            );
        }
        let id = WidgetId::ScmGraphRow(u32::try_from(i).unwrap_or(u32::MAX));
        hits.push(HitRegion {
            id,
            rect: clip,
            cursor: CursorIcon::Pointer,
            tooltip: Some(commit_tooltip(row, offset)),
            enabled: true,
        });
        let hover = ui_state.hover_t(id, now);
        if hover > 0.001 {
            let tint = p.hover_fill(hover);
            p.rect(rect_row, tint, None, p.s(radius_md()), list);
        }
        // Lanes fill the row's full height (no gaps between rows).
        let cell = Rect::new(rect_row.x, rect_row.y, graph_w, row_h);
        paint_lanes(p, row, cell, list);
        // Author and age on the right.
        let mut right = rect_row.right() - p.s(SPACE[2]);
        let age = super::branch_picker::relative_time(row.time, now_secs);
        let meta = p.styled(
            &format!("{} \u{b7} {age}", row.author),
            CAPTION,
            Some(rect_row.w * 0.35),
        );
        right -= meta.width.ceil();
        p.emit_centered_y(
            &meta,
            right,
            rect_row.y,
            row_h,
            rgba(t.text_muted, 1.0),
            clip,
        );
        right -= p.s(SPACE[3]);
        // Badges, then the subject.
        let mut x = cell.right() + p.s(SPACE[2]);
        for b in &row.refs {
            if right - x < p.s(SPACE[7]) {
                break;
            }
            let w = badge(p, b, x, rect_row, (right - x) * 0.5, clip);
            x += w + p.s(SPACE[1]);
        }
        if right - x > 4.0 {
            let subject = p.styled(&row.subject, LABEL, Some(right - x));
            let fg = p.fg(0.92);
            p.emit_centered_y(&subject, x, rect_row.y, row_h, fg, clip);
        }
    }
    // The row of the page being loaded.
    if state.has_more {
        let y = list.y + items.len() as f32 * row_h - state.scroll_y;
        let slot = Rect::new(list.x, y, list.w, row_h);
        if !slot.intersect(list).is_empty() {
            widgets::spinner(p, slot, icon_px * 0.8, rgba(t.text_muted, 1.0), list, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(hash: &str) -> GraphRow {
        GraphRow {
            hash: hash.to_owned(),
            parents: Vec::new(),
            subject: "Subject".to_owned(),
            body: "Body line".to_owned(),
            author: "Ana".to_owned(),
            email: "ana@example.com".to_owned(),
            time: 0,
            refs: Vec::new(),
            lane: 0,
            edges: Vec::new(),
        }
    }

    #[test]
    fn tooltip_has_hash_author_date_and_message() {
        let text = commit_tooltip(&row("0123abcd"), 0);
        assert_eq!(
            text,
            "0123abcd\nAna <ana@example.com>\n1970-01-01 00:00:00\n\nSubject\n\nBody line"
        );
    }

    #[test]
    fn more_pages_load_near_the_end() {
        let mut state = GraphState {
            rows: (0..100).map(|i| row(&i.to_string())).collect(),
            has_more: true,
            row_h: 20.0,
            list_rect: Rect::new(0.0, 0.0, 100.0, 200.0),
            ..GraphState::default()
        };
        assert!(!state.wants_more(), "10 rows shown of 100");
        state.scroll_y = 20.0 * 65.0;
        assert!(state.wants_more());
        state.loading = Some(1);
        assert!(!state.wants_more(), "one page at a time");
        state.loading = None;
        state.has_more = false;
        assert!(!state.wants_more());
    }

    #[test]
    fn the_expanded_commit_lists_its_files_under_it() {
        let mut state = GraphState {
            rows: vec![row("a"), row("b"), row("c")],
            ..GraphState::default()
        };
        assert_eq!(state.items().len(), 3);
        state.expanded = Some("b".to_owned());
        assert_eq!(state.items().len(), 3, "files not listed yet");
        let file = |p: &str| CommitFile {
            path: p.to_owned(),
            old_path: None,
            stat: Some((1, 0)),
        };
        state
            .files
            .insert("b".to_owned(), vec![file("x"), file("y")]);
        assert_eq!(
            state.items(),
            [
                GraphItem::Commit(0),
                GraphItem::Commit(1),
                GraphItem::File(1, 0),
                GraphItem::File(1, 1),
                GraphItem::Commit(2)
            ]
        );
        state.reset();
        assert!(state.expanded.is_none() && state.files.is_empty());
    }

    #[test]
    fn height_is_clamped_to_the_area() {
        let state = GraphState::default();
        assert_eq!(state.wanted_height(1000.0, 30.0, 1.0), DEFAULT_HEIGHT);
        assert_eq!(state.wanted_height(200.0, 30.0, 1.0), 150.0);
        let folded = GraphState {
            collapsed: true,
            ..GraphState::default()
        };
        assert_eq!(folded.wanted_height(1000.0, 30.0, 1.0), 30.0);
    }
}
