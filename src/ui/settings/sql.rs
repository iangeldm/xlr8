//! The `SQL` page of the settings screen (SPEC 37), below the fields of
//! `config.json` → `sql`: the saved connections and the form of the selected
//! one. The form edits a draft; **Save** writes `sql/connections.json`.

use serde_json::{Value, json};

use crate::sql::secret::SecretBytes;
use crate::sql::store::{self, SqlConnection, SqlTarget, SslMode};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::controls::{self, ButtonStyle, DropdownState, FORM_BASE, LineEdit};
use super::{ConfirmTarget, Outcome, Painter, SettingsAction, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

const BASE: u16 = FORM_BASE + 0x600;
pub const NAME: u16 = BASE;
pub const ENGINE: u16 = BASE + 1;
pub const PATH: u16 = BASE + 2;
pub const HOST: u16 = BASE + 3;
pub const PORT: u16 = BASE + 4;
pub const DATABASE: u16 = BASE + 5;
pub const USER: u16 = BASE + 6;
pub const SSLMODE: u16 = BASE + 7;
pub const PRODUCTION: u16 = BASE + 8;
pub const REMEMBER: u16 = BASE + 9;
pub const PASSWORD: u16 = BASE + 10;
const END: u16 = BASE + 11;

/// Whether a control id belongs to this page.
pub fn owns(id: u16) -> bool {
    (BASE..END).contains(&id)
}

/// Buttons of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SqlOp {
    New,
    /// Row of the list.
    Select(u16),
    Browse,
    Test,
    Save,
    Delete,
}

/// What the page asks `App` to do: everything that touches a file, the
/// keyring or a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlCommand {
    Save {
        connection: SqlConnection,
        password: Option<SecretBytes>,
    },
    Delete(String),
    Test {
        connection: SqlConnection,
        password: Option<SecretBytes>,
        request: u64,
    },
    PickDatabase,
}

/// The page's own state; dropped when the page or the screen closes.
#[derive(Debug, Clone, Default)]
pub struct SqlPage {
    /// The saved list, as `App` has it.
    pub connections: Vec<SqlConnection>,
    pub loaded: bool,
    /// Why **Remember password** cannot be used.
    pub keyring: Option<String>,
    /// The connection in the form.
    pub draft: Option<SqlConnection>,
    /// The password typed into the form.
    pub password: SecretBytes,
    /// **Test Connection**: `Some(None)` while it runs.
    pub test: Option<Option<Result<String, String>>>,
    /// The test in flight: older answers are dropped.
    pub request: u64,
    /// Why **Save** did not.
    pub problem: Option<&'static str>,
}

impl SqlPage {
    /// Puts a saved connection (or a new one) in the form.
    pub fn edit(&mut self, connection: SqlConnection) {
        self.draft = Some(connection);
        self.password = SecretBytes::default();
        self.test = None;
        self.problem = None;
    }

    /// A new, empty PostgreSQL connection.
    pub fn new_draft(&mut self) {
        self.edit(SqlConnection {
            id: store::new_id(),
            name: String::new(),
            production: false,
            target: SqlTarget::Postgres {
                host: "localhost".into(),
                port: store::pg_port(),
                database: String::new(),
                user: String::new(),
                sslmode: SslMode::default(),
                remember_password: false,
            },
        });
    }

    fn saved(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|d| self.connections.iter().any(|c| c.id == d.id))
    }
}

fn detail(connection: &SqlConnection) -> String {
    match &connection.target {
        SqlTarget::Sqlite { path } => format!("SQLite \u{b7} {path}"),
        SqlTarget::Postgres {
            host,
            port,
            database,
            user,
            ..
        } => format!("PostgreSQL \u{b7} {user}@{host}:{port}/{database}"),
    }
}

fn ask(out: &mut Outcome, command: SqlCommand) {
    out.actions.push(SettingsAction::Sql(command));
}

pub fn press_button(state: &mut SettingsState, op: SqlOp, out: &mut Outcome) {
    out.redraw = true;
    let page = &mut state.sql;
    match op {
        SqlOp::New => page.new_draft(),
        SqlOp::Select(row) => {
            if let Some(connection) = page.connections.get(usize::from(row)).cloned() {
                page.edit(connection);
            }
        }
        SqlOp::Browse => ask(out, SqlCommand::PickDatabase),
        SqlOp::Test => {
            if let Some(connection) = page.draft.clone() {
                page.request += 1;
                page.test = Some(None);
                let password = (!page.password.expose().is_empty()).then(|| page.password.clone());
                let request = page.request;
                ask(
                    out,
                    SqlCommand::Test {
                        connection,
                        password,
                        request,
                    },
                );
            }
        }
        SqlOp::Save => {
            if !page.loaded {
                return;
            }
            let Some(connection) = page.draft.clone() else {
                return;
            };
            page.problem = connection.problem(&page.connections);
            if page.problem.is_some() {
                return;
            }
            let remembers = matches!(
                connection.target,
                SqlTarget::Postgres {
                    remember_password: true,
                    ..
                }
            );
            let password = (remembers && !page.password.expose().is_empty())
                .then(|| std::mem::take(&mut page.password));
            match page.connections.iter_mut().find(|c| c.id == connection.id) {
                Some(slot) => *slot = connection.clone(),
                None => page.connections.push(connection.clone()),
            }
            ask(
                out,
                SqlCommand::Save {
                    connection,
                    password,
                },
            );
        }
        SqlOp::Delete => {
            if !page.saved() {
                page.draft = None;
                return;
            }
            if state.confirm != Some(ConfirmTarget::DeleteSqlConnection) {
                state.confirm = Some(ConfirmTarget::DeleteSqlConnection);
                return;
            }
            state.confirm = None;
            if let Some(draft) = state.sql.draft.take() {
                state.sql.connections.retain(|c| c.id != draft.id);
                ask(out, SqlCommand::Delete(draft.id));
            }
        }
    }
}

/// What field `id` of the draft holds.
fn value_of(draft: &SqlConnection, id: u16) -> String {
    match (&draft.target, id) {
        (_, NAME) => draft.name.clone(),
        (SqlTarget::Sqlite { path }, PATH) => path.clone(),
        (SqlTarget::Postgres { host, .. }, HOST) => host.clone(),
        (SqlTarget::Postgres { port, .. }, PORT) => port.to_string(),
        (SqlTarget::Postgres { database, .. }, DATABASE) => database.clone(),
        (SqlTarget::Postgres { user, .. }, USER) => user.clone(),
        _ => String::new(),
    }
}

/// Puts `text` into field `id`; `false`: not a valid value.
fn set_value(draft: &mut SqlConnection, others: &[SqlConnection], id: u16, text: &str) -> bool {
    let text = text.trim();
    match (&mut draft.target, id) {
        (_, NAME) => {
            let taken = others.iter().any(|c| c.id != draft.id && c.name == text);
            if text.is_empty() || taken {
                return false;
            }
            draft.name = text.to_owned();
        }
        (SqlTarget::Sqlite { path }, PATH) => {
            if text.is_empty() {
                return false;
            }
            *path = text.to_owned();
        }
        (SqlTarget::Postgres { host, .. }, HOST) => {
            if text.is_empty() {
                return false;
            }
            *host = text.to_owned();
        }
        (SqlTarget::Postgres { port, .. }, PORT) => match text.parse::<u16>() {
            Ok(value) if value > 0 => *port = value,
            _ => return false,
        },
        (SqlTarget::Postgres { database, .. }, DATABASE) => *database = text.to_owned(),
        (SqlTarget::Postgres { user, .. }, USER) => *user = text.to_owned(),
        _ => {}
    }
    true
}

pub fn press(state: &mut SettingsState, id: u16, rect: Rect, out: &mut Outcome) {
    let Some(draft) = state.sql.draft.clone() else {
        return;
    };
    let dropdown =
        |state: &mut SettingsState, options: &[(&str, &str)], current: &str, out: &mut Outcome| {
            let labels = options
                .iter()
                .map(|(label, _)| (*label).to_owned())
                .collect();
            let values: Vec<Value> = options.iter().map(|(_, value)| json!(value)).collect();
            let selected = options.iter().position(|(_, value)| *value == current);
            state.dropdown = Some((DropdownState::new(id, labels, selected, rect), values));
            out.redraw = true;
        };
    match id {
        ENGINE => dropdown(
            state,
            &[("PostgreSQL", "postgres"), ("SQLite", "sqlite")],
            if draft.is_postgres() {
                "postgres"
            } else {
                "sqlite"
            },
            out,
        ),
        SSLMODE => {
            let options: Vec<(&str, &str)> = SslMode::ALL
                .iter()
                .map(|m| (m.label(), m.label()))
                .collect();
            let current = match &draft.target {
                SqlTarget::Postgres { sslmode, .. } => sslmode.label(),
                SqlTarget::Sqlite { .. } => "",
            };
            dropdown(state, &options, current, out);
        }
        PRODUCTION => {
            if let Some(draft) = &mut state.sql.draft {
                draft.production = !draft.production;
            }
            out.redraw = true;
        }
        REMEMBER => {
            if state.sql.keyring.is_none()
                && let Some(SqlTarget::Postgres {
                    remember_password, ..
                }) = state.sql.draft.as_mut().map(|d| &mut d.target)
            {
                *remember_password = !*remember_password;
                out.redraw = true;
            }
        }
        _ => {
            let widget = WidgetId::SettingsField(id);
            if state.edit.as_ref().is_none_or(|(e, _)| *e != widget) {
                // A saved password is never shown: typing replaces it.
                let text = value_of(&draft, id);
                state.edit = Some((widget, LineEdit::new(text)));
                state.edit_error = false;
                out.redraw = true;
            }
        }
    }
}

/// An option of a dropdown was picked.
pub fn pick(state: &mut SettingsState, owner: u16, value: &Value, out: &mut Outcome) {
    let value = value.as_str().unwrap_or_default();
    let Some(draft) = &mut state.sql.draft else {
        return;
    };
    out.redraw = true;
    if owner == ENGINE {
        match (value, draft.is_postgres()) {
            ("sqlite", true) => {
                draft.target = SqlTarget::Sqlite {
                    path: String::new(),
                };
            }
            ("postgres", false) => {
                draft.target = SqlTarget::Postgres {
                    host: "localhost".into(),
                    port: store::pg_port(),
                    database: String::new(),
                    user: String::new(),
                    sslmode: SslMode::default(),
                    remember_password: false,
                };
            }
            _ => {}
        }
    } else if owner == SSLMODE
        && let SqlTarget::Postgres { sslmode, .. } = &mut draft.target
        && let Some(mode) = SslMode::ALL.into_iter().find(|m| m.label() == value)
    {
        *sslmode = mode;
    }
}

/// Commits a text field. An invalid value keeps the edit open in error and
/// returns `false`.
pub fn commit(state: &mut SettingsState, id: u16, mut edit: LineEdit, out: &mut Outcome) -> bool {
    out.redraw = true;
    state.sql.problem = None;
    if id == PASSWORD {
        if !edit.text.is_empty() {
            state.sql.password = SecretBytes::new(std::mem::take(&mut edit.text).into_bytes());
        }
        return true;
    }
    let SettingsState { sql, .. } = state;
    let Some(draft) = &mut sql.draft else {
        return true;
    };
    if set_value(draft, &sql.connections, id, &edit.text) {
        true
    } else {
        state.edit = Some((WidgetId::SettingsField(id), edit));
        state.edit_error = true;
        false
    }
}

fn button(op: SqlOp) -> WidgetId {
    WidgetId::SettingsButton(SettingsButton::Sql(op))
}

/// Draws the page below its fields. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let muted = rgba(theme.ui.text_muted, 1.0);
    let fg = rgba(theme.foreground, 1.0);
    let page = &state.sql;
    let mut y = y0 + p.s(SPACE[3]);

    let title = p.styled("Connections", TITLE, Some(w));
    p.emit(&title, x, y, fg, clip);
    y += title.height + p.s(SPACE[4]);
    if !page.loaded {
        let t = p.styled("Loading\u{2026}", CAPTION, Some(w));
        p.emit(&t, x, y, muted, clip);
        return y + t.height - y0;
    }
    let new = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "New connection",
        Some(Icon::Plus),
        ButtonStyle::Primary,
        button(SqlOp::New),
        clip,
    );
    y = new.bottom() + p.s(SPACE[4]);

    let row_h = p.s(SPACE[7] + SPACE[3]);
    let gap = p.s(SPACE[3]);
    for (i, c) in page.connections.iter().enumerate() {
        let index = u16::try_from(i).unwrap_or(u16::MAX);
        let row = Rect::new(x, y, w, row_h);
        y += row_h + gap;
        if row.bottom() < clip.y || row.y > clip.bottom() {
            continue;
        }
        let selected = page.draft.as_ref().is_some_and(|d| d.id == c.id);
        let bg = if selected {
            rgba(theme.ui.accent, 0.15)
        } else {
            rgba(theme.foreground, 0.02)
        };
        p.rect(
            row,
            bg,
            Some(rgba(theme.ui.border, 1.0)),
            p.s(radius_md()),
            clip,
        );
        hits.push(HitRegion {
            id: button(SqlOp::Select(index)),
            rect: row,
            cursor: winit::window::CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        let icon_px = p.s(ICON_MD);
        let icon = Rect::new(row.x + p.s(SPACE[3]), row.y, icon_px, row_h);
        let symbol = if c.is_postgres() {
            Icon::Server
        } else {
            Icon::FileCog
        };
        p.icon(symbol, icon, icon_px, fg, clip);
        let text_x = icon.right() + p.s(SPACE[3]);
        let text_w = (row.right() - text_x - p.s(SPACE[7])).max(p.s(SPACE[7]));
        let name = p.styled(&c.name, BODY_MEDIUM, Some(text_w));
        let info = p.styled(&detail(c), CAPTION, Some(text_w));
        let ty = row.y + ((row_h - name.height - info.height) * 0.5).floor();
        p.emit(&name, text_x, ty, fg, clip);
        p.emit(&info, text_x, ty + name.height, muted, clip);
        if c.production {
            let badge = p.styled("PROD", CAPTION_STRONG, None);
            p.emit_centered_y(
                &badge,
                row.right() - badge.width - p.s(SPACE[4]),
                row.y,
                row_h,
                rgba(theme.ui.error, 1.0),
                clip,
            );
        }
    }

    if let Some(draft) = &page.draft {
        y += p.s(SPACE[5]);
        let heading = if page.saved() {
            "Edit connection"
        } else {
            "New connection"
        };
        let title = p.styled(heading, TITLE, Some(w));
        p.emit(&title, x, y, fg, clip);
        y += title.height + p.s(SPACE[4]);
        y += render_form(p, ui, hits, state, draft, x, y, w, clip);
    }
    y - y0
}

#[allow(clippy::too_many_arguments)]
fn render_form(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    draft: &SqlConnection,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let muted = rgba(theme.ui.text_muted, 1.0);
    let gap = p.s(SPACE[5]);
    let mut y = y0;
    let edit_of = |id: u16| {
        state
            .edit
            .as_ref()
            .filter(|(e, _)| *e == WidgetId::SettingsField(id))
            .map(|(_, e)| e)
    };
    let error = |id: u16| state.edit_error && edit_of(id).is_some();
    let open = |id: u16| state.dropdown.as_ref().is_some_and(|(d, _)| d.owner == id);

    let text_row = |p: &mut Painter,
                    hits: &mut Vec<HitRegion>,
                    y: &mut f32,
                    id: u16,
                    label: &str,
                    help: &str,
                    placeholder: &str| {
        let row = controls::draw_row(p, ui, hits, clip, x, *y, w, label, help, "", None);
        let mut field = row.control;
        if id == PATH {
            let text = p.styled("Browse\u{2026}", BODY_MEDIUM, None);
            let browse = (text.width + p.s(SPACE[6])).ceil();
            field.w = (field.w - browse - p.s(SPACE[3])).max(1.0);
            controls::draw_button(
                p,
                ui,
                hits,
                field.right() + p.s(SPACE[3]),
                field.y,
                "Browse\u{2026}",
                None,
                ButtonStyle::Normal,
                button(SqlOp::Browse),
                clip,
            );
        }
        controls::draw_text_field(
            p,
            hits,
            field,
            &value_of(draft, id),
            edit_of(id),
            placeholder,
            error(id),
            WidgetId::SettingsField(id),
            clip,
        );
        *y += row.height + gap;
    };

    text_row(p, hits, &mut y, NAME, "Name", "Unique.", "My database");

    let row = controls::draw_row(p, ui, hits, clip, x, y, w, "Engine", "", "", None);
    let engine = if draft.is_postgres() {
        "PostgreSQL"
    } else {
        "SQLite"
    };
    controls::draw_dropdown(p, ui, hits, row.control, engine, open(ENGINE), ENGINE, clip);
    y += row.height + gap;

    match &draft.target {
        SqlTarget::Sqlite { .. } => text_row(
            p,
            hits,
            &mut y,
            PATH,
            "Database file",
            "An existing file. ~ is your home directory.",
            "~/data.db",
        ),
        SqlTarget::Postgres { sslmode, .. } => {
            text_row(p, hits, &mut y, HOST, "Host", "", "localhost");
            text_row(p, hits, &mut y, PORT, "Port", "1 to 65535.", "5432");
            text_row(
                p,
                hits,
                &mut y,
                DATABASE,
                "Database",
                "Empty: the user's name.",
                "",
            );
            text_row(p, hits, &mut y, USER, "User", "", "");
            let row = controls::draw_row(
                p,
                ui,
                hits,
                clip,
                x,
                y,
                w,
                "SSL mode",
                "prefer and require encrypt; verify-full also checks the certificate and host.",
                "",
                None,
            );
            controls::draw_dropdown(
                p,
                ui,
                hits,
                row.control,
                sslmode.label(),
                open(SSLMODE),
                SSLMODE,
                clip,
            );
            y += row.height + gap;
        }
    }

    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Production",
        "Opens read-only until writes are unlocked in the window.",
        "",
        None,
    );
    controls::draw_toggle(
        p,
        ui,
        hits,
        row.control,
        draft.production,
        WidgetId::SettingsField(PRODUCTION),
        clip,
    );
    y += row.height + gap;

    if let SqlTarget::Postgres {
        remember_password, ..
    } = &draft.target
    {
        let help = match &state.sql.keyring {
            Some(why) => format!("Unavailable: {why}"),
            None => "Saved in the system's keyring; without it, asked on connect.".to_owned(),
        };
        let row = controls::draw_row(
            p,
            ui,
            hits,
            clip,
            x,
            y,
            w,
            "Remember password",
            &help,
            "",
            None,
        );
        controls::draw_toggle(
            p,
            ui,
            hits,
            row.control,
            *remember_password && state.sql.keyring.is_none(),
            WidgetId::SettingsField(REMEMBER),
            clip,
        );
        y += row.height + gap;

        let row = controls::draw_row(
            p,
            ui,
            hits,
            clip,
            x,
            y,
            w,
            "Password",
            "For Test Connection; saved only with Remember password.",
            "",
            None,
        );
        let typed = "\u{2022}".repeat(state.sql.password.expose().len().min(32));
        let dots;
        let mut edit = None;
        if let Some(e) = edit_of(PASSWORD) {
            dots = LineEdit {
                text: "*".repeat(e.text.chars().count()),
                cursor: e.text.get(..e.cursor).map_or(0, |t| t.chars().count()),
                all_selected: e.all_selected,
            };
            edit = Some(&dots);
        }
        controls::draw_text_field(
            p,
            hits,
            row.control,
            &typed,
            edit,
            "Unchanged",
            false,
            WidgetId::SettingsField(PASSWORD),
            clip,
        );
        y += row.height + gap;
    }

    let mut bx = x;
    let delete = if state.confirm == Some(ConfirmTarget::DeleteSqlConnection) {
        "Click again to delete"
    } else if state.sql.saved() {
        "Delete"
    } else {
        "Discard"
    };
    let mut bottom = y;
    for (label, style, op) in [
        ("Save", ButtonStyle::Primary, SqlOp::Save),
        ("Test Connection", ButtonStyle::Normal, SqlOp::Test),
        (delete, ButtonStyle::Normal, SqlOp::Delete),
    ] {
        let rect = controls::draw_button(p, ui, hits, bx, y, label, None, style, button(op), clip);
        bx = rect.right() + p.s(SPACE[3]);
        bottom = rect.bottom();
    }
    y = bottom + p.s(SPACE[3]);

    let message = match (&state.sql.problem, &state.sql.test) {
        (Some(problem), _) => Some(((*problem).to_owned(), rgba(theme.ui.error, 1.0))),
        (None, Some(None)) => Some(("Connecting\u{2026}".to_owned(), muted)),
        (None, Some(Some(Ok(line)))) => Some((line.clone(), rgba(theme.ui.success, 1.0))),
        (None, Some(Some(Err(why)))) => Some((why.clone(), rgba(theme.ui.error, 1.0))),
        (None, None) => None,
    };
    if let Some((text, color)) = message {
        let t = p.styled(&text, CAPTION, Some(w));
        p.emit(&t, x, y, color, clip);
        y += t.height;
    }
    y - y0 + gap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_validate_and_ids_belong_here() {
        assert!(owns(NAME) && owns(PASSWORD) && !owns(END));
        let mut page = SqlPage::default();
        page.new_draft();
        let mut draft = page.draft.expect("draft");
        let other = SqlConnection {
            id: "0000000000000001".into(),
            name: "taken".into(),
            ..draft.clone()
        };
        let others = [other];
        assert!(!set_value(&mut draft, &others, NAME, "  "));
        assert!(!set_value(&mut draft, &others, NAME, "taken"));
        assert!(set_value(&mut draft, &others, NAME, "mine"));
        for bad in ["0", "65536", "x", ""] {
            assert!(!set_value(&mut draft, &others, PORT, bad), "{bad}");
        }
        assert!(set_value(&mut draft, &others, PORT, "6543"));
        assert_eq!(value_of(&draft, PORT), "6543");
        assert_eq!(draft.problem(&others), Some("User is required"));
        assert!(set_value(&mut draft, &others, USER, "me"));
        assert_eq!(draft.problem(&others), None);
    }
}
