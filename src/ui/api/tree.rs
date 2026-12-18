//! The «API» tab of the tools panel (SPEC 28): project and environment
//! selectors, the filter and the tree of folders and endpoints.

use std::collections::HashSet;

use crate::api::model::{ApiProject, Item, Method};
use crate::config::theme::Rgb;
use crate::ui::design::{
    BODY, BODY_MEDIUM, CAPTION, ICON_LG, ICON_SM, LABEL, SPACE, TITLE, TypeStyle, metric_control_h,
    metric_row_compact_h, radius_lg, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::fuzzy_score;
use crate::ui::settings::controls::LineEdit;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::{ApiWidget, hit, method_color};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Folder { expanded: bool },
    Endpoint(Method),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub id: String,
    pub depth: u16,
    pub kind: RowKind,
    pub name: String,
    /// Endpoints under a folder.
    pub count: usize,
}

fn endpoints(items: &[Item]) -> usize {
    items
        .iter()
        .map(|i| match i {
            Item::Folder { items, .. } => endpoints(items),
            Item::Endpoint(_) => 1,
        })
        .sum()
}

/// The visible rows of `project`. With a filter, matching endpoints (by name
/// or URL) and the folders that hold them.
pub fn rows(project: &ApiProject, expanded: &HashSet<String>, filter: &str) -> Vec<TreeRow> {
    fn walk(
        items: &[Item],
        depth: u16,
        expanded: &HashSet<String>,
        filter: &str,
        out: &mut Vec<TreeRow>,
    ) {
        for item in items {
            match item {
                Item::Folder {
                    id, name, items, ..
                } => {
                    let open = !filter.is_empty() || expanded.contains(id);
                    let at = out.len();
                    out.push(TreeRow {
                        id: id.clone(),
                        depth,
                        kind: RowKind::Folder { expanded: open },
                        name: name.clone(),
                        count: endpoints(items),
                    });
                    if open {
                        walk(items, depth + 1, expanded, filter, out);
                    }
                    // Nothing inside matched.
                    if !filter.is_empty()
                        && out.len() == at + 1
                        && fuzzy_score(filter, name).is_none()
                    {
                        out.pop();
                    }
                }
                Item::Endpoint(e) => {
                    if filter.is_empty()
                        || fuzzy_score(filter, &e.name).is_some()
                        || fuzzy_score(filter, &e.url).is_some()
                    {
                        out.push(TreeRow {
                            id: e.id.clone(),
                            depth,
                            kind: RowKind::Endpoint(e.method),
                            name: e.name.clone(),
                            count: 0,
                        });
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(&project.items, 0, expanded, filter, &mut out);
    out
}

/// What the panel's keyboard edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renaming {
    Item(String),
    Project,
    /// The auth secret of a folder: `(folder, keyring field)`.
    Secret(String, &'static str),
}

/// A row being dragged.
#[derive(Debug, Clone, PartialEq)]
pub struct RowDrag {
    pub id: String,
    pub start_y: f32,
    pub y: f32,
    pub active: bool,
}

/// Where a dragged row would land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropTarget {
    /// `None`: the root.
    pub folder: Option<String>,
    pub index: usize,
}

/// The panel's state; empty while the client is closed.
#[derive(Debug, Default)]
pub struct ApiPanel {
    pub rows: Vec<TreeRow>,
    /// The selected project's name; `None` without one.
    pub project: Option<String>,
    pub environments: Vec<String>,
    pub active_env: Option<usize>,
    /// The project is a file of the repository.
    pub repo: bool,
    /// Its endpoints.
    pub requests: usize,
    /// The latest port listening in the session.
    pub port: Option<u16>,
    /// Loading, or why the project cannot be shown.
    pub message: Option<String>,
    pub read_only: bool,
    pub filter: String,
    pub filter_focused: bool,
    pub cursor: Option<String>,
    pub rename: Option<(Renaming, LineEdit)>,
    pub drag: Option<RowDrag>,
    /// First row shown.
    pub first: usize,
    pub list: Rect,
    pub row_h: f32,
}

impl ApiPanel {
    fn visible(&self) -> usize {
        (self.list.h / self.row_h.max(1.0)) as usize
    }

    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.rows.len().saturating_sub(self.visible().max(1));
        self.first = (self.first as i64 + i64::from(delta)).clamp(0, max as i64) as usize;
    }

    pub fn cursor_index(&self) -> Option<usize> {
        let id = self.cursor.as_deref()?;
        self.rows.iter().position(|r| r.id == id)
    }

    /// Moves the cursor by `delta` rows and keeps it on screen.
    pub fn move_cursor(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let next = match self.cursor_index() {
            Some(i) => i.saturating_add_signed(delta).min(self.rows.len() - 1),
            None => 0,
        };
        self.cursor = Some(self.rows[next].id.clone());
        let visible = self.visible().max(1);
        if next < self.first {
            self.first = next;
        } else if next >= self.first + visible {
            self.first = next + 1 - visible;
        }
    }

    /// Where a row dropped at `y` goes.
    pub fn drop_target(&self, project: &ApiProject, y: f32) -> Option<DropTarget> {
        let at = self.first as f32 + (y - self.list.y) / self.row_h.max(1.0);
        if at < 0.0 {
            return None;
        }
        let index = at as usize;
        let Some(row) = self.rows.get(index) else {
            return Some(DropTarget {
                folder: None,
                index: project.items.len(),
            });
        };
        let into = at.fract();
        // The middle of a folder drops into it.
        if matches!(row.kind, RowKind::Folder { .. }) && (0.25..0.75).contains(&into) {
            return Some(DropTarget {
                folder: Some(row.id.clone()),
                index: usize::MAX,
            });
        }
        let (folder, position) = project.position(&row.id)?;
        Some(DropTarget {
            folder,
            index: position + usize::from(into >= 0.5),
        })
    }
}

/// A labeled button of the app's set, filling `rect`.
fn button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    widget: ApiWidget,
    rect: Rect,
    label: &str,
    kind: ButtonKind,
) {
    widgets::button_in_rect(
        p,
        ui,
        hits,
        rect,
        label,
        kind,
        WidgetId::Api(widget),
        None,
        rect,
    );
}

fn icon_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    widget: ApiWidget,
    rect: Rect,
    icon: Icon,
    tip: &str,
) {
    let t = *p.tokens();
    let radius = p.s(radius_md());
    p.rect(
        rect,
        rgba(t.fill, 1.0),
        Some(rgba(t.border, 1.0)),
        radius,
        rect,
    );
    if ui.hovered == Some(WidgetId::Api(widget)) {
        let tint = p.hover_fill(1.0);
        p.rect(rect, tint, None, radius, rect);
    }
    let size = p.s(ICON_SM);
    p.icon(icon, rect, size, rgba(t.text_muted, 1.0), rect);
    hit(hits, widget, rect);
    if let Some(last) = hits.last_mut() {
        last.tooltip = Some(tip.to_owned());
    }
}

/// The color of an environment by the usual names.
fn environment_color(p: &Painter, name: &str) -> Rgb {
    let t = p.tokens();
    let name = name.to_lowercase();
    if name.starts_with("prod") {
        t.error
    } else if name.starts_with("stag") || name.starts_with("test") || name.starts_with("qa") {
        t.warning
    } else if name.starts_with("local") || name.starts_with("dev") {
        t.success
    } else {
        t.accent
    }
}

/// One line of centered text; returns the y after it.
fn centered(p: &mut Painter, text: &str, style: TypeStyle, area: Rect, y: f32, color: Rgb) -> f32 {
    let shaped = p.styled(text, style, Some(area.w));
    let x = area.x + ((area.w - shaped.width) * 0.5).floor().max(0.0);
    p.emit(&shaped, x, y, rgba(color, 1.0), area);
    y + shaped.height
}

/// No project yet: what it is, and the two ways to get one.
fn empty(p: &mut Painter, ui: &UiState, hits: &mut Vec<HitRegion>, area: Rect, y: f32) {
    let t = *p.tokens();
    let foreground = p.theme.foreground;
    let gap = p.s(SPACE[3]);
    let h = p.s(metric_control_h());
    let side = p.s(52.0);
    let tile = Rect::new(
        area.x + ((area.w - side) * 0.5).floor(),
        y + p.s(SPACE[6]),
        side,
        side,
    );
    let radius = p.s(radius_lg());
    p.rect(tile, rgba(t.accent_soft, 1.0), None, radius, area);
    let icon = p.s(ICON_LG * 0.75);
    p.icon(Icon::FileCode, tile, icon, rgba(t.accent, 1.0), area);
    let mut y = tile.bottom() + gap * 2.0;
    y = centered(p, "No API projects yet", TITLE, area, y, foreground) + gap;
    y = centered(
        p,
        "A project keeps requests, folders",
        CAPTION,
        area,
        y,
        t.text_muted,
    );
    y = centered(
        p,
        "and environments together.",
        CAPTION,
        area,
        y,
        t.text_muted,
    ) + gap * 2.0;
    let new = Rect::new(area.x, y, area.w, h);
    button(
        p,
        ui,
        hits,
        ApiWidget::NewProject,
        new,
        "New project",
        ButtonKind::Primary,
    );
    let import = Rect::new(area.x, new.bottom() + gap, area.w, h);
    button(
        p,
        ui,
        hits,
        ApiWidget::Import,
        import,
        "Import a collection",
        ButtonKind::Secondary,
    );
}

/// Draws the tab's body in `area`.
pub fn draw(
    p: &mut Painter,
    panel: &mut ApiPanel,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
    focused: bool,
) {
    let t = *p.tokens();
    let h = p.s(metric_row_compact_h());
    let control = p.s(metric_control_h()).max(h);
    let gap = p.s(SPACE[2]);
    let pad = p.s(SPACE[3]);
    let foreground = p.theme.foreground;
    let area = Rect::new(area.x + pad, area.y, (area.w - pad * 2.0).max(0.0), area.h);
    let mut y = area.y;
    let icon = p.s(ICON_SM);

    if let Some((Renaming::Secret(..), edit)) = &panel.rename {
        let dots = "*".repeat(edit.text.chars().count());
        let view = widgets::EditView {
            text: &dots,
            cursor: dots.len(),
            all_selected: false,
        };
        let rect = Rect::new(area.x, y, area.w, control);
        widgets::field_box(p, rect, true, false, area);
        widgets::field_text(p, rect, "", Some(view), "secret", UiFont::Mono, area);
        y += control + gap;
    }
    if let Some(message) = &panel.message {
        let shaped = p.styled(message, CAPTION, Some(area.w));
        p.emit(&shaped, area.x, y, rgba(t.warning, 1.0), area);
        y += shaped.height + gap;
    }
    let Some(name) = panel.project.clone() else {
        panel.list = Rect::default();
        empty(p, ui, hits, area, y);
        return;
    };

    // The project.
    let card_h = (control * 1.7).floor();
    let card = Rect::new(area.x, y, area.w, card_h);
    let radius = p.s(radius_lg());
    p.rect(
        card,
        rgba(t.fill, 1.0),
        Some(rgba(t.border, 1.0)),
        radius,
        area,
    );
    let side = (card_h - pad * 2.0).floor();
    let tile = Rect::new(card.x + pad, card.y + pad, side, side);
    p.rect(tile, rgba(t.accent, 1.0), None, p.s(radius_md()), area);
    let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let letter = p.styled(&initial, TITLE, None);
    p.emit_centered_y(
        &letter,
        tile.x + ((tile.w - letter.width) * 0.5).floor(),
        tile.y,
        tile.h,
        rgba(t.on_accent, 1.0),
        area,
    );
    let text_x = tile.right() + pad;
    let menu = Rect::new(card.right() - h - gap, card.y + (card_h - h) * 0.5, h, h);
    let text_clip = Rect::new(text_x, card.y, (menu.x - text_x).max(0.0), card_h);
    if let Some((Renaming::Project, edit)) = &panel.rename {
        let rect = Rect::new(
            text_x,
            card.y + (card_h - control) * 0.5,
            text_clip.w,
            control,
        );
        widgets::field_box(p, rect, true, false, area);
        widgets::field_text(p, rect, "", Some(edit.view()), "name", UiFont::Sans, area);
    } else {
        hit(hits, ApiWidget::ProjectSelect, card);
        if ui.hovered == Some(WidgetId::Api(ApiWidget::ProjectSelect)) {
            let tint = p.hover_fill(1.0);
            p.rect(card, tint, None, radius, area);
        }
        let half = (card_h * 0.5).floor();
        let shaped = p.styled(&name, BODY_MEDIUM, Some(text_clip.w));
        p.emit_centered_y(
            &shaped,
            text_x,
            card.y + gap,
            half - gap * 0.5,
            rgba(foreground, 1.0),
            text_clip,
        );
        let where_ = if panel.repo { "In repo" } else { "Local" };
        let plural = if panel.requests == 1 { "" } else { "s" };
        let detail = p.styled(
            &format!("{where_} · {} request{plural}", panel.requests),
            CAPTION,
            None,
        );
        p.emit_centered_y(
            &detail,
            text_x,
            card.y + half,
            half - gap,
            rgba(t.text_muted, 1.0),
            text_clip,
        );
    }
    p.icon(Icon::ChevronDown, menu, icon, rgba(t.text_muted, 1.0), area);
    hit(hits, ApiWidget::PanelMenu, menu);
    if let Some(last) = hits.last_mut() {
        last.tooltip = Some("Project actions".to_owned());
    }
    y = card.bottom() + gap;

    // Environments: one button each while they fit.
    let edit = Rect::new(area.right() - control, y, control, control);
    icon_button(
        p,
        ui,
        hits,
        ApiWidget::EnvEdit,
        edit,
        Icon::Settings,
        "Environments",
    );
    let strip = Rect::new(area.x, y, (edit.x - area.x - gap).max(0.0), control);
    let count = panel.environments.len();
    let each = strip.w / count.max(1) as f32;
    if count > 0 && each >= p.s(64.0) {
        p.rect(
            strip,
            rgba(p.theme.background, 1.0),
            Some(rgba(t.border, 1.0)),
            radius,
            area,
        );
        let inset = p.s(SPACE[1]);
        for (i, env) in panel.environments.iter().enumerate() {
            let item = Rect::new(
                strip.x + i as f32 * each + inset,
                strip.y + inset,
                each - inset * 2.0,
                strip.h - inset * 2.0,
            );
            let widget = ApiWidget::EnvPill(i as u16);
            let active = panel.active_env == Some(i);
            if active {
                p.rect(
                    item,
                    rgba(t.accent_soft, 1.0),
                    None,
                    p.s(radius_md()),
                    strip,
                );
            } else if ui.hovered == Some(WidgetId::Api(widget)) {
                let tint = p.hover_fill(1.0);
                p.rect(item, tint, None, p.s(radius_md()), strip);
            }
            let dot = p.s(7.0);
            let label = p.styled(env, LABEL, Some((item.w - dot - gap * 2.0).max(0.0)));
            let x = item.x + ((item.w - dot - gap - label.width) * 0.5).floor().max(0.0);
            let color = environment_color(p, env);
            p.rect(
                Rect::new(x, item.y + ((item.h - dot) * 0.5).floor(), dot, dot),
                rgba(color, 1.0),
                None,
                dot * 0.5,
                strip,
            );
            let text = if active { foreground } else { t.text_muted };
            p.emit_centered_y(&label, x + dot + gap, item.y, item.h, rgba(text, 1.0), item);
            hit(hits, widget, item);
        }
    } else {
        let label = match panel.active_env.and_then(|i| panel.environments.get(i)) {
            Some(env) => format!("{env}  ▾"),
            None => "No environment  ▾".to_owned(),
        };
        button(
            p,
            ui,
            hits,
            ApiWidget::EnvSelect,
            strip,
            &label,
            ButtonKind::Secondary,
        );
    }
    y += control + gap;

    // New request (the primary action), folder and import.
    let import = Rect::new(area.right() - control, y, control, control);
    icon_button(
        p,
        ui,
        hits,
        ApiWidget::Import,
        import,
        Icon::Download,
        "Import…",
    );
    let folder = Rect::new(import.x - gap - control, y, control, control);
    icon_button(
        p,
        ui,
        hits,
        ApiWidget::NewFolder,
        folder,
        Icon::Folder,
        "New folder",
    );
    let new = Rect::new(area.x, y, (folder.x - gap - area.x).max(0.0), control);
    button(
        p,
        ui,
        hits,
        ApiWidget::NewEndpoint,
        new,
        "+  New request",
        ButtonKind::Primary,
    );
    y += control + gap;

    let filter = Rect::new(area.x, y, area.w, control);
    widgets::field_box(p, filter, panel.filter_focused, false, area);
    let slot = Rect::new(filter.x + pad, y, icon, control);
    p.icon(Icon::Search, slot, icon, rgba(t.text_muted, 1.0), area);
    let inner = Rect::new(slot.right(), y, filter.right() - slot.right(), control);
    let edit = panel.filter_focused.then(|| widgets::EditView {
        text: &panel.filter,
        cursor: panel.filter.len(),
        all_selected: false,
    });
    widgets::field_text(
        p,
        inner,
        &panel.filter,
        edit,
        "Search requests",
        UiFont::Sans,
        area,
    );
    hit(hits, ApiWidget::Filter, filter);
    y += control + gap;

    // The detected server, at the bottom.
    let mut bottom = area.bottom();
    if let Some(port) = panel.port {
        let foot = Rect::new(area.x, bottom - control, area.w, control);
        bottom = foot.y - gap;
        p.rect(
            Rect::new(area.x, foot.y - p.hairline(), area.w, p.hairline()),
            rgba(t.border, 1.0),
            None,
            0.0,
            area,
        );
        let dot = p.s(8.0);
        p.rect(
            Rect::new(foot.x, foot.y + ((foot.h - dot) * 0.5).floor(), dot, dot),
            rgba(t.success, 1.0),
            None,
            dot * 0.5,
            area,
        );
        let label = p.styled(&format!("Server detected on :{port}"), CAPTION, None);
        p.emit_centered_y(
            &label,
            foot.x + dot + gap,
            foot.y,
            foot.h,
            rgba(t.text_muted, 1.0),
            area,
        );
        let link = p.styled("Use it", LABEL, None);
        let use_it = Rect::new(
            foot.right() - link.width - pad,
            foot.y,
            link.width + pad,
            foot.h,
        );
        p.emit_centered_y(
            &link,
            use_it.x + pad,
            foot.y,
            foot.h,
            rgba(t.accent, 1.0),
            area,
        );
        hit(hits, ApiWidget::UsePort, use_it);
    }

    // The tree.
    let list = Rect::new(area.x, y, area.w, (bottom - y).max(0.0));
    panel.list = list;
    let row_h = (h * 1.15).floor();
    panel.row_h = row_h;
    panel.scroll_by(0);
    let indent = p.s(SPACE[5]);
    let method_w = p.s(46.0);
    for (i, row) in panel.rows.iter().enumerate().skip(panel.first) {
        let ry = list.y + (i - panel.first) as f32 * row_h;
        if ry >= list.bottom() {
            break;
        }
        let rect = Rect::new(list.x, ry, list.w, row_h);
        let index = u16::try_from(i).unwrap_or(u16::MAX);
        let widget = ApiWidget::Row(index);
        let selected = panel.cursor.as_deref() == Some(row.id.as_str());
        if selected {
            let fill = if focused {
                t.accent_soft
            } else {
                t.surface_elevated
            };
            p.rect(rect, rgba(fill, 1.0), None, p.s(radius_md()), list);
        } else if ui.hovered == Some(WidgetId::Api(widget)) {
            let tint = p.hover_fill(1.0);
            p.rect(rect, tint, None, p.s(radius_md()), list);
        }
        hit(hits, widget, rect.intersect(list));
        let mut x = list.x + gap + f32::from(row.depth) * indent;
        let mut right = list.right() - gap;
        match row.kind {
            RowKind::Folder { expanded } => {
                let chevron = if expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let muted = rgba(t.text_muted, 1.0);
                p.icon(chevron, Rect::new(x, ry, icon, row_h), icon, muted, list);
                x += icon + gap;
                let open = if expanded {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                };
                let accent = rgba(t.accent, 1.0);
                p.icon(open, Rect::new(x, ry, icon, row_h), icon, accent, list);
                x += icon + gap;
                let number = p.styled(&row.count.to_string(), CAPTION, None);
                let badge_h = (row_h * 0.6).floor();
                let badge_w = (number.width + pad).max(badge_h);
                let badge = Rect::new(
                    right - badge_w,
                    ry + ((row_h - badge_h) * 0.5).floor(),
                    badge_w,
                    badge_h,
                );
                p.rect(badge, rgba(t.fill, 1.0), None, badge_h * 0.5, list);
                p.emit_centered_y(
                    &number,
                    badge.x + ((badge.w - number.width) * 0.5).floor(),
                    ry,
                    row_h,
                    muted,
                    list,
                );
                right = badge.x - gap;
            }
            RowKind::Endpoint(method) => {
                let color = method_color(p, method);
                let tag_h = (row_h * 0.62).floor();
                let tag = Rect::new(x, ry + ((row_h - tag_h) * 0.5).floor(), method_w, tag_h);
                p.rect(tag, rgba(color, 0.16), None, p.s(radius_md()), list);
                let name = match method.as_str() {
                    "DELETE" => "DEL",
                    "OPTIONS" => "OPT",
                    other => other,
                };
                let shaped = p.styled(name, CAPTION, None);
                p.emit_centered_y(
                    &shaped,
                    tag.x + ((tag.w - shaped.width) * 0.5).floor().max(0.0),
                    ry,
                    row_h,
                    rgba(color, 1.0),
                    list,
                );
                x += method_w + gap * 2.0;
            }
        }
        let more = selected || ui.hovered == Some(WidgetId::Api(ApiWidget::RowMenu(index)));
        if more {
            let dots = Rect::new(right - h, ry, h, row_h);
            let shaped = p.styled("⋯", BODY, None);
            p.emit_centered_y(
                &shaped,
                dots.x + gap,
                ry,
                row_h,
                rgba(t.text_muted, 1.0),
                list,
            );
            hit(hits, ApiWidget::RowMenu(index), dots.intersect(list));
            right = dots.x;
        }
        let text_w = (right - x).max(0.0);
        if let Some((Renaming::Item(id), edit)) = &panel.rename
            && *id == row.id
        {
            let field = Rect::new(x, ry, list.right() - x, row_h);
            widgets::field_box(p, field, true, false, list);
            widgets::field_text(p, field, "", Some(edit.view()), "name", UiFont::Sans, list);
        } else {
            let style = if matches!(row.kind, RowKind::Folder { .. }) {
                BODY_MEDIUM
            } else {
                BODY
            };
            let shaped = p.styled(&row.name, style, Some(text_w));
            p.emit_centered_y(&shaped, x, ry, row_h, rgba(foreground, 1.0), list);
        }
    }
    // The drop line of a drag.
    if let Some(drag) = &panel.drag
        && drag.active
        && list.contains(list.x + 1.0, drag.y)
    {
        let slot = ((drag.y - list.y) / row_h).round();
        let line = p.s(2.0);
        p.rect(
            Rect::new(list.x, list.y + slot * row_h - line * 0.5, list.w, line),
            rgba(t.accent, 1.0),
            None,
            0.0,
            list,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::Endpoint;

    #[test]
    fn rows_follow_expansion_and_the_filter() {
        let mut p = ApiProject::new("x");
        let mut e = Endpoint::new("Get user");
        e.url = "http://h/users".to_owned();
        p.items = vec![
            Item::Folder {
                id: "f1".to_owned(),
                name: "Accounts".to_owned(),
                auth: Default::default(),
                items: vec![Item::Endpoint(Box::new(e))],
            },
            Item::Endpoint(Box::new(Endpoint::new("Health"))),
        ];
        let closed = HashSet::new();
        assert_eq!(rows(&p, &closed, "").len(), 2);
        let open: HashSet<String> = ["f1".to_owned()].into();
        assert_eq!(rows(&p, &open, "").len(), 3);
        let found = rows(&p, &closed, "users");
        assert_eq!(found.len(), 2, "by URL, with its folder");
        assert_eq!(rows(&p, &closed, "health").len(), 1);
    }
}
