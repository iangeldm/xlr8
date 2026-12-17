//! The endpoint window (SPEC 28): a mosaic window with the request above and
//! its response below. It works on a copy of the endpoint; the app writes
//! the copy back into the project and runs the requests.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::api::model::{
    Auth, Body, Capture, Endpoint, FormField, FormValue, HistoryEntry, KeyLocation, KeyValue,
    Method,
};
use crate::api::url::{path_rows, query_from_url, url_with_query};
use crate::api::vars::Resolver;
use crate::config::theme::Rgb;
use crate::files::document::{self, DocId};
use crate::lint::{Diagnostic, DiagnosticSource, Severity};
use crate::ui::design::{
    BODY, CAPTION, ICON_SM, LABEL, SPACE, metric_control_h, metric_row_compact_h, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::controls::{EditOutcome, LineEdit};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::viewer::{FileView, LoadedHighlight, ViewerParams, render_code};
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::{
    ApiWidget, Completion, CompletionKey, Field, RequestTab, ResponseTab, Table, hit, method_color,
    pill,
};

/// Above this size a JSON response has no block folding.
pub const FOLD_LIMIT: usize = 5 << 20;
/// Below this width (logical) the bars take two rows.
const NARROW: f32 = 520.0;
/// The keyring is slow: say so after this long.
pub const KEYRING_HINT: Duration = Duration::from_millis(500);

/// What keys go to inside the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    None,
    Field(Field),
    Body,
    Response,
}

/// What the app knows that the window shows.
#[derive(Debug, Clone, Default)]
pub struct WindowContext {
    pub resolver: Resolver,
    /// The auth in effect, and whose it is.
    pub auth: Auth,
    pub auth_from: String,
    /// Ports listening in the session's terminals, newest first.
    pub ports: Vec<u16>,
    /// The proxy and limits the options fall back to.
    pub default_timeout: u32,
    pub default_max_mb: u32,
    pub default_follow: bool,
    pub default_redirects: u32,
}

/// A response on screen.
#[derive(Debug, Clone, Default)]
pub struct ResponseInfo {
    pub status: u16,
    pub status_text: String,
    pub elapsed_ms: u32,
    pub size: u64,
    /// The limit it was cut at, in MB.
    pub truncated_at: Option<u32>,
    pub redirects: Vec<String>,
    pub headers: Vec<(String, String)>,
    pub insecure_tls: bool,
    /// The media type of a body that cannot be shown.
    pub binary: Option<String>,
    /// The body as received (for «Save to file»).
    pub raw: Arc<Vec<u8>>,
    /// The formatted text shown.
    pub text: Arc<str>,
    /// `json`, `xml`, `html` or `txt`.
    pub language: &'static str,
    /// `(variable, shown value or why not)`.
    pub captures: Vec<(String, Result<String, String>)>,
    pub from_history: bool,
}

#[derive(Debug, Clone, Default)]
pub enum Run {
    #[default]
    Idle,
    Queued(u64),
    Running {
        id: u64,
        started: Instant,
        /// Still reading secrets.
        keyring: bool,
    },
    Failed(String),
    Done(Box<ResponseInfo>),
}

impl Run {
    pub fn in_flight(&self) -> Option<u64> {
        match self {
            Run::Queued(id) | Run::Running { id, .. } => Some(*id),
            _ => None,
        }
    }
}

/// What the app must do after an event in the window.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowAction {
    /// Send, or cancel the request in flight.
    SendOrCancel,
    /// The endpoint changed.
    Edited,
    /// The auth secret of the field was typed.
    SetSecret(String),
    MethodMenu,
    BodyKindMenu,
    AuthMenu,
    PortMenu,
    WindowMenu,
    ToggleHistory,
    HistoryPick(u16),
    Compare,
    SaveBody,
    SaveFull,
    ChooseBinary,
    ChooseFormFile(u16),
    CopyHeaders,
    /// A pasted cURL command.
    ImportCurl(String),
    Format,
}

#[derive(Debug)]
pub struct ApiWindow {
    pub project: String,
    pub endpoint: String,
    /// The working copy.
    pub ep: Endpoint,
    /// Changes not yet on disk.
    pub dirty: bool,
    pub read_only: bool,
    pub ctx: WindowContext,
    pub request_tab: RequestTab,
    pub response_tab: ResponseTab,
    pub focus: Focus,
    pub edit: Option<LineEdit>,
    /// The variable popup, and where it hangs from (last frame).
    pub completion: Option<Completion>,
    pub completion_anchor: Rect,
    /// The json/text body, in the code editor.
    pub body: FileView,
    pub response: FileView,
    pub run: Run,
    /// The history list while open.
    pub history: Option<Vec<HistoryEntry>>,
    pub checked: Vec<u16>,
    /// Share of the height the request takes.
    pub split: f32,
    pub dragging_split: bool,
    /// First row shown of the request tables and the response lists.
    pub scroll: u16,
    pub list_scroll: u16,
    /// Highlighting to open in the worker.
    pub pending_highlight: Vec<LoadedHighlight>,
    pub content: Rect,
    pub request_rect: Rect,
    pub body_rect: Rect,
    pub response_rect: Rect,
    pub list_rect: Rect,
}

/// A code view over text that is not a file.
fn scratch(name: &str) -> FileView {
    let mut view = FileView::new(PathBuf::from(name), name.to_owned(), 0);
    view.scratch = true;
    view
}

/// Loads `text` into `view`, highlighted as `name`.
fn load(view: &mut FileView, name: &str, id: DocId, text: String) -> Option<LoadedHighlight> {
    let mut fresh = scratch(name);
    let mut doc = document::from_text(id, &fresh.path, text);
    doc.plain = false;
    fresh.request = id;
    let loaded = fresh.apply_loaded(Ok(doc));
    fresh.layout = view.layout;
    *view = fresh;
    loaded
}

impl ApiWindow {
    pub fn new(project: &str, ep: Endpoint, ctx: WindowContext) -> Self {
        Self {
            project: project.to_owned(),
            endpoint: ep.id.clone(),
            ep,
            dirty: false,
            read_only: false,
            ctx,
            request_tab: RequestTab::default(),
            response_tab: ResponseTab::default(),
            focus: Focus::None,
            edit: None,
            completion: None,
            completion_anchor: Rect::default(),
            body: scratch("request.json"),
            response: scratch("response.txt"),
            run: Run::Idle,
            history: None,
            checked: Vec::new(),
            split: 0.45,
            dragging_split: false,
            scroll: 0,
            list_scroll: 0,
            pending_highlight: Vec::new(),
            content: Rect::default(),
            request_rect: Rect::default(),
            body_rect: Rect::default(),
            response_rect: Rect::default(),
            list_rect: Rect::default(),
        }
    }

    pub fn title(&self) -> String {
        let dot = if self.dirty { "● " } else { "" };
        format!("{dot}{} {}", self.ep.method.as_str(), self.ep.name)
    }

    /// The focused editor, for the app's editor keys, mouse and search.
    pub fn editor(&self) -> Option<&FileView> {
        match self.focus {
            Focus::Body => Some(&self.body),
            Focus::Response => Some(&self.response),
            _ => None,
        }
    }

    pub fn editor_mut(&mut self) -> Option<&mut FileView> {
        match self.focus {
            Focus::Body => Some(&mut self.body),
            Focus::Response => Some(&mut self.response),
            _ => None,
        }
    }

    /// Fills the body editor from the endpoint.
    pub fn load_body(&mut self, id: DocId) {
        let (name, text) = match &self.ep.body {
            Body::Json { text } => ("request.json", text.clone()),
            Body::Text { text, content_type } => (name_for(content_type), text.clone()),
            _ => return,
        };
        let loaded = load(&mut self.body, name, id, text);
        self.pending_highlight.extend(loaded);
        self.check_body();
    }

    /// Shows a response.
    pub fn show(&mut self, info: ResponseInfo, id: DocId) {
        let name = match info.language {
            "json" => "response.json",
            "xml" => "response.xml",
            "html" => "response.html",
            _ => "response.txt",
        };
        let loaded = load(&mut self.response, name, id, info.text.to_string());
        self.response.read_only = true;
        if info.text.len() > FOLD_LIMIT {
            self.response.fold_due = None;
        } else {
            self.response.fold_due = Some(Instant::now());
        }
        self.pending_highlight.extend(loaded);
        self.list_scroll = 0;
        self.run = Run::Done(Box::new(info));
    }

    /// Copies the editor's text into the endpoint and marks its problems.
    pub fn sync_body(&mut self) -> bool {
        let Some(buffer) = &self.body.buffer else {
            return false;
        };
        let new = buffer.to_arc_text_and_line_starts().0;
        let changed = match &mut self.ep.body {
            Body::Json { text } | Body::Text { text, .. } if **text != *new => {
                *text = new.to_string();
                true
            }
            _ => false,
        };
        if changed {
            self.check_body();
        }
        changed
    }

    /// Syntax errors and unresolved variables of the body.
    pub fn check_body(&mut self) {
        let (text, json) = match &self.ep.body {
            Body::Json { text } => (text.as_str(), true),
            Body::Text { text, .. } => (text.as_str(), false),
            _ => {
                self.body.local_diagnostics.clear();
                return;
            }
        };
        let mut found = Vec::new();
        if json && !text.trim().is_empty() {
            // Variables stand for any value while checking the syntax.
            let mut checked = text.to_owned();
            for token in crate::api::vars::tokens(text).into_iter().rev() {
                let width = token.range.len();
                let quoted = text[..token.range.start].ends_with('"');
                let fill = if quoted {
                    "x".repeat(width)
                } else {
                    format!("1{}", " ".repeat(width - 1))
                };
                checked.replace_range(token.range, &fill);
            }
            found = crate::lint::local::validate_local(&self.body.path, &checked);
        }
        for (line_index, line) in text.lines().enumerate() {
            for (range, name) in self.ctx.resolver.unresolved(line) {
                let start = line[..range.start].chars().count() as u32;
                let end = start + line[range].chars().count() as u32;
                found.push(Diagnostic {
                    severity: Severity::Error,
                    start_line: line_index as u32,
                    start_col: start,
                    end_line: line_index as u32,
                    end_col: end,
                    message: format!("Unresolved variable {name}"),
                    code: None,
                    source: DiagnosticSource::LocalSyntax("api"),
                });
            }
        }
        self.body.local_diagnostics = found;
    }

    /// Pretty-prints a JSON body, keeping the key order.
    pub fn format_body(&mut self, id: DocId) -> bool {
        let Body::Json { text } = &self.ep.body else {
            return false;
        };
        let pretty = crate::api::format::json_with_variables(text);
        let Some(pretty) = pretty else {
            return false;
        };
        self.ep.body = Body::Json { text: pretty };
        self.load_body(id);
        true
    }

    pub fn unresolved(&self) -> Vec<String> {
        crate::api::request::unresolved(&self.ep, &self.ctx.resolver)
    }

    fn rows(&self, table: Table) -> Vec<(String, String, bool)> {
        let plain = |rows: &[KeyValue]| {
            rows.iter()
                .map(|r| (r.key.clone(), r.value.clone(), r.enabled))
                .collect()
        };
        match (table, &self.ep.body) {
            (Table::Query, _) => plain(&self.ep.query),
            (Table::Path, _) => plain(&self.ep.path_params),
            (Table::Headers, _) => plain(&self.ep.headers),
            (Table::Form, Body::Urlencoded { fields }) => plain(fields),
            (Table::Form, Body::FormData { fields }) => fields
                .iter()
                .map(|f| {
                    let value = match &f.value {
                        FormValue::Text(t) => t.clone(),
                        FormValue::File(p) => p.display().to_string(),
                    };
                    (f.key.clone(), value, f.enabled)
                })
                .collect(),
            (Table::Form, _) => Vec::new(),
        }
    }

    pub fn field_text(&self, field: Field) -> String {
        let row = |table: Table, i: u16| self.rows(table).into_iter().nth(usize::from(i));
        let number = |n: Option<u32>| n.map_or_else(String::new, |n| n.to_string());
        match field {
            Field::Url => self.ep.url.clone(),
            Field::Key(t, i) => row(t, i).map(|r| r.0).unwrap_or_default(),
            Field::Value(t, i) => row(t, i).map(|r| r.1).unwrap_or_default(),
            Field::ContentType => match &self.ep.body {
                Body::Text { content_type, .. } => content_type.clone(),
                _ => String::new(),
            },
            Field::AuthUser => match &self.ep.auth {
                Auth::Basic { username } => username.clone(),
                _ => String::new(),
            },
            Field::AuthKeyName => match &self.ep.auth {
                Auth::ApiKey { name, .. } => name.clone(),
                _ => String::new(),
            },
            Field::Timeout => number(self.ep.options.timeout_secs),
            Field::MaxMb => number(self.ep.options.max_response_mb),
            Field::MaxRedirects => number(self.ep.options.max_redirects),
            Field::CaptureVariable(i) => self
                .ep
                .captures
                .get(usize::from(i))
                .map(|c| c.variable.clone())
                .unwrap_or_default(),
            Field::CaptureSource(i) => self
                .ep
                .captures
                .get(usize::from(i))
                .map(|c| c.source.clone())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub fn set_field(&mut self, field: Field, text: &str) {
        let number = || text.trim().parse::<u32>().ok();
        match field {
            Field::Url => {
                self.ep.url = text.to_owned();
                self.ep.query = query_from_url(text, &self.ep.query);
                self.ep.path_params = path_rows(text, &self.ep.path_params);
            }
            Field::Key(table, i) | Field::Value(table, i) => {
                let key = matches!(field, Field::Key(..));
                let i = usize::from(i);
                let set = |rows: &mut Vec<KeyValue>| {
                    if let Some(r) = rows.get_mut(i) {
                        *(if key { &mut r.key } else { &mut r.value }) = text.to_owned();
                    }
                };
                match (table, &mut self.ep.body) {
                    (Table::Query, _) => {
                        set(&mut self.ep.query);
                        self.ep.url = url_with_query(&self.ep.url, &self.ep.query);
                    }
                    (Table::Path, _) => set(&mut self.ep.path_params),
                    (Table::Headers, _) => set(&mut self.ep.headers),
                    (Table::Form, Body::Urlencoded { fields }) => set(fields),
                    (Table::Form, Body::FormData { fields }) => {
                        if let Some(f) = fields.get_mut(i) {
                            if key {
                                f.key = text.to_owned();
                            } else {
                                f.value = match f.value {
                                    FormValue::Text(_) => FormValue::Text(text.to_owned()),
                                    FormValue::File(_) => FormValue::File(text.into()),
                                };
                            }
                        }
                    }
                    (Table::Form, _) => {}
                }
            }
            Field::ContentType => {
                if let Body::Text { content_type, .. } = &mut self.ep.body {
                    *content_type = text.to_owned();
                }
            }
            Field::AuthUser => {
                if let Auth::Basic { username } = &mut self.ep.auth {
                    *username = text.to_owned();
                }
            }
            Field::AuthKeyName => {
                if let Auth::ApiKey { name, .. } = &mut self.ep.auth {
                    *name = text.to_owned();
                }
            }
            Field::Timeout => self.ep.options.timeout_secs = number().map(|n| n.clamp(1, 600)),
            Field::MaxMb => self.ep.options.max_response_mb = number().map(|n| n.clamp(1, 1024)),
            Field::MaxRedirects => self.ep.options.max_redirects = number().map(|n| n.min(50)),
            Field::CaptureVariable(i) | Field::CaptureSource(i) => {
                if let Some(c) = self.ep.captures.get_mut(usize::from(i)) {
                    if matches!(field, Field::CaptureVariable(_)) {
                        c.variable = text.to_owned();
                    } else {
                        c.source = text.to_owned();
                    }
                }
            }
            _ => {}
        }
    }

    /// Starts editing `field` with the caret at the end.
    pub fn begin(&mut self, field: Field) -> Option<WindowAction> {
        let action = self.blur();
        let mut edit = LineEdit::new(self.field_text(field));
        edit.all_selected = false;
        self.edit = Some(edit);
        self.focus = Focus::Field(field);
        action
    }

    /// Leaves the focused field; a typed secret is handed over.
    pub fn blur(&mut self) -> Option<WindowAction> {
        self.completion = None;
        let edit = self.edit.take();
        let was = std::mem::take(&mut self.focus);
        match (was, edit) {
            (Focus::Field(Field::AuthSecret), Some(edit)) if !edit.text.is_empty() => {
                Some(WindowAction::SetSecret(edit.text))
            }
            _ => None,
        }
    }

    /// A key for the focused field.
    pub fn field_key(
        &mut self,
        key: &winit::keyboard::Key,
        text: Option<&str>,
        mods: crate::input::Mods,
    ) -> Vec<WindowAction> {
        use winit::keyboard::{Key, NamedKey};
        let Focus::Field(field) = self.focus else {
            return Vec::new();
        };
        if matches!(key, Key::Named(NamedKey::Tab)) {
            let next = match field {
                Field::Key(t, i) => Some(Field::Value(t, i)),
                Field::Value(t, i) if usize::from(i) + 1 < self.rows(t).len() => {
                    Some(Field::Key(t, i + 1))
                }
                Field::CaptureVariable(i) => Some(Field::CaptureSource(i)),
                _ => None,
            };
            let action = match next {
                Some(next) => self.begin(next),
                None => self.blur(),
            };
            return action.into_iter().collect();
        }
        if let Some(completion) = &mut self.completion {
            match completion.key(key) {
                CompletionKey::Moved => return Vec::new(),
                CompletionKey::Accept => return self.accept_completion(),
                CompletionKey::Close => {
                    self.completion = None;
                    return Vec::new();
                }
                CompletionKey::Ignored => {}
            }
        }
        let Some(edit) = self.edit.as_mut() else {
            return Vec::new();
        };
        match edit.handle_key(key, text, mods) {
            EditOutcome::Changed => self.apply_edit(field),
            EditOutcome::Submit => {
                let mut out: Vec<_> = self.blur().into_iter().collect();
                if field == Field::Url {
                    out.push(WindowAction::SendOrCancel);
                }
                out
            }
            EditOutcome::Cancel => self.blur().into_iter().collect(),
            EditOutcome::Moved | EditOutcome::Ignored => Vec::new(),
        }
    }

    fn apply_edit(&mut self, field: Field) -> Vec<WindowAction> {
        let Some(text) = self.edit.as_ref().map(|e| e.text.clone()) else {
            return Vec::new();
        };
        let cursor = self.edit.as_ref().map_or(0, |e| e.cursor);
        self.completion = Completion::at(&self.ctx.resolver, &text, cursor);
        if field == Field::AuthSecret {
            return Vec::new();
        }
        self.set_field(field, &text);
        vec![WindowAction::Edited]
    }

    /// Writes the selected variable into the focused field or the body.
    pub fn accept_completion(&mut self) -> Vec<WindowAction> {
        let Some(completion) = self.completion.take() else {
            return Vec::new();
        };
        match self.focus {
            Focus::Field(field) => {
                let Some(edit) = self.edit.as_mut() else {
                    return Vec::new();
                };
                let insertion = completion.insertion(&edit.text[edit.cursor..]);
                edit.text
                    .replace_range(completion.start..edit.cursor, &insertion);
                edit.cursor = completion.start + insertion.len();
                if !insertion.ends_with("}}") {
                    edit.cursor += 2;
                }
                let out = self.apply_edit(field);
                self.completion = None;
                out
            }
            Focus::Body => {
                if let Some(buffer) = &mut self.body.buffer {
                    let at = buffer.cursor;
                    let mut start = at;
                    start.byte_col = completion.start;
                    let insertion = completion.insertion(&buffer.line(at.line)[at.byte_col..]);
                    buffer.replace_range_atomic(start, at, &insertion);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Opens or closes the popup after the body editor changed.
    pub fn complete_body(&mut self) {
        self.completion = self.body.buffer.as_ref().and_then(|b| {
            Completion::at(&self.ctx.resolver, b.line(b.cursor.line), b.cursor.byte_col)
        });
    }

    /// Pasted text for the focused field. A cURL command in the URL bar
    /// fills the endpoint.
    pub fn paste(&mut self, text: &str) -> Vec<WindowAction> {
        let Focus::Field(field) = self.focus else {
            return Vec::new();
        };
        if field == Field::Url && crate::api::curl::is_curl(text) {
            self.blur();
            return vec![WindowAction::ImportCurl(text.to_owned())];
        }
        let Some(edit) = self.edit.as_mut() else {
            return Vec::new();
        };
        edit.insert_str(text.trim_end_matches(['\r', '\n']));
        self.apply_edit(field)
    }

    fn set_body_row(&mut self, table: Table, add: bool, index: usize) {
        let kv = |rows: &mut Vec<KeyValue>| {
            if add {
                rows.push(KeyValue::default());
            } else if index < rows.len() {
                rows.remove(index);
            }
        };
        match (table, &mut self.ep.body) {
            (Table::Query, _) => {
                kv(&mut self.ep.query);
                self.ep.url = url_with_query(&self.ep.url, &self.ep.query);
            }
            (Table::Path, _) => {}
            (Table::Headers, _) => kv(&mut self.ep.headers),
            (Table::Form, Body::Urlencoded { fields }) => kv(fields),
            (Table::Form, Body::FormData { fields }) => {
                if add {
                    fields.push(FormField {
                        key: String::new(),
                        value: FormValue::Text(String::new()),
                        enabled: true,
                    });
                } else if index < fields.len() {
                    fields.remove(index);
                }
            }
            (Table::Form, _) => {}
        }
    }

    fn toggle_row(&mut self, table: Table, i: usize) {
        let flip = |rows: &mut Vec<KeyValue>| {
            if let Some(r) = rows.get_mut(i) {
                r.enabled = !r.enabled;
            }
        };
        match (table, &mut self.ep.body) {
            (Table::Query, _) => {
                flip(&mut self.ep.query);
                self.ep.url = url_with_query(&self.ep.url, &self.ep.query);
            }
            (Table::Path, _) => {}
            (Table::Headers, _) => flip(&mut self.ep.headers),
            (Table::Form, Body::Urlencoded { fields }) => flip(fields),
            (Table::Form, Body::FormData { fields }) => {
                if let Some(f) = fields.get_mut(i) {
                    f.enabled = !f.enabled;
                }
            }
            (Table::Form, _) => {}
        }
    }

    /// A click on one of the window's widgets.
    pub fn click(&mut self, widget: ApiWidget) -> Vec<WindowAction> {
        use WindowAction as A;
        if let ApiWidget::Field(field) = widget {
            if self.focus == Focus::Field(field) {
                return Vec::new();
            }
            if let Field::Value(Table::Form, i) = field
                && let Body::FormData { fields } = &self.ep.body
                && matches!(
                    fields.get(usize::from(i)).map(|f| &f.value),
                    Some(FormValue::File(_))
                )
            {
                return vec![A::ChooseFormFile(i)];
            }
            return self.begin(field).into_iter().collect();
        }
        if let ApiWidget::Complete(i) = widget {
            if let Some(c) = &mut self.completion {
                c.selected = usize::from(i);
            }
            return self.accept_completion();
        }
        let mut out: Vec<_> = self.blur().into_iter().collect();
        match widget {
            ApiWidget::Format => out.push(A::Format),
            ApiWidget::Method => out.push(A::MethodMenu),
            ApiWidget::Send => out.push(A::SendOrCancel),
            ApiWidget::PortChip => out.push(A::PortMenu),
            ApiWidget::WindowMenu => out.push(A::WindowMenu),
            ApiWidget::Tab(tab) => {
                self.request_tab = tab;
                self.scroll = 0;
            }
            ApiWidget::ResponseTab(tab) => {
                self.response_tab = tab;
                self.list_scroll = 0;
                self.history = None;
            }
            ApiWidget::Toggle(t, i) => {
                self.toggle_row(t, usize::from(i));
                out.push(A::Edited);
            }
            ApiWidget::Remove(t, i) => {
                self.set_body_row(t, false, usize::from(i));
                out.push(A::Edited);
            }
            ApiWidget::AddRow(t) => {
                self.set_body_row(t, true, 0);
                let last = self.rows(t).len().saturating_sub(1) as u16;
                out.extend(self.begin(Field::Key(t, last)));
                out.push(A::Edited);
            }
            ApiWidget::FormKind(i) => {
                if let Body::FormData { fields } = &mut self.ep.body
                    && let Some(f) = fields.get_mut(usize::from(i))
                {
                    f.value = match f.value {
                        FormValue::Text(_) => FormValue::File(PathBuf::new()),
                        FormValue::File(_) => FormValue::Text(String::new()),
                    };
                    out.push(A::Edited);
                }
            }
            ApiWidget::BodyKind => out.push(A::BodyKindMenu),
            ApiWidget::ChooseBinary => out.push(A::ChooseBinary),
            ApiWidget::AuthKind => out.push(A::AuthMenu),
            ApiWidget::KeyLocation => {
                if let Auth::ApiKey { location, .. } = &mut self.ep.auth {
                    *location = match location {
                        KeyLocation::Header => KeyLocation::Query,
                        KeyLocation::Query => KeyLocation::Header,
                    };
                    out.push(A::Edited);
                }
            }
            ApiWidget::CaptureRemove(i) => {
                if usize::from(i) < self.ep.captures.len() {
                    self.ep.captures.remove(usize::from(i));
                    out.push(A::Edited);
                }
            }
            ApiWidget::CaptureAdd => {
                self.ep.captures.push(Capture {
                    variable: String::new(),
                    source: "$.".to_owned(),
                });
                let last = self.ep.captures.len() as u16 - 1;
                out.extend(self.begin(Field::CaptureVariable(last)));
                out.push(A::Edited);
            }
            ApiWidget::Insecure => {
                self.ep.options.insecure_tls = !self.ep.options.insecure_tls;
                out.push(A::Edited);
            }
            ApiWidget::Follow => {
                // Global → yes → no.
                self.ep.options.follow_redirects = match self.ep.options.follow_redirects {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                };
                out.push(A::Edited);
            }
            ApiWidget::Splitter => self.dragging_split = true,
            ApiWidget::History => out.push(A::ToggleHistory),
            ApiWidget::HistoryRow(i) => out.push(A::HistoryPick(i)),
            ApiWidget::HistoryCheck(i) => {
                if let Some(at) = self.checked.iter().position(|&c| c == i) {
                    self.checked.remove(at);
                } else {
                    self.checked.push(i);
                    if self.checked.len() > 2 {
                        self.checked.remove(0);
                    }
                }
            }
            ApiWidget::Compare => out.push(A::Compare),
            ApiWidget::SaveBody => out.push(A::SaveBody),
            ApiWidget::SaveFull => out.push(A::SaveFull),
            ApiWidget::CopyHeaders => out.push(A::CopyHeaders),
            _ => {}
        }
        out
    }

    /// Drags the divider to `y`.
    pub fn drag_split(&mut self, y: f32) {
        if self.content.h > 0.0 {
            self.split = ((y - self.request_rect.y) / self.content.h).clamp(0.15, 0.8);
        }
    }

    /// The wheel over the tables or the lists; `false` elsewhere.
    pub fn wheel(&mut self, x: f32, y: f32, rows: i32) -> bool {
        let step = |value: &mut u16, max: usize| {
            let next = (i64::from(*value) + i64::from(rows)).clamp(0, max as i64);
            *value = next as u16;
        };
        if self.list_rect.contains(x, y) {
            let max = match (&self.history, &self.run) {
                (Some(h), _) => h.len(),
                (None, Run::Done(r)) => r.headers.len().max(r.captures.len()),
                _ => 0,
            };
            step(&mut self.list_scroll, max.saturating_sub(1));
            return true;
        }
        if self.request_rect.contains(x, y) && !self.body_rect.contains(x, y) {
            let max = match self.request_tab {
                RequestTab::Params => self.ep.query.len() + self.ep.path_params.len(),
                RequestTab::Headers => self.ep.headers.len(),
                RequestTab::Body => self.rows(Table::Form).len(),
                RequestTab::Captures => self.ep.captures.len(),
                _ => 0,
            };
            step(&mut self.scroll, max);
            return true;
        }
        false
    }
}

fn name_for(content_type: &str) -> &'static str {
    if content_type.contains("json") {
        "request.json"
    } else if content_type.contains("xml") {
        "request.xml"
    } else if content_type.contains("html") {
        "request.html"
    } else {
        "request.txt"
    }
}

// ---------------------------------------------------------------------------
// Drawing

struct Draw<'a, 'b> {
    p: &'a mut Painter<'b>,
    ui: &'a UiState,
    hits: &'a mut Vec<HitRegion>,
    clip: Rect,
    row_h: f32,
    gap: f32,
    /// The focused field, for the variable popup.
    anchor: Rect,
}

impl Draw<'_, '_> {
    fn label(&mut self, text: &str, x: f32, y: f32, color: Rgb) -> f32 {
        let shaped = self.p.styled(text, CAPTION, None);
        self.p
            .emit_centered_y(&shaped, x, y, self.row_h, rgba(color, 1.0), self.clip);
        x + shaped.width
    }

    fn pill(&mut self, widget: ApiWidget, x: f32, y: f32, label: &str, color: Rgb) -> Rect {
        let fill = self.p.tokens().surface_elevated;
        let radius = self.p.s(radius_md());
        let shaped = self.p.styled(label, CAPTION, None);
        let w = shaped.width + self.p.s(SPACE[3]) * 2.0;
        self.p.rect(
            Rect::new(x, y, w, self.row_h),
            rgba(fill, 1.0),
            None,
            radius,
            self.clip,
        );
        pill(
            self.p,
            self.hits,
            widget,
            x,
            y,
            self.row_h,
            label,
            color,
            None,
            self.ui.hovered,
            self.clip,
        )
    }

    fn icon_button(&mut self, widget: ApiWidget, rect: Rect, icon: Icon) {
        if self.ui.hovered == Some(WidgetId::Api(widget)) {
            let tint = self.p.hover_fill(1.0);
            let radius = self.p.s(radius_md());
            self.p.rect(rect, tint, None, radius, self.clip);
        }
        let size = self.p.s(ICON_SM);
        let color = rgba(self.p.tokens().text_muted, 1.0);
        self.p.icon(icon, rect, size, color, self.clip);
        hit(self.hits, widget, rect.intersect(self.clip));
    }

    fn checkbox(&mut self, widget: ApiWidget, x: f32, y: f32, on: bool) -> f32 {
        let size = self.row_h;
        let rect = Rect::new(x, y, size, size);
        let side = self.p.s(ICON_SM);
        let inner = Rect::new(
            x + ((size - side) * 0.5).floor(),
            y + ((size - side) * 0.5).floor(),
            side,
            side,
        );
        let t = *self.p.tokens();
        let radius = self.p.s(SPACE[1]);
        let fill = if on { t.accent } else { t.fill };
        self.p.rect(
            inner,
            rgba(fill, 1.0),
            Some(rgba(t.border, 1.0)),
            radius,
            self.clip,
        );
        if on {
            self.p
                .icon(Icon::Check, inner, side, rgba(t.on_accent, 1.0), self.clip);
        }
        hit(self.hits, widget, rect.intersect(self.clip));
        x + size + self.gap
    }

    /// A text field, with a red underline under unresolved variables.
    fn field(&mut self, win: &ApiWindow, field: Field, rect: Rect, placeholder: &str) {
        let editing = win.focus == Focus::Field(field);
        if editing {
            self.anchor = rect.intersect(self.clip);
        }
        let secret = field == Field::AuthSecret;
        let mut text = win.field_text(field);
        let dots;
        let mut edit = None;
        if editing && let Some(e) = &win.edit {
            let mut view = e.view();
            if secret {
                dots = "*".repeat(view.text.chars().count());
                view.cursor = view.text[..view.cursor.min(view.text.len())]
                    .chars()
                    .count();
                view.text = &dots;
            }
            edit = Some(view);
            text = view.text.to_owned();
        }
        widgets::field_box(self.p, rect, editing, false, self.clip);
        widgets::field_text(
            self.p,
            rect,
            &text,
            edit,
            placeholder,
            UiFont::Mono,
            self.clip,
        );
        if !secret && !text.is_empty() {
            let pad = self.p.s(SPACE[3]);
            let style = crate::ui::design::TypeStyle {
                font: UiFont::Mono,
                ..BODY
            };
            let full = self.p.styled(&text, style, None).width;
            let inner = (rect.w - pad * 2.0).max(0.0);
            // The same scroll `field_text` applies.
            let shift = edit.map_or(0.0, |e| {
                let end = e.cursor.min(e.text.len());
                let at = self.p.styled(&e.text[..end], style, None).width;
                (at - inner + self.p.s(SPACE[1])).max(0.0)
            });
            let t = *self.p.tokens();
            let line = self.p.hairline().max(2.0);
            let clip =
                Rect::new(rect.x + pad, rect.y, inner.min(full), rect.h).intersect(self.clip);
            for (range, _) in win.ctx.resolver.unresolved(&text) {
                let x0 = self.p.styled(&text[..range.start], style, None).width;
                let x1 = self.p.styled(&text[..range.end], style, None).width;
                self.p.rect(
                    Rect::new(
                        rect.x + pad + x0 - shift,
                        rect.bottom() - line * 2.0,
                        x1 - x0,
                        line,
                    ),
                    rgba(t.error, 1.0),
                    None,
                    0.0,
                    clip,
                );
            }
        }
        hit(
            self.hits,
            ApiWidget::Field(field),
            rect.intersect(self.clip),
        );
    }

    /// Rows of `table`; returns the y after them.
    #[allow(clippy::too_many_arguments)]
    fn table(&mut self, win: &ApiWindow, table: Table, area: Rect, y: f32, skip: usize) -> f32 {
        let rows = win.rows(table);
        let form_data = table == Table::Form && matches!(win.ep.body, Body::FormData { .. });
        let fixed = table == Table::Path;
        let mut y = y;
        let step = self.row_h + self.gap;
        for (i, (_, _, enabled)) in rows.iter().enumerate().skip(skip) {
            if y + self.row_h > area.bottom() {
                return y;
            }
            let index = i as u16;
            let mut x = area.x;
            if !fixed {
                x = self.checkbox(ApiWidget::Toggle(table, index), x, y, *enabled);
            }
            let kind_w = if form_data { self.p.s(56.0) } else { 0.0 };
            let remove_w = if fixed { 0.0 } else { self.row_h };
            let free = (area.right() - x - remove_w - kind_w - self.gap * 3.0).max(0.0);
            let key_w = (free * 0.35).floor();
            self.field(
                win,
                Field::Key(table, index),
                Rect::new(x, y, key_w, self.row_h),
                "key",
            );
            x += key_w + self.gap;
            if form_data {
                let file = matches!(
                    &win.ep.body,
                    Body::FormData { fields }
                        if matches!(fields.get(i).map(|f| &f.value), Some(FormValue::File(_)))
                );
                let muted = self.p.tokens().text_muted;
                self.pill(
                    ApiWidget::FormKind(index),
                    x,
                    y,
                    if file { "File" } else { "Text" },
                    muted,
                );
                x += kind_w + self.gap;
            }
            let value = Rect::new(x, y, (free - key_w).max(0.0), self.row_h);
            self.field(win, Field::Value(table, index), value, "value");
            if !fixed {
                let remove = Rect::new(value.right() + self.gap, y, self.row_h, self.row_h);
                self.icon_button(ApiWidget::Remove(table, index), remove, Icon::Close);
            }
            y += step;
        }
        if !fixed && y + self.row_h <= area.bottom() {
            let muted = self.p.tokens().text_muted;
            self.pill(ApiWidget::AddRow(table), area.x, y, "+ Add", muted);
            y += step;
        }
        y
    }

    /// Returns the rows' height: a narrow window puts the URL on its own.
    fn url_bar(&mut self, win: &ApiWindow, area: Rect) -> f32 {
        let narrow = area.w < self.p.s(NARROW);
        let t = *self.p.tokens();
        let y = area.y;
        let color = method_color(self.p, win.ep.method);
        let method = self.pill(
            ApiWidget::Method,
            area.x,
            y,
            &format!("{} ▾", win.ep.method.as_str()),
            color,
        );
        // Right to left.
        let mut right = area.right();
        let menu = Rect::new(right - self.row_h, y, self.row_h, self.row_h);
        self.icon_button(ApiWidget::WindowMenu, menu, Icon::Settings);
        right = menu.x - self.gap;
        let (label, kind) = if win.run.in_flight().is_some() {
            ("Cancel", ButtonKind::Secondary)
        } else {
            ("Send", ButtonKind::Primary)
        };
        let width = self.p.s(84.0);
        let send = Rect::new(right - width, y, width, self.row_h);
        widgets::button_in_rect(
            self.p,
            self.ui,
            self.hits,
            send,
            label,
            kind,
            WidgetId::Api(ApiWidget::Send),
            None,
            self.clip,
        );
        right = send.x - self.gap;
        let mut chips: Vec<(ApiWidget, String, Rgb)> = Vec::new();
        if win.ep.options.insecure_tls {
            chips.push((ApiWidget::TlsChip, "TLS not verified".to_owned(), t.warning));
        }
        let unresolved = win.unresolved();
        if !unresolved.is_empty() {
            let n = unresolved.len();
            let plural = if n == 1 { "" } else { "s" };
            chips.push((
                ApiWidget::VarsChip,
                format!("{n} unresolved variable{plural}"),
                t.error,
            ));
        }
        if crate::api::request::texts(&win.ep)
            .iter()
            .any(|s| s.contains("{{$port}}"))
        {
            let port = win
                .ctx
                .resolver
                .port
                .map_or_else(|| "none".to_owned(), |p| p.to_string());
            chips.push((ApiWidget::PortChip, format!("Port: {port} ▾"), t.accent));
        }
        for (widget, label, color) in &chips {
            let shaped = self.p.styled(label, CAPTION, None);
            let w = (shaped.width + self.p.s(SPACE[3]) * 2.0).ceil();
            let reserved = if narrow { 0.0 } else { self.p.s(120.0) };
            if right - w < method.right() + reserved {
                break;
            }
            right -= w;
            let rect = pill(
                self.p,
                self.hits,
                *widget,
                right,
                y,
                self.row_h,
                label,
                *color,
                Some(*color),
                self.ui.hovered,
                self.clip,
            );
            if *widget == ApiWidget::VarsChip
                && let Some(last) = self.hits.last_mut()
                && last.rect == rect.intersect(self.clip)
            {
                last.tooltip = Some(unresolved.join(", "));
            }
            right -= self.gap;
        }
        let url = if narrow {
            Rect::new(area.x, y + self.row_h + self.gap, area.w, self.row_h)
        } else {
            Rect::new(
                method.right() + self.gap,
                y,
                (right - method.right() - self.gap).max(0.0),
                self.row_h,
            )
        };
        self.field(
            win,
            Field::Url,
            url,
            "https://example.com/path  ·  paste a cURL command",
        );
        url.bottom() - y
    }

    fn tabs<T: Copy + PartialEq>(
        &mut self,
        all: &[T],
        current: T,
        x: f32,
        y: f32,
        title: impl Fn(T) -> String,
        widget: impl Fn(T) -> ApiWidget,
    ) -> f32 {
        let mut x = x;
        for &tab in all {
            let selected = tab == current;
            let shaped = self.p.styled(&title(tab), LABEL, None);
            let pad = self.p.s(SPACE[3]);
            let rect = Rect::new(x, y, (shaped.width + pad * 2.0).ceil(), self.row_h);
            let t = *self.p.tokens();
            if self.ui.hovered == Some(WidgetId::Api(widget(tab))) {
                let tint = self.p.hover_fill(1.0);
                let radius = self.p.s(radius_md());
                self.p.rect(rect, tint, None, radius, self.clip);
            }
            if selected {
                let line = self.p.s(2.0);
                self.p.rect(
                    Rect::new(rect.x + pad, rect.bottom() - line, shaped.width, line),
                    rgba(t.accent, 1.0),
                    None,
                    0.0,
                    self.clip,
                );
            }
            let color = if selected {
                self.p.fg(1.0)
            } else {
                rgba(t.text_muted, 1.0)
            };
            self.p
                .emit_centered_y(&shaped, rect.x + pad, rect.y, rect.h, color, self.clip);
            hit(self.hits, widget(tab), rect.intersect(self.clip));
            x = rect.right() + self.gap;
        }
        x
    }

    fn auth_tab(&mut self, win: &ApiWindow, area: Rect) {
        let t = *self.p.tokens();
        let kind = match &win.ep.auth {
            Auth::Inherit => "Inherit",
            Auth::None => "No auth",
            Auth::Bearer => "Bearer token",
            Auth::Basic { .. } => "Basic",
            Auth::ApiKey { .. } => "API key",
        };
        let mut y = area.y;
        let step = self.row_h + self.gap;
        let chosen = self.pill(
            ApiWidget::AuthKind,
            area.x,
            y,
            &format!("{kind} ▾"),
            self.p.theme.foreground,
        );
        if win.ep.auth.is_inherit() {
            let what = match win.ctx.auth {
                Auth::Bearer => "Bearer token",
                Auth::Basic { .. } => "Basic",
                Auth::ApiKey { .. } => "API key",
                _ => "no auth",
            };
            self.label(
                &format!("Inherited from: {} ({what})", win.ctx.auth_from),
                chosen.right() + self.gap,
                y,
                t.text_muted,
            );
            return;
        }
        y += step;
        let width = (area.w * 0.7).floor();
        let row = |y: f32| Rect::new(area.x, y, width, self.row_h);
        match &win.ep.auth {
            Auth::Basic { .. } => {
                let user = row(y);
                self.field(win, Field::AuthUser, user, "username");
                y += step;
                let secret = Rect::new(area.x, y, width, self.row_h);
                self.field(
                    win,
                    Field::AuthSecret,
                    secret,
                    "password (stored in the keyring)",
                );
            }
            Auth::Bearer => {
                let secret = row(y);
                self.field(
                    win,
                    Field::AuthSecret,
                    secret,
                    "token or {{variable}} (stored in the keyring)",
                );
            }
            Auth::ApiKey { location, .. } => {
                let location = *location;
                let name = row(y);
                self.field(win, Field::AuthKeyName, name, "header or param name");
                let text = match location {
                    KeyLocation::Header => "In header",
                    KeyLocation::Query => "In query",
                };
                self.pill(
                    ApiWidget::KeyLocation,
                    name.right() + self.gap,
                    y,
                    text,
                    t.text_muted,
                );
                y += step;
                let secret = Rect::new(area.x, y, width, self.row_h);
                self.field(
                    win,
                    Field::AuthSecret,
                    secret,
                    "value (stored in the keyring)",
                );
            }
            Auth::Inherit | Auth::None => {}
        }
    }

    fn options_tab(&mut self, win: &ApiWindow, area: Rect) {
        let t = *self.p.tokens();
        let step = self.row_h + self.gap;
        let label_w = self.p.s(180.0);
        let field_w = self.p.s(120.0);
        let mut y = area.y;
        let x = area.x + label_w;
        for (label, field, fallback) in [
            ("Time limit (s)", Field::Timeout, win.ctx.default_timeout),
            ("Response limit (MB)", Field::MaxMb, win.ctx.default_max_mb),
            (
                "Max redirects",
                Field::MaxRedirects,
                win.ctx.default_redirects,
            ),
        ] {
            self.label(label, area.x, y, t.text_muted);
            let rect = Rect::new(x, y, field_w, self.row_h);
            self.field(win, field, rect, &format!("global: {fallback}"));
            y += step;
        }
        self.label("Follow redirects", area.x, y, t.text_muted);
        let follow = match win.ep.options.follow_redirects {
            None => format!(
                "Global ({})",
                if win.ctx.default_follow { "yes" } else { "no" }
            ),
            Some(true) => "Yes".to_owned(),
            Some(false) => "No".to_owned(),
        };
        self.pill(ApiWidget::Follow, x, y, &follow, self.p.theme.foreground);
        y += step;
        self.label("Accept unverified certificates", area.x, y, t.text_muted);
        self.checkbox(ApiWidget::Insecure, x, y, win.ep.options.insecure_tls);
    }

    fn captures_tab(&mut self, win: &ApiWindow, area: Rect) {
        let step = self.row_h + self.gap;
        let mut y = area.y;
        let muted = self.p.tokens().text_muted;
        for i in usize::from(win.scroll).min(win.ep.captures.len())..win.ep.captures.len() {
            if y + self.row_h > area.bottom() {
                return;
            }
            let index = i as u16;
            let free = (area.w - self.row_h - self.gap * 4.0 - self.p.s(16.0)).max(0.0);
            let name = Rect::new(area.x, y, (free * 0.35).floor(), self.row_h);
            self.field(win, Field::CaptureVariable(index), name, "variable");
            self.label("←", name.right() + self.gap, y, muted);
            let source = Rect::new(
                name.right() + self.gap * 2.0 + self.p.s(16.0),
                y,
                free - name.w,
                self.row_h,
            );
            self.field(
                win,
                Field::CaptureSource(index),
                source,
                "$.data.token or header:Name",
            );
            let remove = Rect::new(source.right() + self.gap, y, self.row_h, self.row_h);
            self.icon_button(ApiWidget::CaptureRemove(index), remove, Icon::Close);
            y += step;
        }
        if y + self.row_h <= area.bottom() {
            self.pill(ApiWidget::CaptureAdd, area.x, y, "+ Add capture", muted);
        }
    }

    fn body_tab(&mut self, win: &mut ApiWindow, params: &ViewerParams, area: Rect) {
        let t = *self.p.tokens();
        let kind = match &win.ep.body {
            Body::None => "none",
            Body::Json { .. } => "json",
            Body::Text { .. } => "text",
            Body::Urlencoded { .. } => "urlencoded",
            Body::FormData { .. } => "form-data",
            Body::Binary { .. } => "binary",
        };
        let chosen = self.pill(
            ApiWidget::BodyKind,
            area.x,
            area.y,
            &format!("{kind} ▾"),
            self.p.theme.foreground,
        );
        let below = Rect::new(
            area.x,
            area.y + self.row_h + self.gap,
            area.w,
            (area.h - self.row_h - self.gap).max(0.0),
        );
        match &win.ep.body {
            Body::None => {}
            Body::Json { .. } => {
                let format = self.pill(
                    ApiWidget::Format,
                    chosen.right() + self.gap,
                    area.y,
                    "Format",
                    t.text_muted,
                );
                if let Some(error) = win
                    .body
                    .local_diagnostics
                    .iter()
                    .find(|d| !d.message.starts_with("Unresolved"))
                {
                    let text = format!("Line {}: {}", error.start_line + 1, error.message);
                    self.label(&text, format.right() + self.gap, area.y, t.error);
                }
                self.editor(win, params, below);
            }
            Body::Text { .. } => {
                let rect = Rect::new(
                    chosen.right() + self.gap,
                    area.y,
                    self.p.s(220.0),
                    self.row_h,
                );
                self.field(win, Field::ContentType, rect, "text/plain");
                self.editor(win, params, below);
            }
            Body::Urlencoded { .. } | Body::FormData { .. } => {
                self.table(win, Table::Form, below, below.y, usize::from(win.scroll));
            }
            Body::Binary { path } => {
                let shown = path
                    .as_ref()
                    .map_or_else(|| "No file chosen".to_owned(), |p| p.display().to_string());
                let button = self.pill(
                    ApiWidget::ChooseBinary,
                    below.x,
                    below.y,
                    "Choose file…",
                    self.p.theme.foreground,
                );
                self.label(&shown, button.right() + self.gap, below.y, t.text_muted);
            }
        }
    }

    /// The code editor of a json or text body.
    fn editor(&mut self, win: &mut ApiWindow, params: &ViewerParams, area: Rect) {
        let t = *self.p.tokens();
        self.p.rect(
            area,
            rgba(params.code.colors.background, 1.0),
            Some(rgba(t.border, 1.0)),
            0.0,
            self.clip,
        );
        win.body_rect = area;
        let focused = params.focused && win.focus == Focus::Body;
        code(
            self.p,
            &mut win.body,
            params,
            focused,
            self.ui,
            self.hits,
            area,
        );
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
    view.layout = crate::ui::viewer::ViewerLayout {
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

/// Draws the window's content in `area` (under the window's header), then
/// the variable popup over it.
pub fn draw(
    p: &mut Painter,
    win: &mut ApiWindow,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    win.completion_anchor = Rect::default();
    draw_content(p, win, params, ui, hits, area);
    if let Some(completion) = &win.completion {
        let mut anchor = win.completion_anchor;
        if win.focus == Focus::Body
            && let Some(buffer) = &win.body.buffer
        {
            let layout = win.body.layout;
            let line = buffer.cursor.line as f32 - win.body.scroll_line;
            let column = buffer.line(buffer.cursor.line)[..buffer.cursor.byte_col]
                .chars()
                .count();
            anchor = Rect::new(
                layout.text.x + column as f32 * layout.char_w - win.body.scroll_x,
                layout.text.y + line * layout.line_h,
                0.0,
                layout.line_h,
            );
        }
        if anchor.h > 0.0 {
            completion.draw(p, hits, anchor, area);
        }
    }
}

fn draw_content(
    p: &mut Painter,
    win: &mut ApiWindow,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let row_h = p.s(metric_control_h()).max(p.s(metric_row_compact_h()));
    let gap = p.s(SPACE[2]);
    let pad = p.s(SPACE[3]);
    let inner = Rect::new(
        area.x + pad,
        area.y + pad,
        (area.w - pad * 2.0).max(0.0),
        (area.h - pad * 2.0).max(0.0),
    );
    win.content = inner;
    win.body_rect = Rect::default();
    win.response_rect = Rect::default();
    win.list_rect = Rect::default();
    let t = *p.tokens();
    let mut d = Draw {
        p,
        ui,
        hits,
        clip: inner,
        row_h,
        gap,
        anchor: Rect::default(),
    };
    let mut y = inner.y + d.url_bar(win, inner) + gap;
    d.tabs(
        &RequestTab::ALL,
        win.request_tab,
        inner.x,
        y,
        |tab| {
            let count = match tab {
                RequestTab::Params => win.ep.query.len() + win.ep.path_params.len(),
                RequestTab::Headers => win.ep.headers.len(),
                RequestTab::Captures => win.ep.captures.len(),
                _ => 0,
            };
            if count > 0 {
                format!("{} ({count})", tab.title())
            } else {
                tab.title().to_owned()
            }
        },
        ApiWidget::Tab,
    );
    y += row_h + gap;
    let request_h = (inner.h * win.split - (y - inner.y)).max(row_h);
    let request = Rect::new(
        inner.x,
        y,
        inner.w,
        request_h.min((inner.bottom() - y).max(0.0)),
    );
    win.request_rect = Rect::new(inner.x, inner.y, inner.w, request.bottom() - inner.y);
    d.clip = request;
    let skip = usize::from(win.scroll);
    match win.request_tab {
        RequestTab::Params => {
            let mut y = request.y;
            if !win.ep.path_params.is_empty() {
                d.label("Path params", request.x, y, t.text_muted);
                y += row_h;
                y = d.table(win, Table::Path, request, y, 0);
                d.label("Query params", request.x, y, t.text_muted);
                y += row_h;
            }
            d.table(win, Table::Query, request, y, skip);
        }
        RequestTab::Headers => {
            d.table(win, Table::Headers, request, request.y, skip);
        }
        RequestTab::Body => d.body_tab(win, params, request),
        RequestTab::Auth => d.auth_tab(win, request),
        RequestTab::Captures => d.captures_tab(win, request),
        RequestTab::Options => d.options_tab(win, request),
    }
    d.clip = inner;

    // The divider.
    let split = Rect::new(inner.x, request.bottom() + gap, inner.w, gap.max(6.0));
    let line = d.p.hairline();
    d.p.rect(
        Rect::new(area.x, split.y + (split.h * 0.5).floor(), area.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        area,
    );
    hit(d.hits, ApiWidget::Splitter, split);
    win.completion_anchor = d.anchor;

    // The response.
    let mut y = split.bottom() + gap;
    if y + row_h > inner.bottom() {
        return;
    }
    let info = match &win.run {
        Run::Done(info) => Some(info.clone()),
        _ => None,
    };
    // Narrow: the status on one row, the buttons under it.
    let narrow = inner.w < d.p.s(NARROW);
    let buttons_y = if narrow { y + row_h } else { y };
    let mut right = inner.right();
    let history_label = if win.history.is_some() {
        "Close history"
    } else {
        "History"
    };
    let buttons: &[(ApiWidget, &str, bool)] = &[
        (ApiWidget::History, history_label, true),
        (
            ApiWidget::SaveBody,
            "Save to file",
            info.as_ref().is_some_and(|i| !i.raw.is_empty()),
        ),
        (
            ApiWidget::SaveFull,
            "Save full to file",
            info.as_ref().is_some_and(|i| i.truncated_at.is_some()),
        ),
        (
            ApiWidget::Compare,
            "Compare",
            win.history.is_some() && win.checked.len() == 2,
        ),
        (
            ApiWidget::CopyHeaders,
            "Copy headers",
            info.is_some() && win.response_tab == ResponseTab::Headers,
        ),
    ];
    for &(widget, label, shown) in buttons {
        if !shown {
            continue;
        }
        let shaped = d.p.styled(label, CAPTION, None);
        right -= (shaped.width + d.p.s(SPACE[3]) * 2.0).ceil();
        d.pill(widget, right, buttons_y, label, t.text_muted);
        right -= gap;
    }
    let mut x = inner.x;
    let status_end = if narrow { inner.right() } else { right };
    d.clip = Rect::new(inner.x, y, (status_end - inner.x).max(0.0), row_h);
    match &win.run {
        Run::Idle => {
            d.label("Press Send to see the response", x, y, t.text_muted);
        }
        Run::Queued(_) => {
            d.label("Queued", x, y, t.text_muted);
        }
        Run::Running {
            started, keyring, ..
        } => {
            let text = if *keyring && started.elapsed() >= KEYRING_HINT {
                "Waiting for the keyring…"
            } else {
                "Sending…"
            };
            d.label(text, x, y, t.text_muted);
        }
        Run::Failed(error) => {
            d.label(error, x, y, t.error);
        }
        Run::Done(info) => {
            let color = match info.status / 100 {
                2 => t.success,
                3 => t.accent,
                4 => t.warning,
                _ => t.error,
            };
            let status = format!("{} {}", info.status, info.status_text);
            x = d.label(&status, x, y, color) + gap * 2.0;
            let size = crate::ui::viewer::size_label(info.size);
            let mut meta = format!("{} ms  ·  {size}", info.elapsed_ms);
            if !info.redirects.is_empty() {
                meta.push_str(&format!("  ·  {} redirects", info.redirects.len()));
            }
            if info.from_history {
                meta.push_str("  ·  from history");
            }
            x = d.label(&meta, x, y, t.text_muted) + gap * 2.0;
            if info.insecure_tls {
                x = d.label("TLS not verified", x, y, t.warning) + gap * 2.0;
            }
            if let Some(mb) = info.truncated_at {
                d.label(&format!("Truncated at {mb} MB"), x, y, t.warning);
            }
        }
    }
    d.clip = inner;
    y = buttons_y + row_h + gap;

    if win.history.is_some() {
        history_list(
            &mut d,
            win,
            Rect::new(inner.x, y, inner.w, (inner.bottom() - y).max(0.0)),
        );
        return;
    }
    let Some(info) = info else {
        return;
    };
    d.tabs(
        &ResponseTab::ALL,
        win.response_tab,
        inner.x,
        y,
        |tab| tab.title().to_owned(),
        ApiWidget::ResponseTab,
    );
    y += row_h + gap;
    let mut body = Rect::new(inner.x, y, inner.w, (inner.bottom() - y).max(0.0));
    d.clip = body;
    match win.response_tab {
        ResponseTab::Body => {
            for (i, url) in info.redirects.iter().enumerate() {
                let line = Rect::new(body.x, body.y, body.w, row_h);
                d.label(&format!("{}. → {url}", i + 1), line.x, line.y, t.text_muted);
                body = Rect::new(body.x, body.y + row_h, body.w, (body.h - row_h).max(0.0));
                if i >= 4 {
                    break;
                }
            }
            if info.text.len() > FOLD_LIMIT {
                d.label(
                    "Folding is off for a response this large",
                    body.x,
                    body.y,
                    t.warning,
                );
                body = Rect::new(body.x, body.y + row_h, body.w, (body.h - row_h).max(0.0));
            }
            d.clip = body;
            if let Some(kind) = &info.binary {
                let size = crate::ui::viewer::size_label(info.size);
                d.label(
                    &format!("Binary body: {kind}, {size}"),
                    body.x,
                    body.y,
                    t.text_muted,
                );
            } else if !info.text.is_empty() {
                win.response_rect = body;
                let focused = params.focused && win.focus == Focus::Response;
                code(d.p, &mut win.response, params, focused, d.ui, d.hits, body);
            } else {
                d.label("Empty body", body.x, body.y, t.text_muted);
            }
        }
        ResponseTab::Headers => {
            win.list_rect = body;
            let mut y = body.y;
            for (name, value) in info.headers.iter().skip(usize::from(win.list_scroll)) {
                if y > body.bottom() {
                    break;
                }
                let end = d.label(&format!("{name}: "), body.x, y, t.text_muted);
                d.label(value, end, y, d.p.theme.foreground);
                y += row_h;
            }
        }
        ResponseTab::Captures => {
            win.list_rect = body;
            let mut y = body.y;
            if info.captures.is_empty() {
                d.label("No captures ran for this response", body.x, y, t.text_muted);
            }
            for (name, value) in info.captures.iter().skip(usize::from(win.list_scroll)) {
                let end = d.label(&format!("{name} = "), body.x, y, t.text_muted);
                match value {
                    Ok(value) => d.label(value, end, y, d.p.theme.foreground),
                    Err(why) => d.label(why, end, y, t.warning),
                };
                y += row_h;
            }
        }
    }
}

fn history_list(d: &mut Draw, win: &mut ApiWindow, area: Rect) {
    win.list_rect = area;
    d.clip = area;
    let t = *d.p.tokens();
    let Some(entries) = &win.history else {
        return;
    };
    if entries.is_empty() {
        d.label("No history yet", area.x, area.y, t.text_muted);
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let mut y = area.y;
    for (i, entry) in entries
        .iter()
        .enumerate()
        .skip(usize::from(win.list_scroll))
    {
        if y > area.bottom() {
            break;
        }
        let index = i as u16;
        let x = d.checkbox(
            ApiWidget::HistoryCheck(index),
            area.x,
            y,
            win.checked.contains(&index),
        );
        let row = Rect::new(x, y, (area.right() - x).max(0.0), d.row_h);
        if d.ui.hovered == Some(WidgetId::Api(ApiWidget::HistoryRow(index))) {
            let tint = d.p.hover_fill(1.0);
            d.p.rect(row, tint, None, 0.0, area);
        }
        hit(d.hits, ApiWidget::HistoryRow(index), row.intersect(area));
        let color = match entry.status / 100 {
            2 => t.success,
            3 => t.accent,
            4 => t.warning,
            _ => t.error,
        };
        let mut x = d.label(&entry.status.to_string(), x, y, color) + d.gap * 2.0;
        let age = age(now - entry.at_unix_ms);
        x = d.label(
            &format!("{age}  ·  {} ms", entry.elapsed_ms),
            x,
            y,
            t.text_muted,
        ) + d.gap * 2.0;
        if entry.insecure_tls {
            x = d.label("TLS not verified", x, y, t.warning) + d.gap * 2.0;
        }
        d.label(&entry.url, x, y, d.p.theme.foreground);
        y += d.row_h;
    }
}

/// «3 min ago».
pub fn age(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    match s {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

/// The methods as menu labels.
pub fn method_labels() -> impl Iterator<Item = (Method, &'static str)> {
    Method::ALL.into_iter().map(|m| (m, m.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> ApiWindow {
        ApiWindow::new("p_1", Endpoint::new("e"), WindowContext::default())
    }

    #[test]
    fn the_url_and_its_tables_stay_in_step() {
        let mut w = window();
        w.set_field(Field::Url, "http://h/users/:id?a=1");
        assert_eq!(w.ep.query, [KeyValue::new("a", "1")]);
        assert_eq!(w.ep.path_params, [KeyValue::new("id", "")]);
        w.set_field(Field::Value(Table::Query, 0), "2");
        assert_eq!(w.ep.url, "http://h/users/:id?a=2");
        w.click(ApiWidget::Toggle(Table::Query, 0));
        assert_eq!(w.ep.url, "http://h/users/:id");
    }

    #[test]
    fn a_secret_is_handed_over_when_the_field_is_left() {
        let mut w = window();
        w.ep.auth = Auth::Bearer;
        w.begin(Field::AuthSecret);
        w.paste("abc");
        assert_eq!(w.blur(), Some(WindowAction::SetSecret("abc".to_owned())));
        w.begin(Field::Url);
        assert_eq!(
            w.paste("curl http://x"),
            [WindowAction::ImportCurl("curl http://x".to_owned())]
        );
    }

    #[test]
    fn ages() {
        assert_eq!(age(5_000), "just now");
        assert_eq!(age(120_000), "2 min ago");
    }
}
