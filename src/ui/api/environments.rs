//! The environments dialog (SPEC 28): environments and their variables, and
//! the project tab with its variables, auth and proxy. It edits a copy of the
//! project; the app saves it when it changes.

use crate::api::model::{
    ApiProject, Auth, Environment, KeyLocation, ProxyConfig, Variable, new_id,
};
use crate::api::secrets::{auth_account, proxy_account};
use crate::api::vars::{PROJECT_SCOPE, env_scope, variable_account};
use crate::ui::design::{
    BODY, CAPTION, HEADING, ICON_SM, SCRIM_ALPHA, SPACE, metric_control_h, radius_lg, radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::controls::{EditOutcome, LineEdit};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, Painter};

use super::{ApiWidget, Field, hit, pill};

/// What the dialog asks of the app.
#[derive(Debug, Clone, PartialEq)]
pub enum DialogAction {
    /// The project changed.
    Edited,
    /// A secret was typed: `(keyring account, value)`.
    SetSecret(String, String),
    /// Secrets nothing refers to any more.
    DeleteSecrets(Vec<String>),
    ProjectAuthMenu,
    Close,
}

#[derive(Debug)]
pub struct EnvDialog {
    pub project: ApiProject,
    /// `environments.len()` is the «Project» tab.
    pub selected: usize,
    pub focus: Option<Field>,
    pub edit: Option<LineEdit>,
    pub first: usize,
    pub rect: Rect,
}

impl EnvDialog {
    pub fn new(project: ApiProject, active: Option<&str>) -> Self {
        let selected = active
            .and_then(|id| project.environments.iter().position(|e| e.id == id))
            .unwrap_or(0);
        Self {
            project,
            selected,
            focus: None,
            edit: None,
            first: 0,
            rect: Rect::default(),
        }
    }

    pub fn on_project(&self) -> bool {
        self.selected >= self.project.environments.len()
    }

    fn scope(&self) -> String {
        self.project
            .environments
            .get(self.selected)
            .map_or_else(|| PROJECT_SCOPE.to_owned(), |e| env_scope(&e.id))
    }

    fn variables(&self) -> &[Variable] {
        self.project
            .environments
            .get(self.selected)
            .map_or(&self.project.variables, |e| &e.variables)
    }

    fn variables_mut(&mut self) -> &mut Vec<Variable> {
        match self.project.environments.get_mut(self.selected) {
            Some(e) => &mut e.variables,
            None => &mut self.project.variables,
        }
    }

    pub fn field_text(&self, field: Field) -> String {
        let var = |i: u16| self.variables().get(usize::from(i));
        let proxy = self.project.proxy.as_ref();
        match field {
            Field::ScopeName => self
                .project
                .environments
                .get(self.selected)
                .map(|e| e.name.clone())
                .unwrap_or_default(),
            Field::VarName(i) => var(i).map(|v| v.name.clone()).unwrap_or_default(),
            Field::VarValue(i) => var(i).and_then(|v| v.value.clone()).unwrap_or_default(),
            Field::AuthUser => match &self.project.auth {
                Auth::Basic { username } => username.clone(),
                _ => String::new(),
            },
            Field::AuthKeyName => match &self.project.auth {
                Auth::ApiKey { name, .. } => name.clone(),
                _ => String::new(),
            },
            Field::ProxyUrl => proxy.map(|p| p.url.clone()).unwrap_or_default(),
            Field::ProxyUser => proxy.and_then(|p| p.username.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// Whether what is typed in `field` goes to the keyring.
    fn is_secret(&self, field: Field) -> bool {
        match field {
            Field::VarValue(i) => self
                .variables()
                .get(usize::from(i))
                .is_some_and(|v| v.secret),
            Field::AuthSecret | Field::ProxyPassword => true,
            _ => false,
        }
    }

    fn set_field(&mut self, field: Field, text: &str) -> Vec<DialogAction> {
        match field {
            Field::ScopeName => {
                if let Some(e) = self.project.environments.get_mut(self.selected) {
                    e.name = text.to_owned();
                }
            }
            Field::VarName(i) => {
                let scope = self.scope();
                let id = self.project.id.clone();
                if let Some(v) = self.variables_mut().get_mut(usize::from(i)) {
                    let old = std::mem::replace(&mut v.name, text.trim().to_owned());
                    // The secret stays with the old name: ask for it again.
                    if v.secret && old != v.name {
                        return vec![
                            DialogAction::DeleteSecrets(vec![variable_account(&id, &scope, &old)]),
                            DialogAction::Edited,
                        ];
                    }
                }
            }
            Field::VarValue(i) => {
                if let Some(v) = self.variables_mut().get_mut(usize::from(i)) {
                    v.value = Some(text.to_owned());
                }
            }
            Field::AuthUser => {
                if let Auth::Basic { username } = &mut self.project.auth {
                    *username = text.to_owned();
                }
            }
            Field::AuthKeyName => {
                if let Auth::ApiKey { name, .. } = &mut self.project.auth {
                    *name = text.to_owned();
                }
            }
            Field::ProxyUrl | Field::ProxyUser => {
                let proxy = self.project.proxy.get_or_insert_with(ProxyConfig::default);
                if field == Field::ProxyUrl {
                    proxy.url = text.trim().to_owned();
                } else {
                    proxy.username = (!text.is_empty()).then(|| text.to_owned());
                }
                if proxy.url.is_empty() && proxy.username.is_none() {
                    self.project.proxy = None;
                }
            }
            _ => return Vec::new(),
        }
        vec![DialogAction::Edited]
    }

    /// The account a secret typed in `field` is stored at.
    fn account(&self, field: Field) -> Option<String> {
        let id = &self.project.id;
        match field {
            Field::VarValue(i) => {
                let v = self.variables().get(usize::from(i))?;
                (v.secret && !v.name.is_empty())
                    .then(|| variable_account(id, &self.scope(), &v.name))
            }
            Field::AuthSecret => Some(auth_account(id, id, self.project.auth.secret_field()?)),
            Field::ProxyPassword => Some(proxy_account(id)),
            _ => None,
        }
    }

    pub fn blur(&mut self) -> Vec<DialogAction> {
        let edit = self.edit.take();
        let Some(field) = self.focus.take() else {
            return Vec::new();
        };
        match (edit, self.is_secret(field), self.account(field)) {
            (Some(edit), true, Some(account)) if !edit.text.is_empty() => {
                vec![DialogAction::SetSecret(account, edit.text)]
            }
            _ => Vec::new(),
        }
    }

    pub fn begin(&mut self, field: Field) -> Vec<DialogAction> {
        let out = self.blur();
        let text = if self.is_secret(field) {
            String::new()
        } else {
            self.field_text(field)
        };
        let mut edit = LineEdit::new(text);
        edit.all_selected = false;
        self.edit = Some(edit);
        self.focus = Some(field);
        out
    }

    pub fn key(
        &mut self,
        key: &winit::keyboard::Key,
        text: Option<&str>,
        mods: crate::input::Mods,
    ) -> Vec<DialogAction> {
        use winit::keyboard::{Key, NamedKey};
        let Some(field) = self.focus else {
            return if matches!(key, Key::Named(NamedKey::Escape)) {
                vec![DialogAction::Close]
            } else {
                Vec::new()
            };
        };
        if matches!(key, Key::Named(NamedKey::Tab))
            && let Field::VarName(i) = field
        {
            return self.begin(Field::VarValue(i));
        }
        let Some(edit) = self.edit.as_mut() else {
            return Vec::new();
        };
        match edit.handle_key(key, text, mods) {
            EditOutcome::Changed => self.typed(field),
            EditOutcome::Submit | EditOutcome::Cancel => self.blur(),
            EditOutcome::Moved | EditOutcome::Ignored => Vec::new(),
        }
    }

    fn typed(&mut self, field: Field) -> Vec<DialogAction> {
        if self.is_secret(field) {
            return Vec::new();
        }
        let Some(text) = self.edit.as_ref().map(|e| e.text.clone()) else {
            return Vec::new();
        };
        self.set_field(field, &text)
    }

    pub fn paste(&mut self, pasted: &str) -> Vec<DialogAction> {
        let (Some(field), Some(edit)) = (self.focus, self.edit.as_mut()) else {
            return Vec::new();
        };
        edit.insert_str(pasted.trim_end_matches(['\r', '\n']));
        self.typed(field)
    }

    pub fn click(&mut self, widget: ApiWidget) -> Vec<DialogAction> {
        if let ApiWidget::Field(field) = widget {
            if self.focus == Some(field) {
                return Vec::new();
            }
            return self.begin(field);
        }
        let mut out = self.blur();
        let id = self.project.id.clone();
        match widget {
            ApiWidget::Scope(i) => {
                self.selected = usize::from(i).min(self.project.environments.len());
                self.first = 0;
            }
            ApiWidget::ScopeNew => {
                self.project.environments.push(Environment {
                    id: new_id("env"),
                    name: "new environment".to_owned(),
                    variables: Vec::new(),
                });
                self.selected = self.project.environments.len() - 1;
                out.extend(self.begin(Field::ScopeName));
                if let Some(edit) = &mut self.edit {
                    edit.all_selected = true;
                }
                out.push(DialogAction::Edited);
            }
            ApiWidget::ScopeDuplicate => {
                if let Some(env) = self.project.environments.get(self.selected) {
                    let mut copy = env.clone();
                    copy.id = new_id("env");
                    copy.name = format!("{} copy", copy.name);
                    self.project.environments.insert(self.selected + 1, copy);
                    self.selected += 1;
                    out.push(DialogAction::Edited);
                }
            }
            ApiWidget::ScopeDelete => {
                if self.selected < self.project.environments.len() {
                    let env = self.project.environments.remove(self.selected);
                    let accounts = env
                        .variables
                        .iter()
                        .filter(|v| v.secret)
                        .map(|v| variable_account(&id, &env_scope(&env.id), &v.name))
                        .collect();
                    self.selected = self.selected.saturating_sub(1);
                    out.push(DialogAction::DeleteSecrets(accounts));
                    out.push(DialogAction::Edited);
                }
            }
            ApiWidget::VarAdd => {
                self.variables_mut().push(Variable::default());
                let last = self.variables().len() as u16 - 1;
                out.extend(self.begin(Field::VarName(last)));
                out.push(DialogAction::Edited);
            }
            ApiWidget::VarRemove(i) => {
                let i = usize::from(i);
                if i < self.variables().len() {
                    let scope = self.scope();
                    let v = self.variables_mut().remove(i);
                    if v.secret {
                        out.push(DialogAction::DeleteSecrets(vec![variable_account(
                            &id, &scope, &v.name,
                        )]));
                    }
                    out.push(DialogAction::Edited);
                }
            }
            ApiWidget::VarSecret(i) => {
                let scope = self.scope();
                if let Some(v) = self.variables_mut().get_mut(usize::from(i)) {
                    v.secret = !v.secret;
                    if v.secret {
                        // The value leaves the file for the keyring.
                        if let Some(value) = v.value.take().filter(|v| !v.is_empty()) {
                            out.push(DialogAction::SetSecret(
                                variable_account(&id, &scope, &v.name),
                                value,
                            ));
                        }
                    } else {
                        out.push(DialogAction::DeleteSecrets(vec![variable_account(
                            &id, &scope, &v.name,
                        )]));
                    }
                    out.push(DialogAction::Edited);
                }
            }
            ApiWidget::ProjectAuth => out.push(DialogAction::ProjectAuthMenu),
            ApiWidget::ProjectKeyLocation => {
                if let Auth::ApiKey { location, .. } = &mut self.project.auth {
                    *location = match location {
                        KeyLocation::Header => KeyLocation::Query,
                        KeyLocation::Query => KeyLocation::Header,
                    };
                    out.push(DialogAction::Edited);
                }
            }
            ApiWidget::DialogClose | ApiWidget::Scrim => out.push(DialogAction::Close),
            _ => {}
        }
        out
    }

    pub fn wheel(&mut self, rows: i32) {
        let max = self.variables().len().saturating_sub(1);
        self.first = (self.first as i64 + i64::from(rows)).clamp(0, max as i64) as usize;
    }
}

/// Draws the dialog centered in `viewport` over a scrim.
pub fn draw(
    p: &mut Painter,
    dialog: &mut EnvDialog,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    viewport: Rect,
) {
    let t = *p.tokens();
    let foreground = p.theme.foreground;
    p.rect(viewport, [0.0, 0.0, 0.0, SCRIM_ALPHA], None, 0.0, viewport);
    hit(hits, ApiWidget::Scrim, viewport);
    let w = p.s(720.0).min(viewport.w - p.s(SPACE[5]) * 2.0);
    let h = p.s(460.0).min(viewport.h - p.s(SPACE[5]) * 2.0);
    let rect = Rect::new(
        viewport.x + ((viewport.w - w) * 0.5).floor(),
        viewport.y + ((viewport.h - h) * 0.5).floor(),
        w.max(0.0),
        h.max(0.0),
    );
    dialog.rect = rect;
    let radius = p.s(radius_lg());
    p.rect(
        rect,
        rgba(t.surface_elevated, 1.0),
        Some(rgba(t.border, 1.0)),
        radius,
        viewport,
    );
    hit(hits, ApiWidget::Dialog, rect);
    let pad = p.s(SPACE[5]);
    let gap = p.s(SPACE[2]);
    let row = p.s(metric_control_h());
    let inner = Rect::new(
        rect.x + pad,
        rect.y + pad,
        rect.w - pad * 2.0,
        rect.h - pad * 2.0,
    );
    let title = p.styled("Environments", HEADING, None);
    p.emit(&title, inner.x, inner.y, rgba(foreground, 1.0), inner);
    let close = Rect::new(inner.right() - row, inner.y, row, row);
    let icon = p.s(ICON_SM);
    p.icon(Icon::Close, close, icon, rgba(t.text_muted, 1.0), inner);
    hit(hits, ApiWidget::DialogClose, close);
    let top = inner.y + row + gap * 2.0;

    // Left: the environments and the project.
    let side = Rect::new(
        inner.x,
        top,
        p.s(180.0).min(inner.w * 0.35),
        inner.bottom() - top,
    );
    let names: Vec<String> = dialog
        .project
        .environments
        .iter()
        .map(|e| e.name.clone())
        .chain(["Project".to_owned()])
        .collect();
    let mut y = side.y;
    for (i, name) in names.iter().enumerate() {
        if y + row * 2.0 > side.bottom() {
            break;
        }
        let item = Rect::new(side.x, y, side.w, row);
        let widget = ApiWidget::Scope(i as u16);
        if i == dialog.selected {
            p.rect(item, rgba(t.accent_soft, 1.0), None, p.s(radius_md()), side);
        } else if ui.hovered == Some(WidgetId::Api(widget)) {
            let tint = p.hover_fill(1.0);
            p.rect(item, tint, None, p.s(radius_md()), side);
        }
        let shaped = p.styled(name, BODY, Some(side.w - gap * 2.0));
        p.emit_centered_y(&shaped, item.x + gap, y, row, rgba(foreground, 1.0), side);
        hit(hits, widget, item);
        y += row;
    }
    let mut x = side.x;
    let by = side.bottom() - row;
    for (widget, label) in [
        (ApiWidget::ScopeNew, "New"),
        (ApiWidget::ScopeDuplicate, "Duplicate"),
        (ApiWidget::ScopeDelete, "Delete"),
    ] {
        if dialog.on_project() && widget != ApiWidget::ScopeNew {
            continue;
        }
        let r = pill(
            p,
            hits,
            widget,
            x,
            by,
            row,
            label,
            t.text_muted,
            None,
            ui.hovered,
            side,
        );
        x = r.right() + gap;
    }

    // Right: the selected scope.
    let main = Rect::new(
        side.right() + pad,
        top,
        inner.right() - side.right() - pad,
        inner.bottom() - top,
    );
    let mut y = main.y;
    let field = |p: &mut Painter,
                 hits: &mut Vec<HitRegion>,
                 dialog: &EnvDialog,
                 which: Field,
                 r: Rect,
                 placeholder: &str| {
        let editing = dialog.focus == Some(which);
        let secret = dialog.is_secret(which);
        let mut text = if secret {
            String::new()
        } else {
            dialog.field_text(which)
        };
        let dots;
        let mut edit = None;
        if editing && let Some(e) = &dialog.edit {
            let mut view = e.view();
            if secret {
                dots = "*".repeat(view.text.chars().count());
                view.cursor = view.text[..view.cursor.min(view.text.len())]
                    .chars()
                    .count();
                view.text = &dots;
            }
            text = view.text.to_owned();
            edit = Some(view);
        }
        widgets::field_box(p, r, editing, false, main);
        widgets::field_text(p, r, &text, edit, placeholder, UiFont::Mono, main);
        hit(hits, ApiWidget::Field(which), r.intersect(main));
    };
    let label = |p: &mut Painter, text: &str, x: f32, y: f32| {
        let shaped = p.styled(text, CAPTION, None);
        p.emit_centered_y(&shaped, x, y, row, rgba(t.text_muted, 1.0), main);
    };

    if dialog.on_project() {
        let kind = match dialog.project.auth {
            Auth::Bearer => "Bearer token",
            Auth::Basic { .. } => "Basic",
            Auth::ApiKey { .. } => "API key",
            _ => "No auth",
        };
        label(p, "Auth", main.x, y);
        let x = main.x + p.s(72.0);
        let chosen = pill(
            p,
            hits,
            ApiWidget::ProjectAuth,
            x,
            y,
            row,
            &format!("{kind} ▾"),
            foreground,
            Some(t.text_muted),
            ui.hovered,
            main,
        );
        y += row + gap;
        let width = (main.right() - x).max(0.0);
        let half = ((width - gap) * 0.5).floor();
        match &dialog.project.auth {
            Auth::Bearer => {
                let r = Rect::new(x, y, width, row);
                field(
                    p,
                    hits,
                    dialog,
                    Field::AuthSecret,
                    r,
                    "token (stored in the keyring)",
                );
                y += row + gap;
            }
            Auth::Basic { .. } => {
                let r = Rect::new(x, y, half, row);
                field(p, hits, dialog, Field::AuthUser, r, "username");
                let r = Rect::new(r.right() + gap, y, half, row);
                field(p, hits, dialog, Field::AuthSecret, r, "password (keyring)");
                y += row + gap;
            }
            Auth::ApiKey { location, .. } => {
                let text = match location {
                    KeyLocation::Header => "In header",
                    KeyLocation::Query => "In query",
                };
                pill(
                    p,
                    hits,
                    ApiWidget::ProjectKeyLocation,
                    chosen.right() + gap,
                    y - row - gap,
                    row,
                    text,
                    t.text_muted,
                    Some(t.text_muted),
                    ui.hovered,
                    main,
                );
                let r = Rect::new(x, y, half, row);
                field(p, hits, dialog, Field::AuthKeyName, r, "name");
                let r = Rect::new(r.right() + gap, y, half, row);
                field(p, hits, dialog, Field::AuthSecret, r, "value (keyring)");
                y += row + gap;
            }
            _ => {}
        }
        label(p, "Proxy", main.x, y);
        let r = Rect::new(x, y, width, row);
        field(
            p,
            hits,
            dialog,
            Field::ProxyUrl,
            r,
            "http://host:port (empty: environment)",
        );
        y += row + gap;
        if dialog.project.proxy.is_some() {
            let r = Rect::new(x, y, half, row);
            field(p, hits, dialog, Field::ProxyUser, r, "proxy user");
            let r = Rect::new(r.right() + gap, y, half, row);
            field(
                p,
                hits,
                dialog,
                Field::ProxyPassword,
                r,
                "password (keyring)",
            );
            y += row + gap;
        }
        label(p, "Project variables", main.x, y);
        y += row;
    } else {
        label(p, "Name", main.x, y);
        let x = main.x + p.s(72.0);
        let r = Rect::new(x, y, (main.right() - x).max(0.0), row);
        field(p, hits, dialog, Field::ScopeName, r, "name");
        y += row + gap;
    }

    let count = dialog.variables().len();
    let first = dialog.first.min(count);
    let secret_w = p.s(72.0);
    for i in first..count {
        if y + row * 2.0 + gap > main.bottom() {
            break;
        }
        let index = i as u16;
        let secret = dialog.variables()[i].secret;
        let free = (main.w - secret_w - row - gap * 3.0).max(0.0);
        let name = Rect::new(main.x, y, (free * 0.4).floor(), row);
        field(p, hits, dialog, Field::VarName(index), name, "name");
        let value = Rect::new(name.right() + gap, y, free - name.w, row);
        let placeholder = if secret {
            "type to replace the keyring value"
        } else {
            "value"
        };
        field(p, hits, dialog, Field::VarValue(index), value, placeholder);
        let text = if secret { "✓ secret" } else { "secret" };
        pill(
            p,
            hits,
            ApiWidget::VarSecret(index),
            value.right() + gap,
            y,
            row,
            text,
            if secret { t.accent } else { t.text_muted },
            secret.then_some(t.accent),
            ui.hovered,
            main,
        );
        let remove = Rect::new(main.right() - row, y, row, row);
        p.icon(Icon::Close, remove, icon, rgba(t.text_muted, 1.0), main);
        hit(hits, ApiWidget::VarRemove(index), remove);
        y += row + gap;
    }
    if y + row <= main.bottom() {
        pill(
            p,
            hits,
            ApiWidget::VarAdd,
            main.x,
            y,
            row,
            "+ Add variable",
            t.text_muted,
            Some(t.text_muted),
            ui.hovered,
            main,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marking_secret_moves_the_value_out_of_the_project() {
        let mut d = EnvDialog::new(ApiProject::new("x"), None);
        d.click(ApiWidget::ScopeNew);
        d.blur();
        d.click(ApiWidget::VarAdd);
        d.paste("token");
        d.begin(Field::VarValue(0));
        d.paste("s3cret");
        let out = d.click(ApiWidget::VarSecret(0));
        assert!(
            out.iter()
                .any(|a| matches!(a, DialogAction::SetSecret(_, v) if v == "s3cret"))
        );
        assert!(
            !serde_json::to_string(&d.project)
                .expect("json")
                .contains("s3cret")
        );
        d.begin(Field::VarValue(0));
        d.paste("other");
        let out = d.blur();
        assert!(matches!(&out[..], [DialogAction::SetSecret(_, v)] if v == "other"));
    }
}
