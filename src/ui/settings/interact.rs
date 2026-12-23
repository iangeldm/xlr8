//! Input on the settings screen (SPEC 10): clicks, slider drags and keys
//! turn into local state changes and [`SettingsAction`]s for `App`. No
//! drawing and no I/O here, so it is tested without a GPU.

use serde_json::Value;
use winit::keyboard::{Key, NamedKey};

use crate::ai::models::batch_notice;
use crate::bindings::Action;
use crate::config::patch::{self, ConfigPatch, parse_path};
use crate::input::Mods;
use crate::input::reach::Reach;
use crate::ui::layout::Rect;
use crate::ui::state::WidgetId;

use super::ai_page;
use super::controls::{
    self, ControlPart, DropdownState, EditOutcome, LineEdit, format_number, number_value,
    parse_number, slider_value, step_float, step_int, text_value,
};
use super::customize;
use super::fields::{FIELDS, FieldKind, SettingsPage};
use super::font_picker;
use super::json_page;
use super::keybindings;
use super::profiles;
use super::theme_editor;
use super::themes;
use super::transfer;
use super::{
    ConfirmTarget, Outcome, PageContext, SettingsAction, SettingsButton, SettingsState, SliderDrag,
};

/// Value at a dotted `path` of a JSON tree (`Null` when missing).
pub fn value_at<'v>(root: &'v Value, path: &str) -> &'v Value {
    path.split('.')
        .try_fold(root, |node, key| node.as_object()?.get(key))
        .unwrap_or(&Value::Null)
}

/// Whether the effective value of `path` differs from its default.
pub fn is_modified(values: &Value, path: &str) -> bool {
    let current = value_at(values, path);
    match patch::default_at(&parse_path(path)) {
        Some(default) => default != current,
        None => !current.is_null(),
    }
}

/// Display label of a `Choice` option: `block` → `Block`,
/// `side_by_side` → `Side by side`.
pub fn choice_label(raw: &str) -> String {
    let mut chars = raw.chars();
    match chars.next() {
        Some(first) => first
            .to_uppercase()
            .chain(chars.map(|c| if c == '_' { ' ' } else { c }))
            .collect(),
        None => String::new(),
    }
}

/// Label of the platform-default entry of `default_profile`.
pub const PLATFORM_DEFAULT: &str = "Platform default";

/// Options (labels and JSON values) of a dropdown field.
pub fn dropdown_options(kind: FieldKind, ctx: &PageContext) -> Vec<(String, Value)> {
    match kind {
        FieldKind::Choice(options) => options
            .iter()
            .map(|o| (choice_label(o), Value::String((*o).to_owned())))
            .collect(),
        FieldKind::Theme => ctx
            .theme_names
            .iter()
            .map(|n| (n.clone(), Value::String(n.clone())))
            .collect(),
        FieldKind::Editor => std::iter::once(("Auto".to_owned(), Value::from("auto")))
            .chain(
                ctx.editors
                    .iter()
                    .map(|e| (e.name.clone(), Value::String(e.id.clone()))),
            )
            .chain(std::iter::once((
                "Custom".to_owned(),
                Value::from("custom"),
            )))
            .collect(),
        FieldKind::Profile => std::iter::once((PLATFORM_DEFAULT.to_owned(), Value::Null))
            .chain(
                ctx.profile_names
                    .iter()
                    .map(|n| (n.clone(), Value::String(n.clone()))),
            )
            .collect(),
        _ => Vec::new(),
    }
}

/// Label shown in a closed dropdown for `value`.
pub fn dropdown_label(kind: FieldKind, value: &Value) -> String {
    match (kind, value) {
        (FieldKind::Profile, Value::Null) => PLATFORM_DEFAULT.to_owned(),
        (FieldKind::Choice(_), Value::String(s)) => choice_label(s),
        (FieldKind::Editor, Value::String(id)) => crate::files::editors::display_name(id),
        (_, Value::String(s)) => s.clone(),
        (_, other) => format_number(other),
    }
}

/// Sets `path` in the local copy of the effective config.
fn set_local(root: &mut Value, path: &[String], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut node = root;
    for key in parents {
        let Some(map) = node.as_object_mut() else {
            return;
        };
        let child = map
            .entry(key.clone())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        node = child;
    }
    if let Some(map) = node.as_object_mut() {
        map.insert(last.clone(), value);
    }
}

/// Whether a control belongs to the SQL page (never, without the feature).
fn sql_owns(id: u16) -> bool {
    #[cfg(feature = "sql")]
    return super::sql::owns(id);
    #[cfg(not(feature = "sql"))]
    {
        let _ = id;
        false
    }
}

impl SettingsState {
    /// Patches the local values (so the control shows its new state at
    /// once) and queues the patch for `settings-worker`.
    pub(super) fn emit_patch(&mut self, patch: ConfigPatch, out: &mut Outcome) {
        match &patch {
            ConfigPatch::Set { path, value } => set_local(&mut self.values, path, value.clone()),
            ConfigPatch::Remove { path } => {
                if let Some(default) = patch::default_at(path) {
                    set_local(&mut self.values, path, default.clone());
                } else if path.first().is_some_and(|k| k == "appearance") {
                    // An unset color has no default value to show.
                    set_local(&mut self.values, path, Value::Null);
                }
            }
            ConfigPatch::SetProfiles(items) => {
                set_local(
                    &mut self.values,
                    &["profiles".to_owned()],
                    Value::Array(items.clone()),
                );
            }
            ConfigPatch::ResetAll => {}
        }
        out.actions.push(SettingsAction::Patch(patch));
        out.redraw = true;
    }

    /// An option of the dropdown owned by `owner` was picked.
    fn pick_option(&mut self, owner: u16, value: Value, ctx: &PageContext, out: &mut Outcome) {
        if owner == theme_editor::VARIANT {
            theme_editor::pick(self, value, out);
        } else if super::ssh::owns(owner) {
            super::ssh::pick(self, owner, &value, out);
        } else if sql_owns(owner) {
            #[cfg(feature = "sql")]
            super::sql::pick(self, owner, &value, out);
        } else if profiles::owns(owner) {
            profiles::pick(self, owner, value, ctx, out);
        } else {
            self.emit_field(owner as usize, value, out);
        }
    }

    fn emit_field(&mut self, field: usize, value: Value, out: &mut Outcome) {
        let patch = ConfigPatch::for_value(parse_path(FIELDS[field].path), value);
        self.emit_patch(patch, out);
    }

    /// Commits the text field being edited. An unparsable number keeps the
    /// edit open in error and returns `false`.
    pub fn commit_edit(&mut self, out: &mut Outcome, ctx: &PageContext) -> bool {
        let Some((id, edit)) = self.edit.take() else {
            return true;
        };
        if let WidgetId::SettingsField(i) = id
            && theme_editor::owns(i)
        {
            let ok = theme_editor::commit(self, i, edit, ctx, out);
            if ok {
                self.edit_error = false;
            }
            return ok;
        }
        if let WidgetId::SettingsField(i) = id
            && customize::owns(i)
        {
            let ok = customize::commit(self, i, edit, out);
            if ok {
                self.edit_error = false;
            }
            return ok;
        }
        if let WidgetId::ThemeCardAction(i, themes::ThemeAction::Rename) = id {
            let ok = themes::commit_rename(self, i, edit, out);
            if ok {
                self.edit_error = false;
            }
            return ok;
        }
        if id == WidgetId::SettingsField(super::remote::NAME_FIELD) {
            super::remote::commit_name(self, edit, out);
            return true;
        }
        if id == WidgetId::SettingsField(keybindings::FILTER) {
            self.kb_filter = edit.text;
            out.redraw = true;
            return true;
        }
        // The API key stays a draft until Save (never in the config).
        // `Enter` or leaving the field saves the key, as «Save» does.
        if id == WidgetId::SettingsField(ai_page::KEY_FIELD) {
            self.ai.key_draft.clear();
            if !edit.text.trim().is_empty() {
                self.ai.key_status = None;
                out.actions.push(SettingsAction::SaveApiKey(edit.text));
            }
            out.redraw = true;
            return true;
        }
        #[cfg(feature = "sql")]
        if let WidgetId::SettingsField(i) = id
            && super::sql::owns(i)
        {
            let ok = super::sql::commit(self, i, edit, out);
            if ok {
                self.edit_error = false;
            }
            return ok;
        }
        if let WidgetId::SettingsField(i) = id
            && super::ssh::owns(i)
        {
            let ok = super::ssh::commit(self, i, edit, out);
            if ok {
                self.edit_error = false;
            }
            return ok;
        }
        if let WidgetId::SettingsField(i) | WidgetId::SettingsPart(i, _) = id
            && profiles::owns(i)
        {
            let ok = profiles::commit(self, id, edit, ctx, out);
            if ok {
                self.edit_error = false;
            }
            return ok;
        }
        let WidgetId::SettingsField(i) = id else {
            return true;
        };
        let Some(field) = FIELDS.get(i as usize) else {
            return true;
        };
        let value = match field.kind {
            FieldKind::Int { .. } | FieldKind::Float { .. } | FieldKind::OptFloat { .. } => {
                match parse_number(field.kind, &edit.text) {
                    Some(v) => v,
                    None => {
                        self.edit = Some((id, edit));
                        self.edit_error = true;
                        out.redraw = true;
                        return false;
                    }
                }
            }
            FieldKind::Text => text_value(&edit.text, false),
            FieldKind::OptText | FieldKind::FontFamily => text_value(&edit.text, true),
            _ => return true,
        };
        self.edit_error = false;
        out.redraw = true;
        if value != *value_at(&self.values, field.path) {
            self.emit_field(i as usize, value, out);
        }
        true
    }

    /// Left press on `hit` without `y` or Shift (tests).
    #[cfg(test)]
    pub fn press(&mut self, hit: Option<(WidgetId, Rect)>, x: f32, ctx: &PageContext) -> Outcome {
        self.press_at(hit, x, 0.0, false, ctx)
    }

    /// Left press on `hit` (the topmost enabled hit region and its rect),
    /// with the pointer's `y` and Shift (text selection).
    pub fn press_at(
        &mut self,
        hit: Option<(WidgetId, Rect)>,
        x: f32,
        y: f32,
        shift: bool,
        ctx: &PageContext,
    ) -> Outcome {
        let mut out = Outcome::default();
        let id = hit.map(|(id, _)| id);

        // An open model picker (SPEC 17) takes the click the same way.
        if let Some(picker) = self.ai.picker.take() {
            match id {
                Some(WidgetId::SettingsPart(owner, ControlPart::Option(i)))
                    if owner == picker.field =>
                {
                    let models = self.ai_models();
                    let rows = picker.rows(&models);
                    if let Some(model) = rows
                        .get(i as usize)
                        .and_then(|r| ai_page::row_id(r, &models))
                    {
                        self.emit_field(owner as usize, Value::String(model), &mut out);
                    }
                }
                Some(WidgetId::SettingsPart(owner, ControlPart::Filter))
                    if owner == picker.field =>
                {
                    self.ai.picker = Some(picker);
                }
                _ => {}
            }
            out.redraw = true;
            return out;
        }

        // An open font picker takes the click: pick a family, keep the
        // filter, or close.
        if let Some(picker) = self.font_picker.take() {
            match id {
                Some(WidgetId::SettingsPart(owner, ControlPart::Option(i)))
                    if owner == picker.field =>
                {
                    let families = self.fonts.clone().unwrap_or_default();
                    let option = picker.options(&families).into_iter().nth(i as usize);
                    if let Some(option) = option {
                        self.emit_field(
                            owner as usize,
                            font_picker::option_value(option.as_deref()),
                            &mut out,
                        );
                    }
                }
                Some(WidgetId::SettingsPart(owner, ControlPart::Filter))
                    if owner == picker.field =>
                {
                    self.font_picker = Some(picker);
                }
                _ => {}
            }
            out.redraw = true;
            return out;
        }

        // An open dropdown takes the click: pick an option or close.
        if let Some((dropdown, values)) = self.dropdown.take() {
            if let Some(WidgetId::SettingsPart(owner, ControlPart::Option(i))) = id
                && owner == dropdown.owner
                && let Some(value) = values.get(i as usize).cloned()
            {
                self.pick_option(owner, value, ctx, &mut out);
            }
            out.redraw = true;
            return out;
        }

        // Clicking elsewhere commits the edit in progress (or drops it if
        // it does not parse).
        if let Some((edit_id, _)) = &self.edit
            && id != Some(*edit_id)
            && !self.commit_edit(&mut out, ctx)
        {
            self.edit = None;
            self.edit_error = false;
        }

        if let Some(target) = self.confirm
            && id != Some(target.widget())
        {
            self.confirm = None;
            out.redraw = true;
        }
        if id != Some(WidgetId::SettingsSearch) && self.focus.take().is_some() {
            out.redraw = true;
        }
        // Capture and conflicts end on any click outside their buttons.
        if !matches!(id, Some(WidgetId::SettingsButton(SettingsButton::Key(..))))
            && (self.capture.take().is_some() || self.kb_conflict.take().is_some())
        {
            self.kb_notice = None;
            out.redraw = true;
        }

        let Some((id, rect)) = hit else {
            return out;
        };
        match id {
            WidgetId::SettingsPage(page) => {
                self.search.clear();
                self.go_to(page);
                out.redraw = true;
            }
            WidgetId::JsonEditor => {
                if let Some(json) = &mut self.json {
                    json.pointer(x, y, false, shift);
                    json.dragging = true;
                    out.redraw = true;
                }
            }
            WidgetId::JsonDiagnostic(i) => {
                if let Some(json) = &mut self.json
                    && let Some(line) = json.diagnostics.get(i).map(|d| d.line)
                {
                    json.go_to_line(line);
                    out.redraw = true;
                }
            }
            WidgetId::SettingsButton(
                button @ (SettingsButton::JsonSave
                | SettingsButton::JsonDiscard
                | SettingsButton::JsonCancel
                | SettingsButton::JsonReload
                | SettingsButton::JsonKeepMine),
            ) => self.json_button(button, std::time::Instant::now(), &mut out),
            WidgetId::SettingsSearch => {
                self.focus = Some(WidgetId::SettingsSearch);
                self.focus_visible = false;
                out.redraw = true;
            }
            WidgetId::ProfileRow(row) => {
                let user = profiles::config_profiles(&self.values);
                if let Some(r) = profiles::rows(&ctx.detected_profiles, &user).get(row) {
                    self.profile_sel = Some(r.name.clone());
                    self.edit = None;
                    out.redraw = true;
                }
            }
            WidgetId::SettingsButton(
                button @ (SettingsButton::NewProfile | SettingsButton::Profile(..)),
            ) => profiles::press_button(self, button, ctx, &mut out),
            WidgetId::ThemeCard(i) => themes::apply(self, i, &mut out),
            WidgetId::CodeThemeCard(i) => themes::apply_code_theme(self, i, &mut out),
            WidgetId::ThemeCardAction(i, action) => {
                themes::press_action(self, i, action, ctx, &mut out);
            }
            WidgetId::SettingsButton(SettingsButton::Key(action, op)) => {
                keybindings::press_button(self, action, op, &mut out);
            }
            WidgetId::SettingsButton(
                button @ (SettingsButton::ExportSettings
                | SettingsButton::ImportSettings
                | SettingsButton::ConfirmImport
                | SettingsButton::CancelImport
                | SettingsButton::ImportTheme
                | SettingsButton::OpenConfigFolder
                | SettingsButton::ResetAll),
            ) => transfer::press_button(self, button, &mut out),
            WidgetId::SettingsButton(SettingsButton::Remote(button)) => {
                super::remote::press_button(self, button, &mut out);
            }
            WidgetId::SettingsButton(SettingsButton::Ssh(op)) => {
                super::ssh::press_button(self, op, &mut out);
            }
            #[cfg(feature = "sql")]
            WidgetId::SettingsButton(SettingsButton::Sql(op)) => {
                super::sql::press_button(self, op, &mut out);
            }
            WidgetId::SettingsButton(button) => self.press_button(button, &mut out),
            WidgetId::SettingsField(i) if super::ssh::owns(i) => {
                super::ssh::press(self, i, rect, &mut out);
            }
            #[cfg(feature = "sql")]
            WidgetId::SettingsField(i) if super::sql::owns(i) => {
                super::sql::press(self, i, rect, &mut out);
            }
            WidgetId::SettingsField(i) if ai_page::owns(i) => {
                let draft = self.ai.key_draft.clone();
                self.start_edit(WidgetId::SettingsField(i), draft, &mut out);
            }
            WidgetId::SettingsField(i) if transfer::owns(i) => transfer::press(self, i, &mut out),
            WidgetId::SettingsField(i) if keybindings::owns(i) => {
                keybindings::press(self, i, &mut out);
            }
            WidgetId::SettingsField(i) if customize::owns(i) => {
                customize::press(self, i, None, x, &mut out);
            }
            WidgetId::SettingsPart(i, part) if customize::owns(i) => {
                customize::press(self, i, Some(part), x, &mut out);
            }
            WidgetId::SettingsField(i) if theme_editor::owns(i) => {
                theme_editor::press(self, i, None, rect, x, &mut out);
            }
            WidgetId::SettingsPart(i, part) if theme_editor::owns(i) => {
                theme_editor::press(self, i, Some(part), rect, x, &mut out);
            }
            WidgetId::SettingsField(i) if profiles::owns(i) => {
                profiles::press(self, i, None, rect, ctx, &mut out);
            }
            WidgetId::SettingsPart(i, part) if profiles::owns(i) => {
                profiles::press(self, i, Some(part), rect, ctx, &mut out);
            }
            WidgetId::SettingsField(i) => self.press_field(i, rect, ctx, &mut out),
            WidgetId::SettingsPart(i, part) => self.press_part(i, part, x, &mut out),
            _ => {}
        }
        out
    }

    fn press_button(&mut self, button: SettingsButton, out: &mut Outcome) {
        out.redraw = true;
        match button {
            SettingsButton::Close => out.actions.push(SettingsAction::Close),
            SettingsButton::ThemeGallery => {
                self.select_page(SettingsPage::Themes);
            }
            SettingsButton::PauseHistory => {
                out.actions
                    .push(SettingsAction::Perform(Action::PauseHistory));
            }
            SettingsButton::OpenStats => {
                out.actions.push(SettingsAction::Close);
                out.actions.push(SettingsAction::Perform(Action::OpenStats));
            }
            SettingsButton::RescanEditors => out.actions.push(SettingsAction::RescanEditors),
            SettingsButton::OpenCodeThemesFolder => {
                out.actions.push(SettingsAction::OpenCodeThemesFolder);
            }
            SettingsButton::AiKeySave => {
                // The field may still be in edit: its text is the key.
                let typed = match self.edit.take() {
                    Some((WidgetId::SettingsField(ai_page::KEY_FIELD), edit)) => edit.text,
                    other => {
                        self.edit = other;
                        self.ai.key_draft.clone()
                    }
                };
                self.ai.key_draft.clear();
                if !typed.trim().is_empty() {
                    self.ai.key_status = None;
                    out.actions.push(SettingsAction::SaveApiKey(typed));
                }
            }
            SettingsButton::AiKeyRemove => {
                self.ai.key_draft.clear();
                self.ai.key_status = None;
                out.actions.push(SettingsAction::RemoveApiKey);
            }
            SettingsButton::AiTest => {
                let model = self.ai_model().to_owned();
                if model.is_empty() {
                    self.ai.test = Some(Err("Choose a model first".to_owned()));
                } else if let Some((text, _)) = batch_notice(&model) {
                    self.ai.test = Some(Err(text));
                } else if !self.ai.testing {
                    self.ai.testing = true;
                    self.ai.test = None;
                    out.actions.push(SettingsAction::TestAi(model));
                }
            }
            SettingsButton::AiUseChatModel => {
                let field = FIELDS.iter().position(|f| f.path == AI_MODEL_PATH);
                if let (Some(field), Some((_, base))) = (field, batch_notice(self.ai_model())) {
                    self.ai.test = None;
                    self.emit_field(field, Value::String(base), out);
                }
            }
            SettingsButton::ClearHistory => {
                self.two_step(ConfirmTarget::ClearHistory, Action::ClearHistory, out)
            }
            SettingsButton::ResetStats => {
                self.two_step(ConfirmTarget::ResetStats, Action::ResetStats, out)
            }
            SettingsButton::ClearSavedSession => {
                self.two_step(ConfirmTarget::ClearSession, Action::ClearSavedSession, out)
            }
            // Handled by the profile, keybinding and theme pages.
            SettingsButton::NewProfile
            | SettingsButton::Profile(..)
            | SettingsButton::Key(..)
            | SettingsButton::ExportSettings
            | SettingsButton::ImportSettings
            | SettingsButton::ConfirmImport
            | SettingsButton::CancelImport
            | SettingsButton::ImportTheme
            | SettingsButton::OpenConfigFolder
            | SettingsButton::ResetAll
            | SettingsButton::JsonSave
            | SettingsButton::JsonDiscard
            | SettingsButton::JsonCancel
            | SettingsButton::JsonReload
            | SettingsButton::JsonKeepMine => {}
            SettingsButton::CustomizeVariant(_)
            | SettingsButton::CustomizeResetColors
            | SettingsButton::ResetPanelPositions => customize::button(self, button, out),
            SettingsButton::ThemeBack => {
                self.theme_editor = None;
                self.scroll = 0.0;
            }
            SettingsButton::CycleSnippetLang => {
                let len = crate::files::snippets::KNOWN_SNIPPET_LANGUAGES.len();
                self.snippet_lang_idx = (self.snippet_lang_idx + 1) % len;
            }
            SettingsButton::ExportSnippets => {
                out.actions.push(SettingsAction::ExportSnippets);
            }
            SettingsButton::ImportSnippets => {
                let langs = crate::files::snippets::KNOWN_SNIPPET_LANGUAGES;
                let default_language = langs[self.snippet_lang_idx % langs.len()].to_owned();
                out.actions
                    .push(SettingsAction::ImportSnippets { default_language });
            }
            SettingsButton::RestoreDefaultSnippets => {
                out.actions.push(SettingsAction::RestoreDefaultSnippets);
            }
            SettingsButton::OpenSnippetsJson => {
                self.select_page(SettingsPage::ConfigJson);
            }
            SettingsButton::InstallExtension(idx) => {
                if let Some(ext) = crate::lsp::extensions::EXTENSIONS.get(usize::from(idx)) {
                    if let Some(slot) = self.extension_statuses.get_mut(usize::from(idx)) {
                        *slot = crate::lsp::extensions::ExtensionStatus::Busy;
                    }
                    out.actions.push(SettingsAction::InstallExtension(ext.id));
                }
            }
            SettingsButton::UninstallExtension(idx) => {
                if let Some(ext) = crate::lsp::extensions::EXTENSIONS.get(usize::from(idx)) {
                    if let Some(slot) = self.extension_statuses.get_mut(usize::from(idx)) {
                        *slot = crate::lsp::extensions::ExtensionStatus::Busy;
                    }
                    out.actions.push(SettingsAction::UninstallExtension(ext.id));
                }
            }
            SettingsButton::RefreshExtensions => {
                out.actions.push(SettingsAction::RefreshExtensions);
            }
            // Handled by `remote::press_button`.
            SettingsButton::Remote(_) | SettingsButton::Ssh(_) => {}
            #[cfg(feature = "sql")]
            SettingsButton::Sql(_) => {}
        }
    }

    /// First click arms the button, the second runs `action`.
    fn two_step(&mut self, target: ConfirmTarget, action: Action, out: &mut Outcome) {
        if self.confirm == Some(target) {
            self.confirm = None;
            out.actions.push(SettingsAction::Perform(action));
        } else {
            self.confirm = Some(target);
        }
    }

    fn press_field(&mut self, i: u16, rect: Rect, ctx: &PageContext, out: &mut Outcome) {
        let Some(field) = FIELDS.get(i as usize) else {
            return;
        };
        let current = value_at(&self.values, field.path).clone();
        match field.kind {
            FieldKind::Bool => {
                let on = current.as_bool().unwrap_or(false);
                self.emit_field(i as usize, Value::Bool(!on), out);
            }
            FieldKind::Int { .. } | FieldKind::Float { .. } | FieldKind::OptFloat { .. } => {
                self.start_edit(WidgetId::SettingsField(i), format_number(&current), out);
            }
            FieldKind::AiModel => {
                let mut picker = ai_page::ModelPicker::new(i, rect);
                if let Some(id) = current.as_str() {
                    picker.filter = super::controls::LineEdit::new(id);
                    let n = picker.rows(&self.ai_models()).len();
                    picker.filter_changed(n);
                }
                if self.ai.models.is_none() {
                    out.actions.push(SettingsAction::NeedModels);
                }
                self.ai.picker = Some(picker);
                out.redraw = true;
            }
            FieldKind::FontFamily => {
                let mut picker = font_picker::FontPicker::new(i, rect, current.as_str());
                match &self.fonts {
                    Some(fonts) => picker.locate(fonts),
                    None => out.actions.push(SettingsAction::NeedFonts),
                }
                self.font_picker = Some(picker);
                out.redraw = true;
            }
            FieldKind::Text | FieldKind::OptText => {
                let text = current.as_str().unwrap_or_default().to_owned();
                self.start_edit(WidgetId::SettingsField(i), text, out);
            }
            FieldKind::Choice(_) | FieldKind::Theme | FieldKind::Profile | FieldKind::Editor => {
                let options = dropdown_options(field.kind, ctx);
                let selected = options.iter().position(|(label, value)| {
                    *value == current
                        || (matches!(field.kind, FieldKind::Theme)
                            && current
                                .as_str()
                                .is_some_and(|c| c.eq_ignore_ascii_case(label)))
                });
                let (labels, values): (Vec<_>, Vec<_>) = options.into_iter().unzip();
                self.dropdown = Some((DropdownState::new(i, labels, selected, rect), values));
                out.redraw = true;
            }
            FieldKind::ReadOnly | FieldKind::Composite => {}
        }
    }

    /// The configured OpenRouter model (empty: none).
    pub(super) fn ai_model(&self) -> &str {
        value_at(&self.values, AI_MODEL_PATH)
            .as_str()
            .unwrap_or_default()
            .trim()
    }

    /// The model list (empty until loaded).
    fn ai_models(&self) -> std::sync::Arc<Vec<crate::ai::models::ModelInfo>> {
        match &self.ai.models {
            Some(Ok(models)) => std::sync::Arc::clone(models),
            _ => std::sync::Arc::new(Vec::new()),
        }
    }

    fn start_edit(&mut self, id: WidgetId, text: String, out: &mut Outcome) {
        if self.edit.as_ref().is_some_and(|(e, _)| *e == id) {
            return;
        }
        self.edit = Some((id, LineEdit::new(text)));
        self.edit_error = false;
        out.redraw = true;
    }

    fn press_part(&mut self, i: u16, part: ControlPart, x: f32, out: &mut Outcome) {
        let Some(field) = FIELDS.get(i as usize) else {
            return;
        };
        let current = value_at(&self.values, field.path).clone();
        match (part, field.kind) {
            (ControlPart::Reset, _) => {
                self.edit = None;
                self.emit_patch(
                    ConfigPatch::Remove {
                        path: parse_path(field.path),
                    },
                    out,
                );
            }
            (ControlPart::Dec | ControlPart::Inc, kind) => {
                let dir = if part == ControlPart::Inc { 1 } else { -1 };
                let next = match kind {
                    FieldKind::Int { min, max, step } => {
                        let v = current.as_i64().unwrap_or(min);
                        Value::from(step_int(v, step, dir, min, max))
                    }
                    FieldKind::Float { min, max, step, .. } => {
                        let v = current.as_f64().unwrap_or(min);
                        number_value(kind, step_float(v, step, dir, min, max))
                    }
                    FieldKind::OptFloat { min, max, step } => {
                        // From «Auto»: step from the size it stands for.
                        let terminal = value_at(&self.values, "font.size").as_f64();
                        let v = current
                            .as_f64()
                            .unwrap_or_else(|| (terminal.unwrap_or(min) - 2.0).max(9.0));
                        number_value(kind, step_float(v, step, dir, min, max))
                    }
                    _ => return,
                };
                self.edit = None;
                if next != current {
                    self.emit_field(i as usize, next, out);
                }
            }
            (ControlPart::Track, FieldKind::Float { min, max, step, .. }) => {
                let Some(track) = self.tracks.iter().find(|(f, _)| *f == i).map(|(_, r)| *r) else {
                    return;
                };
                self.drag = Some(SliderDrag {
                    field: i,
                    track,
                    value: slider_value(x, track, min, max, step),
                });
                out.redraw = true;
            }
            _ => {}
        }
    }

    /// Pointer motion while a theme color slider is held.
    pub fn drag_color(&mut self, x: f32) -> Option<Outcome> {
        theme_editor::drag_to(self, x).or_else(|| customize::drag_to(self, x))
    }

    /// Pointer motion while a slider is held. Returns whether it changed.
    pub fn drag_to(&mut self, x: f32) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let FieldKind::Float { min, max, step, .. } = FIELDS[drag.field as usize].kind else {
            return false;
        };
        let value = slider_value(x, drag.track, min, max, step);
        let changed = value != drag.value;
        drag.value = value;
        changed
    }

    /// Left release: a slider writes its value now (sliders patch on release).
    pub fn release(&mut self) -> Outcome {
        let mut out = Outcome::default();
        if let Some(json) = &mut self.json {
            json.dragging = false;
        }
        if theme_editor::release(self) | customize::release(self) {
            out.redraw = true;
        }
        if let Some(drag) = self.drag.take() {
            let field = &FIELDS[drag.field as usize];
            let value = number_value(field.kind, drag.value);
            if value != *value_at(&self.values, field.path) {
                self.emit_field(drag.field as usize, value, &mut out);
            }
            out.redraw = true;
        }
        out
    }

    /// Keys for an open dropdown, a text field or a pending confirmation.
    /// `None` when the screen itself should handle the key (navigation,
    /// `Esc` to close).
    /// Whether the field being edited holds a secret.
    pub fn edit_is_secret(&self) -> bool {
        match self.edit.as_ref().map(|(id, _)| *id) {
            Some(WidgetId::SettingsField(i)) => is_secret_field(i),
            _ => false,
        }
    }

    /// What typing or pasting changed in the field being edited.
    fn edit_changed(&mut self, out: &mut Outcome) {
        self.edit_error = false;
        out.redraw = true;
        // The keybinding filter applies while typing.
        if let Some((WidgetId::SettingsField(keybindings::FILTER), edit)) = &self.edit {
            self.kb_filter = edit.text.clone();
        }
        // A theme color applies while typing (when valid).
        theme_editor::typed(self, out);
        customize::typed(self, out);
    }

    /// `v`, `c` or `x` on the field being edited.
    pub fn edit_clipboard(&mut self, action: &str, out: &mut Outcome) {
        out.redraw = true;
        match action {
            "v" => out.actions.push(SettingsAction::PasteField),
            "c" | "x" if self.edit_is_secret() => {}
            "c" => {
                if let Some((_, edit)) = &self.edit {
                    out.actions.push(SettingsAction::Copy(edit.text.clone()));
                }
            }
            _ => {
                if let Some((_, edit)) = &mut self.edit {
                    let text = std::mem::take(&mut edit.text);
                    edit.cursor = 0;
                    edit.all_selected = false;
                    out.actions.push(SettingsAction::Copy(text));
                    self.edit_changed(out);
                }
            }
        }
    }

    /// Clipboard text for the field being edited: its first line.
    pub fn paste_edit(&mut self, text: &str) -> Outcome {
        let mut out = Outcome::default();
        if let Some((_, edit)) = &mut self.edit {
            edit.insert_str(text.lines().next().unwrap_or_default());
            self.edit_changed(&mut out);
        }
        out
    }

    pub fn key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: Mods,
        ctx: &PageContext,
    ) -> Option<Outcome> {
        // `Ctrl+F` (`Cmd+F`) focuses the search box from anywhere.
        let cmd = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.ctrl()
        };
        if cmd && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("f")) {
            let mut out = Outcome::redraw();
            if !self.commit_edit(&mut out, ctx) {
                self.edit = None;
                self.edit_error = false;
            }
            self.dropdown = None;
            self.font_picker = None;
            self.focus = Some(WidgetId::SettingsSearch);
            self.focus_visible = true;
            return Some(out);
        }
        if self.focus == Some(WidgetId::SettingsSearch) {
            let mut out = Outcome::redraw();
            match key {
                Key::Named(NamedKey::Escape) if !self.search.is_empty() => self.search.clear(),
                Key::Named(NamedKey::Escape | NamedKey::Enter | NamedKey::Tab) => self.focus = None,
                Key::Named(NamedKey::Backspace) => {
                    Reach::of(mods).pop(&mut self.search);
                }
                _ => match text.filter(|t| !t.chars().any(char::is_control)) {
                    Some(t) if !cmd && !t.is_empty() => {
                        self.search.push_str(t);
                        self.scroll = 0.0;
                        self.dropdown = None;
                    }
                    _ => out.redraw = false,
                },
            }
            return Some(out);
        }
        let models = self.ai_models();
        if let Some(picker) = &mut self.ai.picker {
            let n = picker.rows(&models).len();
            let mut out = Outcome::redraw();
            match key {
                Key::Named(NamedKey::ArrowDown) => picker.move_by(1, n),
                Key::Named(NamedKey::ArrowUp) => picker.move_by(-1, n),
                Key::Named(NamedKey::PageDown) => picker.move_by(10, n),
                Key::Named(NamedKey::PageUp) => picker.move_by(-10, n),
                Key::Named(NamedKey::Enter) => {
                    let field = picker.field;
                    let rows = picker.rows(&models);
                    let model = rows
                        .get(picker.highlighted)
                        .and_then(|r| ai_page::row_id(r, &models));
                    self.ai.picker = None;
                    if let Some(model) = model {
                        self.emit_field(field as usize, Value::String(model), &mut out);
                    }
                }
                Key::Named(NamedKey::Escape | NamedKey::Tab) => self.ai.picker = None,
                _ => match picker.filter.handle_key(key, text, mods) {
                    EditOutcome::Changed => {
                        let n = picker.rows(&models).len();
                        picker.filter_changed(n);
                    }
                    EditOutcome::Moved => {}
                    _ => out.redraw = false,
                },
            }
            return Some(out);
        }
        if let Some(picker) = &mut self.font_picker {
            let families = self.fonts.clone().unwrap_or_default();
            let n = picker.options(&families).len();
            let mut out = Outcome::redraw();
            match key {
                Key::Named(NamedKey::ArrowDown) => picker.move_by(1, n),
                Key::Named(NamedKey::ArrowUp) => picker.move_by(-1, n),
                Key::Named(NamedKey::PageDown) => picker.move_by(10, n),
                Key::Named(NamedKey::PageUp) => picker.move_by(-10, n),
                Key::Named(NamedKey::Enter) => {
                    let field = picker.field;
                    let option = picker
                        .options(&families)
                        .into_iter()
                        .nth(picker.highlighted);
                    self.font_picker = None;
                    if let Some(option) = option {
                        self.emit_field(
                            field as usize,
                            font_picker::option_value(option.as_deref()),
                            &mut out,
                        );
                    }
                }
                Key::Named(NamedKey::Escape | NamedKey::Tab) => self.font_picker = None,
                _ => match picker.filter.handle_key(key, text, mods) {
                    EditOutcome::Changed => picker.filter_changed(),
                    EditOutcome::Moved => {}
                    _ => out.redraw = false,
                },
            }
            return Some(out);
        }
        if let Some((dropdown, values)) = &mut self.dropdown {
            let mut out = Outcome::redraw();
            match key {
                Key::Named(NamedKey::ArrowDown) => dropdown.move_by(1),
                Key::Named(NamedKey::ArrowUp) => dropdown.move_by(-1),
                Key::Named(NamedKey::Enter | NamedKey::Space) => {
                    let (owner, i) = (dropdown.owner, dropdown.highlighted);
                    let value = values.get(i).cloned();
                    self.dropdown = None;
                    if let Some(value) = value {
                        self.pick_option(owner, value, ctx, &mut out);
                    }
                }
                Key::Named(NamedKey::Escape | NamedKey::Tab) => self.dropdown = None,
                _ => out.redraw = false,
            }
            return Some(out);
        }
        if self.edit.is_some() {
            let mut out = Outcome::default();
            // Paste, copy and cut work in every text field; a secret is
            // never put on the clipboard.
            if cmd
                && !mods.alt()
                && let Key::Character(c) = key
                && let Some(action) = ["v", "c", "x"]
                    .into_iter()
                    .find(|k| c.eq_ignore_ascii_case(k))
            {
                self.edit_clipboard(action, &mut out);
                return Some(out);
            }
            let Some((_, edit)) = &mut self.edit else {
                return Some(out);
            };
            match edit.handle_key(key, text, mods) {
                EditOutcome::Changed => self.edit_changed(&mut out),
                EditOutcome::Moved => out.redraw = true,
                EditOutcome::Submit => {
                    self.commit_edit(&mut out, ctx);
                }
                EditOutcome::Cancel => {
                    self.edit = None;
                    self.edit_error = false;
                    out.redraw = true;
                }
                EditOutcome::Ignored => {}
            }
            return Some(out);
        }
        if self.confirm.is_some() && matches!(key, Key::Named(NamedKey::Escape)) {
            self.confirm = None;
            return Some(Outcome::redraw());
        }
        if self.page == SettingsPage::ConfigJson
            && self.search.trim().is_empty()
            && self.focus.is_none()
            && let Some(json) = &mut self.json
            && json.loaded
        {
            if json.leave.is_some() && matches!(key, Key::Named(NamedKey::Escape)) {
                json.leave = None;
                return Some(Outcome::redraw());
            }
            let now = std::time::Instant::now();
            let mut out = Outcome::redraw();
            match json.key(key, text, mods, now)? {
                json_page::PageKey::Redraw => {}
                json_page::PageKey::Save => {
                    self.json_button(SettingsButton::JsonSave, now, &mut out)
                }
                json_page::PageKey::Copy(text) => out.actions.push(SettingsAction::Copy(text)),
                json_page::PageKey::Paste => out.actions.push(SettingsAction::Paste),
            }
            return Some(out);
        }
        None
    }

    /// The font list arrived (`SettingsAction::NeedFonts`).
    pub fn set_fonts(&mut self, fonts: std::sync::Arc<[String]>) {
        if let Some(picker) = &mut self.font_picker {
            picker.locate(&fonts);
        }
        self.fonts = Some(fonts);
    }

    /// Mouse wheel over the open font picker scrolls its list. Returns
    /// `None` when the picker is closed or the pointer is elsewhere.
    pub fn wheel_picker(&mut self, rows: isize, x: f32, y: f32) -> Option<bool> {
        if self
            .ai
            .picker
            .as_ref()
            .is_some_and(|m| m.rect.contains(x, y))
        {
            let n = {
                let models = self.ai_models();
                self.ai.picker.as_ref().map_or(0, |m| m.rows(&models).len())
            };
            return self.ai.picker.as_mut().map(|m| m.scroll(rows, n));
        }
        let picker = self.font_picker.as_mut()?;
        if !picker.rect.contains(x, y) {
            return None;
        }
        let n = picker
            .options(self.fonts.as_deref().unwrap_or_default())
            .len();
        Some(picker.scroll(rows, n))
    }

    /// Refreshes the effective values after a reload. A slider being
    /// dragged and a text being edited keep their own value.
    pub fn set_values(&mut self, values: Value) {
        self.values = values;
    }

    /// Whether `field` is the slider being dragged, and its live value.
    pub fn drag_value(&self, field: u16) -> Option<f64> {
        self.drag.filter(|d| d.field == field).map(|d| d.value)
    }
}

/// Number shown for a slider (live while dragging).
pub fn slider_text(state: &SettingsState, field: u16, value: &Value) -> String {
    match state.drag_value(field) {
        Some(v) => format_number(&number_value(FIELDS[field as usize].kind, v)),
        None => format_number(value),
    }
}

/// Fraction of a slider (live while dragging).
pub fn slider_fraction(state: &SettingsState, field: u16, value: &Value) -> f32 {
    let FieldKind::Float { min, max, .. } = FIELDS[field as usize].kind else {
        return 0.0;
    };
    let v = state
        .drag_value(field)
        .or_else(|| value.as_f64())
        .unwrap_or(min);
    controls::slider_fraction(v, min, max)
}

/// Fields whose text must never be shown or copied.
fn is_secret_field(id: u16) -> bool {
    let secret =
        id == ai_page::KEY_FIELD || id == super::ssh::PASSWORD || id == super::ssh::PASSPHRASE;
    #[cfg(feature = "sql")]
    let secret = secret || id == super::sql::PASSWORD;
    secret
}

/// Whether a press on field `id` starts editing its text (and not a switch,
/// a dropdown or a stepper).
pub fn is_text_field(id: u16) -> bool {
    use super::fields::FieldKind;
    if let Some(field) = FIELDS.get(usize::from(id)) {
        return matches!(
            field.kind,
            FieldKind::Text
                | FieldKind::OptText
                | FieldKind::Int { .. }
                | FieldKind::Float { .. }
                | FieldKind::OptFloat { .. }
        );
    }
    if ai_page::owns(id) {
        return true;
    }
    if super::ssh::owns(id) {
        return [
            super::ssh::NAME,
            super::ssh::HOST,
            super::ssh::USER,
            super::ssh::PORT,
            super::ssh::KEY,
            super::ssh::CWD,
            super::ssh::PASSWORD,
            super::ssh::PASSPHRASE,
        ]
        .contains(&id);
    }
    #[cfg(feature = "sql")]
    if super::sql::owns(id) {
        return [
            super::sql::NAME,
            super::sql::PATH,
            super::sql::HOST,
            super::sql::PORT,
            super::sql::DATABASE,
            super::sql::USER,
            super::sql::PASSWORD,
        ]
        .contains(&id);
    }
    false
}

/// Path of the OpenRouter model.
const AI_MODEL_PATH: &str = "source_control.ai.model";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use serde_json::json;
    use std::time::Instant;

    fn field(path: &str) -> u16 {
        FIELDS.iter().position(|f| f.path == path).unwrap() as u16
    }

    fn state() -> SettingsState {
        let values = serde_json::to_value(Config::default()).unwrap();
        SettingsState::new(SettingsPage::Appearance, Instant::now(), values)
    }

    #[test]
    fn text_fields_paste_copy_and_cut_but_never_copy_a_secret() {
        let mut s = state();
        let id = WidgetId::SettingsField(field("font.family"));
        s.edit = Some((id, LineEdit::new("abc")));
        s.edit.as_mut().unwrap().1.all_selected = false;
        s.edit.as_mut().unwrap().1.cursor = 3;
        let out = s.paste_edit("def\nsecond line");
        assert!(out.redraw);
        assert_eq!(s.edit.as_ref().unwrap().1.text, "abcdef");
        let mut out = Outcome::default();
        s.edit_clipboard("c", &mut out);
        assert_eq!(out.actions, [SettingsAction::Copy("abcdef".to_owned())]);
        let mut out = Outcome::default();
        s.edit_clipboard("x", &mut out);
        assert_eq!(s.edit.as_ref().unwrap().1.text, "");
        assert_eq!(out.actions, [SettingsAction::Copy("abcdef".to_owned())]);
        let mut out = Outcome::default();
        s.edit_clipboard("v", &mut out);
        assert_eq!(out.actions, [SettingsAction::PasteField]);

        // The OpenRouter key: pasting works, copying and cutting do not.
        s.edit = Some((
            WidgetId::SettingsField(ai_page::KEY_FIELD),
            LineEdit::new("sk-or-secret"),
        ));
        assert!(s.edit_is_secret());
        for action in ["c", "x"] {
            let mut out = Outcome::default();
            s.edit_clipboard(action, &mut out);
            assert!(out.actions.is_empty());
        }
        assert_eq!(s.edit.as_ref().unwrap().1.text, "sk-or-secret");
        assert!(is_text_field(ai_page::KEY_FIELD));
        assert!(!is_text_field(field("api.follow_redirects")));
    }

    #[test]
    fn enter_in_the_api_key_field_saves_the_key() {
        let mut s = state();
        s.edit = Some((
            WidgetId::SettingsField(ai_page::KEY_FIELD),
            LineEdit::new("sk-or-abc"),
        ));
        let mut out = Outcome::default();
        assert!(s.commit_edit(&mut out, &PageContext::default()));
        assert_eq!(
            out.actions,
            [SettingsAction::SaveApiKey("sk-or-abc".into())]
        );
        assert!(s.ai.key_draft.is_empty());
    }

    fn patches(out: &Outcome) -> Vec<ConfigPatch> {
        out.actions
            .iter()
            .filter_map(|a| match a {
                SettingsAction::Patch(p) => Some(p.clone()),
                _ => None,
            })
            .collect()
    }

    fn press(s: &mut SettingsState, id: WidgetId) -> Outcome {
        s.press(
            Some((id, Rect::new(0.0, 0.0, 100.0, 30.0))),
            0.0,
            &PageContext::default(),
        )
    }

    #[test]
    fn toggle_writes_only_that_key_and_default_removes() {
        let mut s = state();
        let blink = field("cursor.blink");
        let out = press(&mut s, WidgetId::SettingsField(blink));
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("cursor.blink"),
                value: json!(true)
            }]
        );
        assert_eq!(value_at(&s.values, "cursor.blink"), &json!(true));
        assert!(is_modified(&s.values, "cursor.blink"));
        // Back to the default: the key is removed.
        let out = press(&mut s, WidgetId::SettingsField(blink));
        assert_eq!(
            patches(&out),
            [ConfigPatch::Remove {
                path: parse_path("cursor.blink")
            }]
        );
        assert!(!is_modified(&s.values, "cursor.blink"));
    }

    #[test]
    fn steppers_and_reset() {
        let mut s = state();
        let size = field("font.size");
        let out = press(&mut s, WidgetId::SettingsPart(size, ControlPart::Inc));
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("font.size"),
                value: json!(17.5)
            }]
        );
        let out = press(&mut s, WidgetId::SettingsPart(size, ControlPart::Reset));
        assert_eq!(
            patches(&out),
            [ConfigPatch::Remove {
                path: parse_path("font.size")
            }]
        );
        assert_eq!(value_at(&s.values, "font.size"), &json!(17.0));
        // At the top of the range nothing is written.
        let weight = field("font.weight");
        set_local(&mut s.values, &parse_path("font.weight"), json!(900));
        let out = press(&mut s, WidgetId::SettingsPart(weight, ControlPart::Inc));
        assert!(patches(&out).is_empty());
    }

    #[test]
    fn typed_number_commits_on_enter_and_rejects_garbage() {
        let mut s = state();
        let size = field("font.size");
        press(&mut s, WidgetId::SettingsField(size));
        let none = Mods::default();
        for c in ["1", "8", "x"] {
            s.key(
                &Key::Character(c.into()),
                Some(c),
                none,
                &PageContext::default(),
            );
        }
        let out = s
            .key(
                &Key::Named(NamedKey::Enter),
                None,
                none,
                &PageContext::default(),
            )
            .unwrap();
        assert!(patches(&out).is_empty());
        assert!(s.edit_error && s.edit.is_some(), "stays open in error");
        s.key(
            &Key::Named(NamedKey::Backspace),
            None,
            none,
            &PageContext::default(),
        );
        assert!(!s.edit_error);
        let out = s
            .key(
                &Key::Named(NamedKey::Enter),
                None,
                none,
                &PageContext::default(),
            )
            .unwrap();
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("font.size"),
                value: json!(18.0)
            }]
        );
        assert!(s.edit.is_none());
    }

    #[test]
    fn opt_text_cleared_writes_null_default() {
        let mut s = state();
        let family = field("font.family");
        set_local(&mut s.values, &parse_path("font.family"), json!("Iosevka"));
        press(&mut s, WidgetId::SettingsField(family));
        s.key(
            &Key::Named(NamedKey::Backspace),
            None,
            Mods::default(),
            &PageContext::default(),
        );
        let out = s
            .key(
                &Key::Named(NamedKey::Enter),
                None,
                Mods::default(),
                &PageContext::default(),
            )
            .unwrap();
        // Empty = null = the default: the key is removed.
        assert_eq!(
            patches(&out),
            [ConfigPatch::Remove {
                path: parse_path("font.family")
            }]
        );
    }

    #[test]
    fn click_elsewhere_commits_the_edit() {
        let mut s = state();
        let seps = field("behavior.word_separators");
        press(&mut s, WidgetId::SettingsField(seps));
        s.key(
            &Key::Character(",".into()),
            Some(","),
            Mods::default(),
            &PageContext::default(),
        );
        let out = s.press(None, 0.0, &PageContext::default());
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("behavior.word_separators"),
                value: json!(",")
            }]
        );
    }

    #[test]
    fn dropdown_picks_by_click_and_by_keyboard() {
        let mut s = state();
        let shape = field("cursor.shape");
        press(&mut s, WidgetId::SettingsField(shape));
        let (dropdown, _) = s.dropdown.as_ref().unwrap();
        assert_eq!(dropdown.options, ["Block", "Beam", "Underline"]);
        assert_eq!(dropdown.highlighted, 0, "current value highlighted");
        let out = press(
            &mut s,
            WidgetId::SettingsPart(shape, ControlPart::Option(1)),
        );
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("cursor.shape"),
                value: json!("beam")
            }]
        );
        assert!(s.dropdown.is_none());

        let ctx = PageContext {
            profile_names: vec!["PowerShell".into(), "Git Bash".into()],
            ..PageContext::default()
        };
        let profile = field("default_profile");
        s.press(
            Some((WidgetId::SettingsField(profile), Rect::default())),
            0.0,
            &ctx,
        );
        let none = Mods::default();
        s.key(
            &Key::Named(NamedKey::ArrowDown),
            None,
            none,
            &PageContext::default(),
        );
        s.key(
            &Key::Named(NamedKey::ArrowDown),
            None,
            none,
            &PageContext::default(),
        );
        let out = s
            .key(
                &Key::Named(NamedKey::Enter),
                None,
                none,
                &PageContext::default(),
            )
            .unwrap();
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("default_profile"),
                value: json!("Git Bash")
            }]
        );
        // A click outside an open dropdown only closes it.
        press(&mut s, WidgetId::SettingsField(shape));
        let out = s.press(None, 0.0, &PageContext::default());
        assert!(patches(&out).is_empty() && s.dropdown.is_none());
    }

    #[test]
    fn slider_writes_on_release_only() {
        let mut s = state();
        let lh = field("font.line_height");
        s.tracks = vec![(lh, Rect::new(0.0, 0.0, 100.0, 4.0))];
        let out = s.press(
            Some((
                WidgetId::SettingsPart(lh, ControlPart::Track),
                Rect::default(),
            )),
            50.0,
            &PageContext::default(),
        );
        assert!(patches(&out).is_empty());
        assert!(s.drag_to(100.0));
        assert_eq!(slider_text(&s, lh, &json!(1.2)), "2");
        let out = s.release();
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("font.line_height"),
                value: json!(2.0)
            }]
        );
        assert!(s.release().actions.is_empty());
    }

    #[test]
    fn clear_saved_session_needs_two_clicks() {
        let mut s = state();
        let clear = WidgetId::SettingsButton(SettingsButton::ClearSavedSession);
        assert!(press(&mut s, clear).actions.is_empty());
        assert_eq!(s.confirm, Some(ConfirmTarget::ClearSession));
        assert_eq!(
            press(&mut s, clear).actions,
            [SettingsAction::Perform(Action::ClearSavedSession)]
        );
        assert_eq!(s.confirm, None);
    }

    #[test]
    fn destructive_history_buttons_need_two_clicks() {
        let mut s = state();
        let clear = WidgetId::SettingsButton(SettingsButton::ClearHistory);
        assert!(press(&mut s, clear).actions.is_empty());
        assert_eq!(s.confirm, Some(ConfirmTarget::ClearHistory));
        assert_eq!(
            press(&mut s, clear).actions,
            [SettingsAction::Perform(Action::ClearHistory)]
        );
        // Clicking elsewhere disarms it.
        press(&mut s, WidgetId::SettingsButton(SettingsButton::ResetStats));
        s.press(None, 0.0, &PageContext::default());
        assert_eq!(s.confirm, None);
        assert_eq!(
            press(&mut s, WidgetId::SettingsButton(SettingsButton::OpenStats)).actions,
            [
                SettingsAction::Close,
                SettingsAction::Perform(Action::OpenStats)
            ]
        );
    }

    #[test]
    fn font_picker_asks_for_fonts_filters_and_picks() {
        let mut s = state();
        let family = field("font.family");
        let out = press(&mut s, WidgetId::SettingsField(family));
        assert_eq!(out.actions, [SettingsAction::NeedFonts]);
        s.set_fonts(vec!["Cascadia Mono".to_owned(), "Iosevka".to_owned()].into());
        // Second open: the list is cached, nothing asked.
        s.font_picker = None;
        assert!(
            press(&mut s, WidgetId::SettingsField(family))
                .actions
                .is_empty()
        );
        let none = Mods::default();
        for c in ["i", "o"] {
            s.key(
                &Key::Character(c.into()),
                Some(c),
                none,
                &PageContext::default(),
            );
        }
        let out = s
            .key(
                &Key::Named(NamedKey::Enter),
                None,
                none,
                &PageContext::default(),
            )
            .unwrap();
        assert_eq!(
            patches(&out),
            [ConfigPatch::Set {
                path: parse_path("font.family"),
                value: json!("Iosevka")
            }]
        );
        assert!(s.font_picker.is_none());
        // `System default` (first option) writes null = default: removed.
        press(&mut s, WidgetId::SettingsField(family));
        let out = press(
            &mut s,
            WidgetId::SettingsPart(family, ControlPart::Option(0)),
        );
        assert_eq!(
            patches(&out),
            [ConfigPatch::Remove {
                path: parse_path("font.family")
            }]
        );
    }

    #[test]
    fn labels_and_options() {
        assert_eq!(choice_label("underline"), "Underline");
        assert_eq!(
            dropdown_label(FieldKind::Profile, &Value::Null),
            PLATFORM_DEFAULT
        );
        let ctx = PageContext {
            theme_names: vec!["xlr8 Dark".into()],
            ..PageContext::default()
        };
        assert_eq!(
            dropdown_options(FieldKind::Theme, &ctx),
            [("xlr8 Dark".to_owned(), json!("xlr8 Dark"))]
        );
    }

    #[test]
    fn a_batch_model_is_not_tested_and_one_click_fixes_it() {
        let mut s = state();
        s.values["source_control"]["ai"]["model"] = json!("a/x:batch");
        let mut out = Outcome::default();
        s.press_button(SettingsButton::AiTest, &mut out);
        assert!(out.actions.is_empty(), "nothing is sent");
        assert!(!s.ai.testing);
        assert_eq!(
            s.ai.test,
            Some(Err(batch_notice("a/x:batch").expect("notice").0))
        );
        s.press_button(SettingsButton::AiUseChatModel, &mut out);
        assert_eq!(s.ai_model(), "a/x");
        assert_eq!(s.ai.test, None);
    }
}
