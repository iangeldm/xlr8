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
    BODY, CAPTION, ICON_SM, LABEL, SPACE, TITLE, TypeStyle, metric_control_h, metric_row_compact_h,
    radius_lg, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::controls::{EditOutcome, LineEdit};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::viewer::{FileView, LoadedHighlight, ViewerAction, ViewerParams, render_code};
use crate::ui::widgets::{self, ButtonKind, Painter};

use super::{
    ApiWidget, Completion, CompletionKey, Field, RequestTab, ResponseTab, Table, hit, method_color,
    pill,
};

/// Above this size a JSON response has no block folding.
pub const FOLD_LIMIT: usize = 5 << 20;
/// From this width (logical) the response sits beside the request.
const SIDE_BY_SIDE: f32 = 880.0;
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
    /// The folders the endpoint is in, outermost first.
    pub folders: Vec<String>,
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
    SetBody(u8),
    SetAuth(u8),
    CopyCurl,
    CopyBody,
    Find,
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
    /// Where the field's selection starts; it ends at the caret.
    pub anchor: Option<usize>,
    /// The pointer is selecting in the field.
    pub field_drag: bool,
    /// The fields drawn last frame, and what turns a point into a caret:
    /// their padding, a character's width and the focused one's scroll.
    pub field_rects: Vec<(Field, Rect)>,
    pub field_metrics: (f32, f32, f32),
    last_click: Option<(Field, Instant)>,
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
    /// Share of the height the request takes when stacked, and of the width
    /// when side by side.
    pub split: f32,
    pub split_x: f32,
    pub wide: bool,
    pub dragging_split: bool,
    /// The request tab's scroll (physical pixels) and its limit.
    pub request_scroll: f32,
    pub request_max: f32,
    /// First row shown of the response lists.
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
            anchor: None,
            field_drag: false,
            field_rects: Vec::new(),
            field_metrics: (0.0, 1.0, 0.0),
            last_click: None,
            completion: None,
            completion_anchor: Rect::default(),
            body: scratch("request.json"),
            response: scratch("response.txt"),
            run: Run::Idle,
            history: None,
            checked: Vec::new(),
            split: 0.45,
            split_x: 0.55,
            wide: false,
            dragging_split: false,
            request_scroll: 0.0,
            request_max: 0.0,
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
        if self.response_tab == ResponseTab::History {
            self.response_tab = ResponseTab::Body;
        }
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

    /// The URL as it will go out, secrets kept as `{{name}}`.
    pub fn preview(&self) -> String {
        let vars = &self.ctx.resolver;
        let filled = crate::api::url::fill_path(&self.ep.url, &self.ep.path_params, |v| {
            vars.resolve_masked(v)
        });
        vars.resolve_masked(&filled.replace("%7B%7B", "{{").replace("%7D%7D", "}}"))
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
        if let Some(search) = &mut self.response.search {
            search.focused = false;
        }
        action
    }

    /// The selected bytes of the focused field.
    pub fn selection(&self) -> Option<std::ops::Range<usize>> {
        let edit = self.edit.as_ref()?;
        if edit.all_selected {
            return (!edit.text.is_empty()).then_some(0..edit.text.len());
        }
        let anchor = self.anchor?.min(edit.text.len());
        (anchor != edit.cursor).then(|| anchor.min(edit.cursor)..anchor.max(edit.cursor))
    }

    pub fn selected_text(&self) -> Option<String> {
        let range = self.selection()?;
        self.edit.as_ref()?.text.get(range).map(str::to_owned)
    }

    /// Removes the selection; `false` without one.
    fn take_selection(&mut self) -> bool {
        let range = self.selection();
        self.anchor = None;
        let (Some(range), Some(edit)) = (range, self.edit.as_mut()) else {
            return false;
        };
        edit.all_selected = false;
        edit.cursor = range.start;
        edit.text.replace_range(range, "");
        true
    }

    /// «Cut» and `Delete` of the selection.
    pub fn delete_selection(&mut self) -> Vec<WindowAction> {
        let Focus::Field(field) = self.focus else {
            return Vec::new();
        };
        if self.take_selection() {
            self.apply_edit(field)
        } else {
            Vec::new()
        }
    }

    pub fn select_all_field(&mut self) {
        self.anchor = None;
        if let Some(edit) = &mut self.edit {
            edit.all_selected = true;
            edit.cursor = edit.text.len();
        }
    }

    /// The byte of the focused field under `x` (fields use the mono font).
    fn byte_at(&self, field: Field, x: f32) -> Option<usize> {
        let rect = self.field_rects.iter().find(|(f, _)| *f == field)?.1;
        let (pad, char_w, shift) = self.field_metrics;
        let column = ((x - rect.x - pad + shift) / char_w.max(1.0))
            .round()
            .max(0.0) as usize;
        let text = &self.edit.as_ref()?.text;
        Some(
            text.char_indices()
                .nth(column)
                .map_or(text.len(), |(i, _)| i),
        )
    }

    /// A press on a field: the caret goes there; twice selects it all.
    pub fn press_field(&mut self, field: Field, x: f32) -> Vec<WindowAction> {
        if let Field::Value(Table::Form, i) = field
            && let Body::FormData { fields } = &self.ep.body
            && matches!(
                fields.get(usize::from(i)).map(|f| &f.value),
                Some(FormValue::File(_))
            )
        {
            return vec![WindowAction::ChooseFormFile(i)];
        }
        let mut out = Vec::new();
        if self.focus != Focus::Field(field) {
            out.extend(self.begin(field));
            // The new field scrolls to its end.
            self.field_metrics.2 = 0.0;
        }
        let now = Instant::now();
        let double = self
            .last_click
            .is_some_and(|(f, at)| f == field && now - at < Duration::from_millis(400));
        self.last_click = Some((field, now));
        if double {
            self.select_all_field();
            return out;
        }
        if let Some(at) = self.byte_at(field, x)
            && let Some(edit) = &mut self.edit
        {
            edit.all_selected = false;
            edit.cursor = at;
            self.anchor = Some(at);
            self.field_drag = true;
        }
        out
    }

    pub fn drag_field(&mut self, x: f32) {
        let Focus::Field(field) = self.focus else {
            return;
        };
        if let Some(at) = self.byte_at(field, x)
            && let Some(edit) = &mut self.edit
        {
            edit.cursor = at;
        }
    }

    /// Leaves the focused field; a typed secret is handed over.
    pub fn blur(&mut self) -> Option<WindowAction> {
        self.completion = None;
        self.anchor = None;
        self.field_drag = false;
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
        // A partial selection: deleting removes it, typing replaces it.
        let partial =
            self.selection().is_some() && self.edit.as_ref().is_some_and(|e| !e.all_selected);
        if partial {
            if matches!(key, Key::Named(NamedKey::Backspace | NamedKey::Delete)) {
                return self.delete_selection();
            }
            let typed = !mods.ctrl()
                && !mods.super_key()
                && text.is_some_and(|t| !t.is_empty() && !t.chars().any(char::is_control));
            if typed {
                self.take_selection();
            }
        }
        // `Shift` with the arrows selects.
        let moves = matches!(
            key,
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::Home | NamedKey::End)
        );
        if moves {
            if mods.shift() {
                if self.anchor.is_none() {
                    self.anchor = self.edit.as_ref().map(|e| e.cursor);
                }
            } else {
                self.anchor = None;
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
        self.take_selection();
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
                self.request_scroll = 0.0;
            }
            ApiWidget::ResponseTab(tab) => {
                self.list_scroll = 0;
                // The history is read when its tab opens and dropped on
                // leaving it.
                if (tab == ResponseTab::History) != (self.response_tab == ResponseTab::History) {
                    if tab == ResponseTab::History {
                        out.push(A::ToggleHistory);
                    } else {
                        self.history = None;
                        self.checked.clear();
                    }
                }
                self.response_tab = tab;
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
            ApiWidget::BodyPick(kind) => out.push(A::SetBody(kind)),
            ApiWidget::ChooseBinary => out.push(A::ChooseBinary),
            ApiWidget::AuthCard(kind) => out.push(A::SetAuth(kind)),
            ApiWidget::CopyCurl => out.push(A::CopyCurl),
            ApiWidget::CopyBody => out.push(A::CopyBody),
            ApiWidget::Find => out.push(A::Find),
            ApiWidget::FindClose => self.response.search = None,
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
            ApiWidget::Splitter | ApiWidget::SplitterX => self.dragging_split = true,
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

    /// Drags the divider to the pointer.
    pub fn drag_split(&mut self, x: f32, y: f32) {
        let area = self.content;
        if self.wide && area.w > 0.0 {
            self.split_x = ((x - area.x) / area.w).clamp(0.3, 0.7);
        } else if area.h > 0.0 {
            self.split = ((y - area.y) / area.h).clamp(0.2, 0.8);
        }
    }

    /// The wheel over the request or the response's lists; `false` elsewhere.
    pub fn wheel(&mut self, x: f32, y: f32, rows: i32) -> bool {
        if self.list_rect.contains(x, y) {
            let max = match (&self.history, &self.run) {
                (Some(h), _) => h.len(),
                (None, Run::Done(r)) => r.headers.len().max(r.captures.len()),
                _ => 0,
            };
            let next = (i64::from(self.list_scroll) + i64::from(rows))
                .clamp(0, max.saturating_sub(1) as i64);
            self.list_scroll = next as u16;
            return true;
        }
        if self.request_rect.contains(x, y) && !self.body_rect.contains(x, y) {
            let step = self.body.layout.line_h.max(20.0);
            self.request_scroll =
                (self.request_scroll + rows as f32 * step).clamp(0.0, self.request_max);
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
    fields: Vec<(Field, Rect)>,
    metrics: (f32, f32, f32),
}

impl Draw<'_, '_> {
    fn label(&mut self, text: &str, x: f32, y: f32, color: Rgb) -> f32 {
        let shaped = self.p.styled(text, CAPTION, None);
        self.p
            .emit_centered_y(&shaped, x, y, self.row_h, rgba(color, 1.0), self.clip);
        x + shaped.width
    }

    fn text(&mut self, text: &str, style: TypeStyle, x: f32, y: f32, h: f32, color: Rgb) -> f32 {
        let shaped = self.p.styled(text, style, None);
        self.p
            .emit_centered_y(&shaped, x, y, h, rgba(color, 1.0), self.clip);
        x + shaped.width
    }

    fn width(&mut self, text: &str, style: TypeStyle) -> f32 {
        self.p.styled(text, style, None).width
    }

    fn card(&mut self, rect: Rect, fill: Rgb, edge: Rgb) {
        let radius = self.p.s(radius_lg());
        self.p.rect(
            rect,
            rgba(fill, 1.0),
            Some(rgba(edge, 1.0)),
            radius,
            self.clip,
        );
    }

    fn line(&mut self, x: f32, y: f32, w: f32) {
        let color = rgba(self.p.tokens().border, 1.0);
        let h = self.p.hairline();
        self.p
            .rect(Rect::new(x, y, w, h), color, None, 0.0, self.clip);
    }

    fn hovered(&self, widget: ApiWidget) -> bool {
        self.ui.hovered == Some(WidgetId::Api(widget))
    }

    fn hover(&mut self, widget: ApiWidget, rect: Rect) {
        if self.hovered(widget) {
            let tint = self.p.hover_fill(1.0);
            let radius = self.p.s(radius_md());
            self.p.rect(rect, tint, None, radius, self.clip);
        }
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

    /// A labeled button of the app's set, `rect` wide.
    fn button(&mut self, widget: ApiWidget, rect: Rect, label: &str, kind: ButtonKind) {
        widgets::button_in_rect(
            self.p,
            self.ui,
            self.hits,
            rect,
            label,
            kind,
            WidgetId::Api(widget),
            None,
            self.clip,
        );
    }

    fn icon_button(&mut self, widget: ApiWidget, rect: Rect, icon: Icon, tip: &str) {
        self.hover(widget, rect);
        let size = self.p.s(ICON_SM);
        let color = rgba(self.p.tokens().text_muted, 1.0);
        self.p.icon(icon, rect, size, color, self.clip);
        let clipped = rect.intersect(self.clip);
        hit(self.hits, widget, clipped);
        if !tip.is_empty()
            && let Some(last) = self.hits.last_mut()
            && last.id == WidgetId::Api(widget)
        {
            last.tooltip = Some(tip.to_owned());
        }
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
        let radius = self.p.s(SPACE[2]);
        let fill = if on { t.accent } else { t.fill };
        self.p.rect(
            inner,
            rgba(fill, 1.0),
            Some(rgba(if on { t.accent } else { t.border }, 1.0)),
            radius,
            self.clip,
        );
        if on {
            self.p
                .icon(Icon::Check, inner, side, rgba(t.on_accent, 1.0), self.clip);
        }
        hit(self.hits, widget, rect.intersect(self.clip));
        x + size
    }

    /// A text field. `{{variables}}` and `:params` get a tinted chip, and
    /// unresolved ones a red underline. Without `boxed` the box only shows
    /// while editing (the cells of a table, the URL bar).
    fn field(&mut self, win: &ApiWindow, field: Field, rect: Rect, placeholder: &str, boxed: bool) {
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
        if boxed || editing {
            widgets::field_box(self.p, rect, editing, false, self.clip);
        }
        let pad = self.p.s(SPACE[3]);
        let style = TypeStyle {
            font: UiFont::Mono,
            ..BODY
        };
        let inner = (rect.w - pad * 2.0).max(0.0);
        let char_w = self.width("0000000000", style) / 10.0;
        self.fields.push((field, rect.intersect(self.clip)));
        // The same scroll `field_text` applies.
        let shift = edit.map_or(0.0, |e| {
            let end = e.cursor.min(e.text.len());
            let at = self.width(&e.text[..end], style);
            (at - inner + self.p.s(SPACE[1])).max(0.0)
        });
        let clip = Rect::new(rect.x + pad, rect.y, inner, rect.h).intersect(self.clip);
        if editing {
            self.metrics = (pad, char_w, shift);
        } else if self.metrics.1 <= 1.0 {
            self.metrics = (pad, char_w, 0.0);
        }
        let t = *self.p.tokens();
        // A selection of part of the text (all of it is painted by the
        // field itself).
        if editing
            && let Some(range) = win.selection()
            && win.edit.as_ref().is_some_and(|e| !e.all_selected)
            && !secret
        {
            let x0 = self.width(&text[..range.start], style);
            let x1 = self.width(&text[..range.end], style);
            let height = (rect.h * 0.7).floor();
            let selection = rgba(self.p.theme.selection_background, 1.0);
            self.p.rect(
                Rect::new(
                    rect.x + pad + x0 - shift,
                    rect.y + ((rect.h - height) * 0.5).floor(),
                    x1 - x0,
                    height,
                ),
                selection,
                None,
                0.0,
                clip,
            );
        }
        let spans = |d: &mut Self, from: usize, to: usize| {
            let x0 = d.width(&text[..from], style);
            let x1 = d.width(&text[..to], style);
            (rect.x + pad + x0 - shift, x1 - x0)
        };
        if !secret && !text.is_empty() {
            let height = (rect.h * 0.62).floor();
            let top = rect.y + ((rect.h - height) * 0.5).floor();
            let radius = self.p.s(radius_md());
            let mut marks: Vec<(usize, usize, Rgb)> = crate::api::vars::tokens(&text)
                .into_iter()
                .filter(|token| token.name.is_some())
                .map(|token| (token.range.start, token.range.end, t.accent))
                .collect();
            if field == Field::Url {
                for name in crate::api::url::path_names(&text) {
                    let param = format!(":{name}");
                    if let Some(at) = text.find(&param) {
                        marks.push((at, at + param.len(), t.warning));
                    }
                }
            }
            for (from, to, color) in marks {
                let (x, w) = spans(self, from, to);
                self.p.rect(
                    Rect::new(x, top, w, height),
                    rgba(color, 0.18),
                    None,
                    radius,
                    clip,
                );
            }
        }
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
            let line = self.p.hairline().max(2.0);
            let unresolved: Vec<_> = win
                .ctx
                .resolver
                .unresolved(&text)
                .into_iter()
                .map(|(range, _)| range)
                .collect();
            for range in unresolved {
                let (x, w) = spans(self, range.start, range.end);
                self.p.rect(
                    Rect::new(x, rect.bottom() - line * 2.0, w, line),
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

    /// A bordered key/value card of `table`; returns the y after it.
    fn table(&mut self, win: &ApiWindow, table: Table, area: Rect, y: f32) -> f32 {
        let rows = win.rows(table);
        let form_data = table == Table::Form && matches!(win.ep.body, Body::FormData { .. });
        let fixed = table == Table::Path;
        let t = *self.p.tokens();
        let head_h = self.row_h;
        let step = self.row_h + self.p.hairline();
        let add = usize::from(!fixed);
        let card = Rect::new(area.x, y, area.w, head_h + step * (rows.len() + add) as f32);
        self.card(card, t.surface, t.border);
        let check_w = if fixed { self.gap } else { self.row_h };
        let kind_w = if form_data { self.p.s(56.0) } else { 0.0 };
        let remove_w = if fixed { self.gap } else { self.row_h };
        let free = (area.w - check_w - kind_w - remove_w).max(0.0);
        let key_w = (free * 0.38).floor();
        let key_x = area.x + check_w;
        let value_x = key_x + key_w + kind_w;
        let pad = self.p.s(SPACE[3]);
        self.text("KEY", CAPTION, key_x + pad, y, head_h, t.text_muted);
        self.text("VALUE", CAPTION, value_x + pad, y, head_h, t.text_muted);
        let mut y = y + head_h;
        for (i, (_, _, enabled)) in rows.iter().enumerate() {
            let index = i as u16;
            self.line(area.x, y, area.w);
            let inner_y = y + self.p.hairline();
            if !fixed {
                self.checkbox(ApiWidget::Toggle(table, index), area.x, inner_y, *enabled);
            }
            let key = Rect::new(key_x, inner_y, key_w, self.row_h);
            self.field(win, Field::Key(table, index), key, "key", false);
            if form_data {
                let file = matches!(
                    &win.ep.body,
                    Body::FormData { fields }
                        if matches!(fields.get(i).map(|f| &f.value), Some(FormValue::File(_)))
                );
                self.pill(
                    ApiWidget::FormKind(index),
                    key.right(),
                    inner_y,
                    if file { "File" } else { "Text" },
                    t.text_muted,
                );
            }
            let value = Rect::new(value_x, inner_y, free - key_w, self.row_h);
            self.field(win, Field::Value(table, index), value, "value", false);
            if !fixed {
                let remove = Rect::new(value.right(), inner_y, self.row_h, self.row_h);
                self.icon_button(
                    ApiWidget::Remove(table, index),
                    remove,
                    Icon::Close,
                    "Remove",
                );
            }
            y += step;
        }
        if !fixed {
            self.line(area.x, y, area.w);
            let row = Rect::new(area.x, y + self.p.hairline(), area.w, self.row_h);
            let widget = ApiWidget::AddRow(table);
            self.hover(widget, row);
            let icon = self.p.s(ICON_SM);
            let slot = Rect::new(row.x + pad, row.y, icon, row.h);
            self.p
                .icon(Icon::Plus, slot, icon, rgba(t.accent, 1.0), self.clip);
            self.text(
                "Add row",
                LABEL,
                slot.right() + self.gap,
                row.y,
                row.h,
                t.accent,
            );
            hit(self.hits, widget, row.intersect(self.clip));
            y += step;
        }
        y
    }

    fn section(&mut self, title: &str, x: f32, y: f32) -> f32 {
        let muted = self.p.tokens().text_muted;
        self.label(title, x, y, muted);
        y + self.row_h
    }

    /// Where the request is, its name and the window's actions.
    fn heading(&mut self, win: &ApiWindow, area: Rect) {
        let t = *self.p.tokens();
        let foreground = self.p.theme.foreground;
        let h = self.row_h;
        let menu = Rect::new(area.right() - h, area.y, h, h);
        self.icon_button(ApiWidget::WindowMenu, menu, Icon::Settings, "More actions");
        let copy_w = (self.width("Copy as cURL", LABEL) + self.p.s(SPACE[5]) * 2.0).ceil();
        let copy = Rect::new(menu.x - self.gap - copy_w, area.y, copy_w, h);
        self.button(
            ApiWidget::CopyCurl,
            copy,
            "Copy as cURL",
            ButtonKind::Secondary,
        );
        let outer = self.clip;
        self.clip = Rect::new(area.x, area.y, (copy.x - area.x - self.gap).max(0.0), h);
        let mut x = area.x;
        if !win.ctx.folders.is_empty() {
            let path = format!("{}  ›", win.ctx.folders.join("  ›  "));
            x = self.text(&path, CAPTION, x, area.y, h, t.text_muted) + self.gap;
        }
        x = self.text(&win.ep.name, TITLE, x, area.y, h, foreground) + self.p.s(SPACE[4]);
        let saved = if win.read_only {
            "Read-only"
        } else if win.dirty {
            "Saving…"
        } else {
            "Saved"
        };
        self.text(saved, CAPTION, x, area.y, h, t.text_muted);
        self.clip = outer;
    }

    /// Method, URL and Send, then what will be sent. Returns the y after.
    fn composer(&mut self, win: &ApiWindow, area: Rect) -> f32 {
        let t = *self.p.tokens();
        let h = (self.row_h * 1.35).floor();
        let y = area.y;
        let send_w = self.p.s(96.0).min(area.w * 0.3);
        let send = Rect::new(area.right() - send_w, y, send_w, h);
        let (label, kind) = if win.run.in_flight().is_some() {
            ("Cancel", ButtonKind::Secondary)
        } else {
            ("Send", ButtonKind::Primary)
        };
        self.button(ApiWidget::Send, send, label, kind);
        let bar = Rect::new(area.x, y, (send.x - self.gap - area.x).max(0.0), h);
        self.card(bar, t.fill, t.border);
        let color = method_color(self.p, win.ep.method);
        let method_text = format!("{}  ▾", win.ep.method.as_str());
        let method_w = (self.width(&method_text, LABEL) + self.p.s(SPACE[4]) * 2.0).ceil();
        let method = Rect::new(bar.x, bar.y, method_w, h);
        let radius = self.p.s(radius_lg());
        self.p
            .rect(method, rgba(color, 0.14), None, radius, self.clip);
        self.hover(ApiWidget::Method, method);
        self.text(
            &method_text,
            LABEL,
            method.x + self.p.s(SPACE[4]),
            y,
            h,
            color,
        );
        hit(self.hits, ApiWidget::Method, method.intersect(self.clip));
        let line = self.p.hairline();
        let url = Rect::new(
            method.right() + line,
            y + line,
            (bar.right() - method.right() - line * 2.0).max(0.0),
            h - line * 2.0,
        );
        self.field(
            win,
            Field::Url,
            url,
            "https://example.com/path  ·  paste a cURL command",
            false,
        );

        // The URL as it goes out, and what needs attention.
        let y = bar.bottom() + self.p.s(SPACE[2]);
        let mut right = area.right();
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
            let w = (self.width(label, CAPTION) + self.p.s(SPACE[3]) * 2.0).ceil();
            right -= w;
            pill(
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
                && last.id == WidgetId::Api(ApiWidget::VarsChip)
            {
                last.tooltip = Some(unresolved.join(", "));
            }
            right -= self.gap;
        }
        if !win.ep.url.trim().is_empty() {
            let outer = self.clip;
            self.clip = Rect::new(area.x, y, (right - area.x).max(0.0), self.row_h);
            let x = self.label("Will send", area.x, y, t.text_muted) + self.gap * 2.0;
            let style = TypeStyle {
                font: UiFont::Mono,
                ..CAPTION
            };
            let foreground = self.p.theme.foreground;
            self.text(&win.preview(), style, x, y, self.row_h, foreground);
            self.clip = outer;
        }
        y + self.row_h
    }

    /// Underlined tabs with their counts.
    fn tabs<T: Copy + PartialEq>(
        &mut self,
        all: &[T],
        current: T,
        x: f32,
        y: f32,
        title: impl Fn(T) -> (&'static str, usize),
        widget: impl Fn(T) -> ApiWidget,
    ) -> f32 {
        let mut x = x;
        for &tab in all {
            let selected = tab == current;
            let (name, count) = title(tab);
            let t = *self.p.tokens();
            let pad = self.p.s(SPACE[3]);
            let name_w = self.width(name, LABEL);
            let number = count.to_string();
            let badge_w = if count > 0 {
                self.width(&number, CAPTION) + self.p.s(SPACE[3]) + self.gap
            } else {
                0.0
            };
            let rect = Rect::new(x, y, (name_w + badge_w + pad * 2.0).ceil(), self.row_h);
            self.hover(widget(tab), rect);
            let color = if selected {
                self.p.theme.foreground
            } else {
                t.text_muted
            };
            let mut at = self.text(name, LABEL, rect.x + pad, y, rect.h, color) + self.gap;
            if count > 0 {
                let h = (rect.h * 0.62).floor();
                let badge = Rect::new(at, y + ((rect.h - h) * 0.5).floor(), badge_w - self.gap, h);
                let fill = if selected { t.accent_soft } else { t.fill };
                self.p
                    .rect(badge, rgba(fill, 1.0), None, h * 0.5, self.clip);
                at += self.p.s(SPACE[2]) * 0.75;
                let tint = if selected { t.accent } else { t.text_muted };
                self.text(&number, CAPTION, at, y, rect.h, tint);
            }
            if selected {
                let line = self.p.s(2.0);
                self.p.rect(
                    Rect::new(rect.x + pad, rect.bottom() - line, rect.w - pad * 2.0, line),
                    rgba(t.accent, 1.0),
                    None,
                    0.0,
                    self.clip,
                );
            }
            hit(self.hits, widget(tab), rect.intersect(self.clip));
            x = rect.right() + self.p.s(SPACE[1]);
        }
        x
    }

    fn auth_tab(&mut self, win: &ApiWindow, area: Rect, y: f32) -> f32 {
        let t = *self.p.tokens();
        let foreground = self.p.theme.foreground;
        let inherited = match win.ctx.auth {
            Auth::Bearer => "Bearer token",
            Auth::Basic { .. } => "Basic",
            Auth::ApiKey { .. } => "API key",
            _ => "No auth",
        };
        let from = format!("{inherited} from {}", win.ctx.auth_from);
        let cards: [(&str, &str); 5] = [
            ("Inherit", &from),
            ("No auth", "Without credentials"),
            ("Bearer token", "Authorization header"),
            ("Basic", "User and password"),
            ("API key", "Header or query param"),
        ];
        let chosen = match win.ep.auth {
            Auth::Inherit => 0,
            Auth::None => 1,
            Auth::Bearer => 2,
            Auth::Basic { .. } => 3,
            Auth::ApiKey { .. } => 4,
        };
        let columns = if area.w < self.p.s(420.0) { 2 } else { 3 };
        let w = ((area.w - self.gap * (columns - 1) as f32) / columns as f32).floor();
        let h = (self.row_h * 1.9).floor();
        let pad = self.p.s(SPACE[4]);
        for (i, (name, detail)) in cards.iter().enumerate() {
            let card = Rect::new(
                area.x + (i % columns) as f32 * (w + self.gap),
                y + (i / columns) as f32 * (h + self.gap),
                w,
                h,
            );
            let widget = ApiWidget::AuthCard(i as u8);
            if i == chosen {
                self.card(card, t.accent_soft, t.accent);
            } else {
                self.card(card, t.surface, t.border);
                self.hover(widget, card);
            }
            let outer = self.clip;
            self.clip =
                Rect::new(card.x + pad, card.y, card.w - pad * 2.0, card.h).intersect(outer);
            let half = (h * 0.5).floor();
            self.text(
                name,
                LABEL,
                card.x + pad,
                card.y + self.gap * 0.5,
                half,
                foreground,
            );
            self.text(
                detail,
                CAPTION,
                card.x + pad,
                card.y + half - self.gap * 0.5,
                half,
                t.text_muted,
            );
            self.clip = outer;
            hit(self.hits, widget, card.intersect(outer));
        }
        let mut y = y + (cards.len().div_ceil(columns)) as f32 * (h + self.gap) + self.gap;
        let step = self.row_h + self.gap;
        let width = area.w.min(self.p.s(460.0));
        match &win.ep.auth {
            Auth::Basic { .. } => {
                y = self.section("Username", area.x, y);
                self.field(
                    win,
                    Field::AuthUser,
                    Rect::new(area.x, y, width, self.row_h),
                    "username",
                    true,
                );
                y += step;
                y = self.section("Password", area.x, y);
                self.field(
                    win,
                    Field::AuthSecret,
                    Rect::new(area.x, y, width, self.row_h),
                    "stored in the keyring",
                    true,
                );
                y += step;
            }
            Auth::Bearer => {
                y = self.section("Token", area.x, y);
                self.field(
                    win,
                    Field::AuthSecret,
                    Rect::new(area.x, y, width, self.row_h),
                    "token or {{variable}} (stored in the keyring)",
                    true,
                );
                y += step;
            }
            Auth::ApiKey { location, .. } => {
                let location = *location;
                y = self.section("Name", area.x, y);
                let name = Rect::new(area.x, y, width * 0.7, self.row_h);
                self.field(win, Field::AuthKeyName, name, "header or param name", true);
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
                y = self.section("Value", area.x, y);
                self.field(
                    win,
                    Field::AuthSecret,
                    Rect::new(area.x, y, width, self.row_h),
                    "stored in the keyring",
                    true,
                );
                y += step;
            }
            Auth::Inherit | Auth::None => {}
        }
        y
    }

    fn options_tab(&mut self, win: &ApiWindow, area: Rect, y: f32) -> f32 {
        let t = *self.p.tokens();
        let step = self.row_h + self.gap;
        let label_w = self.p.s(200.0).min(area.w * 0.6);
        let field_w = self.p.s(120.0).min(area.w - label_w);
        let mut y = y;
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
            self.field(win, field, rect, &format!("global: {fallback}"), true);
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
        y + step
    }

    fn captures_tab(&mut self, win: &ApiWindow, area: Rect, y: f32) -> f32 {
        let step = self.row_h + self.gap;
        let t = *self.p.tokens();
        let mut y = self.section("Save values of the response: variable ← source", area.x, y);
        for i in 0..win.ep.captures.len() {
            let index = i as u16;
            let free = (area.w - self.row_h - self.gap * 2.0).max(0.0);
            let name = Rect::new(area.x, y, (free * 0.35).floor(), self.row_h);
            self.field(win, Field::CaptureVariable(index), name, "variable", true);
            let source = Rect::new(name.right() + self.gap, y, free - name.w, self.row_h);
            self.field(
                win,
                Field::CaptureSource(index),
                source,
                "$.data.token or header:Name",
                true,
            );
            let remove = Rect::new(source.right() + self.gap, y, self.row_h, self.row_h);
            self.icon_button(
                ApiWidget::CaptureRemove(index),
                remove,
                Icon::Close,
                "Remove",
            );
            y += step;
        }
        self.pill(ApiWidget::CaptureAdd, area.x, y, "+ Add capture", t.accent);
        y + step
    }

    /// The body's kind as a segmented control, then its editor, table or
    /// file. Editors fill what is left of `area`.
    fn body_tab(&mut self, win: &mut ApiWindow, params: &ViewerParams, area: Rect, y: f32) -> f32 {
        let t = *self.p.tokens();
        let chosen = match &win.ep.body {
            Body::None => 0,
            Body::Json { .. } => 1,
            Body::Text { .. } => 2,
            Body::Urlencoded { .. } => 3,
            Body::FormData { .. } => 4,
            Body::Binary { .. } => 5,
        };
        let names = ["None", "JSON", "Text", "Form", "Multipart", "File"];
        let pad = self.p.s(SPACE[3]);
        let mut x = area.x;
        let mut y = y;
        for (i, name) in names.iter().enumerate() {
            let w = (self.width(name, LABEL) + pad * 2.0).ceil();
            if x + w > area.right() && x > area.x {
                x = area.x;
                y += self.row_h + self.gap;
            }
            let rect = Rect::new(x, y, w, self.row_h);
            let widget = ApiWidget::BodyPick(i as u8);
            if i == chosen {
                let radius = self.p.s(radius_md());
                self.p
                    .rect(rect, rgba(t.accent_soft, 1.0), None, radius, self.clip);
            } else {
                self.hover(widget, rect);
            }
            let color = if i == chosen { t.accent } else { t.text_muted };
            self.text(name, LABEL, x + pad, y, self.row_h, color);
            hit(self.hits, widget, rect.intersect(self.clip));
            x += w + self.p.s(SPACE[1]);
        }
        let mut top = y + self.row_h + self.gap;
        match &win.ep.body {
            Body::None => top,
            Body::Json { .. } | Body::Text { .. } => {
                if matches!(win.ep.body, Body::Json { .. }) {
                    let format = self.pill(ApiWidget::Format, area.x, top, "Format", t.text_muted);
                    let error = win
                        .body
                        .local_diagnostics
                        .iter()
                        .find(|d| !d.message.starts_with("Unresolved"));
                    let (text, color) = match error {
                        Some(e) => (format!("Line {}: {}", e.start_line + 1, e.message), t.error),
                        None => ("Valid JSON".to_owned(), t.success),
                    };
                    self.label(&text, format.right() + self.gap, top, color);
                } else {
                    let rect = Rect::new(area.x, top, self.p.s(220.0).min(area.w), self.row_h);
                    self.field(win, Field::ContentType, rect, "text/plain", true);
                }
                top += self.row_h + self.gap;
                let rest = Rect::new(area.x, top, area.w, (area.bottom() - top).max(0.0));
                self.editor(win, params, rest);
                area.bottom()
            }
            Body::Urlencoded { .. } | Body::FormData { .. } => {
                self.table(win, Table::Form, area, top)
            }
            Body::Binary { path } => {
                let shown = path
                    .as_ref()
                    .map_or_else(|| "No file chosen".to_owned(), |p| p.display().to_string());
                let button = self.pill(
                    ApiWidget::ChooseBinary,
                    area.x,
                    top,
                    "Choose file…",
                    self.p.theme.foreground,
                );
                self.label(&shown, button.right() + self.gap, top, t.text_muted);
                top + self.row_h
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

    /// The request half: heading, URL, tabs and the tab's content, which
    /// scrolls on its own.
    fn request(&mut self, win: &mut ApiWindow, params: &ViewerParams, area: Rect) {
        let t = *self.p.tokens();
        self.clip = area;
        let mut y = area.y;
        // A short pane keeps the room for the URL.
        if area.h >= self.p.s(260.0) {
            self.heading(win, area);
            y += self.row_h + self.gap;
        }
        y = self.composer(win, Rect::new(area.x, y, area.w, area.bottom() - y)) + self.gap;
        let (params_n, headers_n, captures_n) = (
            win.ep.query.len() + win.ep.path_params.len(),
            win.ep.headers.len(),
            win.ep.captures.len(),
        );
        self.tabs(
            &RequestTab::ALL,
            win.request_tab,
            area.x,
            y,
            |tab| {
                let count = match tab {
                    RequestTab::Params => params_n,
                    RequestTab::Headers => headers_n,
                    RequestTab::Captures => captures_n,
                    _ => 0,
                };
                (tab.title(), count)
            },
            ApiWidget::Tab,
        );
        y += self.row_h;
        self.line(area.x, y, area.w);
        y += self.p.s(SPACE[4]);

        let view = Rect::new(area.x, y, area.w, (area.bottom() - y).max(0.0));
        win.request_rect = view;
        self.clip = view;
        win.request_scroll = win.request_scroll.min(win.request_max);
        let start = view.y - win.request_scroll;
        let end = match win.request_tab {
            RequestTab::Params => {
                let mut y = start;
                if !win.ep.path_params.is_empty() {
                    y = self.section("Path params", view.x, y);
                    y = self.table(win, Table::Path, view, y) + self.gap * 2.0;
                    y = self.section("Query params", view.x, y);
                }
                self.table(win, Table::Query, view, y)
            }
            RequestTab::Headers => self.table(win, Table::Headers, view, start),
            RequestTab::Body => self.body_tab(win, params, view, start),
            RequestTab::Auth => self.auth_tab(win, view, start),
            RequestTab::Captures => self.captures_tab(win, view, start),
            RequestTab::Options => self.options_tab(win, view, start),
        };
        win.request_max = (end + win.request_scroll - view.bottom()).max(0.0);
        if win.request_max > 0.0 && view.h > 0.0 {
            let total = view.h + win.request_max;
            let h = (view.h * view.h / total).max(self.p.s(24.0));
            let top = view.y + (view.h - h) * (win.request_scroll / win.request_max);
            let w = self.p.s(4.0);
            self.p.rect(
                Rect::new(view.right() - w, top, w, h),
                rgba(t.text_muted, 0.4),
                None,
                w * 0.5,
                view,
            );
        }
    }

    /// `TIME` over `84 ms`; returns the right edge.
    fn stat(&mut self, label: &str, value: &str, x: f32, y: f32, h: f32) -> f32 {
        let t = *self.p.tokens();
        let line = self.p.hairline();
        self.p.rect(
            Rect::new(x, y + self.gap, line, h - self.gap * 2.0),
            rgba(t.border, 1.0),
            None,
            0.0,
            self.clip,
        );
        let x = x + self.p.s(SPACE[4]);
        let half = (h * 0.5).floor();
        let foreground = self.p.theme.foreground;
        let a = self.text(label, CAPTION, x, y, half, t.text_muted);
        let b = self.text(value, LABEL, x, y + half, half, foreground);
        a.max(b) + self.p.s(SPACE[4])
    }

    /// The status, time and size; or what the request is doing.
    fn summary(&mut self, win: &ApiWindow, area: Rect) {
        let t = *self.p.tokens();
        let h = area.h;
        let y = area.y;
        match &win.run {
            Run::Idle => {
                self.text(
                    "Press Send to see the response",
                    BODY,
                    area.x,
                    y,
                    h,
                    t.text_muted,
                );
            }
            Run::Queued(_) => {
                self.text("Queued", BODY, area.x, y, h, t.text_muted);
            }
            Run::Running {
                started, keyring, ..
            } => {
                let text = if *keyring && started.elapsed() >= KEYRING_HINT {
                    "Waiting for the keyring…"
                } else {
                    "Sending…"
                };
                self.text(text, BODY, area.x, y, h, t.accent);
            }
            Run::Failed(error) => {
                self.text(error, BODY, area.x, y, h, t.error);
            }
            Run::Done(info) => {
                let color = match info.status / 100 {
                    2 => t.success,
                    3 => t.accent,
                    4 => t.warning,
                    _ => t.error,
                };
                let status = format!("{} {}", info.status, info.status_text);
                let pad = self.p.s(SPACE[4]);
                let w = self.width(status.trim(), TITLE) + pad * 2.0;
                let badge = Rect::new(area.x, y, w.ceil(), h);
                let radius = self.p.s(radius_lg());
                self.p
                    .rect(badge, rgba(color, 0.14), None, radius, self.clip);
                self.text(status.trim(), TITLE, badge.x + pad, y, h, color);
                let mut x = badge.right() + self.p.s(SPACE[4]);
                x = self.stat("TIME", &format!("{} ms", info.elapsed_ms), x, y, h);
                let size = crate::ui::viewer::size_label(info.size);
                x = self.stat("SIZE", &size, x, y, h);
                if !info.redirects.is_empty() {
                    x = self.stat("REDIRECTS", &info.redirects.len().to_string(), x, y, h);
                }
                if info.from_history {
                    x = self.stat("SOURCE", "History", x, y, h);
                }
                if info.insecure_tls {
                    x = self.text("TLS not verified", CAPTION, x, y, h, t.warning) + pad;
                }
                if let Some(mb) = info.truncated_at {
                    self.text(
                        &format!("Truncated at {mb} MB"),
                        CAPTION,
                        x,
                        y,
                        h,
                        t.warning,
                    );
                }
            }
        }
    }

    /// The search of the response: a button until it opens, then its field
    /// with the count, the case toggle and «close».
    fn find(&mut self, win: &ApiWindow, rect: Rect) {
        let t = *self.p.tokens();
        let icon = self.p.s(ICON_SM);
        let y = rect.y;
        let focused = win.response.search.as_ref().is_some_and(|s| s.focused);
        let edge = if focused { t.focus } else { t.border };
        self.card(rect, t.fill, edge);
        let slot = Rect::new(rect.x + self.p.s(SPACE[3]), y, icon, rect.h);
        self.p
            .icon(Icon::Search, slot, icon, rgba(t.text_muted, 1.0), self.clip);
        let x = slot.right() + self.gap;
        let Some(search) = &win.response.search else {
            self.hover(ApiWidget::Find, rect);
            self.text("Find in response", CAPTION, x, y, rect.h, t.text_muted);
            hit(self.hits, ApiWidget::Find, rect.intersect(self.clip));
            return;
        };
        let mut right = rect.right() - self.row_h;
        let close = Rect::new(right, y, self.row_h, rect.h);
        right -= self.row_h;
        let case = Rect::new(right, y, self.row_h, rect.h);
        let counter = search.counter();
        right -= self.width(&counter, CAPTION) + self.gap;
        let foreground = self.p.theme.foreground;
        let (text, color) = if search.query.is_empty() {
            ("Find in response", t.text_muted)
        } else {
            (search.query.as_str(), foreground)
        };
        let outer = self.clip;
        self.clip = Rect::new(x, y, (right - x - self.gap).max(0.0), rect.h);
        let style = TypeStyle {
            font: UiFont::Mono,
            ..BODY
        };
        let end = self.text(text, style, x, y, rect.h, color);
        if focused {
            let caret = if search.query.is_empty() { x } else { end };
            let w = self.p.hairline();
            let h = (rect.h * 0.6).floor();
            let color = rgba(self.p.theme.cursor, 1.0);
            self.p.rect(
                Rect::new(caret, y + ((rect.h - h) * 0.5).floor(), w, h),
                color,
                None,
                0.0,
                self.clip,
            );
        }
        self.clip = outer;
        hit(
            self.hits,
            ApiWidget::Find,
            Rect::new(rect.x, y, (case.x - rect.x).max(0.0), rect.h).intersect(self.clip),
        );
        self.text(&counter, CAPTION, right, y, rect.h, t.text_muted);
        if search.case_sensitive {
            let radius = self.p.s(radius_md());
            self.p
                .rect(case, rgba(t.accent_soft, 1.0), None, radius, self.clip);
        }
        let tint = if search.case_sensitive {
            t.accent
        } else {
            t.text_muted
        };
        let w = self.width("Aa", LABEL);
        self.text(
            "Aa",
            LABEL,
            case.x + ((case.w - w) * 0.5).floor(),
            y,
            rect.h,
            tint,
        );
        self.hits.push(HitRegion {
            id: WidgetId::ViewerAction(ViewerAction::SearchCase),
            rect: case.intersect(self.clip),
            cursor: winit::window::CursorIcon::Pointer,
            tooltip: Some("Match case".to_owned()),
            enabled: true,
        });
        self.icon_button(ApiWidget::FindClose, close, Icon::Close, "Close (Esc)");
    }

    /// The response half. Only the body, the lists and the history scroll.
    fn response(&mut self, win: &mut ApiWindow, params: &ViewerParams, area: Rect, wide: bool) {
        let t = *self.p.tokens();
        self.clip = area;
        let head = Rect::new(area.x, area.y, area.w, (self.row_h * 1.5).floor());
        self.summary(win, head);
        let mut y = head.bottom() + self.gap;
        let info = match &win.run {
            Run::Done(info) => Some(info.clone()),
            _ => None,
        };
        let headers_n = info.as_ref().map_or(0, |i| i.headers.len());
        let captures_n = info.as_ref().map_or(0, |i| i.captures.len());
        let history_n = win.history.as_ref().map_or(0, Vec::len);
        let tabs_end = self.tabs(
            &ResponseTab::ALL,
            win.response_tab,
            area.x,
            y,
            |tab| {
                let count = match tab {
                    ResponseTab::Body => 0,
                    ResponseTab::Headers => headers_n,
                    ResponseTab::Captures => captures_n,
                    ResponseTab::History => history_n,
                };
                (tab.title(), count)
            },
            ApiWidget::ResponseTab,
        );

        // The body's actions: beside the tabs when stacked, else a toolbar.
        let actions: Vec<(ApiWidget, Icon, &str)> = info
            .as_ref()
            .filter(|_| win.response_tab == ResponseTab::Body)
            .map(|i| {
                let mut out = Vec::new();
                if !i.raw.is_empty() {
                    out.push((ApiWidget::SaveBody, Icon::Download, "Save to file"));
                }
                if !i.text.is_empty() {
                    out.push((ApiWidget::CopyBody, Icon::Copy, "Copy body"));
                    out.push((ApiWidget::Find, Icon::Search, "Find in response (Ctrl+F)"));
                }
                out
            })
            .unwrap_or_default();
        let searching = win.response_tab == ResponseTab::Body && win.response.search.is_some();
        let toolbar = searching || (wide && !actions.is_empty());
        if !toolbar {
            let mut right = area.right();
            for (widget, icon, tip) in &actions {
                right -= self.row_h;
                if right < tabs_end {
                    break;
                }
                let rect = Rect::new(right, y, self.row_h, self.row_h);
                self.icon_button(*widget, rect, *icon, tip);
            }
        }
        y += self.row_h;
        self.line(area.x, y, area.w);
        y += self.gap;
        if toolbar {
            let mut right = area.right();
            for (widget, icon, tip) in actions.iter().filter(|a| a.0 != ApiWidget::Find) {
                right -= self.row_h;
                let rect = Rect::new(right, y, self.row_h, self.row_h);
                self.icon_button(*widget, rect, *icon, tip);
            }
            let find = Rect::new(area.x, y, (right - self.gap - area.x).max(0.0), self.row_h);
            self.find(win, find);
            y += self.row_h + self.gap;
        }

        let mut body = Rect::new(area.x, y, area.w, (area.bottom() - y).max(0.0));
        self.clip = body;
        if win.response_tab == ResponseTab::History {
            history_list(self, win, body);
            return;
        }
        let Some(info) = info else {
            return;
        };
        if let Some(mb) = info.truncated_at {
            let w = self.width("Save full to file", LABEL) + self.p.s(SPACE[5]) * 2.0;
            let rect = Rect::new(body.x, body.y, w.ceil(), self.row_h);
            self.button(
                ApiWidget::SaveFull,
                rect,
                "Save full to file",
                ButtonKind::Primary,
            );
            self.label(
                &format!("The body passed {mb} MB"),
                rect.right() + self.gap,
                body.y,
                t.warning,
            );
            let used = self.row_h + self.gap;
            body = Rect::new(body.x, body.y + used, body.w, (body.h - used).max(0.0));
            self.clip = body;
        }
        match win.response_tab {
            ResponseTab::Body => {
                for (i, url) in info.redirects.iter().enumerate().take(5) {
                    self.label(&format!("{}. → {url}", i + 1), body.x, body.y, t.text_muted);
                    body = Rect::new(
                        body.x,
                        body.y + self.row_h,
                        body.w,
                        (body.h - self.row_h).max(0.0),
                    );
                }
                if info.text.len() > FOLD_LIMIT {
                    self.label(
                        "Folding is off for a response this large",
                        body.x,
                        body.y,
                        t.warning,
                    );
                    body = Rect::new(
                        body.x,
                        body.y + self.row_h,
                        body.w,
                        (body.h - self.row_h).max(0.0),
                    );
                }
                self.clip = body;
                if let Some(kind) = &info.binary {
                    let size = crate::ui::viewer::size_label(info.size);
                    self.label(
                        &format!("Binary body: {kind}, {size}"),
                        body.x,
                        body.y,
                        t.text_muted,
                    );
                } else if !info.text.is_empty() {
                    win.response_rect = body;
                    let focused = params.focused && win.focus == Focus::Response;
                    code(
                        self.p,
                        &mut win.response,
                        params,
                        focused,
                        self.ui,
                        self.hits,
                        body,
                    );
                } else {
                    self.label("Empty body", body.x, body.y, t.text_muted);
                }
            }
            ResponseTab::Headers => {
                win.list_rect = body;
                let copy = self.pill(
                    ApiWidget::CopyHeaders,
                    body.x,
                    body.y,
                    "Copy headers",
                    t.text_muted,
                );
                let mut y = copy.bottom() + self.gap;
                self.clip = Rect::new(body.x, y, body.w, (body.bottom() - y).max(0.0));
                let name_w = (body.w * 0.34).floor();
                let foreground = self.p.theme.foreground;
                for (name, value) in info.headers.iter().skip(usize::from(win.list_scroll)) {
                    if y > body.bottom() {
                        break;
                    }
                    let outer = self.clip;
                    self.clip =
                        Rect::new(body.x, y, name_w - self.gap, self.row_h).intersect(outer);
                    self.label(name, body.x, y, t.text_muted);
                    self.clip = outer;
                    self.label(value, body.x + name_w, y, foreground);
                    y += self.row_h;
                    self.line(body.x, y, body.w);
                }
            }
            ResponseTab::Captures => {
                win.list_rect = body;
                let mut y = body.y;
                let foreground = self.p.theme.foreground;
                if info.captures.is_empty() {
                    self.label("No captures ran for this response", body.x, y, t.text_muted);
                }
                for (name, value) in info.captures.iter().skip(usize::from(win.list_scroll)) {
                    let card = Rect::new(body.x, y, body.w, self.row_h);
                    self.card(card, t.fill, t.border);
                    let x = body.x + self.p.s(SPACE[4]);
                    let end =
                        self.text(name, LABEL, x, y, self.row_h, t.accent) + self.p.s(SPACE[4]);
                    match value {
                        Ok(value) => self.label(value, end, y, foreground),
                        Err(why) => self.label(why, end, y, t.warning),
                    };
                    y += self.row_h + self.gap;
                }
            }
            ResponseTab::History => {}
        }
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

/// Side by side when wide; else the request above and the response taking
/// the rest. The divider resizes either way.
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
    let pad = p.s(SPACE[4]);
    win.content = area;
    win.wide = area.w >= p.s(SIDE_BY_SIDE);
    win.body_rect = Rect::default();
    win.response_rect = Rect::default();
    win.request_rect = Rect::default();
    win.list_rect = Rect::default();
    let t = *p.tokens();
    let mut d = Draw {
        p,
        ui,
        hits,
        clip: area,
        row_h,
        gap,
        anchor: Rect::default(),
        fields: Vec::new(),
        metrics: (0.0, 1.0, 0.0),
    };
    let line = d.p.hairline();
    let grab = gap.max(6.0);
    let inside = |r: Rect| {
        Rect::new(
            r.x + pad,
            r.y + pad,
            (r.w - pad * 2.0).max(0.0),
            (r.h - pad * 2.0).max(0.0),
        )
    };
    let (request, response, divider, handle, widget) = if win.wide {
        let w = (area.w * win.split_x).floor();
        (
            Rect::new(area.x, area.y, w, area.h),
            Rect::new(area.x + w + line, area.y, area.w - w - line, area.h),
            Rect::new(area.x + w, area.y, line, area.h),
            Rect::new(area.x + w - grab * 0.5, area.y, grab, area.h),
            ApiWidget::SplitterX,
        )
    } else {
        let h = (area.h * win.split).floor();
        (
            Rect::new(area.x, area.y, area.w, h),
            Rect::new(area.x, area.y + h + line, area.w, area.h - h - line),
            Rect::new(area.x, area.y + h, area.w, line),
            Rect::new(area.x, area.y + h - grab * 0.5, area.w, grab),
            ApiWidget::Splitter,
        )
    };
    d.p.rect(response, rgba(t.surface, 1.0), None, 0.0, area);
    d.request(win, params, inside(request));
    d.response(win, params, inside(response), win.wide);
    win.completion_anchor = d.anchor;
    win.field_rects = std::mem::take(&mut d.fields);
    win.field_metrics = d.metrics;
    let color = if d.hovered(widget) || win.dragging_split {
        t.accent
    } else {
        t.border
    };
    d.p.rect(divider, rgba(color, 1.0), None, 0.0, area);
    hit(d.hits, widget, handle);
}

fn history_list(d: &mut Draw, win: &mut ApiWindow, area: Rect) {
    win.list_rect = area;
    d.clip = area;
    let t = *d.p.tokens();
    let Some(entries) = &win.history else {
        d.label("Loading…", area.x, area.y, t.text_muted);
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
    if win.checked.len() == 2 {
        let w = d.width("Compare two responses", LABEL) + d.p.s(SPACE[5]) * 2.0;
        let rect = Rect::new(area.x, y, w.ceil(), d.row_h);
        d.button(
            ApiWidget::Compare,
            rect,
            "Compare two responses",
            ButtonKind::Primary,
        );
        y += d.row_h + d.gap;
    } else {
        d.label(
            "Check two responses to compare them",
            area.x,
            y,
            t.text_muted,
        );
        y += d.row_h;
    }
    for (i, entry) in entries
        .iter()
        .enumerate()
        .skip(usize::from(win.list_scroll))
    {
        if y > area.bottom() {
            break;
        }
        let index = i as u16;
        let row = Rect::new(area.x, y, area.w, d.row_h);
        d.card(row, t.fill, t.border);
        let x = d.checkbox(
            ApiWidget::HistoryCheck(index),
            area.x,
            y,
            win.checked.contains(&index),
        );
        let open = Rect::new(x, y, (area.right() - x).max(0.0), d.row_h);
        d.hover(ApiWidget::HistoryRow(index), open);
        hit(d.hits, ApiWidget::HistoryRow(index), open.intersect(area));
        let color = match entry.status / 100 {
            2 => t.success,
            3 => t.accent,
            4 => t.warning,
            _ => t.error,
        };
        let mut x = d.text(&entry.status.to_string(), LABEL, x, y, d.row_h, color) + d.gap * 2.0;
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
        let foreground = d.p.theme.foreground;
        d.label(&entry.url, x, y, foreground);
        y += d.row_h + d.gap;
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
