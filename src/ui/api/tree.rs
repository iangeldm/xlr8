//! The «API» tab of the tools panel (SPEC 28): project and environment
//! selectors, the filter and the tree of folders and endpoints.

use std::collections::HashSet;

use crate::api::model::{ApiProject, Item, Method};
use crate::ui::design::{BODY, CAPTION, ICON_SM, LABEL, SPACE, metric_row_compact_h, radius_md};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::fuzzy_score;
use crate::ui::settings::controls::LineEdit;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, Painter};

use super::{ApiWidget, hit, method_color, pill};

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
    pub environment: Option<String>,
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
    let gap = p.s(SPACE[2]);
    let pad = p.s(SPACE[3]);
    let foreground = p.theme.foreground;
    let area = Rect::new(area.x + pad, area.y, (area.w - pad * 2.0).max(0.0), area.h);
    let mut y = area.y;

    // Selectors and the menu.
    let menu = Rect::new(area.right() - h, y, h, h);
    if ui.hovered == Some(WidgetId::Api(ApiWidget::PanelMenu)) {
        let tint = p.hover_fill(1.0);
        p.rect(menu, tint, None, p.s(radius_md()), area);
    }
    let icon = p.s(ICON_SM);
    p.icon(Icon::Settings, menu, icon, rgba(t.text_muted, 1.0), area);
    hit(hits, ApiWidget::PanelMenu, menu);
    let name = panel
        .project
        .clone()
        .unwrap_or_else(|| "No project".to_owned());
    if let Some((Renaming::Project, edit)) = &panel.rename {
        let rect = Rect::new(area.x, y, (menu.x - area.x - gap).max(0.0), h);
        widgets::field_box(p, rect, true, false, area);
        widgets::field_text(p, rect, "", Some(edit.view()), "name", UiFont::Sans, area);
    } else {
        let width = (menu.x - area.x - gap).max(0.0);
        let clip = Rect::new(area.x, y, width, h);
        let project = pill(
            p,
            hits,
            ApiWidget::ProjectSelect,
            area.x,
            y,
            h,
            &format!("{name} ▾"),
            foreground,
            Some(t.text_muted),
            ui.hovered,
            clip,
        );
        if panel.project.is_some() {
            let env = panel.environment.as_deref().unwrap_or("No environment");
            pill(
                p,
                hits,
                ApiWidget::EnvSelect,
                project.right() + gap,
                y,
                h,
                &format!("{env} ▾"),
                t.text_muted,
                Some(t.text_muted),
                ui.hovered,
                clip,
            );
        }
    }
    y += h + gap;

    if let Some((Renaming::Secret(..), edit)) = &panel.rename {
        let dots = "*".repeat(edit.text.chars().count());
        let view = widgets::EditView {
            text: &dots,
            cursor: dots.len(),
            all_selected: false,
        };
        let rect = Rect::new(area.x, y, area.w, h);
        widgets::field_box(p, rect, true, false, area);
        widgets::field_text(p, rect, "", Some(view), "secret", UiFont::Mono, area);
        y += h + gap;
    }

    if let Some(message) = &panel.message {
        let shaped = p.styled(message, CAPTION, Some(area.w));
        p.emit(&shaped, area.x, y, rgba(t.warning, 1.0), area);
        y += shaped.height + gap;
    }
    if panel.project.is_none() {
        panel.list = Rect::default();
        let shaped = p.styled(
            "Create or import a project from the menu.",
            CAPTION,
            Some(area.w),
        );
        p.emit(&shaped, area.x, y, rgba(t.text_muted, 1.0), area);
        return;
    }

    // Filter and «new».
    let folder = Rect::new(area.right() - h, y, h, h);
    let endpoint = Rect::new(folder.x - h, y, h, h);
    for (widget, rect, icon_kind, tip) in [
        (ApiWidget::NewEndpoint, endpoint, Icon::Plus, "New endpoint"),
        (ApiWidget::NewFolder, folder, Icon::Folder, "New folder"),
    ] {
        if ui.hovered == Some(WidgetId::Api(widget)) {
            let tint = p.hover_fill(1.0);
            p.rect(rect, tint, None, p.s(radius_md()), area);
        }
        p.icon(icon_kind, rect, icon, rgba(t.text_muted, 1.0), area);
        hit(hits, widget, rect);
        if let Some(last) = hits.last_mut() {
            last.tooltip = Some(tip.to_owned());
        }
    }
    let filter = Rect::new(area.x, y, (endpoint.x - area.x - gap).max(0.0), h);
    widgets::field_box(p, filter, panel.filter_focused, false, area);
    let edit = panel.filter_focused.then(|| widgets::EditView {
        text: &panel.filter,
        cursor: panel.filter.len(),
        all_selected: false,
    });
    widgets::field_text(
        p,
        filter,
        &panel.filter,
        edit,
        "Filter endpoints",
        UiFont::Sans,
        area,
    );
    hit(hits, ApiWidget::Filter, filter);
    y += h + gap;

    // The tree.
    let list = Rect::new(area.x, y, area.w, (area.bottom() - y).max(0.0));
    panel.list = list;
    panel.row_h = h;
    panel.scroll_by(0);
    let indent = p.s(SPACE[4]);
    let method_w = p.s(52.0);
    for (i, row) in panel.rows.iter().enumerate().skip(panel.first) {
        let ry = list.y + (i - panel.first) as f32 * h;
        if ry >= list.bottom() {
            break;
        }
        let rect = Rect::new(list.x, ry, list.w, h);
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
        let mut x = list.x + f32::from(row.depth) * indent;
        match row.kind {
            RowKind::Folder { expanded } => {
                let chevron = if expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                p.icon(
                    chevron,
                    Rect::new(x, ry, icon, h),
                    icon,
                    rgba(t.text_muted, 1.0),
                    list,
                );
                x += icon + gap;
                p.icon(
                    if expanded {
                        Icon::FolderOpen
                    } else {
                        Icon::Folder
                    },
                    Rect::new(x, ry, icon, h),
                    icon,
                    rgba(t.text_muted, 1.0),
                    list,
                );
                x += icon + gap;
            }
            RowKind::Endpoint(method) => {
                let color = method_color(p, method);
                let shaped = p.styled(method.as_str(), CAPTION, None);
                p.emit_centered_y(&shaped, x, ry, h, rgba(color, 1.0), list);
                x += method_w;
            }
        }
        let text_w = (list.right() - x - h).max(0.0);
        if let Some((Renaming::Item(id), edit)) = &panel.rename
            && *id == row.id
        {
            let field = Rect::new(x, ry, text_w + h, h);
            widgets::field_box(p, field, true, false, list);
            widgets::field_text(p, field, "", Some(edit.view()), "name", UiFont::Sans, list);
        } else {
            let style = if matches!(row.kind, RowKind::Folder { .. }) {
                LABEL
            } else {
                BODY
            };
            let shaped = p.styled(&row.name, style, Some(text_w));
            p.emit_centered_y(&shaped, x, ry, h, rgba(foreground, 1.0), list);
            if selected || ui.hovered == Some(WidgetId::Api(ApiWidget::RowMenu(index))) {
                let more = Rect::new(rect.right() - h, ry, h, h);
                let dots = p.styled("⋯", BODY, None);
                p.emit_centered_y(&dots, more.x + pad, ry, h, rgba(t.text_muted, 1.0), list);
                hit(hits, ApiWidget::RowMenu(index), more.intersect(list));
            }
        }
    }
    // The drop line of a drag.
    if let Some(drag) = &panel.drag
        && drag.active
        && list.contains(list.x + 1.0, drag.y)
    {
        let slot = ((drag.y - list.y) / h).round();
        let line = p.s(2.0);
        p.rect(
            Rect::new(list.x, list.y + slot * h - line * 0.5, list.w, line),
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
