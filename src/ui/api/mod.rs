//! The API client's interface (SPEC 28): the panel's tree, the endpoint
//! window and the environments dialog. Nothing here exists until the client
//! is opened.

pub mod environments;
pub mod tree;
pub mod window;

use crate::api::model::Method;
use crate::api::vars::Resolver;
use crate::config::theme::Rgb;

use super::design::{BODY, CAPTION, SPACE, metric_row_compact_h, radius_md, radius_sm};
use super::layout::{Rect, rgba};
use super::state::{HitRegion, WidgetId};
use super::widgets::Painter;
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

/// The rows of a table of the endpoint window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Table {
    Query,
    Path,
    Headers,
    /// Urlencoded and form-data fields.
    Form,
}

/// A one-line field of the endpoint window or the environments dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Url,
    Key(Table, u16),
    Value(Table, u16),
    ContentType,
    AuthUser,
    AuthSecret,
    AuthKeyName,
    Timeout,
    MaxMb,
    MaxRedirects,
    CaptureVariable(u16),
    CaptureSource(u16),
    /// Dialog: the scope's name.
    ScopeName,
    VarName(u16),
    VarValue(u16),
    ProxyUrl,
    ProxyUser,
    ProxyPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RequestTab {
    #[default]
    Params,
    Headers,
    Body,
    Auth,
    Captures,
    Options,
}

impl RequestTab {
    pub const ALL: [RequestTab; 6] = [
        RequestTab::Params,
        RequestTab::Headers,
        RequestTab::Body,
        RequestTab::Auth,
        RequestTab::Captures,
        RequestTab::Options,
    ];

    pub fn title(self) -> &'static str {
        match self {
            RequestTab::Params => "Params",
            RequestTab::Headers => "Headers",
            RequestTab::Body => "Body",
            RequestTab::Auth => "Auth",
            RequestTab::Captures => "Captures",
            RequestTab::Options => "Options",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResponseTab {
    #[default]
    Body,
    Headers,
    Captures,
    History,
}

impl ResponseTab {
    pub const ALL: [ResponseTab; 4] = [
        ResponseTab::Body,
        ResponseTab::Headers,
        ResponseTab::Captures,
        ResponseTab::History,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ResponseTab::Body => "Body",
            ResponseTab::Headers => "Headers",
            ResponseTab::Captures => "Captures",
            ResponseTab::History => "History",
        }
    }
}

/// Every clickable part of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApiWidget {
    /// A row of the variable popup.
    Complete(u16),
    // Panel.
    ProjectSelect,
    EnvSelect,
    Filter,
    NewEndpoint,
    NewFolder,
    NewProject,
    Import,
    EnvPill(u16),
    EnvEdit,
    UsePort,
    Row(u16),
    RowMenu(u16),
    // Window.
    Method,
    Send,
    PortChip,
    VarsChip,
    TlsChip,
    WindowMenu,
    Tab(RequestTab),
    ResponseTab(ResponseTab),
    Field(Field),
    Toggle(Table, u16),
    Remove(Table, u16),
    AddRow(Table),
    FormKind(u16),
    BodyPick(u8),
    Format,
    ChooseBinary,
    AuthCard(u8),
    CopyCurl,
    CopyBody,
    Find,
    FindClose,
    KeyLocation,
    CaptureRemove(u16),
    CaptureAdd,
    Insecure,
    Follow,
    Splitter,
    SplitterX,
    HistoryRow(u16),
    HistoryCheck(u16),
    Compare,
    SaveBody,
    SaveFull,
    CopyHeaders,
    // Environments dialog.
    Scrim,
    Dialog,
    Scope(u16),
    ScopeNew,
    ScopeDuplicate,
    ScopeDelete,
    VarSecret(u16),
    VarRemove(u16),
    VarAdd,
    ProjectAuth,
    ProjectKeyLocation,
    DialogClose,
}

/// The color of a method's label.
pub fn method_color(p: &Painter, method: Method) -> Rgb {
    let t = p.tokens();
    match method {
        Method::Get | Method::Head => t.success,
        Method::Post => t.warning,
        Method::Put | Method::Patch => t.accent,
        Method::Delete => t.error,
        Method::Options => t.text_muted,
    }
}

/// Registers a hit region.
pub(crate) fn hit(hits: &mut Vec<HitRegion>, widget: ApiWidget, rect: Rect) {
    let cursor = match widget {
        ApiWidget::Field(_) | ApiWidget::Filter => CursorIcon::Text,
        ApiWidget::Splitter => CursorIcon::RowResize,
        ApiWidget::SplitterX => CursorIcon::ColResize,
        ApiWidget::Scrim | ApiWidget::Dialog => CursorIcon::Default,
        _ => CursorIcon::Pointer,
    };
    if rect.w > 0.0 && rect.h > 0.0 {
        hits.push(HitRegion {
            id: WidgetId::Api(widget),
            rect,
            cursor,
            // The controls that are only an icon say what they do.
            tooltip: match widget {
                ApiWidget::DialogClose => Some("Close".to_owned()),
                ApiWidget::VarRemove(_) => Some("Remove variable".to_owned()),
                ApiWidget::RowMenu(_) => Some("More".to_owned()),
                _ => None,
            },
            enabled: true,
        });
    }
}

/// A small labeled control: a selector, a chip or a text action. Returns its
/// rectangle, `h` high from `x`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pill(
    p: &mut Painter,
    hits: &mut Vec<HitRegion>,
    widget: ApiWidget,
    x: f32,
    y: f32,
    h: f32,
    label: &str,
    color: Rgb,
    fill: Option<Rgb>,
    hovered: Option<WidgetId>,
    clip: Rect,
) -> Rect {
    let pad = p.s(SPACE[3]);
    let shaped = p.styled(label, CAPTION, None);
    let rect = Rect::new(x, y, (shaped.width + pad * 2.0).ceil(), h);
    let radius = p.s(radius_sm());
    if let Some(fill) = fill {
        p.rect(rect, rgba(fill, 0.18), None, radius, clip);
    }
    if hovered == Some(WidgetId::Api(widget)) {
        let tint = p.hover_fill(1.0);
        p.rect(rect, tint, None, radius, clip);
    }
    p.emit_centered_y(&shaped, rect.x + pad, rect.y, h, rgba(color, 1.0), clip);
    hit(hits, widget, rect.intersect(clip));
    rect
}

/// Rows of the variable popup on screen.
const COMPLETION_ROWS: usize = 8;

/// The popup after `{{` (SPEC 28): `(name, scope, shown value)`.
#[derive(Debug, Clone)]
pub struct Completion {
    /// Byte offset, in the field or line, where the partial name starts.
    pub start: usize,
    pub items: Vec<(String, String, String)>,
    pub selected: usize,
}

/// What a key did to the popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKey {
    Moved,
    Accept,
    Close,
    Ignored,
}

impl Completion {
    /// The popup for the caret at `cursor` of `text`, if it follows an open
    /// `{{` with something to offer.
    pub fn at(vars: &Resolver, text: &str, cursor: usize) -> Option<Self> {
        let start = crate::api::vars::open_at(text, cursor)?;
        let items = vars.candidates(&text[start..cursor]);
        (!items.is_empty()).then_some(Self {
            start,
            items,
            selected: 0,
        })
    }

    pub fn key(&mut self, key: &Key) -> CompletionKey {
        match key {
            Key::Named(NamedKey::ArrowUp) => {
                self.selected = self.selected.saturating_sub(1);
                CompletionKey::Moved
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.selected = (self.selected + 1).min(self.items.len() - 1);
                CompletionKey::Moved
            }
            Key::Named(NamedKey::Enter | NamedKey::Tab) => CompletionKey::Accept,
            Key::Named(NamedKey::Escape) => CompletionKey::Close,
            _ => CompletionKey::Ignored,
        }
    }

    /// What accepting writes over the partial name; `after` is the text that
    /// follows the caret.
    pub fn insertion(&self, after: &str) -> String {
        let name = &self.items[self.selected.min(self.items.len() - 1)].0;
        if after.starts_with("}}") {
            name.clone()
        } else {
            format!("{name}}}}}")
        }
    }

    /// Draws the list below `anchor` (above it without room).
    pub(crate) fn draw(
        &self,
        p: &mut Painter,
        hits: &mut Vec<HitRegion>,
        anchor: Rect,
        bounds: Rect,
    ) {
        let t = *p.tokens();
        let row = p.s(metric_row_compact_h());
        let pad = p.s(SPACE[3]);
        let rows = self.items.len().min(COMPLETION_ROWS);
        let first = (self.selected + 1).saturating_sub(rows);
        let w = p.s(360.0).min(bounds.w);
        let h = rows as f32 * row + pad;
        let x = anchor.x.min(bounds.right() - w).max(bounds.x);
        let y = if anchor.bottom() + h <= bounds.bottom() {
            anchor.bottom()
        } else {
            (anchor.y - h).max(bounds.y)
        };
        let rect = Rect::new(x, y, w, h);
        let radius = p.s(radius_md());
        p.rect(
            rect,
            rgba(t.surface_elevated, 1.0),
            Some(rgba(t.border, 1.0)),
            radius,
            bounds,
        );
        for (i, (name, scope, value)) in self.items.iter().enumerate().skip(first).take(rows) {
            let item = Rect::new(x, y + pad * 0.5 + (i - first) as f32 * row, w, row);
            if i == self.selected {
                p.rect(item, rgba(t.accent_soft, 1.0), None, 0.0, rect);
            }
            let foreground = p.theme.foreground;
            let label = p.styled(name, BODY, Some(w * 0.45));
            p.emit_centered_y(&label, x + pad, item.y, row, rgba(foreground, 1.0), rect);
            let detail = p.styled(&format!("{scope}  {value}"), CAPTION, Some(w * 0.45));
            p.emit_centered_y(
                &detail,
                x + w - pad - detail.width,
                item.y,
                row,
                rgba(t.text_muted, 1.0),
                rect,
            );
            hit(hits, ApiWidget::Complete(i as u16), item);
        }
    }
}
