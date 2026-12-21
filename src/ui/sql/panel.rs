//! The «SQL» tab of the tools panel (SPEC 37): the connections and their
//! schema trees, loaded one level at a time.

use std::collections::{HashMap, HashSet};

use crate::sql::engine::{ItemKind, SchemaItem, SchemaPath, qualified};
use crate::sql::store::SqlConnection;
use crate::ui::design::{
    BODY, CAPTION, ICON_SM, SPACE, metric_control_h, metric_row_compact_h, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::fuzzy_score;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::{SqlWidget, hit, production_badge, region};

/// One level of a tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Loading,
    Loaded(Vec<SchemaItem>),
    Failed(String),
    /// After **Disconnect**.
    Disconnected,
}

/// The expanded part of one connection.
#[derive(Debug, Default)]
pub struct ConnTree {
    /// The levels asked for: what is expanded.
    pub nodes: HashMap<SchemaPath, Node>,
    /// «System», «Tables» and «Views» opened: `(schema, group)`.
    pub groups: HashSet<(Option<String>, Group)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    System,
    Tables,
    Views,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Tables => "Tables",
            Self::Views => "Views",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Connection {
        postgres: bool,
        production: bool,
        expanded: bool,
    },
    Group {
        group: Group,
        expanded: bool,
    },
    Schema {
        expanded: bool,
    },
    Object {
        view: bool,
        expanded: bool,
    },
    Column {
        type_name: String,
        not_null: bool,
        primary_key: bool,
    },
    /// «Connecting…», the engine's error or «Disconnected».
    Status {
        error: bool,
        retry: bool,
    },
}

/// What a row stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKey {
    Connection,
    Group(Option<String>, Group),
    Schema(String),
    Object {
        schema: Option<String>,
        name: String,
    },
    Column(String),
    /// The message under a level, and the level.
    Status(SchemaPath),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow {
    pub connection: String,
    pub key: RowKey,
    pub depth: u16,
    pub kind: RowKind,
    pub name: String,
}

impl TreeRow {
    /// The quoted identifier of a table or a column, for **Copy name**.
    pub fn identifier(&self) -> Option<String> {
        match &self.key {
            RowKey::Object { schema, name } => Some(qualified(schema.as_deref(), name)),
            RowKey::Schema(name) => Some(qualified(None, name)),
            RowKey::Column(name) => Some(qualified(None, name)),
            _ => None,
        }
    }
}

struct Builder<'a> {
    connection: &'a str,
    tree: &'a ConnTree,
    rows: Vec<TreeRow>,
}

impl Builder<'_> {
    fn push(&mut self, key: RowKey, depth: u16, kind: RowKind, name: impl Into<String>) {
        self.rows.push(TreeRow {
            connection: self.connection.to_owned(),
            key,
            depth,
            kind,
            name: name.into(),
        });
    }

    /// The items of an expanded level, or its status row.
    fn level(&mut self, path: &SchemaPath, depth: u16) -> Option<Vec<SchemaItem>> {
        let (name, error, retry) = match self.tree.nodes.get(path) {
            Some(Node::Loaded(items)) => return Some(items.clone()),
            None => return None,
            Some(Node::Loading) => ("Connecting\u{2026}".to_owned(), false, false),
            Some(Node::Failed(message)) => (
                message.lines().next().unwrap_or_default().to_owned(),
                true,
                true,
            ),
            Some(Node::Disconnected) => ("Disconnected".to_owned(), false, true),
        };
        self.push(
            RowKey::Status(path.clone()),
            depth,
            RowKind::Status { error, retry },
            name,
        );
        None
    }

    /// «Tables» and «Views» of a schema (or of a SQLite database).
    fn tables(&mut self, schema: Option<&str>, items: &[SchemaItem], depth: u16) {
        for (group, kind) in [
            (Group::Tables, ItemKind::Table),
            (Group::Views, ItemKind::View),
        ] {
            let key = (schema.map(str::to_owned), group);
            let expanded = self.tree.groups.contains(&key);
            self.push(
                RowKey::Group(key.0, group),
                depth,
                RowKind::Group { group, expanded },
                group.label(),
            );
            if !expanded {
                continue;
            }
            for item in items.iter().filter(|i| i.kind == kind) {
                let path = SchemaPath::Table {
                    schema: schema.map(str::to_owned),
                    name: item.name.clone(),
                };
                self.push(
                    RowKey::Object {
                        schema: schema.map(str::to_owned),
                        name: item.name.clone(),
                    },
                    depth + 1,
                    RowKind::Object {
                        view: group == Group::Views,
                        expanded: self.tree.nodes.contains_key(&path),
                    },
                    item.name.clone(),
                );
                for column in self.level(&path, depth + 2).unwrap_or_default() {
                    self.push(
                        RowKey::Column(column.name.clone()),
                        depth + 2,
                        RowKind::Column {
                            type_name: column.type_name,
                            not_null: column.not_null,
                            primary_key: column.primary_key,
                        },
                        column.name,
                    );
                }
            }
        }
    }

    fn schema(&mut self, name: &str, depth: u16) {
        let path = SchemaPath::Schema(name.to_owned());
        let expanded = self.tree.nodes.contains_key(&path);
        self.push(
            RowKey::Schema(name.to_owned()),
            depth,
            RowKind::Schema { expanded },
            name,
        );
        if let Some(items) = self.level(&path, depth + 1) {
            self.tables(Some(name), &items, depth + 1);
        }
    }
}

/// The visible rows: the connections whose name matches, each with its
/// expanded levels.
pub fn rows(
    connections: &[SqlConnection],
    trees: &HashMap<String, ConnTree>,
    filter: &str,
) -> Vec<TreeRow> {
    let empty = ConnTree::default();
    let mut out = Vec::new();
    for connection in connections {
        if !filter.is_empty() && fuzzy_score(filter, &connection.name).is_none() {
            continue;
        }
        let tree = trees.get(&connection.id).unwrap_or(&empty);
        let mut builder = Builder {
            connection: &connection.id,
            tree,
            rows: std::mem::take(&mut out),
        };
        let postgres = connection.is_postgres();
        builder.push(
            RowKey::Connection,
            0,
            RowKind::Connection {
                postgres,
                production: connection.production,
                expanded: tree.nodes.contains_key(&SchemaPath::Root),
            },
            connection.name.clone(),
        );
        if let Some(items) = builder.level(&SchemaPath::Root, 1) {
            if postgres {
                for item in items.iter().filter(|i| i.kind == ItemKind::Schema) {
                    builder.schema(&item.name, 1);
                }
                let system = (None, Group::System);
                let expanded = tree.groups.contains(&system);
                builder.push(
                    RowKey::Group(None, Group::System),
                    1,
                    RowKind::Group {
                        group: Group::System,
                        expanded,
                    },
                    Group::System.label(),
                );
                if expanded {
                    for item in items.iter().filter(|i| i.kind == ItemKind::SystemSchema) {
                        builder.schema(&item.name, 2);
                    }
                }
            } else {
                builder.tables(None, &items, 1);
            }
        }
        out = builder.rows;
    }
    out
}

/// The panel's state; empty while the client is closed.
#[derive(Debug, Default)]
pub struct SqlPanel {
    pub rows: Vec<TreeRow>,
    pub trees: HashMap<String, ConnTree>,
    /// `connections.json` has been read.
    pub loaded: bool,
    pub filter: String,
    pub filter_focused: bool,
    /// The selected row.
    pub cursor: Option<usize>,
    /// First row shown.
    pub first: usize,
    pub list: Rect,
    pub row_h: f32,
    /// The last click, for the double click.
    pub clicked: Option<(usize, std::time::Instant)>,
}

impl SqlPanel {
    fn visible(&self) -> usize {
        (self.list.h / self.row_h.max(1.0)) as usize
    }

    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.rows.len().saturating_sub(self.visible().max(1));
        self.first = (self.first as i64 + i64::from(delta)).clamp(0, max as i64) as usize;
    }

    pub fn move_cursor(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let next = match self.cursor {
            Some(i) => i.saturating_add_signed(delta).min(self.rows.len() - 1),
            None => 0,
        };
        self.cursor = Some(next);
        let visible = self.visible().max(1);
        if next < self.first {
            self.first = next;
        } else if next >= self.first + visible {
            self.first = next + 1 - visible;
        }
    }

    /// Builds the rows again after the connections or a level changed.
    pub fn rebuild(&mut self, connections: &[SqlConnection]) {
        self.rows = rows(connections, &self.trees, &self.filter);
        self.cursor = self
            .cursor
            .filter(|_| !self.rows.is_empty())
            .map(|c| c.min(self.rows.len() - 1));
        self.scroll_by(0);
    }
}

fn icon_of(kind: &RowKind) -> Option<Icon> {
    Some(match kind {
        RowKind::Connection { postgres: true, .. } => Icon::Server,
        RowKind::Connection { .. } => Icon::FileCog,
        RowKind::Group { .. } => Icon::Folder,
        RowKind::Schema { .. } => Icon::FolderOpen,
        RowKind::Object { view: false, .. } => Icon::ListTree,
        RowKind::Object { view: true, .. } => Icon::Eye,
        RowKind::Column {
            primary_key: true, ..
        } => Icon::FileLock,
        RowKind::Column { not_null: true, .. } => Icon::AlertCircle,
        RowKind::Column { .. } | RowKind::Status { .. } => return None,
    })
}

fn expanded_of(kind: &RowKind) -> Option<bool> {
    match kind {
        RowKind::Connection { expanded, .. }
        | RowKind::Group { expanded, .. }
        | RowKind::Schema { expanded }
        | RowKind::Object { expanded, .. } => Some(*expanded),
        _ => None,
    }
}

/// Draws the tab's body in `area`.
pub fn draw(
    p: &mut Painter,
    panel: &mut SqlPanel,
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
    let full = area;
    let area = Rect::new(area.x + pad, area.y, (area.w - pad * 2.0).max(0.0), area.h);
    let mut y = area.y;
    let icon = p.s(ICON_SM);
    let foreground = p.theme.foreground;

    if !panel.loaded {
        let shaped = p.styled("Loading\u{2026}", CAPTION, None);
        p.emit(&shaped, area.x, y, rgba(t.text_muted, 1.0), area);
        panel.list = Rect::default();
        return;
    }
    if panel.rows.is_empty() && panel.filter.is_empty() {
        panel.list = Rect::default();
        widgets::panel_empty(
            p,
            ui,
            hits,
            full,
            Icon::Server,
            "No connections yet",
            "Add a SQLite file or a PostgreSQL server.",
            &[(
                "New connection",
                ButtonKind::Primary,
                WidgetId::Sql(SqlWidget::NewConnection),
            )],
        );
        return;
    }

    // The filter, with the button beside it.
    let add = Rect::new(area.right() - control, y, control, control);
    let filter = Rect::new(area.x, y, (area.w - control - gap).max(0.0), control);
    widgets::field_box(p, filter, panel.filter_focused && focused, false, area);
    let view = (panel.filter_focused && focused).then_some(widgets::EditView {
        text: &panel.filter,
        cursor: panel.filter.len(),
        all_selected: false,
    });
    widgets::field_text(
        p,
        filter,
        &panel.filter,
        view,
        "Filter connections",
        UiFont::Sans,
        area,
    );
    region(
        hits,
        SqlWidget::Filter,
        filter,
        winit::window::CursorIcon::Text,
    );
    widgets::button_in_rect(
        p,
        ui,
        hits,
        add,
        "+",
        ButtonKind::Secondary,
        WidgetId::Sql(SqlWidget::NewConnection),
        Some("New connection"),
        area,
    );
    y += control + gap;

    let list = Rect::new(full.x, y, full.w, (full.bottom() - y).max(0.0));
    panel.list = list;
    panel.row_h = h;
    panel.scroll_by(0);
    let indent = p.s(SPACE[4]);
    let radius = p.s(radius_md());
    let visible = (list.h / h.max(1.0)).ceil() as usize;
    for (i, row) in panel
        .rows
        .iter()
        .enumerate()
        .skip(panel.first)
        .take(visible)
    {
        let top = list.y + (i - panel.first) as f32 * h;
        let rect = Rect::new(area.x, top, area.w, h);
        let shown = rect.intersect(list);
        let index = i.min(usize::from(u16::MAX)) as u16;
        hit(hits, SqlWidget::Row(index), shown);
        let hovered = matches!(
            ui.hovered,
            Some(WidgetId::Sql(SqlWidget::Row(n) | SqlWidget::RowMenu(n) | SqlWidget::Retry(n)))
                if n == index
        );
        if hovered {
            let tint = p.hover_fill(1.0);
            p.rect(rect, tint, None, radius, list);
        }
        if focused && panel.cursor == Some(i) {
            p.rect(rect, rgba(t.accent, 0.14), None, radius, list);
        }
        let mut x = area.x + f32::from(row.depth) * indent;
        if let Some(open) = expanded_of(&row.kind) {
            let chevron = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            p.icon(
                chevron,
                Rect::new(x, top, icon, h),
                icon,
                rgba(t.text_muted, 1.0),
                list,
            );
        }
        x += icon + p.s(SPACE[1]);
        if let Some(symbol) = icon_of(&row.kind) {
            p.icon(
                symbol,
                Rect::new(x, top, icon, h),
                icon,
                rgba(t.text_muted, 1.0),
                list,
            );
        }
        if !matches!(row.kind, RowKind::Status { .. }) {
            x += icon + gap;
        }
        let mut right = rect.right();
        match &row.kind {
            RowKind::Connection { production, .. } => {
                if hovered {
                    let menu = Rect::new(right - h, top, h, h);
                    p.icon(Icon::Ellipsis, menu, icon, rgba(t.text_muted, 1.0), list);
                    hit(hits, SqlWidget::RowMenu(index), menu.intersect(list));
                    right = menu.x;
                }
                if *production {
                    let badge = p.styled("PROD", crate::ui::design::CAPTION_STRONG, None);
                    let width = badge.width + p.s(SPACE[2]) * 2.0;
                    production_badge(p, right - width - gap, top, h, false, list);
                    right -= width + gap * 2.0;
                }
            }
            RowKind::Column { type_name, .. } => {
                let shaped = p.styled(type_name, CAPTION, Some(area.w * 0.45));
                let tx = right - shaped.width - gap;
                p.emit_centered_y(&shaped, tx, top, h, rgba(t.text_muted, 1.0), list);
                right = tx - gap;
            }
            RowKind::Status { retry: true, .. } => {
                let shaped = p.styled("Retry", CAPTION, None);
                let tx = right - shaped.width - gap;
                p.emit_centered_y(&shaped, tx, top, h, rgba(t.accent, 1.0), list);
                hit(
                    hits,
                    SqlWidget::Retry(index),
                    Rect::new(tx, top, shaped.width, h).intersect(list),
                );
                right = tx - gap;
            }
            _ => {}
        }
        let color = match &row.kind {
            RowKind::Status { error: true, .. } => t.error,
            RowKind::Status { .. } => t.text_muted,
            _ => foreground,
        };
        let style = if matches!(row.kind, RowKind::Status { .. }) {
            CAPTION
        } else {
            BODY
        };
        let width = (right - x).max(0.0);
        let shaped = p.styled(&row.name, style, Some(width));
        p.emit_centered_y(
            &shaped,
            x,
            top,
            h,
            rgba(color, 1.0),
            Rect::new(x, top, width, h).intersect(list),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::store::{SqlTarget, SslMode};

    fn connection(id: &str, postgres: bool) -> SqlConnection {
        SqlConnection {
            id: id.into(),
            name: id.into(),
            production: false,
            target: if postgres {
                SqlTarget::Postgres {
                    host: "h".into(),
                    port: 5432,
                    database: "d".into(),
                    user: "u".into(),
                    sslmode: SslMode::Prefer,
                    remember_password: false,
                }
            } else {
                SqlTarget::Sqlite { path: "a".into() }
            },
        }
    }

    fn names(rows: &[TreeRow]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn only_expanded_levels_have_rows() {
        let list = [connection("pg", true), connection("lite", false)];
        let mut trees = HashMap::new();
        assert_eq!(names(&rows(&list, &trees, "")), ["pg", "lite"]);
        assert_eq!(names(&rows(&list, &trees, "lt")), ["lite"]);

        let mut tree = ConnTree::default();
        tree.nodes.insert(SchemaPath::Root, Node::Loading);
        trees.insert("lite".to_owned(), tree);
        assert_eq!(
            names(&rows(&list, &trees, "")),
            ["pg", "lite", "Connecting\u{2026}"]
        );

        let tree = trees.get_mut("lite").expect("tree");
        tree.nodes.insert(
            SchemaPath::Root,
            Node::Loaded(vec![
                SchemaItem::new("Orders", ItemKind::Table),
                SchemaItem::new("v", ItemKind::View),
            ]),
        );
        tree.groups.insert((None, Group::Tables));
        let found = rows(&list, &trees, "");
        assert_eq!(names(&found), ["pg", "lite", "Tables", "Orders", "Views"]);
        assert_eq!(found[3].identifier().as_deref(), Some("\"Orders\""));

        let mut tree = ConnTree::default();
        tree.nodes.insert(
            SchemaPath::Root,
            Node::Loaded(vec![
                SchemaItem::new("public", ItemKind::Schema),
                SchemaItem::new("pg_catalog", ItemKind::SystemSchema),
            ]),
        );
        trees.insert("pg".to_owned(), tree);
        assert_eq!(
            names(&rows(&list, &trees, "pg")),
            ["pg", "public", "System"]
        );
    }
}
