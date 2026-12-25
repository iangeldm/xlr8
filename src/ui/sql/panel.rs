//! The «SQL» tab of the tools panel (SPEC 37): the connections and their
//! schema trees, loaded one level at a time.

use std::collections::{HashMap, HashSet};

use crate::config::theme::{ResolvedUiTokens, Rgb};
use crate::sql::engine::{ItemKind, SchemaItem, SchemaPath, qualified};
use crate::sql::store::SqlConnection;
use crate::ui::brands::Brand;
use crate::ui::design::{
    CAPTION, ICON_FILE, ICON_SM, LABEL, SPACE, metric_control_h, metric_row_compact_h, radius_md,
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

/// Whether a connection is in use, by its tree or by a query window. In
/// order: of several, the last one is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ConnectionStatus {
    #[default]
    Idle,
    Connected,
    Error,
    Connecting,
}

impl ConnectionStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Idle => "Not connected",
            Self::Connected => "Connected",
            Self::Error => "Error",
            Self::Connecting => "Connecting\u{2026}",
        }
    }

    fn color(self, t: &ResolvedUiTokens) -> Rgb {
        match self {
            Self::Idle => t.text_muted,
            Self::Connected => t.success,
            Self::Error => t.error,
            Self::Connecting => t.warning,
        }
    }
}

impl ConnTree {
    pub fn status(&self) -> ConnectionStatus {
        match self.nodes.get(&SchemaPath::Root) {
            Some(Node::Loading) => ConnectionStatus::Connecting,
            Some(Node::Loaded(_)) => ConnectionStatus::Connected,
            Some(Node::Failed(_)) => ConnectionStatus::Error,
            Some(Node::Disconnected) | None => ConnectionStatus::Idle,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Connection {
        status: ConnectionStatus,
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
/// expanded levels. `windows`, the state of each query window's connection.
pub fn rows(
    connections: &[SqlConnection],
    trees: &HashMap<String, ConnTree>,
    windows: &[(String, ConnectionStatus)],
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
        let status = windows
            .iter()
            .filter(|(id, _)| *id == connection.id)
            .fold(tree.status(), |all, (_, one)| all.max(*one));
        builder.push(
            RowKey::Connection,
            0,
            RowKind::Connection {
                status,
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
    /// The state of each query window's connection, by connection id.
    pub windows: Vec<(String, ConnectionStatus)>,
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
        self.rows = rows(connections, &self.trees, &self.windows, &self.filter);
        self.cursor = self
            .cursor
            .filter(|_| !self.rows.is_empty())
            .map(|c| c.min(self.rows.len() - 1));
        self.scroll_by(0);
    }
}

fn icon_of(kind: &RowKind) -> Option<Icon> {
    Some(match kind {
        RowKind::Group { .. } => Icon::Folder,
        RowKind::Schema { .. } => Icon::Schema,
        RowKind::Object { view: false, .. } => Icon::Table,
        RowKind::Object { view: true, .. } => Icon::Eye,
        RowKind::Column {
            primary_key: true, ..
        } => Icon::Key,
        RowKind::Column { .. } => Icon::Columns,
        // A connection shows its engine's logo.
        RowKind::Connection { .. } | RowKind::Status { .. } => return None,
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
    let pad = p.s(SPACE[2]);
    let full = area;
    let area = Rect::new(area.x + pad, area.y, (area.w - pad * 2.0).max(0.0), area.h);
    let mut y = area.y;
    let icon = p.s(ICON_SM);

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
            Icon::Database,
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
    let add = Rect::new(area.right() - h, y + ((control - h) * 0.5).floor(), h, h);
    let filter = Rect::new(area.x, y, (area.w - h - gap).max(0.0), control);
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
    widgets::bar_button(
        p,
        ui,
        hits,
        add,
        Icon::Plus,
        icon,
        WidgetId::Sql(SqlWidget::NewConnection),
        false,
        Some("New connection".to_owned()),
        area,
    );
    y += control + gap;

    let list = Rect::new(full.x, y, full.w, (full.bottom() - y).max(0.0));
    panel.list = list;
    panel.row_h = h;
    panel.scroll_by(0);
    // The rows are drawn as the ones of the Files tree.
    let indent = p.s(SPACE[4]);
    let radius = p.s(radius_md());
    let file_icon = p.s(ICON_FILE);
    let visible = (list.h / h.max(1.0)).ceil() as usize;
    let first = panel.first.min(panel.rows.len());
    let end = (first + visible).min(panel.rows.len());
    let depths: Vec<u16> = panel.rows[first..end].iter().map(|r| r.depth).collect();
    let rest = panel.rows[end..].iter().map(|r| r.depth);
    let guides = crate::ui::guides::continued(&depths, rest);
    let guide_x = area.x + p.s(SPACE[2]) + (icon * 0.5).floor();
    for (i, row) in panel.rows.iter().enumerate().take(end).skip(first) {
        let top = list.y + (i - first) as f32 * h;
        let rect = Rect::new(area.x, top, area.w, h);
        let shown = rect.intersect(list);
        let index = i.min(usize::from(u16::MAX)) as u16;
        hit(hits, SqlWidget::Row(index), shown);
        let hovered = matches!(
            ui.hovered,
            Some(WidgetId::Sql(SqlWidget::Row(n) | SqlWidget::RowMenu(n) | SqlWidget::Retry(n)))
                if n == index
        );
        if panel.cursor == Some(i) {
            p.rect(rect, rgba(t.accent_soft, 1.0), None, radius, list);
        } else if hovered {
            let tint = p.hover_fill(1.0);
            p.rect(rect, tint, None, radius, list);
        }
        let x0 = area.x + p.s(SPACE[2]) + f32::from(row.depth) * indent;
        let open = expanded_of(&row.kind);
        crate::ui::guides::draw(
            p,
            rect,
            guide_x,
            indent,
            row.depth,
            guides.get(i - first).copied().unwrap_or(0),
            if open.is_some() { x0 } else { x0 + icon - gap },
            shown,
        );
        if let Some(open) = open {
            let chevron = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            p.icon(
                chevron,
                Rect::new(x0, top, icon, h),
                icon,
                rgba(t.text_muted, 1.0),
                list,
            );
        }
        let slot = Rect::new(x0 + icon + gap * 0.5, top, icon, h);
        if let Some(symbol) = icon_of(&row.kind) {
            p.icon(symbol, slot, file_icon, rgba(t.text_muted, 1.0), list);
        }
        let mut x = slot.x;
        if !matches!(row.kind, RowKind::Status { .. }) {
            x = slot.right() + gap;
        }
        if let RowKind::Connection {
            status, postgres, ..
        } = &row.kind
        {
            let brand = if *postgres {
                Brand::Postgres
            } else {
                Brand::Sqlite
            };
            p.brand(brand, slot, file_icon, 1.0, list);
            let dot = p.s(SPACE[2]).max(4.0);
            let at = Rect::new(x, top + ((h - dot) * 0.5).floor(), dot, dot);
            p.rect(at, rgba(status.color(&t), 1.0), None, dot * 0.5, list);
            // The logo and the dot say the state.
            hits.push(HitRegion {
                id: WidgetId::Sql(SqlWidget::Row(index)),
                rect: Rect::new(slot.x, top, at.right() - slot.x, h).intersect(list),
                cursor: winit::window::CursorIcon::Pointer,
                tooltip: Some(status.label().to_owned()),
                enabled: true,
            });
            x = at.right() + gap;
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
            RowKind::Column {
                type_name,
                not_null,
                ..
            } => {
                let text = if *not_null {
                    format!("{type_name} not null")
                } else {
                    type_name.clone()
                };
                let shaped = p.styled(text.trim_start(), CAPTION, Some(area.w * 0.5));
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
            _ => p.theme.foreground,
        };
        let style = if matches!(row.kind, RowKind::Status { .. }) {
            CAPTION
        } else {
            LABEL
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
        assert_eq!(names(&rows(&list, &trees, &[], "")), ["pg", "lite"]);
        assert_eq!(names(&rows(&list, &trees, &[], "lt")), ["lite"]);

        let mut tree = ConnTree::default();
        tree.nodes.insert(SchemaPath::Root, Node::Loading);
        trees.insert("lite".to_owned(), tree);
        assert_eq!(
            names(&rows(&list, &trees, &[], "")),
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
        let found = rows(&list, &trees, &[], "");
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
            names(&rows(&list, &trees, &[], "pg")),
            ["pg", "public", "System"]
        );
    }

    #[test]
    fn a_connection_shows_the_state_of_its_tree_and_windows() {
        use ConnectionStatus::{Connected, Connecting, Error, Idle};
        let list = [connection("pg", true)];
        let state = |node: Option<Node>, windows: &[ConnectionStatus]| {
            let mut tree = ConnTree::default();
            if let Some(node) = node {
                tree.nodes.insert(SchemaPath::Root, node);
            }
            let trees = HashMap::from([("pg".to_owned(), tree)]);
            let mut all = vec![("other".to_owned(), Error)];
            all.extend(windows.iter().map(|&s| ("pg".to_owned(), s)));
            match &rows(&list, &trees, &all, "")[0].kind {
                RowKind::Connection { status, .. } => *status,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(state(None, &[]), Idle);
        assert_eq!(state(Some(Node::Loading), &[]), Connecting);
        assert_eq!(state(Some(Node::Loaded(Vec::new())), &[]), Connected);
        assert_eq!(state(Some(Node::Failed("no".into())), &[]), Error);
        assert_eq!(state(Some(Node::Disconnected), &[]), Idle);
        // A window counts with the tree closed, and the other way round.
        assert_eq!(state(None, &[Idle, Connected]), Connected);
        assert_eq!(state(None, &[Connected, Connecting]), Connecting);
        let loaded = Some(Node::Loaded(Vec::new()));
        assert_eq!(state(loaded, &[Idle]), Connected);
    }
}
