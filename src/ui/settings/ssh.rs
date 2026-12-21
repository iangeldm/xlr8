//! The `SSH` page of the settings screen (SPEC 36): the hosts of
//! `config.json`, those of `~/.ssh/config` (read-only, with «Copy to
//! xlr8»), and the form of the selected one.
//!
//! Like the `Profiles` page, the form is derived every frame from the
//! effective `profiles` array, and every change rewrites it with
//! `ConfigPatch::SetProfiles`. A value `ssh` could not take keeps its field
//! open in error, so `config.json` never gets a profile that is dropped.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::config::patch::{ConfigPatch, parse_path};
use crate::config::ssh::{ForwardConfig, ForwardKind, SshConfig, listen_port, valid_name};
use crate::config::{IntegrationMode, ProfileConfig};
use crate::ssh::IMPORTED_PREFIX;
use crate::ssh::config_file::{SshHost, SshScan};
use crate::ssh::secret::{SecretBytes, SecretKind};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::controls::{self, ButtonStyle, DropdownState, FORM_BASE, LineEdit};
use super::profiles::{config_profiles, profile_value, unique_name};
use super::{ConfirmTarget, Outcome, Painter, SettingsAction, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

const BASE: u16 = FORM_BASE + 0x400;
pub const NAME: u16 = BASE;
pub const HOST: u16 = BASE + 1;
pub const USER: u16 = BASE + 2;
pub const PORT: u16 = BASE + 3;
pub const KEY: u16 = BASE + 4;
pub const CWD: u16 = BASE + 5;
pub const INTEGRATION: u16 = BASE + 6;
pub const REMEMBER: u16 = BASE + 7;
pub const PASSWORD: u16 = BASE + 8;
pub const PASSPHRASE: u16 = BASE + 9;
/// Fields of forwarding `n`: `FORWARD_KIND + n`, and so on.
const FORWARD_KIND: u16 = BASE + 0x40;
const FORWARD_LISTEN: u16 = BASE + 0x60;
const FORWARD_TARGET: u16 = BASE + 0x80;
/// Forwardings the form edits.
const MAX_FORWARDS: u16 = 0x20;
const END: u16 = FORWARD_TARGET + MAX_FORWARDS;

/// Whether a control id belongs to this page.
pub fn owns(id: u16) -> bool {
    (BASE..END).contains(&id)
}

/// Buttons of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SshOp {
    New,
    /// Row of the list.
    Select(u16),
    CopyToXlr8(u16),
    Delete,
    Test,
    PickKey,
    AddForward,
    RemoveForward(u16),
}

/// What the page asks `App` to do: everything that reads a file, starts a
/// process or touches the keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshCommand {
    Test {
        profile: String,
        config: SshConfig,
    },
    /// Whether the profile has secrets saved.
    CheckSecrets(String),
    StoreSecret {
        profile: String,
        kind: SecretKind,
        secret: SecretBytes,
    },
    DeleteSecrets(String),
    RenameSecrets {
        from: String,
        to: String,
    },
    PickKey(String),
}

/// What the keyring holds for a profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretStatus {
    pub profile: String,
    pub password: bool,
    pub passphrase: bool,
    /// Why the keyring cannot be used.
    pub error: Option<String>,
}

/// The page's own state; dropped when the page or the screen closes.
#[derive(Debug, Clone, Default)]
pub struct SshPage {
    /// `~/.ssh/config` was asked for.
    pub requested: bool,
    pub scan: Option<SshScan>,
    /// Selected host, by name.
    pub selected: Option<String>,
    pub secrets: SecretStatus,
    /// Profile and result of «Test Connection»; `None` result: running.
    pub test: Option<(String, Option<String>)>,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub detail: String,
    /// From `~/.ssh/config`: read-only.
    pub imported: bool,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn address(user: Option<&str>, host: &str, port: Option<u16>) -> String {
    let mut text = user.map_or_else(|| host.to_owned(), |user| format!("{user}@{host}"));
    if let Some(port) = port {
        text.push_str(&format!(":{port}"));
    }
    text
}

/// The SSH profiles of `config.json`, then the imported hosts that no
/// profile replaces.
pub fn rows(user: &[ProfileConfig], hosts: &[SshHost]) -> Vec<Row> {
    let mut rows: Vec<Row> = user
        .iter()
        .filter_map(|p| {
            let ssh = p.ssh.as_ref()?;
            Some(Row {
                name: p.name.clone(),
                detail: address(ssh.user.as_deref(), &ssh.host, ssh.port),
                imported: false,
            })
        })
        .collect();
    for host in hosts {
        let name = format!("{IMPORTED_PREFIX}{}", host.alias);
        if !user.iter().any(|p| same(&p.name, &name)) {
            let target = host.host_name.as_deref().unwrap_or(&host.alias);
            rows.push(Row {
                name,
                detail: format!(
                    "~/.ssh/config · {}",
                    address(host.user.as_deref(), target, host.port)
                ),
                imported: true,
            });
        }
    }
    rows
}

fn hosts(page: &SshPage) -> &[SshHost] {
    page.scan.as_ref().map_or(&[], |scan| &scan.hosts)
}

fn new_profile(name: String, host: String) -> ProfileConfig {
    ProfileConfig {
        name,
        command: None,
        args: Vec::new(),
        env: Default::default(),
        cwd: None,
        icon: None,
        integration: IntegrationMode::Auto,
        hidden: false,
        ssh: Some(SshConfig {
            host,
            ..SshConfig::default()
        }),
    }
}

/// The selected `config.json` profile.
fn selected(state: &SettingsState) -> Option<ProfileConfig> {
    let name = state.ssh.selected.as_deref()?;
    config_profiles(&state.values)
        .into_iter()
        .find(|p| p.ssh.is_some() && same(&p.name, name))
}

fn set_profiles(state: &mut SettingsState, user: &[ProfileConfig], out: &mut Outcome) {
    let values: Vec<Value> = user.iter().map(profile_value).collect();
    state.emit_patch(ConfigPatch::SetProfiles(values), out);
}

/// Applies `change` to the selected profile and writes the array.
fn edit_selected(
    state: &mut SettingsState,
    out: &mut Outcome,
    change: impl FnOnce(&mut ProfileConfig),
) {
    let Some(name) = state.ssh.selected.clone() else {
        return;
    };
    let mut user = config_profiles(&state.values);
    let Some(profile) = user.iter_mut().find(|p| same(&p.name, &name)) else {
        return;
    };
    let before = profile.clone();
    change(profile);
    if *profile == before {
        return;
    }
    set_profiles(state, &user, out);
}

fn edit_ssh(state: &mut SettingsState, out: &mut Outcome, change: impl FnOnce(&mut SshConfig)) {
    edit_selected(state, out, |profile| {
        if let Some(ssh) = &mut profile.ssh {
            change(ssh);
        }
    });
}

fn ask(out: &mut Outcome, command: SshCommand) {
    out.actions.push(SettingsAction::Ssh(command));
}

fn select(state: &mut SettingsState, name: String, out: &mut Outcome) {
    state.ssh.selected = Some(name.clone());
    state.ssh.secrets = SecretStatus::default();
    state.edit = None;
    state.confirm = None;
    if selected(state).is_some() {
        ask(out, SshCommand::CheckSecrets(name));
    }
}

/// The first local port from 8080 no forwarding of `ssh` listens on.
fn free_port(ssh: &SshConfig) -> u16 {
    (8080..u16::MAX)
        .find(|port| {
            !ssh.forwards
                .iter()
                .any(|f| listen_port(&f.listen) == Some(*port))
        })
        .unwrap_or(8080)
}

pub fn press_button(state: &mut SettingsState, op: SshOp, out: &mut Outcome) {
    out.redraw = true;
    let user = config_profiles(&state.values);
    let list = rows(&user, hosts(&state.ssh));
    let taken: Vec<String> = user.iter().map(|p| p.name.clone()).collect();
    match op {
        SshOp::New => {
            let name = unique_name("New host", &taken);
            let mut user = user;
            user.push(new_profile(name.clone(), "example.com".to_owned()));
            set_profiles(state, &user, out);
            select(state, name, out);
        }
        SshOp::Select(row) => {
            if let Some(row) = list.get(usize::from(row)) {
                select(state, row.name.clone(), out);
            }
        }
        SshOp::CopyToXlr8(row) => {
            let Some(row) = list.get(usize::from(row)).filter(|r| r.imported) else {
                return;
            };
            let alias = row.name[IMPORTED_PREFIX.len()..].to_owned();
            let name = row.name.clone();
            let mut user = user;
            user.push(new_profile(name.clone(), alias));
            set_profiles(state, &user, out);
            select(state, name, out);
        }
        SshOp::Delete => {
            let Some(profile) = selected(state) else {
                return;
            };
            if state.confirm != Some(ConfirmTarget::DeleteSshHost) {
                state.confirm = Some(ConfirmTarget::DeleteSshHost);
                return;
            }
            state.confirm = None;
            let rest: Vec<_> = user
                .into_iter()
                .filter(|p| !same(&p.name, &profile.name))
                .collect();
            set_profiles(state, &rest, out);
            let was_default = state
                .values
                .get("default_profile")
                .and_then(Value::as_str)
                .is_some_and(|d| same(d, &profile.name));
            if was_default {
                state.emit_patch(
                    ConfigPatch::Remove {
                        path: parse_path("default_profile"),
                    },
                    out,
                );
            }
            state.ssh.selected = None;
            ask(out, SshCommand::DeleteSecrets(profile.name));
        }
        SshOp::Test => {
            if let Some(profile) = selected(state)
                && let Some(config) = profile.ssh
            {
                state.ssh.test = Some((profile.name.clone(), None));
                ask(
                    out,
                    SshCommand::Test {
                        profile: profile.name,
                        config,
                    },
                );
            }
        }
        SshOp::PickKey => {
            if let Some(profile) = selected(state) {
                ask(out, SshCommand::PickKey(profile.name));
            }
        }
        SshOp::AddForward => edit_ssh(state, out, |ssh| {
            if ssh.forwards.len() < usize::from(MAX_FORWARDS) {
                let port = free_port(ssh);
                ssh.forwards.push(ForwardConfig {
                    kind: ForwardKind::Local,
                    listen: port.to_string(),
                    target: Some(format!("localhost:{port}")),
                });
            }
        }),
        SshOp::RemoveForward(i) => edit_ssh(state, out, |ssh| {
            if usize::from(i) < ssh.forwards.len() {
                ssh.forwards.remove(usize::from(i));
            }
        }),
    }
}

/// The private key picked in the file dialog.
pub fn set_identity_file(
    state: &mut SettingsState,
    profile: &str,
    path: PathBuf,
    out: &mut Outcome,
) {
    if state
        .ssh
        .selected
        .as_deref()
        .is_some_and(|s| same(s, profile))
    {
        edit_ssh(state, out, |ssh| {
            ssh.identity_file = Some(path.to_string_lossy().into_owned());
        });
    }
}

fn kind_value(kind: ForwardKind) -> &'static str {
    match kind {
        ForwardKind::Local => "local",
        ForwardKind::Remote => "remote",
        ForwardKind::Dynamic => "dynamic",
    }
}

fn kind_label(kind: ForwardKind) -> &'static str {
    match kind {
        ForwardKind::Local => "Local",
        ForwardKind::Remote => "Remote",
        ForwardKind::Dynamic => "Dynamic",
    }
}

/// `forward` turned into `kind`, keeping it valid.
fn with_kind(forward: &mut ForwardConfig, kind: ForwardKind) {
    forward.kind = kind;
    match kind {
        ForwardKind::Dynamic => forward.target = None,
        _ => {
            if forward.target.is_none() {
                let port = listen_port(&forward.listen).unwrap_or(8080);
                forward.target = Some(format!("localhost:{port}"));
            }
        }
    }
}

/// Click on a control of the form.
pub fn press(state: &mut SettingsState, id: u16, rect: Rect, out: &mut Outcome) {
    let Some(profile) = selected(state) else {
        return;
    };
    let Some(ssh) = &profile.ssh else {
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
    let edit = |state: &mut SettingsState, text: String, out: &mut Outcome| {
        let widget = WidgetId::SettingsField(id);
        if state.edit.as_ref().is_none_or(|(e, _)| *e != widget) {
            state.edit = Some((widget, LineEdit::new(text)));
            state.edit_error = false;
            out.redraw = true;
        }
    };
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    match id {
        NAME => edit(state, profile.name.clone(), out),
        HOST => edit(state, ssh.host.clone(), out),
        USER => edit(state, text(&ssh.user), out),
        PORT => edit(
            state,
            ssh.port.map(|p| p.to_string()).unwrap_or_default(),
            out,
        ),
        KEY => edit(state, text(&ssh.identity_file), out),
        CWD => edit(state, text(&ssh.remote_cwd), out),
        INTEGRATION => dropdown(
            state,
            &[("Auto", "auto"), ("Off", "off")],
            if profile.integration == IntegrationMode::Off {
                "off"
            } else {
                "auto"
            },
            out,
        ),
        REMEMBER => {
            let on = !ssh.remember_password;
            edit_ssh(state, out, |ssh| ssh.remember_password = on);
            if !on {
                state.ssh.secrets = SecretStatus::default();
                ask(out, SshCommand::DeleteSecrets(profile.name.clone()));
            }
        }
        // A saved secret is never shown: typing replaces it.
        PASSWORD | PASSPHRASE => edit(state, String::new(), out),
        _ => {
            let forward = |base: u16| {
                id.checked_sub(base)
                    .filter(|&i| i < MAX_FORWARDS)
                    .and_then(|i| ssh.forwards.get(usize::from(i)))
            };
            if let Some(forward) = forward(FORWARD_KIND) {
                dropdown(
                    state,
                    &[
                        ("Local", "local"),
                        ("Remote", "remote"),
                        ("Dynamic", "dynamic"),
                    ],
                    kind_value(forward.kind),
                    out,
                );
            } else if let Some(forward) = forward(FORWARD_LISTEN) {
                edit(state, forward.listen.clone(), out);
            } else if let Some(forward) = forward(FORWARD_TARGET) {
                edit(state, text(&forward.target), out);
            }
        }
    }
}

/// An option of a dropdown was picked.
pub fn pick(state: &mut SettingsState, owner: u16, value: &Value, out: &mut Outcome) {
    let value = value.as_str().unwrap_or_default();
    if owner == INTEGRATION {
        edit_selected(state, out, |p| {
            p.integration = if value == "off" {
                IntegrationMode::Off
            } else {
                IntegrationMode::Auto
            };
        });
    } else if let Some(i) = owner
        .checked_sub(FORWARD_KIND)
        .filter(|&i| i < MAX_FORWARDS)
    {
        let kind = match value {
            "remote" => ForwardKind::Remote,
            "dynamic" => ForwardKind::Dynamic,
            _ => ForwardKind::Local,
        };
        edit_ssh(state, out, |ssh| {
            if let Some(forward) = ssh.forwards.get_mut(usize::from(i)) {
                with_kind(forward, kind);
            }
        });
    }
}

/// `text` as field `id` of `profile`, among `others`; `None`: not valid.
fn edited(
    profile: &ProfileConfig,
    others: &[String],
    id: u16,
    text: &str,
) -> Option<ProfileConfig> {
    let mut profile = profile.clone();
    let text = text.trim();
    let optional = || (!text.is_empty()).then(|| text.to_owned());
    if id == NAME {
        if text.is_empty() || others.iter().any(|name| same(name, text)) {
            return None;
        }
        profile.name = text.to_owned();
        return Some(profile);
    }
    let ssh = profile.ssh.as_mut()?;
    match id {
        HOST => ssh.host = text.to_owned(),
        USER => ssh.user = optional(),
        PORT => {
            ssh.port = match optional() {
                Some(port) => Some(port.parse().ok().filter(|&p| p != 0)?),
                None => None,
            };
        }
        KEY => ssh.identity_file = optional(),
        CWD => ssh.remote_cwd = optional(),
        _ => {
            let at = |base: u16| {
                id.checked_sub(base)
                    .filter(|&i| i < MAX_FORWARDS)
                    .map(usize::from)
            };
            match at(FORWARD_LISTEN) {
                Some(i) => ssh.forwards.get_mut(i)?.listen = text.to_owned(),
                None => ssh.forwards.get_mut(at(FORWARD_TARGET)?)?.target = optional(),
            }
        }
    }
    (valid_name(&ssh.host) && ssh.check().is_ok()).then_some(profile)
}

/// Commits a text field. An invalid value keeps the edit open in error and
/// returns `false`.
pub fn commit(state: &mut SettingsState, id: u16, edit: LineEdit, out: &mut Outcome) -> bool {
    out.redraw = true;
    let Some(profile) = selected(state) else {
        return true;
    };
    if id == PASSWORD || id == PASSPHRASE {
        if !edit.text.is_empty() {
            let kind = if id == PASSWORD {
                SecretKind::Password
            } else {
                SecretKind::Passphrase
            };
            ask(
                out,
                SshCommand::StoreSecret {
                    profile: profile.name,
                    kind,
                    secret: SecretBytes::new(edit.text.into_bytes()),
                },
            );
        }
        return true;
    }
    let user = config_profiles(&state.values);
    let others: Vec<String> = user
        .iter()
        .filter(|p| !same(&p.name, &profile.name))
        .map(|p| p.name.clone())
        .collect();
    let Some(next) = edited(&profile, &others, id, &edit.text) else {
        state.edit = Some((WidgetId::SettingsField(id), edit));
        state.edit_error = true;
        return false;
    };
    if next == profile {
        return true;
    }
    let new_name = next.name.clone();
    edit_selected(state, out, |p| *p = next);
    if new_name != profile.name {
        state.ssh.selected = Some(new_name.clone());
        let was_default = state
            .values
            .get("default_profile")
            .and_then(Value::as_str)
            .is_some_and(|d| same(d, &profile.name));
        if was_default {
            state.emit_patch(
                ConfigPatch::for_value(parse_path("default_profile"), json!(new_name)),
                out,
            );
        }
        ask(
            out,
            SshCommand::RenameSecrets {
                from: profile.name,
                to: new_name,
            },
        );
    }
    true
}

// ---------------------------------------------------------------------------
// Drawing

fn button_width(p: &mut Painter, label: &str) -> f32 {
    let text = p.styled(label, BODY_MEDIUM, None);
    (text.width + p.s(SPACE[6])).ceil()
}

fn masked(text: &str) -> String {
    "\u{2022}".repeat(text.chars().count())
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
    let user = config_profiles(&state.values);
    let list = rows(&user, hosts(&state.ssh));
    let mut y = y0;

    if let Some(scan) = &state.ssh.scan
        && scan.program.is_none()
    {
        let t = p.styled(
            "OpenSSH client not found. See docs/ssh.md.",
            CAPTION,
            Some(w),
        );
        p.emit(&t, x, y, rgba(theme.ui.warning, 1.0), clip);
        y += t.height + p.s(SPACE[3]);
    }
    let new = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "New host",
        Some(Icon::Plus),
        ButtonStyle::Primary,
        WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::New)),
        clip,
    );
    y = new.bottom() + p.s(SPACE[4]);

    let row_h = p.s(SPACE[7] + SPACE[3]);
    let gap = p.s(SPACE[3]);
    for (i, r) in list.iter().enumerate() {
        let index = u16::try_from(i).unwrap_or(u16::MAX);
        let row = Rect::new(x, y, w, row_h);
        y += row_h + gap;
        // Only what shows is drawn: `~/.ssh/config` may hold hundreds.
        if row.bottom() < clip.y || row.y > clip.bottom() {
            continue;
        }
        let selected = state
            .ssh
            .selected
            .as_deref()
            .is_some_and(|s| same(s, &r.name));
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
        let mut bx = row.right() - p.s(SPACE[3]);
        if r.imported {
            let by = row.y + ((row_h - controls::control_height(p)) * 0.5).floor();
            bx -= button_width(p, "Copy to xlr8");
            controls::draw_button(
                p,
                ui,
                hits,
                bx,
                by,
                "Copy to xlr8",
                None,
                ButtonStyle::Normal,
                WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::CopyToXlr8(index))),
                clip,
            );
        } else {
            hits.push(HitRegion {
                id: WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::Select(index))),
                rect: row,
                cursor: winit::window::CursorIcon::Pointer,
                tooltip: None,
                enabled: true,
            });
        }
        let icon_px = p.s(ICON_MD);
        let icon = Rect::new(row.x + p.s(SPACE[3]), row.y, icon_px, row_h);
        p.icon(Icon::Server, icon, icon_px, fg, clip);
        let text_x = icon.right() + p.s(SPACE[3]);
        let text_w = (bx - text_x - p.s(SPACE[3])).max(p.s(SPACE[7]));
        let name = p.styled(&r.name, BODY_MEDIUM, Some(text_w));
        let detail = p.styled(&r.detail, CAPTION, Some(text_w));
        let ty = row.y + ((row_h - name.height - detail.height) * 0.5).floor();
        p.emit(&name, text_x, ty, fg, clip);
        p.emit(&detail, text_x, ty + name.height, muted, clip);
    }

    if let Some(profile) = selected(state) {
        y += p.s(SPACE[5]);
        let title = p.styled(&format!("Edit “{}”", profile.name), TITLE, Some(w));
        p.emit(&title, x, y, fg, clip);
        y += title.height + p.s(SPACE[4]);
        y += render_form(p, ui, hits, state, &profile, x, y, w, clip);
    }
    y - y0
}

#[allow(clippy::too_many_arguments)]
fn render_form(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    profile: &ProfileConfig,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let Some(ssh) = &profile.ssh else {
        return 0.0;
    };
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

    let port = ssh.port.map(|p| p.to_string()).unwrap_or_default();
    let fields = [
        (
            NAME,
            "Name",
            "Unique, case-insensitive.",
            profile.name.as_str(),
            "",
        ),
        (
            HOST,
            "Host",
            "Host name, address or ~/.ssh/config alias.",
            &ssh.host,
            "",
        ),
        (
            USER,
            "User",
            "",
            ssh.user.as_deref().unwrap_or(""),
            "ssh's default",
        ),
        (PORT, "Port", "1 to 65535.", &port, "22"),
        (
            KEY,
            "Private key",
            "Used alone (IdentitiesOnly). ~ is your home directory.",
            ssh.identity_file.as_deref().unwrap_or(""),
            "ssh's default",
        ),
        (
            CWD,
            "Remote directory",
            "Where the shell starts on the host.",
            ssh.remote_cwd.as_deref().unwrap_or(""),
            "Home directory",
        ),
    ];
    for (id, label, help, value, placeholder) in fields {
        let row = controls::draw_row(p, ui, hits, clip, x, y, w, label, help, "", None);
        let mut field = row.control;
        if id == KEY {
            let browse = button_width(p, "Browse…");
            field.w = (field.w - browse - p.s(SPACE[3])).max(1.0);
            controls::draw_button(
                p,
                ui,
                hits,
                field.right() + p.s(SPACE[3]),
                field.y,
                "Browse…",
                None,
                ButtonStyle::Normal,
                WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::PickKey)),
                clip,
            );
        }
        controls::draw_text_field(
            p,
            hits,
            field,
            value,
            edit_of(id),
            placeholder,
            error(id),
            WidgetId::SettingsField(id),
            clip,
        );
        y += row.height + gap;
    }

    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Shell integration",
        "Auto: blocks, status and cwd on bash, zsh and fish hosts.",
        "",
        None,
    );
    let label = if profile.integration == IntegrationMode::Off {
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

    // Forwardings: one row each, type, listen and target.
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        "Port forwarding",
        "Applied when connecting. Listen: port or address:port; target: host:port.",
        "",
        None,
    );
    controls::draw_button(
        p,
        ui,
        hits,
        row.control.x,
        row.control.y,
        "Add",
        Some(Icon::Plus),
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::AddForward)),
        clip,
    );
    y += row.height + p.s(SPACE[3]);
    let height = controls::control_height(p);
    let space = p.s(SPACE[3]);
    for (i, forward) in ssh
        .forwards
        .iter()
        .take(usize::from(MAX_FORWARDS))
        .enumerate()
    {
        let i = i as u16;
        let kind_w = (w * 0.2).floor();
        let field_w = ((w - kind_w - height - space * 3.0) * 0.5).floor().max(1.0);
        let kind = Rect::new(x, y, kind_w, height);
        controls::draw_dropdown(
            p,
            ui,
            hits,
            kind,
            kind_label(forward.kind),
            open(FORWARD_KIND + i),
            FORWARD_KIND + i,
            clip,
        );
        let listen = Rect::new(kind.right() + space, y, field_w, height);
        controls::draw_text_field(
            p,
            hits,
            listen,
            &forward.listen,
            edit_of(FORWARD_LISTEN + i),
            "8080",
            error(FORWARD_LISTEN + i),
            WidgetId::SettingsField(FORWARD_LISTEN + i),
            clip,
        );
        let target = Rect::new(listen.right() + space, y, field_w, height);
        if forward.kind != ForwardKind::Dynamic {
            controls::draw_text_field(
                p,
                hits,
                target,
                forward.target.as_deref().unwrap_or(""),
                edit_of(FORWARD_TARGET + i),
                "localhost:80",
                error(FORWARD_TARGET + i),
                WidgetId::SettingsField(FORWARD_TARGET + i),
                clip,
            );
        }
        let remove = Rect::new(target.right() + space, y, height, height);
        controls::draw_icon_button(
            p,
            ui,
            hits,
            remove,
            Icon::Trash,
            WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::RemoveForward(i))),
            clip,
        );
        y += height + space;
    }
    y += gap;

    // Secrets.
    let status = &state.ssh.secrets;
    let help = match &status.error {
        Some(error) => format!("The system keyring cannot be used: {error}"),
        None => {
            "Kept in the system keyring and typed when ssh asks, once per connection.".to_owned()
        }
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
    let usable = status.error.is_none() || ssh.remember_password;
    if usable {
        controls::draw_toggle(
            p,
            ui,
            hits,
            row.control,
            ssh.remember_password,
            WidgetId::SettingsField(REMEMBER),
            clip,
        );
    } else {
        let t = p.styled("Unavailable", BODY, None);
        p.emit(
            &t,
            row.control.right() - t.width,
            row.control.y,
            muted,
            clip,
        );
    }
    y += row.height + gap;
    if ssh.remember_password && status.error.is_none() {
        for (id, label, saved) in [
            (PASSWORD, "Password", status.password),
            (PASSPHRASE, "Key passphrase", status.passphrase),
        ] {
            let help = if saved {
                "Saved. Type to replace it."
            } else {
                "Not saved."
            };
            let row = controls::draw_row(p, ui, hits, clip, x, y, w, label, help, "", None);
            let edit = edit_of(id);
            let shown_edit = edit.map(|e| LineEdit {
                text: masked(&e.text),
                cursor: masked(&e.text[..e.cursor]).len(),
                all_selected: e.all_selected,
            });
            let placeholder = if saved {
                "••••••••"
            } else {
                ""
            };
            controls::draw_text_field(
                p,
                hits,
                row.control,
                "",
                shown_edit.as_ref(),
                placeholder,
                false,
                WidgetId::SettingsField(id),
                clip,
            );
            y += row.height + gap;
        }
    }

    // Test and delete.
    let test = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Test Connection",
        None,
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::Test)),
        clip,
    );
    let delete = if state.confirm == Some(ConfirmTarget::DeleteSshHost) {
        "Click again to delete"
    } else {
        "Delete"
    };
    let delete = controls::draw_button(
        p,
        ui,
        hits,
        test.right() + p.s(SPACE[3]),
        y,
        delete,
        None,
        ButtonStyle::Danger,
        WidgetId::SettingsButton(SettingsButton::Ssh(SshOp::Delete)),
        clip,
    );
    y = delete.bottom() + p.s(SPACE[3]);
    if let Some((name, result)) = &state.ssh.test
        && same(name, &profile.name)
    {
        let text = result.as_deref().unwrap_or("Testing…");
        let t = p.styled(text, CAPTION, Some(w));
        p.emit(&t, x, y, muted, clip);
        y += t.height;
    }
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(profiles: Value) -> SettingsState {
        SettingsState::new(
            super::super::SettingsPage::Ssh,
            std::time::Instant::now(),
            json!({ "profiles": profiles }),
        )
    }

    fn commit_text(state: &mut SettingsState, id: u16, text: &str) -> (bool, Outcome) {
        let mut out = Outcome::default();
        let ok = commit(state, id, LineEdit::new(text), &mut out);
        (ok, out)
    }

    fn api() -> SettingsState {
        let mut state = state(json!([{ "name": "api", "ssh": { "host": "api" } }]));
        state.ssh.selected = Some("api".to_owned());
        state
    }

    #[test]
    fn ids_belong_only_to_this_page() {
        for id in [NAME, PASSPHRASE, FORWARD_KIND, END - 1] {
            assert!(owns(id));
            assert!(!super::super::customize::owns(id));
            assert!(!super::super::theme_editor::owns(id));
            assert!(!super::super::profiles::owns(id));
        }
        assert!(!owns(END));
    }

    #[test]
    fn profiles_first_then_hosts_without_an_entry() {
        let user = [
            new_profile("api".to_owned(), "api".to_owned()),
            new_profile("SSH: copied".to_owned(), "copied".to_owned()),
        ];
        let hosts = ["box", "copied"].map(|alias| SshHost {
            alias: alias.to_owned(),
            ..SshHost::default()
        });
        let list = rows(&user, &hosts);
        let names: Vec<_> = list.iter().map(|r| (r.name.as_str(), r.imported)).collect();
        assert_eq!(
            names,
            [("api", false), ("SSH: copied", false), ("SSH: box", true)]
        );
    }

    #[test]
    fn invalid_values_keep_the_field_open() {
        for (id, text) in [
            (PORT, "0"),
            (PORT, "70000"),
            (HOST, ""),
            (HOST, "-oProxyCommand=x"),
            (NAME, ""),
        ] {
            let mut state = api();
            let (ok, out) = commit_text(&mut state, id, text);
            assert!(!ok && state.edit_error, "{id} {text:?}");
            assert!(out.actions.is_empty());
        }
    }

    #[test]
    fn a_valid_value_writes_the_profiles() {
        let mut state = api();
        let (ok, out) = commit_text(&mut state, PORT, "2222");
        assert!(ok);
        assert_eq!(out.actions.len(), 1);
        assert_eq!(state.values["profiles"][0]["ssh"]["port"], 2222);
    }

    #[test]
    fn renaming_moves_the_secrets() {
        let mut state = api();
        let (ok, out) = commit_text(&mut state, NAME, "prod");
        assert!(ok);
        assert!(
            out.actions
                .contains(&SettingsAction::Ssh(SshCommand::RenameSecrets {
                    from: "api".to_owned(),
                    to: "prod".to_owned()
                }))
        );
        assert_eq!(state.ssh.selected.as_deref(), Some("prod"));
    }

    #[test]
    fn delete_asks_twice_and_removes_the_secrets() {
        let mut state = api();
        let mut out = Outcome::default();
        press_button(&mut state, SshOp::Delete, &mut out);
        assert!(out.actions.is_empty());
        press_button(&mut state, SshOp::Delete, &mut out);
        assert!(
            out.actions
                .contains(&SettingsAction::Ssh(SshCommand::DeleteSecrets(
                    "api".to_owned()
                )))
        );
        assert!(config_profiles(&state.values).is_empty());
    }

    #[test]
    fn forwardings_stay_valid_through_every_change() {
        let mut state = api();
        let mut out = Outcome::default();
        press_button(&mut state, SshOp::AddForward, &mut out);
        press_button(&mut state, SshOp::AddForward, &mut out);
        pick(&mut state, FORWARD_KIND, &json!("dynamic"), &mut out);
        pick(&mut state, FORWARD_KIND + 1, &json!("remote"), &mut out);
        let ssh = config_profiles(&state.values)[0].ssh.clone().expect("ssh");
        assert_eq!(ssh.check(), Ok(()));
        assert_eq!(ssh.forwards[0].target, None);
        assert_eq!(ssh.forwards[1].listen, "8081");
        pick(&mut state, FORWARD_KIND, &json!("local"), &mut out);
        let ssh = config_profiles(&state.values)[0].ssh.clone().expect("ssh");
        assert_eq!(ssh.check(), Ok(()));
    }

    #[test]
    fn a_typed_secret_goes_to_the_keyring_only() {
        let mut state = api();
        let (ok, out) = commit_text(&mut state, PASSWORD, "hunter2");
        assert!(ok);
        assert!(matches!(
            out.actions.as_slice(),
            [SettingsAction::Ssh(SshCommand::StoreSecret { .. })]
        ));
        assert!(!format!("{:?}", out.actions).contains("hunter2"));
        assert!(!state.values.to_string().contains("hunter2"));
    }
}
