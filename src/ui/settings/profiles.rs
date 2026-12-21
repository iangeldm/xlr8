//! `Profiles` page of the settings screen (SPEC 10): detected (SPEC 05) and
//! custom shell profiles, with create, duplicate, delete (custom only,
//! two-step), hide/show, default and a form for every profile key.
//!
//! The form is derived every frame from the effective `profiles` array and
//! the detected list, so it can never go stale. Editing a detected profile
//! writes an entry with its same name (the SPEC 05 override rule). Every
//! change rewrites the whole array with `ConfigPatch::SetProfiles`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::config::IntegrationMode;
use crate::config::ProfileConfig;
use crate::config::patch::{ConfigPatch, parse_path};
use crate::config::ssh::SshConfig;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::controls::{self, ButtonStyle, ControlPart, FORM_BASE, LineEdit, part};
use super::{ConfirmTarget, Outcome, PageContext, Painter, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

/// Form control ids.
pub const NAME: u16 = FORM_BASE;
pub const COMMAND: u16 = FORM_BASE + 1;
pub const ARGS: u16 = FORM_BASE + 2;
pub const ENV: u16 = FORM_BASE + 3;
pub const CWD: u16 = FORM_BASE + 4;
pub const ICON: u16 = FORM_BASE + 5;
pub const INTEGRATION: u16 = FORM_BASE + 6;
pub const HIDDEN: u16 = FORM_BASE + 7;
const LAST: u16 = HIDDEN;

/// Whether a control id belongs to the profile form.
pub fn owns(id: u16) -> bool {
    (NAME..=LAST).contains(&id)
}

/// Per-row operations of the profile list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileOp {
    SetDefault,
    ToggleHidden,
    Duplicate,
    /// Custom profiles: two-step delete.
    Delete,
    /// Edited detected profiles: drop the override.
    Reset,
}

/// A detected profile, as the page needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedProfile {
    pub name: String,
    pub command: String,
    pub icon: Option<String>,
}

/// Where a row of the list comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Detected,
    /// Detected, with an entry of its name in `profiles`.
    DetectedEdited,
    Custom,
}

/// One row of the profile list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRow {
    pub name: String,
    pub kind: RowKind,
    pub hidden: bool,
    pub icon: Option<String>,
    /// Executable, for the shell's logo (PowerShell, Bash, cmd).
    pub command: String,
}

/// The editable fields of a profile, as the form shows them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileForm {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// Empty value = `null` (removes the variable).
    pub env: Vec<(String, String)>,
    /// Empty = `null` (home directory).
    pub cwd: String,
    pub icon: Option<String>,
    pub integration: IntegrationMode,
    pub hidden: bool,
    /// Kept as is: SSH profiles are edited on the SSH page (SPEC 36).
    pub ssh: Option<SshConfig>,
}

impl ProfileForm {
    pub fn from_config(p: &ProfileConfig) -> Self {
        Self {
            name: p.name.clone(),
            command: p.command.clone().unwrap_or_default(),
            args: p.args.clone(),
            env: p
                .env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone().unwrap_or_default()))
                .collect(),
            cwd: p.cwd.clone().unwrap_or_default(),
            icon: p.icon.clone(),
            integration: p.integration,
            hidden: p.hidden,
            ssh: p.ssh.clone(),
        }
    }

    fn from_detected(d: &DetectedProfile) -> Self {
        Self {
            name: d.name.clone(),
            command: d.command.clone(),
            icon: d.icon.clone(),
            ..Self::default()
        }
    }

    pub fn to_config(&self) -> ProfileConfig {
        let mut env = BTreeMap::new();
        for (k, v) in &self.env {
            let k = k.trim();
            if !k.is_empty() {
                env.insert(k.to_owned(), (!v.is_empty()).then(|| v.clone()));
            }
        }
        ProfileConfig {
            name: self.name.trim().to_owned(),
            command: Some(self.command.trim().to_owned()).filter(|c| !c.is_empty()),
            args: self
                .args
                .iter()
                .filter(|a| !a.is_empty())
                .cloned()
                .collect(),
            env,
            cwd: Some(self.cwd.trim().to_owned()).filter(|c| !c.is_empty()),
            icon: self.icon.clone().filter(|i| !i.is_empty()),
            integration: self.integration,
            hidden: self.hidden,
            ssh: self.ssh.clone(),
        }
    }
}

/// JSON of a profile with only the keys that differ from their default,
/// so `config.json` stays short.
pub fn profile_value(p: &ProfileConfig) -> Value {
    let mut map = Map::new();
    map.insert("name".to_owned(), Value::from(p.name.clone()));
    if let Some(command) = &p.command {
        map.insert("command".to_owned(), Value::from(command.clone()));
    }
    if !p.args.is_empty() {
        map.insert("args".to_owned(), Value::from(p.args.clone()));
    }
    if !p.env.is_empty() {
        let env: Map<String, Value> = p
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone().map_or(Value::Null, Value::from)))
            .collect();
        map.insert("env".to_owned(), Value::Object(env));
    }
    if let Some(cwd) = &p.cwd {
        map.insert("cwd".to_owned(), Value::from(cwd.clone()));
    }
    if let Some(icon) = &p.icon {
        map.insert("icon".to_owned(), Value::from(icon.clone()));
    }
    if p.integration != IntegrationMode::default() {
        map.insert("integration".to_owned(), Value::from("off"));
    }
    if p.hidden {
        map.insert("hidden".to_owned(), Value::Bool(true));
    }
    if let Some(ssh) = &p.ssh {
        match serde_json::to_value(ssh) {
            Ok(value) => {
                map.insert("ssh".to_owned(), value);
            }
            Err(err) => log::warn!("profile {:?}: ssh not written: {err}", p.name),
        }
    }
    Value::Object(map)
}

/// The `profiles` array of the effective config (invalid entries skipped).
pub fn config_profiles(values: &Value) -> Vec<ProfileConfig> {
    values
        .get("profiles")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// List rows in merge order: detected ones (replaced in place), then
/// custom ones in config order.
pub fn rows(detected: &[DetectedProfile], user: &[ProfileConfig]) -> Vec<ProfileRow> {
    let mut rows: Vec<ProfileRow> = detected
        .iter()
        .map(|d| {
            let entry = user.iter().find(|p| same(&p.name, &d.name));
            ProfileRow {
                name: d.name.clone(),
                kind: if entry.is_some() {
                    RowKind::DetectedEdited
                } else {
                    RowKind::Detected
                },
                hidden: entry.is_some_and(|p| p.hidden),
                icon: entry
                    .and_then(|p| p.icon.clone())
                    .or_else(|| d.icon.clone()),
                command: entry
                    .and_then(|p| p.command.clone())
                    .unwrap_or_else(|| d.command.clone()),
            }
        })
        .collect();
    // SSH profiles have their own page.
    for p in user.iter().filter(|p| p.ssh.is_none()) {
        if !detected.iter().any(|d| same(&d.name, &p.name))
            && !rows.iter().any(|r| same(&r.name, &p.name))
        {
            rows.push(ProfileRow {
                name: p.name.clone(),
                kind: RowKind::Custom,
                hidden: p.hidden,
                icon: p.icon.clone(),
                command: p.command.clone().unwrap_or_default(),
            });
        }
    }
    rows
}

/// Form of the profile named `name`: its config entry, else the detected
/// profile.
pub fn form_of(
    name: &str,
    detected: &[DetectedProfile],
    user: &[ProfileConfig],
) -> Option<ProfileForm> {
    user.iter()
        .find(|p| same(&p.name, name))
        .map(ProfileForm::from_config)
        .or_else(|| {
            detected
                .iter()
                .find(|d| same(&d.name, name))
                .map(ProfileForm::from_detected)
        })
}

/// `base`, or `base 2`, `base 3`… : the first name no row uses.
pub fn unique_name(base: &str, taken: &[String]) -> String {
    let free = |n: &str| !taken.iter().any(|t| same(t, n));
    if free(base) {
        return base.to_owned();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| free(n))
        .unwrap_or_else(|| base.to_owned())
}

/// Replaces (by name) or appends `form` in `user`. A detected profile's
/// entry that no longer changes anything is dropped.
pub fn upsert(
    mut user: Vec<ProfileConfig>,
    old_name: &str,
    form: &ProfileForm,
    detected: &[DetectedProfile],
) -> Vec<ProfileConfig> {
    let config = form.to_config();
    match user.iter().position(|p| same(&p.name, old_name)) {
        Some(i) => user[i] = config,
        None => user.push(config),
    }
    user.retain(|p| !is_noop_override(p, detected));
    user
}

/// An entry with a detected profile's name equal to the detected profile
/// itself: it changes nothing.
fn is_noop_override(p: &ProfileConfig, detected: &[DetectedProfile]) -> bool {
    let Some(d) = detected.iter().find(|d| same(&d.name, &p.name)) else {
        return false;
    };
    let plain = ProfileForm::from_detected(d).to_config();
    let mut q = p.clone();
    q.name = plain.name.clone();
    if q == plain {
        return true;
    }
    // `{ "name": … }` alone (e.g. shown again after hiding).
    q.command = plain.command.clone();
    p.command.is_none() && q == plain
}

fn set_profiles(state: &mut SettingsState, user: &[ProfileConfig], out: &mut Outcome) {
    let values: Vec<Value> = user.iter().map(profile_value).collect();
    state.emit_patch(ConfigPatch::SetProfiles(values), out);
}

/// The selected profile's name, if it still exists.
fn selected(state: &SettingsState, ctx: &PageContext) -> Option<String> {
    let user = config_profiles(&state.values);
    let name = state.profile_sel.as_deref()?;
    rows(&ctx.detected_profiles, &user)
        .into_iter()
        .find(|r| same(&r.name, name))
        .map(|r| r.name)
}

/// Applies `change` to the selected profile's form and writes the array.
fn edit_selected(
    state: &mut SettingsState,
    ctx: &PageContext,
    out: &mut Outcome,
    change: impl FnOnce(&mut ProfileForm),
) {
    let Some(name) = selected(state, ctx) else {
        return;
    };
    let user = config_profiles(&state.values);
    let Some(mut form) = form_of(&name, &ctx.detected_profiles, &user) else {
        return;
    };
    let before = form.clone();
    change(&mut form);
    if form == before {
        return;
    }
    let user = upsert(user, &name, &form, &ctx.detected_profiles);
    set_profiles(state, &user, out);
}

/// Row operation `op` on row `row`.
pub fn press_button(
    state: &mut SettingsState,
    button: SettingsButton,
    ctx: &PageContext,
    out: &mut Outcome,
) {
    let user = config_profiles(&state.values);
    let rows = rows(&ctx.detected_profiles, &user);
    let taken: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
    out.redraw = true;
    match button {
        SettingsButton::NewProfile => {
            let name = unique_name("New profile", &taken);
            let form = ProfileForm {
                name: name.clone(),
                command: ctx.default_command.clone(),
                ..ProfileForm::default()
            };
            let user = upsert(user, &name, &form, &ctx.detected_profiles);
            state.profile_sel = Some(name);
            set_profiles(state, &user, out);
        }
        SettingsButton::Profile(row, op) => {
            let Some(r) = rows.get(row as usize) else {
                return;
            };
            let name = r.name.clone();
            match op {
                ProfileOp::SetDefault => {
                    state.emit_patch(
                        ConfigPatch::for_value(parse_path("default_profile"), Value::from(name)),
                        out,
                    );
                }
                ProfileOp::ToggleHidden => {
                    state.profile_sel = Some(name);
                    edit_selected(state, ctx, out, |f| f.hidden = !f.hidden);
                }
                ProfileOp::Duplicate => {
                    let Some(mut form) = form_of(&name, &ctx.detected_profiles, &user) else {
                        return;
                    };
                    form.name = unique_name(&format!("{name} copy"), &taken);
                    form.hidden = false;
                    let new_name = form.name.clone();
                    let user = upsert(user, &new_name, &form, &ctx.detected_profiles);
                    state.profile_sel = Some(new_name);
                    set_profiles(state, &user, out);
                }
                ProfileOp::Delete | ProfileOp::Reset => {
                    let target = ConfirmTarget::DeleteProfile(row);
                    if op == ProfileOp::Delete && state.confirm != Some(target) {
                        state.confirm = Some(target);
                        return;
                    }
                    state.confirm = None;
                    let user: Vec<ProfileConfig> =
                        user.into_iter().filter(|p| !same(&p.name, &name)).collect();
                    set_profiles(state, &user, out);
                    if op == ProfileOp::Delete {
                        if state.profile_sel.as_deref().is_some_and(|s| same(s, &name)) {
                            state.profile_sel = None;
                        }
                        let is_default = state
                            .values
                            .get("default_profile")
                            .and_then(Value::as_str)
                            .is_some_and(|d| same(d, &name));
                        if is_default {
                            state.emit_patch(
                                ConfigPatch::Remove {
                                    path: parse_path("default_profile"),
                                },
                                out,
                            );
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// Click on a form control.
pub fn press(
    state: &mut SettingsState,
    id: u16,
    part_: Option<ControlPart>,
    rect: Rect,
    ctx: &PageContext,
    out: &mut Outcome,
) {
    let user = config_profiles(&state.values);
    let Some(name) = selected(state, ctx) else {
        return;
    };
    let Some(form) = form_of(&name, &ctx.detected_profiles, &user) else {
        return;
    };
    let detected = ctx.detected_profiles.iter().any(|d| same(&d.name, &name));
    let start = |state: &mut SettingsState, wid: WidgetId, text: String, out: &mut Outcome| {
        if state.edit.as_ref().is_none_or(|(e, _)| *e != wid) {
            state.edit = Some((wid, LineEdit::new(text)));
            state.edit_error = false;
            out.redraw = true;
        }
    };
    match (id, part_) {
        (NAME, None) if !detected => start(state, WidgetId::SettingsField(NAME), form.name, out),
        (COMMAND, None) => start(state, WidgetId::SettingsField(COMMAND), form.command, out),
        (CWD, None) => start(state, WidgetId::SettingsField(CWD), form.cwd, out),
        (HIDDEN, None) => edit_selected(state, ctx, out, |f| f.hidden = !f.hidden),
        (ICON | INTEGRATION, None) => {
            let (labels, values, selected): (Vec<String>, Vec<Value>, Option<usize>) = if id == ICON
            {
                let mut labels = vec!["(none)".to_owned()];
                let mut values = vec![Value::Null];
                for name in Icon::PROFILE_NAMES {
                    labels.push((*name).to_owned());
                    values.push(Value::from(*name));
                }
                let current = form.icon.as_deref().map_or(Value::Null, Value::from);
                let sel = values.iter().position(|v| *v == current);
                (labels, values, sel)
            } else {
                let sel = usize::from(form.integration == IntegrationMode::Off);
                (
                    vec!["Auto".to_owned(), "Off".to_owned()],
                    vec![Value::from("auto"), Value::from("off")],
                    Some(sel),
                )
            };
            state.dropdown = Some((
                controls::DropdownState::new(id, labels, selected, rect),
                values,
            ));
            out.redraw = true;
        }
        (ARGS, Some(ControlPart::Item(i))) => {
            let text = form.args.get(i as usize).cloned().unwrap_or_default();
            start(state, part(ARGS, ControlPart::Item(i)), text, out);
        }
        (ARGS, Some(ControlPart::Add)) => {
            let n = form.args.len() as u16;
            start(state, part(ARGS, ControlPart::Item(n)), String::new(), out);
        }
        (ARGS, Some(ControlPart::ItemRemove(i))) => edit_selected(state, ctx, out, |f| {
            if (i as usize) < f.args.len() {
                f.args.remove(i as usize);
            }
        }),
        (ENV, Some(ControlPart::ItemKey(i))) => {
            let text = form
                .env
                .get(i as usize)
                .map(|(k, _)| k.clone())
                .unwrap_or_default();
            start(state, part(ENV, ControlPart::ItemKey(i)), text, out);
        }
        (ENV, Some(ControlPart::Item(i))) => {
            let text = form
                .env
                .get(i as usize)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            start(state, part(ENV, ControlPart::Item(i)), text, out);
        }
        (ENV, Some(ControlPart::Add)) => {
            let n = form.env.len() as u16;
            start(
                state,
                part(ENV, ControlPart::ItemKey(n)),
                String::new(),
                out,
            );
        }
        (ENV, Some(ControlPart::ItemRemove(i))) => edit_selected(state, ctx, out, |f| {
            if (i as usize) < f.env.len() {
                f.env.remove(i as usize);
            }
        }),
        _ => {}
    }
}

/// Commits a text edit of the form. A bad name (empty or taken) keeps the
/// edit open in error and returns `false`.
pub fn commit(
    state: &mut SettingsState,
    id: WidgetId,
    edit: LineEdit,
    ctx: &PageContext,
    out: &mut Outcome,
) -> bool {
    let text = edit.text.clone();
    out.redraw = true;
    match id {
        WidgetId::SettingsField(NAME) => {
            let Some(old) = selected(state, ctx) else {
                return true;
            };
            let new = text.trim().to_owned();
            let user = config_profiles(&state.values);
            let taken = rows(&ctx.detected_profiles, &user)
                .into_iter()
                .any(|r| same(&r.name, &new) && !same(&r.name, &old));
            if new.is_empty() || taken {
                state.edit = Some((id, edit));
                state.edit_error = true;
                return false;
            }
            if new == old {
                return true;
            }
            edit_selected(state, ctx, out, |f| f.name = new.clone());
            state.profile_sel = Some(new.clone());
            let was_default = state
                .values
                .get("default_profile")
                .and_then(Value::as_str)
                .is_some_and(|d| same(d, &old));
            if was_default {
                state.emit_patch(
                    ConfigPatch::for_value(parse_path("default_profile"), Value::from(new)),
                    out,
                );
            }
        }
        WidgetId::SettingsField(COMMAND) => edit_selected(state, ctx, out, |f| f.command = text),
        WidgetId::SettingsField(CWD) => edit_selected(state, ctx, out, |f| f.cwd = text),
        WidgetId::SettingsPart(ARGS, ControlPart::Item(i)) => edit_selected(state, ctx, out, |f| {
            let i = i as usize;
            match (i < f.args.len(), text.is_empty()) {
                (true, true) => {
                    f.args.remove(i);
                }
                (true, false) => f.args[i] = text,
                (false, false) => f.args.push(text),
                (false, true) => {}
            }
        }),
        WidgetId::SettingsPart(ENV, ControlPart::ItemKey(i)) => {
            edit_selected(state, ctx, out, |f| {
                let i = i as usize;
                let key = text.trim().to_owned();
                match (i < f.env.len(), key.is_empty()) {
                    (true, true) => {
                        f.env.remove(i);
                    }
                    (true, false) => f.env[i].0 = key,
                    (false, false) => f.env.push((key, String::new())),
                    (false, true) => {}
                }
            })
        }
        WidgetId::SettingsPart(ENV, ControlPart::Item(i)) => edit_selected(state, ctx, out, |f| {
            if let Some(item) = f.env.get_mut(i as usize) {
                item.1 = text;
            }
        }),
        _ => {}
    }
    true
}

/// An option of the icon or integration dropdown was picked.
pub fn pick(
    state: &mut SettingsState,
    owner: u16,
    value: Value,
    ctx: &PageContext,
    out: &mut Outcome,
) {
    match owner {
        ICON => edit_selected(state, ctx, out, |f| {
            f.icon = value.as_str().map(str::to_owned);
        }),
        INTEGRATION => edit_selected(state, ctx, out, |f| {
            f.integration = if value.as_str() == Some("off") {
                IntegrationMode::Off
            } else {
                IntegrationMode::Auto
            };
        }),
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// Width of a [`controls::draw_button`] with `label`.
fn button_width(p: &mut Painter, label: &str) -> f32 {
    let t = p.styled(label, BODY_MEDIUM, None);
    (t.width + p.s(SPACE[6])).ceil()
}

/// Draws the page. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    ctx: &PageContext,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let user = config_profiles(&state.values);
    let list = rows(&ctx.detected_profiles, &user);
    let default = state.values.get("default_profile").and_then(Value::as_str);
    let mut y = y0;
    let new_btn = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "New profile",
        Some(Icon::Plus),
        ButtonStyle::Primary,
        WidgetId::SettingsButton(SettingsButton::NewProfile),
        clip,
    );
    y = new_btn.bottom() + p.s(SPACE[4]);
    if !ctx.profiles_ready {
        let t = p.styled("Detecting shells…", CAPTION, None);
        p.emit(&t, x, y, rgba(theme.ui.text_muted, 1.0), clip);
        y += t.height + p.s(SPACE[3]);
    }

    let row_h = p.s(SPACE[7] + SPACE[3]);
    let gap = p.s(SPACE[3]);
    let sel = state.profile_sel.as_deref();
    for (i, r) in list.iter().enumerate() {
        let row = Rect::new(x, y, w, row_h);
        let id = WidgetId::ProfileRow(i);
        let selected = sel.is_some_and(|s| same(s, &r.name));
        let radius = p.s(radius_md());
        let bg = if selected {
            rgba(theme.ui.accent, 0.15)
        } else if ui.hovered == Some(id) {
            rgba(theme.foreground, 0.05)
        } else {
            rgba(theme.foreground, 0.02)
        };
        p.rect(row, bg, Some(rgba(theme.ui.border, 1.0)), radius, clip);
        hits.push(HitRegion {
            id,
            rect: row,
            cursor: winit::window::CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        let icon_slot = Rect::new(row.x + p.s(SPACE[3]), row.y, row_h - p.s(SPACE[3]), row_h);
        let isz = p.s(ICON_MD);
        let alpha = if r.hidden { 0.45 } else { 0.9 };
        // The shell's own logo, as in the sessions list; else its icon.
        let shell = crate::shell::profiles::Profile::detected(
            &r.name,
            std::path::PathBuf::from(&r.command),
        );
        match crate::ui::brands::shell_brand(&shell) {
            Some(brand) => p.brand(brand, icon_slot, isz, alpha, clip),
            None => {
                let icon = r
                    .icon
                    .as_deref()
                    .and_then(Icon::from_name)
                    .unwrap_or(Icon::SquareTerminal);
                p.icon(icon, icon_slot, isz, rgba(theme.foreground, alpha), clip);
            }
        }

        // Buttons, right to left.
        let is_default = default.is_some_and(|d| same(d, &r.name));
        let armed = state.confirm == Some(ConfirmTarget::DeleteProfile(i as u16));
        let mut buttons: Vec<(&str, ProfileOp, ButtonStyle)> = Vec::new();
        match r.kind {
            RowKind::Custom => buttons.push(if armed {
                (
                    "Click again to delete",
                    ProfileOp::Delete,
                    ButtonStyle::Danger,
                )
            } else {
                ("Delete", ProfileOp::Delete, ButtonStyle::Danger)
            }),
            RowKind::DetectedEdited => {
                buttons.push(("Reset", ProfileOp::Reset, ButtonStyle::Normal))
            }
            RowKind::Detected => {}
        }
        buttons.push(("Duplicate", ProfileOp::Duplicate, ButtonStyle::Normal));
        buttons.push((
            if r.hidden { "Show" } else { "Hide" },
            ProfileOp::ToggleHidden,
            ButtonStyle::Normal,
        ));
        if !is_default {
            buttons.push(("Make default", ProfileOp::SetDefault, ButtonStyle::Normal));
        }
        let by = row.y + ((row_h - controls::control_height(p)) * 0.5).floor();
        let mut bx = row.right() - p.s(SPACE[3]);
        for (label, op, style) in buttons {
            bx -= button_width(p, label);
            controls::draw_button(
                p,
                ui,
                hits,
                bx,
                by,
                label,
                None,
                style,
                WidgetId::SettingsButton(SettingsButton::Profile(i as u16, op)),
                clip,
            );
            bx -= p.s(SPACE[3]);
        }

        let name_x = icon_slot.right() + p.s(SPACE[2]);
        let tag = match r.kind {
            RowKind::Detected => "Detected",
            RowKind::DetectedEdited => "Detected · edited",
            RowKind::Custom => "Custom",
        };
        let mut meta = tag.to_owned();
        if is_default {
            meta.push_str(" · Default");
        }
        if r.hidden {
            meta.push_str(" · Hidden");
        }
        let text_w = (bx - name_x - p.s(SPACE[3])).max(p.s(SPACE[7] + SPACE[3]));
        let name_t = p.styled(&r.name, BODY_MEDIUM, Some(text_w));
        let meta_t = p.styled(&meta, CAPTION, Some(text_w));
        let ty = row.y + ((row_h - name_t.height - meta_t.height) * 0.5).floor();
        p.emit(&name_t, name_x, ty, rgba(theme.foreground, alpha), clip);
        p.emit(
            &meta_t,
            name_x,
            ty + name_t.height,
            rgba(theme.ui.text_muted, 1.0),
            clip,
        );
        y += row_h + gap;
    }

    if let Some(name) = selected(state, ctx)
        && let Some(form) = form_of(&name, &ctx.detected_profiles, &user)
    {
        y += p.s(SPACE[5]);
        let detected = ctx.detected_profiles.iter().any(|d| same(&d.name, &name));
        let title = p.styled(&format!("Edit “{name}”"), TITLE, Some(w));
        p.emit(&title, x, y, rgba(theme.foreground, 1.0), clip);
        y += title.height + p.s(SPACE[2]);
        if detected {
            let note = p.styled(
                "Detected profile: changes are saved as a profile with the same name.",
                CAPTION,
                Some(w),
            );
            p.emit(&note, x, y, rgba(theme.ui.text_muted, 1.0), clip);
            y += note.height;
        }
        y += p.s(SPACE[4]);
        y += render_form(p, ui, hits, state, &form, detected, x, y, w, clip);
    }
    y - y0
}

/// The form of the selected profile. Returns the height used.
#[allow(clippy::too_many_arguments)]
fn render_form(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    form: &ProfileForm,
    detected: bool,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let gap = p.s(SPACE[5]);
    let mut y = y0;
    let edit_of = |wid: WidgetId| {
        state
            .edit
            .as_ref()
            .filter(|(e, _)| *e == wid)
            .map(|(_, e)| e)
    };
    let error =
        |wid: WidgetId| state.edit_error && state.edit.as_ref().is_some_and(|(e, _)| *e == wid);

    // Name.
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Name",
        "Unique, case-insensitive.",
        "profiles[].name",
        None,
    );
    if detected {
        let t = p.styled(&form.name, BODY, Some(row.control.w));
        p.emit(
            &t,
            row.control.x + p.s(SPACE[3]),
            row.control.y + ((row.control.h - t.height) * 0.5).floor(),
            rgba(theme.foreground, 0.7),
            clip,
        );
    } else {
        let wid = WidgetId::SettingsField(NAME);
        controls::draw_text_field(
            p,
            hits,
            row.control,
            &form.name,
            edit_of(wid),
            "",
            error(wid),
            wid,
            clip,
        );
    }
    y += row.height + gap;

    for (id, label, help, key, value, placeholder) in [
        (
            COMMAND,
            "Command",
            "Executable: a name looked up in PATH or a full path.",
            "profiles[].command",
            &form.command,
            "",
        ),
        (
            CWD,
            "Start directory",
            "Empty is the home directory. ~ expands to it.",
            "profiles[].cwd",
            &form.cwd,
            "Home directory",
        ),
    ] {
        let row = controls::draw_row(p, ui, hits, clip, x, y, w, label, help, key, None);
        let wid = WidgetId::SettingsField(id);
        controls::draw_text_field(
            p,
            hits,
            row.control,
            value,
            edit_of(wid),
            placeholder,
            false,
            wid,
            clip,
        );
        y += row.height + gap;
    }

    // Arguments (one text field per item; a new item is edited in place).
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Arguments",
        "With arguments the profile runs without shell integration.",
        "profiles[].args",
        None,
    );
    let mut items = form.args.clone();
    let editing = state.edit.as_ref().and_then(|(e, edit)| match e {
        WidgetId::SettingsPart(ARGS, ControlPart::Item(i)) => Some((*i, edit)),
        _ => None,
    });
    if let Some((i, _)) = editing
        && i as usize == items.len()
    {
        items.push(String::new());
    }
    let list_rect = Rect::new(row.control.x, row.control.y, row.control.w, 0.0);
    let h = controls::draw_text_list(
        p, ui, hits, list_rect, &items, editing, "argument", ARGS, clip,
    );
    y += row.height.max(h) + gap;

    // Environment.
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Environment",
        "Variables to set; an empty value removes the variable.",
        "profiles[].env",
        None,
    );
    let mut env = form.env.clone();
    let editing = state.edit.as_ref().and_then(|(e, edit)| match e {
        WidgetId::SettingsPart(ENV, ControlPart::ItemKey(i)) => Some((*i, true, edit)),
        WidgetId::SettingsPart(ENV, ControlPart::Item(i)) => Some((*i, false, edit)),
        _ => None,
    });
    if let Some((i, _, _)) = editing
        && i as usize == env.len()
    {
        env.push((String::new(), String::new()));
    }
    let list_rect = Rect::new(row.control.x, row.control.y, row.control.w, 0.0);
    let h = controls::draw_kv_list(p, ui, hits, list_rect, &env, editing, ENV, clip);
    y += row.height.max(h) + gap;

    // Icon and integration dropdowns, hidden switch.
    let open = |id: u16| state.dropdown.as_ref().is_some_and(|(d, _)| d.owner == id);
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Icon",
        "Icon shown in tabs and menus.",
        "profiles[].icon",
        None,
    );
    controls::draw_dropdown(
        p,
        ui,
        hits,
        row.control,
        form.icon.as_deref().unwrap_or("(none)"),
        open(ICON),
        ICON,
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
        "Shell integration",
        "Auto injects the xlr8 integration script into pwsh, powershell, bash, zsh and fish.",
        "profiles[].integration",
        None,
    );
    let label = if form.integration == IntegrationMode::Off {
        "Off"
    } else {
        "Auto"
    };
    controls::draw_dropdown(
        p,
        ui,
        hits,
        row.control,
        label,
        open(INTEGRATION),
        INTEGRATION,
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
        "Hidden",
        "Hide the profile from the list without deleting it.",
        "profiles[].hidden",
        None,
    );
    controls::draw_toggle(
        p,
        ui,
        hits,
        row.control,
        form.hidden,
        WidgetId::SettingsField(HIDDEN),
        clip,
    );
    y += row.height;
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn detected() -> Vec<DetectedProfile> {
        vec![DetectedProfile {
            name: "PowerShell".into(),
            command: "pwsh.exe".into(),
            icon: None,
        }]
    }

    #[test]
    fn form_round_trips_env_null_and_empty_args() {
        let config: ProfileConfig = serde_json::from_value(json!({
            "name": "Dev",
            "command": "bash",
            "env": { "TERM": "xterm-256color", "DEBUG": null },
            "cwd": "~/src"
        }))
        .unwrap();
        let form = ProfileForm::from_config(&config);
        assert!(form.args.is_empty());
        assert_eq!(
            form.env,
            [
                ("DEBUG".to_owned(), String::new()),
                ("TERM".to_owned(), "xterm-256color".to_owned())
            ]
        );
        assert_eq!(form.to_config(), config, "null stays null");
        assert_eq!(
            profile_value(&form.to_config()),
            json!({
                "name": "Dev",
                "command": "bash",
                "env": { "DEBUG": null, "TERM": "xterm-256color" },
                "cwd": "~/src"
            }),
            "no empty args, defaults left out"
        );
    }

    #[test]
    fn form_drops_blank_items_and_writes_non_defaults() {
        let form = ProfileForm {
            name: " Fish ".into(),
            command: "fish".into(),
            args: vec!["-l".into(), String::new()],
            env: vec![(" ".into(), "x".into())],
            cwd: "  ".into(),
            icon: Some("terminal".into()),
            integration: IntegrationMode::Off,
            hidden: true,
            ssh: None,
        };
        assert_eq!(
            profile_value(&form.to_config()),
            json!({
                "name": "Fish",
                "command": "fish",
                "args": ["-l"],
                "icon": "terminal",
                "integration": "off",
                "hidden": true
            })
        );
    }

    #[test]
    fn rows_keep_detected_first_and_mark_overrides() {
        let user: Vec<ProfileConfig> = serde_json::from_value(json!([
            { "name": "Dev", "command": "bash" },
            { "name": "powershell", "hidden": true }
        ]))
        .unwrap();
        let rows = rows(&detected(), &user);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, RowKind::DetectedEdited);
        assert!(rows[0].hidden);
        assert_eq!(rows[1].kind, RowKind::Custom);
        assert_eq!(rows[1].name, "Dev");
    }

    #[test]
    fn editing_a_detected_profile_writes_an_override_and_resetting_drops_it() {
        let d = detected();
        let mut form = form_of("PowerShell", &d, &[]).unwrap();
        assert_eq!(form.command, "pwsh.exe");
        form.args.push("-NoLogo".into());
        let user = upsert(Vec::new(), "PowerShell", &form, &d);
        assert_eq!(user.len(), 1);
        assert_eq!(user[0].name, "PowerShell");
        assert_eq!(user[0].command.as_deref(), Some("pwsh.exe"));
        // Undoing the change leaves an entry equal to the detected profile:
        // it is dropped.
        form.args.clear();
        assert!(upsert(user, "PowerShell", &form, &d).is_empty());
    }

    #[test]
    fn create_make_default_and_delete_in_two_steps() {
        use crate::ui::settings::fields::SettingsPage;
        use crate::ui::settings::{Outcome, SettingsAction};
        let values = serde_json::to_value(crate::config::Config::default()).unwrap();
        let mut s = SettingsState::new(SettingsPage::Profiles, std::time::Instant::now(), values);
        let ctx = PageContext {
            detected_profiles: detected(),
            profiles_ready: true,
            default_command: "pwsh.exe".into(),
            ..PageContext::default()
        };
        let mut out = Outcome::default();
        press_button(&mut s, SettingsButton::NewProfile, &ctx, &mut out);
        assert_eq!(s.profile_sel.as_deref(), Some("New profile"));
        assert_eq!(
            out.actions,
            [SettingsAction::Patch(ConfigPatch::SetProfiles(vec![
                json!({
                    "name": "New profile",
                    "command": "pwsh.exe"
                })
            ]))]
        );
        // Row 0 is the detected PowerShell, row 1 the new profile.
        let mut out = Outcome::default();
        press_button(
            &mut s,
            SettingsButton::Profile(1, ProfileOp::SetDefault),
            &ctx,
            &mut out,
        );
        assert_eq!(s.values["default_profile"], json!("New profile"));

        let mut out = Outcome::default();
        let delete = SettingsButton::Profile(1, ProfileOp::Delete);
        press_button(&mut s, delete, &ctx, &mut out);
        assert!(out.actions.is_empty(), "first click only arms");
        press_button(&mut s, delete, &ctx, &mut out);
        assert_eq!(
            out.actions,
            [
                SettingsAction::Patch(ConfigPatch::SetProfiles(Vec::new())),
                SettingsAction::Patch(ConfigPatch::Remove {
                    path: parse_path("default_profile")
                })
            ]
        );
        assert!(s.profile_sel.is_none());
    }

    #[test]
    fn unique_names() {
        let taken = vec!["New profile".to_owned(), "new profile 2".to_owned()];
        assert_eq!(unique_name("New profile", &taken), "New profile 3");
        assert_eq!(unique_name("Dev", &taken), "Dev");
    }
}
