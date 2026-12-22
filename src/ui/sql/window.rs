//! A query window of the mosaic (SPEC 37): the bar, the SQL editor, the
//! divider, the results and their status line.

use std::path::PathBuf;
use std::time::Instant;

use winit::window::CursorIcon;

use crate::files::document::{self, DocId};
use crate::sql::mark::mark;
use crate::sql::result::{DbError, ResultSet};
use crate::sql::store::{HistoryEntry, SqlConnection};
use crate::sql::{ConnWorker, ExportHandle};
use crate::ui::design::{
    BODY, CAPTION, ICON_SM, MONO, SPACE, metric_control_h, metric_row_compact_h, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::fuzzy_score;
use crate::ui::settings::controls::LineEdit;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::viewer::{FileView, LoadedHighlight, ViewerLayout, ViewerParams, render_code};
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::grid::{self, Grid};
use super::panel::ConnectionStatus;
use super::{SqlWidget, hit, production_badge, region};

/// Most editor text `session.json` keeps.
pub const SESSION_TEXT: usize = 256 * 1024;

/// What the window queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A saved connection, by id.
    Saved(String),
    /// A SQLite file opened from Files.
    Temporary(PathBuf),
    /// None chosen yet.
    None,
}

#[derive(Debug, Clone, Default)]
pub enum RunStatus {
    #[default]
    Idle,
    Running {
        since: Instant,
        /// The timeout already asked to cancel.
        timed_out: bool,
    },
    Done(String),
    Failed(String),
    /// The server is gone; **Run** reconnects.
    Lost(String),
}

/// The state of a window's connection: `open`, whether it has one at all,
/// and `connected`, whether the last run left it open.
fn window_status(run: &RunStatus, open: bool, connected: bool) -> ConnectionStatus {
    match run {
        RunStatus::Lost(_) => ConnectionStatus::Error,
        _ if !open => ConnectionStatus::Idle,
        _ if connected => ConnectionStatus::Connected,
        RunStatus::Running { .. } => ConnectionStatus::Connecting,
        RunStatus::Failed(_) => ConnectionStatus::Error,
        RunStatus::Idle | RunStatus::Done(_) => ConnectionStatus::Idle,
    }
}

#[derive(Debug, Default)]
pub struct HistoryList {
    /// `None` while it loads.
    pub entries: Option<Vec<HistoryEntry>>,
    pub search: LineEdit,
    pub cursor: usize,
    pub first: usize,
    /// Of the last frame.
    pub rect: Rect,
}

impl HistoryList {
    /// The indexes of the entries that match the search.
    pub fn matches(&self) -> Vec<usize> {
        let entries = self.entries.as_deref().unwrap_or_default();
        (0..entries.len())
            .filter(|&i| {
                self.search.text.is_empty()
                    || fuzzy_score(&self.search.text, &entries[i].sql).is_some()
            })
            .collect()
    }
}

#[derive(Debug, Default)]
pub struct ExportState {
    pub handle: Option<ExportHandle>,
    pub rows: u64,
    /// «Exported N rows», and the file.
    pub done: Option<(u64, PathBuf)>,
}

#[derive(Debug)]
pub struct SqlWindow {
    /// Stable id the threads answer to.
    pub key: u64,
    pub target: Target,
    /// The connection as last resolved.
    pub connection: Option<SqlConnection>,
    /// `connections.json` was read and `target` is not in it.
    pub missing: bool,
    pub editor: FileView,
    /// Buffer version at the last run (or load): the title's `●`.
    clean_version: u64,
    pub result: Option<ResultSet>,
    /// The statement of `result`, which **Export** runs again.
    pub statement: String,
    pub status: RunStatus,
    pub writes_unlocked: bool,
    pub in_transaction: bool,
    pub worker: Option<ConnWorker>,
    /// The last run left `worker`'s connection open.
    pub connected: bool,
    pub export: ExportState,
    pub history: Option<HistoryList>,
    pub grid: Grid,
    /// The last run was **Run all** (to run again after a password).
    pub last_all: bool,
    /// The keyboard is on the results rather than the editor.
    pub grid_focus: bool,
    /// Share of the height the editor takes.
    pub split: f32,
    pub dragging_split: bool,
    pub content: Rect,
    pub editor_rect: Rect,
    split_area: Rect,
    pub connection_rect: Rect,
    /// `sql.max_cell_chars`, as of the last tick.
    pub max_cell_chars: usize,
    /// Highlighting to open in the worker.
    pub pending_highlight: Vec<LoadedHighlight>,
}

impl SqlWindow {
    pub fn new(key: u64, target: Target) -> Self {
        let mut editor = FileView::new(PathBuf::from("query.sql"), "query.sql".to_owned(), 0);
        editor.scratch = true;
        Self {
            key,
            target,
            connection: None,
            missing: false,
            editor,
            clean_version: 0,
            result: None,
            statement: String::new(),
            status: RunStatus::Idle,
            writes_unlocked: false,
            in_transaction: false,
            worker: None,
            connected: false,
            export: ExportState::default(),
            history: None,
            grid: Grid::default(),
            last_all: false,
            grid_focus: false,
            split: 0.4,
            dragging_split: false,
            content: Rect::default(),
            editor_rect: Rect::default(),
            split_area: Rect::default(),
            connection_rect: Rect::default(),
            max_cell_chars: 500,
            pending_highlight: Vec::new(),
        }
    }

    /// Fills the editor.
    pub fn load(&mut self, id: DocId, text: String) {
        let mut fresh = FileView::new(self.editor.path.clone(), "query.sql".to_owned(), id);
        fresh.scratch = true;
        let mut doc = document::from_text(id, &fresh.path, text);
        doc.plain = false;
        let loaded = fresh.apply_loaded(Ok(doc));
        fresh.layout = self.editor.layout;
        self.editor = fresh;
        self.clean_version = self.version();
        self.pending_highlight.extend(loaded);
    }

    fn version(&self) -> u64 {
        self.editor.buffer.as_ref().map_or(0, |b| b.version)
    }

    pub fn text(&self) -> String {
        self.editor.buffer.as_ref().map_or_else(String::new, |b| {
            b.to_arc_text_and_line_starts().0.to_string()
        })
    }

    /// The text `session.json` keeps.
    pub fn session_text(&self) -> String {
        let mut text = self.text();
        if text.len() > SESSION_TEXT {
            let mut end = SESSION_TEXT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        text
    }

    pub fn dirty(&self) -> bool {
        self.version() != self.clean_version
    }

    pub fn mark_clean(&mut self) {
        self.clean_version = self.version();
    }

    pub fn name(&self) -> String {
        match (&self.connection, &self.target) {
            (Some(connection), _) => connection.name.clone(),
            (None, Target::Temporary(path)) => path
                .file_name()
                .map_or_else(|| "database".into(), |n| n.to_string_lossy().into_owned()),
            (None, _) => "SQL".to_owned(),
        }
    }

    pub fn production(&self) -> bool {
        self.connection.as_ref().is_some_and(|c| c.production)
    }

    pub fn title(&self) -> String {
        let dot = if self.dirty() { "\u{25cf} " } else { "" };
        let production = match (self.production(), self.writes_unlocked) {
            (false, _) => "",
            (true, false) => " \u{b7} PROD",
            (true, true) => " \u{b7} PROD \u{b7} WRITES ON",
        };
        format!("{dot}{}{production}", self.name())
    }

    /// The editor, for the app's keys, mouse and search.
    pub fn editor(&self) -> Option<&FileView> {
        (!self.grid_focus).then_some(&self.editor)
    }

    pub fn editor_mut(&mut self) -> Option<&mut FileView> {
        (!self.grid_focus).then_some(&mut self.editor)
    }

    /// The state of the window's own connection.
    pub fn connection_status(&self) -> ConnectionStatus {
        window_status(&self.status, self.worker.is_some(), self.connected)
    }

    pub fn running(&self) -> bool {
        matches!(self.status, RunStatus::Running { .. })
    }

    /// Shows an error and, when PostgreSQL points at a character, marks it.
    /// `at` is where the statement starts in the editor.
    pub fn show_error(&mut self, error: &DbError, at: usize) {
        if let (Some(position), Some(buffer)) = (error.position, &self.editor.buffer) {
            let text = buffer.to_arc_text_and_line_starts().0;
            self.editor.local_diagnostics = mark(&text, at, position, &error.message);
        }
        let message = error.to_string();
        self.status = if error.lost {
            RunStatus::Lost(message)
        } else {
            RunStatus::Failed(message)
        };
    }

    /// Where the divider goes while it is dragged.
    pub fn drag_split(&mut self, y: f32) {
        let area = self.split_area;
        if area.h > 0.0 {
            self.split = ((y - area.y) / area.h).clamp(0.1, 0.9);
        }
    }
}

/// What the frame needs besides the window.
pub struct Draw {
    /// `sql.max_cell_chars`.
    pub max_chars: usize,
    pub now: Instant,
}

fn rows_label(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} row{}", if n == 1 { "" } else { "s" })
}

/// The status line of a finished run.
pub fn done_line(
    result: Option<&ResultSet>,
    affected: Option<u64>,
    statements: usize,
    elapsed: std::time::Duration,
) -> String {
    let mut parts = Vec::new();
    if statements > 1 {
        parts.push(format!("{statements} statements"));
    }
    match (result, affected) {
        (Some(set), _) if set.too_large => {
            parts.push("result too large \u{b7} export instead".to_owned());
        }
        (Some(set), _) if set.truncated => {
            parts.push(format!(
                "{} shown \u{b7} more available",
                rows_label(set.rows() as u64)
            ));
        }
        (Some(set), _) => parts.push(rows_label(set.rows() as u64)),
        (None, Some(n)) => parts.push(format!("{} affected", rows_label(n))),
        (None, None) => parts.push("OK".to_owned()),
    }
    let ms = elapsed.as_secs_f64() * 1000.0;
    parts.push(if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.2} s", ms / 1000.0)
    });
    parts.join(" \u{b7} ")
}

struct Bar<'a, 'p> {
    p: &'a mut Painter<'p>,
    ui: &'a UiState,
    hits: &'a mut Vec<HitRegion>,
    clip: Rect,
    y: f32,
    h: f32,
}

impl Bar<'_, '_> {
    fn width(&mut self, label: &str) -> f32 {
        let shaped = self.p.styled(label, crate::ui::design::LABEL, None);
        shaped.width + self.p.s(SPACE[4]) * 2.0
    }

    fn button(&mut self, x: f32, width: f32, label: &str, kind: ButtonKind, widget: SqlWidget) {
        let rect = Rect::new(x, self.y, width, self.h);
        widgets::button_in_rect(
            self.p,
            self.ui,
            self.hits,
            rect,
            label,
            kind,
            WidgetId::Sql(widget),
            None,
            self.clip,
        );
    }

    /// A button at the right edge; returns the new right edge.
    fn right(&mut self, right: f32, label: &str, kind: ButtonKind, widget: SqlWidget) -> f32 {
        let width = self.width(label);
        self.button(right - width, width, label, kind, widget);
        right - width - self.p.s(SPACE[2])
    }
}

/// `view` in the code editor's painter, filling `area`.
fn code(
    p: &mut Painter,
    view: &mut FileView,
    params: &ViewerParams,
    focused: bool,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    view.layout = ViewerLayout {
        area,
        body: area,
        text: area,
        line_h: params.editor_line_h.max(1.0),
        char_w: view.layout.char_w,
    };
    let probe = p.text(
        &"0".repeat(64),
        UiFont::Mono,
        params.editor_font_px / p.scale,
        crate::ui::design::WEIGHT_REGULAR,
        None,
    );
    view.layout.char_w = (probe.width / 64.0).max(1.0);
    let mut local = ViewerParams {
        focused,
        top: view.scroll_line,
        ..params.clone()
    };
    local.area = area;
    render_code(p, view, &local, ui, hits, area);
}

/// Draws the window's content in `area`, under the window's header.
pub fn draw(
    p: &mut Painter,
    win: &mut SqlWindow,
    params: &ViewerParams,
    data: &Draw,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let t = *p.tokens();
    win.content = area;
    let gap = p.s(SPACE[2]);
    let pad = p.s(SPACE[3]);
    let control = p.s(metric_control_h());
    let row = p.s(metric_row_compact_h());
    let line = p.hairline();

    // The bar: one row, or two when the window is too narrow for the name,
    // the badge and every button.
    let name = win.name();
    let chevron = p.s(ICON_SM);
    let unlock = win.production() && !win.writes_unlocked;
    let temporary = matches!(win.target, Target::Temporary(_));
    let mut bar = Bar {
        p: &mut *p,
        ui,
        hits: &mut *hits,
        clip: area,
        y: area.y + pad * 0.5,
        h: control,
    };
    let name_w = bar.width(&name) + chevron;
    let badge_w = if win.production() {
        let label = if win.writes_unlocked {
            "PROD \u{b7} WRITES ON"
        } else {
            "PROD"
        };
        bar.width(label)
    } else {
        0.0
    };
    let mut buttons = vec!["Run all", "Run", "History"];
    if win.running() {
        buttons.push("Cancel");
    }
    if temporary {
        buttons.push("Save connection");
    }
    if unlock {
        buttons.push("Unlock writes");
    }
    let needed: f32 = buttons.iter().map(|b| bar.width(b) + gap).sum::<f32>()
        + name_w
        + badge_w
        + pad * 2.0
        + gap;
    let two_rows = needed > area.w;
    let top = bar.y;
    let second = top + control + gap;
    if two_rows {
        bar.y = second;
    }
    let mut right = area.right() - pad;
    if win.running() {
        right = bar.right(right, "Cancel", ButtonKind::Danger, SqlWidget::Cancel);
    }
    right = bar.right(right, "Run all", ButtonKind::Secondary, SqlWidget::RunAll);
    right = bar.right(
        right,
        "Run",
        if win.running() {
            ButtonKind::Secondary
        } else {
            ButtonKind::Primary
        },
        SqlWidget::Run,
    );
    right = bar.right(right, "History", ButtonKind::Ghost, SqlWidget::History);
    let history_x = right;
    // With two rows the rest goes beside the connection.
    bar.y = top;
    let mut right = if two_rows { area.right() - pad } else { right };
    if temporary {
        right = bar.right(
            right,
            "Save connection",
            ButtonKind::Ghost,
            SqlWidget::SaveConnection,
        );
    }
    if unlock {
        right = bar.right(right, "Unlock writes", ButtonKind::Ghost, SqlWidget::Unlock);
    }
    let mut x = area.x + pad;
    let room = (right - x - badge_w - gap).max(0.0);
    let width = name_w.min(room);
    win.connection_rect = Rect::new(x, bar.y, width, control);
    bar.button(
        x,
        width,
        "",
        ButtonKind::Secondary,
        SqlWidget::ConnectionSelect,
    );
    {
        let text = Rect::new(
            x + pad,
            bar.y,
            (width - pad * 2.0 - chevron).max(0.0),
            control,
        );
        let shaped = bar.p.styled(&name, crate::ui::design::LABEL, Some(text.w));
        let color = rgba(bar.p.theme.foreground, 1.0);
        bar.p.emit_centered_y(
            &shaped,
            text.x,
            text.y,
            control,
            color,
            text.intersect(area),
        );
        bar.p.icon(
            Icon::ChevronDown,
            Rect::new(text.right() + gap * 0.5, bar.y, chevron, control),
            chevron,
            rgba(t.text_muted, 1.0),
            area,
        );
    }
    x += width + gap;
    if win.production() && right > x {
        let clip = Rect::new(x, bar.y, right - x, control);
        production_badge(bar.p, x, bar.y, control, win.writes_unlocked, clip);
    }
    let bar_h = if two_rows {
        control * 2.0 + gap + pad
    } else {
        control + pad
    };
    p.rect(
        Rect::new(area.x, area.y + bar_h - line, area.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        area,
    );

    // Editor, divider, results.
    let below = Rect::new(area.x, area.y + bar_h, area.w, (area.h - bar_h).max(0.0));
    win.split_area = below;
    let editor_h = (below.h * win.split).floor();
    let editor = Rect::new(below.x, below.y, below.w, editor_h);
    win.editor_rect = editor;
    p.rect(
        editor,
        rgba(params.code.colors.background, 1.0),
        None,
        0.0,
        area,
    );
    let focused = params.focused && !win.grid_focus && win.history.is_none();
    code(p, &mut win.editor, params, focused, ui, hits, editor);

    let grab = p.s(6.0);
    let divider = Rect::new(below.x, editor.bottom() - grab * 0.5, below.w, grab);
    let dragging = win.dragging_split || ui.hovered == Some(WidgetId::Sql(SqlWidget::Splitter));
    p.rect(
        Rect::new(below.x, editor.bottom(), below.w, line),
        rgba(if dragging { t.accent } else { t.border }, 1.0),
        None,
        0.0,
        area,
    );

    // The header of the results.
    let header = Rect::new(below.x, editor.bottom() + line, below.w, row + gap);
    let status_h = row;
    let results = Rect::new(
        below.x,
        header.bottom(),
        below.w,
        (below.bottom() - header.bottom() - status_h).max(0.0),
    );
    let mut bar = Bar {
        p: &mut *p,
        ui,
        hits: &mut *hits,
        clip: header,
        y: header.y + gap * 0.5,
        h: row,
    };
    let mut right = header.right() - pad;
    if win.export.handle.is_some() {
        right = bar.right(
            right,
            "Cancel export",
            ButtonKind::Ghost,
            SqlWidget::ExportCancel,
        );
        let label = format!("Exporting\u{2026} {}", rows_label(win.export.rows));
        let shaped = bar.p.styled(&label, CAPTION, None);
        right -= shaped.width;
        bar.p
            .emit_centered_y(&shaped, right, bar.y, row, rgba(t.text_muted, 1.0), header);
    } else {
        if win.result.is_some() {
            right = bar.right(right, "Export", ButtonKind::Ghost, SqlWidget::Export);
        }
        if let Some((rows, _)) = &win.export.done {
            right = bar.right(
                right,
                "Open folder",
                ButtonKind::Ghost,
                SqlWidget::OpenFolder,
            );
            let label = format!("Exported {}", rows_label(*rows));
            let shaped = bar.p.styled(&label, CAPTION, None);
            right -= shaped.width;
            bar.p
                .emit_centered_y(&shaped, right, bar.y, row, rgba(t.success, 1.0), header);
        }
    }
    let title = p.styled("Results", crate::ui::design::LABEL_STRONG, None);
    p.emit_centered_y(
        &title,
        header.x + pad,
        header.y,
        header.h,
        rgba(p.theme.foreground, 1.0),
        Rect::new(header.x, header.y, (right - header.x).max(0.0), header.h),
    );
    // Over the editor's last pixels.
    region(hits, SqlWidget::Splitter, divider, CursorIcon::RowResize);

    match &win.result {
        Some(set) if !set.columns.is_empty() => {
            let data = grid::Draw {
                set,
                max_chars: data.max_chars,
                focused: params.focused && win.grid_focus,
            };
            grid::draw(p, &mut win.grid, &data, ui, hits, results);
        }
        _ => win.grid.area = Rect::default(),
    }

    // The status line.
    let status = Rect::new(below.x, below.bottom() - status_h, below.w, status_h);
    p.rect(
        Rect::new(status.x, status.y, status.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        area,
    );
    let (text, color, reconnect) = match &win.status {
        _ if win.missing => ("Connection not found".to_owned(), t.error, false),
        _ if win.target == Target::None => ("Choose a connection".to_owned(), t.text_muted, false),
        RunStatus::Idle => ("Ready".to_owned(), t.text_muted, false),
        RunStatus::Running { since, .. } => {
            let secs = data.now.saturating_duration_since(*since).as_secs_f32();
            (format!("Running\u{2026} {secs:.0} s"), t.text_muted, false)
        }
        RunStatus::Done(line) => (line.clone(), t.text_muted, false),
        RunStatus::Failed(message) => (message.clone(), t.error, false),
        RunStatus::Lost(message) => (message.clone(), t.error, true),
    };
    let mut right = status.right() - pad;
    if reconnect {
        let shaped = p.styled("Reconnect", CAPTION, None);
        right -= shaped.width;
        p.emit_centered_y(
            &shaped,
            right,
            status.y,
            status.h,
            rgba(t.accent, 1.0),
            status,
        );
        hit(
            hits,
            SqlWidget::Reconnect,
            Rect::new(right, status.y, shaped.width, status.h),
        );
        right -= gap * 2.0;
    }
    if win.in_transaction {
        let shaped = p.styled("Transaction open", CAPTION, None);
        right -= shaped.width;
        p.emit_centered_y(
            &shaped,
            right,
            status.y,
            status.h,
            rgba(t.warning, 1.0),
            status,
        );
        right -= gap * 2.0;
    }
    // A long error wraps into the results, where there is no table.
    let width = (right - status.x - pad).max(0.0);
    let first = text.lines().next().unwrap_or_default();
    let shaped = p.styled(first, CAPTION, Some(width));
    p.emit_centered_y(
        &shaped,
        status.x + pad,
        status.y,
        status.h,
        rgba(color, 1.0),
        Rect::new(status.x, status.y, right - status.x, status.h),
    );
    if let RunStatus::Failed(message) | RunStatus::Lost(message) = &win.status
        && win.result.is_none()
    {
        let shaped = p.styled(message, BODY, Some((results.w - pad * 2.0).max(1.0)));
        p.emit(
            &shaped,
            results.x + pad,
            results.y + pad,
            rgba(t.error, 1.0),
            results,
        );
    }

    if let Some(history) = &mut win.history {
        let width = p.s(520.0).min(area.w - pad * 2.0);
        let x = (history_x - width * 0.5).clamp(area.x + pad, area.right() - pad - width);
        let top = area.y + bar_h;
        let rect = Rect::new(x, top, width, p.s(360.0).min(area.bottom() - top - pad));
        draw_history(p, history, ui, hits, rect);
    }
}

fn draw_history(
    p: &mut Painter,
    history: &mut HistoryList,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
) {
    let t = *p.tokens();
    let pad = p.s(SPACE[3]);
    let control = p.s(metric_control_h());
    let row = p.s(metric_row_compact_h());
    history.rect = rect;
    let radius = p.s(radius_md());
    // Over the editor: its own layer covers what is behind.
    p.out.finish_layer();
    p.rect(
        rect,
        rgba(t.surface_elevated, 1.0),
        Some(rgba(t.border, 1.0)),
        radius,
        rect,
    );
    let search = Rect::new(rect.x + pad, rect.y + pad, rect.w - pad * 2.0, control);
    widgets::field_box(p, search, true, false, rect);
    widgets::field_text(
        p,
        search,
        &history.search.text,
        Some(history.search.view()),
        "Search history",
        UiFont::Sans,
        rect,
    );
    region(hits, SqlWidget::HistorySearch, search, CursorIcon::Text);
    let list = Rect::new(
        rect.x,
        search.bottom() + pad,
        rect.w,
        (rect.bottom() - search.bottom() - pad * 2.0).max(0.0),
    );
    let found = history.matches();
    if history.entries.is_none() || found.is_empty() {
        let label = if history.entries.is_none() {
            "Loading\u{2026}"
        } else {
            "No queries yet"
        };
        let shaped = p.styled(label, CAPTION, None);
        p.emit(&shaped, list.x + pad, list.y, rgba(t.text_muted, 1.0), list);
        return;
    }
    let visible = ((list.h / row) as usize).max(1);
    history.cursor = history.cursor.min(found.len() - 1);
    if history.cursor < history.first {
        history.first = history.cursor;
    } else if history.cursor >= history.first + visible {
        history.first = history.cursor + 1 - visible;
    }
    history.first = history.first.min(found.len().saturating_sub(visible));
    let entries = history.entries.as_deref().unwrap_or_default();
    for (n, &index) in found.iter().enumerate().skip(history.first).take(visible) {
        let entry = &entries[index];
        let top = list.y + (n - history.first) as f32 * row;
        let band = Rect::new(list.x + pad * 0.5, top, list.w - pad, row);
        let widget = SqlWidget::HistoryRow(n.min(usize::from(u16::MAX)) as u16);
        hit(hits, widget, band);
        if n == history.cursor || ui.hovered == Some(WidgetId::Sql(widget)) {
            let tint = p.hover_fill(1.0);
            p.rect(band, tint, None, radius, list);
        }
        let note = match (&entry.error, entry.rows) {
            (Some(_), _) => "error".to_owned(),
            (None, Some(n)) => rows_label(n),
            (None, None) => "OK".to_owned(),
        };
        let note = p.styled(
            &format!("{note} \u{b7} {} ms", entry.duration_ms),
            CAPTION,
            None,
        );
        let color = if entry.error.is_some() {
            t.error
        } else {
            t.text_muted
        };
        let note_x = band.right() - note.width - pad * 0.5;
        p.emit_centered_y(&note, note_x, top, row, rgba(color, 1.0), list);
        let line: String = entry
            .sql
            .split_whitespace()
            .take(60)
            .collect::<Vec<_>>()
            .join(" ");
        let width = (note_x - band.x - pad).max(0.0);
        let shaped = p.styled(&line, MONO, Some(width));
        p.emit_centered_y(
            &shaped,
            band.x + pad * 0.5,
            top,
            row,
            rgba(p.theme.foreground, 1.0),
            list,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn status_lines() {
        assert_eq!(rows_label(10_000), "10,000 rows");
        assert_eq!(rows_label(1), "1 row");
        let line = done_line(None, Some(3), 2, Duration::from_millis(12));
        assert_eq!(line, "2 statements \u{b7} 3 rows affected \u{b7} 12 ms");
        let line = done_line(None, None, 1, Duration::from_millis(1500));
        assert_eq!(line, "OK \u{b7} 1.50 s");
    }

    #[test]
    fn the_title_and_the_session_text() {
        let mut window = SqlWindow::new(1, Target::Temporary("/a/b.db".into()));
        window.load(1, "select 1".into());
        assert_eq!(window.title(), "b.db");
        assert_eq!(window.session_text(), "select 1");
        window
            .editor
            .buffer
            .as_mut()
            .expect("buffer")
            .insert_text("x");
        assert!(window.title().starts_with('\u{25cf}'));
    }

    #[test]
    fn a_window_goes_through_the_states_of_its_connection() {
        use ConnectionStatus::{Connected, Connecting, Error, Idle};
        let running = RunStatus::Running {
            since: Instant::now(),
            timed_out: false,
        };
        assert_eq!(window_status(&RunStatus::Idle, false, false), Idle);
        assert_eq!(window_status(&running, true, false), Connecting);
        let done = RunStatus::Done(String::new());
        assert_eq!(window_status(&done, true, true), Connected);
        // The next queries use the open connection.
        assert_eq!(window_status(&running, true, true), Connected);
        // A wrong query does not close it; a server that cannot be reached
        // or that went away does.
        let failed = RunStatus::Failed(String::new());
        assert_eq!(window_status(&failed, true, true), Connected);
        assert_eq!(window_status(&failed, true, false), Error);
        let lost = RunStatus::Lost(String::new());
        assert_eq!(window_status(&lost, true, false), Error);
        // **Disconnect** frees the connection.
        assert_eq!(window_status(&RunStatus::Idle, false, true), Idle);
    }
}
