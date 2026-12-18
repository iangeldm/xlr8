//! The Settings page «Remote» (SPEC 29): the switch, Tailscale's state, the
//! address and ports, «Pair a device» with its QR code, and the devices.

use qrcodegen::{QrCode, QrCodeEcc};

use super::controls::{self, ButtonStyle, LineEdit};
use super::fields::SettingsPage;
use super::{ConfirmTarget, Outcome, SettingsAction, SettingsButton, SettingsState};
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, Painter};

/// The device name field.
pub const NAME_FIELD: u16 = controls::FORM_BASE + 0x70;

/// What the page shows; filled by the app.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteView {
    pub enabled: bool,
    pub status: Status,
    /// The command turning Remote on runs.
    pub command: String,
    pub pairing: Option<PairingView>,
    pub devices: Vec<DeviceView>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Status {
    #[default]
    Off,
    Starting,
    /// `name:port` in the tailnet.
    Ready(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PairingView {
    /// Already spaced for reading.
    pub code: String,
    /// What the QR code holds.
    pub url: String,
    pub seconds_left: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub read_only: bool,
    pub added: String,
    pub last_seen: String,
    pub lock: bool,
    pub connected: bool,
}

/// What the page asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCommand {
    Enable,
    Disable,
    /// Ends the connected device's session.
    Disconnect,
    Retry,
    Pair,
    CancelPair,
    Rename(String, String),
    TogglePermission(String),
    Revoke(String),
    RemoveLock(String),
}

/// A button of the page. Rows are indexes into `state.remote.devices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RemoteButton {
    TurnOn,
    ConfirmOn,
    CancelOn,
    TurnOff,
    Disconnect,
    Retry,
    Pair,
    CancelPair,
    CopyAddress,
    CopyCode,
    Rename(u16),
    Permission(u16),
    Revoke(u16),
    RemoveLock(u16),
}

/// The page's own state.
#[derive(Debug, Clone, Default)]
pub struct RemotePage {
    pub view: RemoteView,
    /// The command is shown, waiting for the confirmation.
    pub confirming: bool,
    /// Device whose name is being edited.
    pub renaming: Option<String>,
}

pub fn press_button(state: &mut SettingsState, button: RemoteButton, out: &mut Outcome) {
    out.redraw = true;
    let row = |i: u16| state.remote.view.devices.get(usize::from(i));
    if matches!(button, RemoteButton::CopyAddress | RemoteButton::CopyCode) {
        let view = &state.remote.view;
        let text = match (button, &view.status, &view.pairing) {
            (RemoteButton::CopyAddress, Status::Ready(host), _) => host.clone(),
            (RemoteButton::CopyCode, _, Some(pairing)) => pairing.code.clone(),
            _ => return,
        };
        out.actions.push(SettingsAction::Copy(text));
        out.actions.push(SettingsAction::Toast {
            message: "Copied".to_owned(),
            error: false,
        });
        return;
    }
    let command = match button {
        RemoteButton::TurnOn => {
            state.remote.confirming = true;
            None
        }
        RemoteButton::CancelOn => {
            state.remote.confirming = false;
            None
        }
        RemoteButton::ConfirmOn => {
            state.remote.confirming = false;
            Some(RemoteCommand::Enable)
        }
        // Handled above: they ask the app for no `RemoteCommand`.
        RemoteButton::CopyAddress | RemoteButton::CopyCode => None,
        RemoteButton::TurnOff => Some(RemoteCommand::Disable),
        RemoteButton::Disconnect => Some(RemoteCommand::Disconnect),
        RemoteButton::Retry => Some(RemoteCommand::Retry),
        RemoteButton::Pair => Some(RemoteCommand::Pair),
        RemoteButton::CancelPair => Some(RemoteCommand::CancelPair),
        RemoteButton::Permission(i) => {
            row(i).map(|d| RemoteCommand::TogglePermission(d.id.clone()))
        }
        RemoteButton::RemoveLock(i) => row(i).map(|d| RemoteCommand::RemoveLock(d.id.clone())),
        RemoteButton::Revoke(i) => {
            let id = row(i).map(|d| d.id.clone());
            if state.confirm == Some(ConfirmTarget::RevokeDevice(i)) {
                state.confirm = None;
                id.map(RemoteCommand::Revoke)
            } else {
                state.confirm = Some(ConfirmTarget::RevokeDevice(i));
                None
            }
        }
        RemoteButton::Rename(i) => {
            if let Some(device) = row(i).cloned() {
                state.remote.renaming = Some(device.id);
                state.edit = Some((
                    WidgetId::SettingsField(NAME_FIELD),
                    LineEdit::new(device.name),
                ));
            }
            None
        }
    };
    if let Some(command) = command {
        out.actions.push(SettingsAction::Remote(command));
    }
}

/// `Enter` or a click away from the name field.
pub fn commit_name(state: &mut SettingsState, edit: LineEdit, out: &mut Outcome) {
    out.redraw = true;
    if let Some(id) = state.remote.renaming.take()
        && !edit.text.trim().is_empty()
    {
        out.actions
            .push(SettingsAction::Remote(RemoteCommand::Rename(id, edit.text)));
    }
}

/// The QR code with its quiet zone, dark on white in every theme.
fn qr(p: &mut Painter, url: &str, x: f32, y: f32, side: f32, clip: Rect) -> f32 {
    let Ok(code) = QrCode::encode_text(url, QrCodeEcc::Medium) else {
        return 0.0;
    };
    let modules = code.size() + 8;
    let cell = (side / modules as f32).floor().max(1.0);
    let side = cell * modules as f32;
    let white = [1.0, 1.0, 1.0, 1.0];
    let black = [0.0, 0.0, 0.0, 1.0];
    p.rect(Rect::new(x, y, side, side), white, None, p.s(6.0), clip);
    for row in 0..code.size() {
        let mut column = 0;
        while column < code.size() {
            if !code.get_module(column, row) {
                column += 1;
                continue;
            }
            // One rectangle per run of dark modules.
            let start = column;
            while column < code.size() && code.get_module(column, row) {
                column += 1;
            }
            let rect = Rect::new(
                x + (start + 4) as f32 * cell,
                y + (row + 4) as f32 * cell,
                (column - start) as f32 * cell,
                cell,
            );
            p.rect(rect, black, None, 0.0, clip);
        }
    }
    side
}

/// The page above its port fields. Returns the height used.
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
    debug_assert_eq!(state.page, SettingsPage::Remote);
    let theme = p.theme;
    let view = &state.remote.view;
    let gap = p.s(SPACE[3]);
    let mut y = y0;
    let text = |p: &mut Painter, y: &mut f32, value: &str, alpha: f32| {
        let shaped = p.text(value, UiFont::Sans, 13.0, 400, Some(w));
        p.emit(&shaped, x, *y, rgba(theme.foreground, alpha), clip);
        *y += shaped.height + p.s(SPACE[3]);
    };
    let button = |p: &mut Painter,
                  hits: &mut Vec<HitRegion>,
                  x: f32,
                  y: f32,
                  label: &str,
                  style: ButtonStyle,
                  what: RemoteButton| {
        controls::draw_button(
            p,
            ui,
            hits,
            x,
            y,
            label,
            None,
            style,
            WidgetId::SettingsButton(SettingsButton::Remote(what)),
            clip,
        )
    };

    text(
        p,
        &mut y,
        "View and control these terminals from your phone, over your Tailscale network. \
         Whoever you allow can run any command on this computer.",
        0.7,
    );
    let status = match &view.status {
        Status::Off => "Off".to_owned(),
        Status::Starting => "Starting…".to_owned(),
        Status::Ready(host) => format!("On · https://{host}"),
        Status::Failed(why) => why.clone(),
    };
    // The state at a glance: a dot, then the words.
    let t = *p.tokens();
    let dot = match &view.status {
        Status::Ready(_) => t.success,
        Status::Failed(_) => t.error,
        Status::Off | Status::Starting => t.text_muted,
    };
    let shaped = p.styled(&status, BODY_MEDIUM, Some(w - p.s(SPACE[5])));
    let size = p.s(ACTIVITY_DOT);
    let line = p.s(BODY_MEDIUM.line());
    p.rect(
        Rect::new(x, y + ((line - size) * 0.5).round(), size, size),
        rgba(dot, 1.0),
        None,
        size * 0.5,
        clip,
    );
    p.emit(
        &shaped,
        x + p.s(SPACE[5]),
        y,
        rgba(theme.foreground, 1.0),
        clip,
    );
    y += shaped.height.max(line) + p.s(SPACE[4]);

    if !view.enabled {
        if state.remote.confirming {
            text(p, &mut y, "xlr8 will run this command:", 0.7);
            text(p, &mut y, &view.command, 1.0);
            text(
                p,
                &mut y,
                "Tailscale's certificate publishes this computer's name in public logs: \
                 use a neutral one.",
                0.7,
            );
            let b = button(
                p,
                hits,
                x,
                y,
                "Run and turn on",
                ButtonStyle::Primary,
                RemoteButton::ConfirmOn,
            );
            button(
                p,
                hits,
                b.right() + gap,
                y,
                "Cancel",
                ButtonStyle::Normal,
                RemoteButton::CancelOn,
            );
            y = b.bottom() + p.s(SPACE[5]);
        } else {
            let b = button(
                p,
                hits,
                x,
                y,
                "Turn on Remote…",
                ButtonStyle::Primary,
                RemoteButton::TurnOn,
            );
            y = b.bottom() + p.s(SPACE[5]);
        }
        return y - y0;
    }

    let b = button(
        p,
        hits,
        x,
        y,
        "Turn off Remote",
        ButtonStyle::Normal,
        RemoteButton::TurnOff,
    );
    let next = b.right() + gap;
    match &view.status {
        Status::Failed(_) => {
            button(
                p,
                hits,
                next,
                y,
                "Try again",
                ButtonStyle::Primary,
                RemoteButton::Retry,
            );
        }
        Status::Ready(_) if view.pairing.is_none() => {
            button(
                p,
                hits,
                next,
                y,
                "Pair a device",
                ButtonStyle::Primary,
                RemoteButton::Pair,
            );
        }
        Status::Ready(_) => {
            button(
                p,
                hits,
                next,
                y,
                "Cancel pairing",
                ButtonStyle::Normal,
                RemoteButton::CancelPair,
            );
        }
        _ => {}
    }
    y = b.bottom() + p.s(SPACE[5]);

    if let Some(pairing) = &view.pairing
        && let Status::Ready(host) = &view.status
    {
        let side = qr(p, &pairing.url, x, y, p.s(200.0), clip);
        // Beside the code when there is room, else under it.
        let beside = w >= side + p.s(SPACE[6] + 240.0);
        let column = if beside { x + side + p.s(SPACE[6]) } else { x };
        let width = p.s(320.0).min(x + w - column);
        let mut row = if beside { y } else { y + side + p.s(SPACE[5]) };
        let intro = p.styled("Scan with the phone's camera, or enter:", BODY, Some(width));
        p.emit(&intro, column, row, rgba(theme.foreground, 0.7), clip);
        row += intro.height + p.s(SPACE[4]);
        for (label, value, tip, what) in [
            (
                "Address",
                host.as_str(),
                "Copy address",
                RemoteButton::CopyAddress,
            ),
            (
                "Code",
                pairing.code.as_str(),
                "Copy code",
                RemoteButton::CopyCode,
            ),
        ] {
            let caption = p.styled(label, CAPTION, None);
            p.emit(&caption, column, row, rgba(t.text_muted, 1.0), clip);
            row += caption.height + p.s(SPACE[2]);
            let well = Rect::new(column, row, width, p.s(metric_input_h()));
            p.rect(
                well,
                rgba(t.fill, 1.0),
                Some(rgba(t.border, 1.0)),
                p.s(radius_md()),
                clip,
            );
            let slot = p.s(metric_control_h()).min(well.h);
            let copy = Rect::new(
                well.right() - slot - p.s(SPACE[1]),
                well.y + ((well.h - slot) * 0.5).round(),
                slot,
                slot,
            );
            let room = (copy.x - well.x - p.s(SPACE[4])).max(0.0);
            let shaped = p.styled(value, MONO, Some(room));
            p.emit_centered_y(
                &shaped,
                well.x + p.s(SPACE[3]),
                well.y,
                well.h,
                rgba(theme.foreground, 1.0),
                clip,
            );
            let size = p.s(ICON_MD);
            widgets::bar_button(
                p,
                ui,
                hits,
                copy,
                Icon::Copy,
                size,
                WidgetId::SettingsButton(SettingsButton::Remote(what)),
                false,
                Some(tip.to_owned()),
                clip,
            );
            row = well.bottom() + p.s(SPACE[4]);
        }
        let expiry = p.styled(
            &format!("Single use. Expires in {} s.", pairing.seconds_left),
            CAPTION,
            None,
        );
        p.emit(&expiry, column, row, rgba(t.text_muted, 1.0), clip);
        row += expiry.height;
        y = row.max(y + side) + p.s(SPACE[5]);
    }

    y += p.s(SPACE[3]);
    let heading = p.styled("Devices", TITLE, None);
    p.emit(&heading, x, y, rgba(theme.foreground, 1.0), clip);
    y += heading.height + p.s(SPACE[4]);
    if view.devices.is_empty() {
        text(p, &mut y, "No device is paired.", 0.7);
    }
    for (i, device) in view.devices.iter().enumerate() {
        let i = i as u16;
        p.rect(
            Rect::new(x, y, w, p.hairline()),
            rgba(t.border, 1.0),
            None,
            0.0,
            clip,
        );
        y += p.s(SPACE[4]);
        let size = p.s(ICON_MD);
        let tone = if device.connected {
            t.accent
        } else {
            t.text_muted
        };
        p.icon(
            Icon::Smartphone,
            Rect::new(x, y, size, p.s(BODY_MEDIUM.line())),
            size,
            rgba(tone, 1.0),
            clip,
        );
        let inset = x + size + p.s(SPACE[3]);
        if state.remote.renaming.as_deref() == Some(device.id.as_str()) {
            let edit = state
                .edit
                .as_ref()
                .filter(|(id, _)| *id == WidgetId::SettingsField(NAME_FIELD))
                .map(|(_, edit)| edit);
            let rect = Rect::new(inset, y, p.s(240.0).min(w), p.s(metric_input_h()));
            controls::draw_text_field(
                p,
                hits,
                rect,
                &device.name,
                edit,
                "Device name",
                false,
                WidgetId::SettingsField(NAME_FIELD),
                clip,
            );
            y = rect.bottom() + p.s(SPACE[2]);
        } else {
            let name = p.styled(&device.name, BODY_MEDIUM, Some(w - p.s(SPACE[7])));
            p.emit(&name, inset, y, rgba(theme.foreground, 1.0), clip);
            y += name.height + p.s(SPACE[1]);
        }
        let lock = if device.lock { " · locked" } else { "" };
        let live = if device.connected {
            "Connected · "
        } else {
            ""
        };
        let meta = p.styled(
            &format!(
                "{live}Added {} · last connected {}{lock}",
                device.added, device.last_seen
            ),
            CAPTION,
            Some(w - p.s(SPACE[7])),
        );
        p.emit(&meta, inset, y, rgba(t.text_muted, 1.0), clip);
        y += meta.height + p.s(SPACE[3]);
        let permission = if device.read_only {
            "Read only"
        } else {
            "Full control"
        };
        let mut b = button(
            p,
            hits,
            inset,
            y,
            permission,
            ButtonStyle::Normal,
            RemoteButton::Permission(i),
        );
        b = button(
            p,
            hits,
            b.right() + gap,
            y,
            "Rename",
            ButtonStyle::Normal,
            RemoteButton::Rename(i),
        );
        if device.lock {
            b = button(
                p,
                hits,
                b.right() + gap,
                y,
                "Remove lock",
                ButtonStyle::Normal,
                RemoteButton::RemoveLock(i),
            );
        }
        if device.connected {
            b = button(
                p,
                hits,
                b.right() + gap,
                y,
                "Disconnect",
                ButtonStyle::Normal,
                RemoteButton::Disconnect,
            );
        }
        let armed = state.confirm == Some(ConfirmTarget::RevokeDevice(i));
        let (label, style) = if armed {
            ("Click again to revoke", ButtonStyle::Danger)
        } else {
            ("Revoke", ButtonStyle::Normal)
        };
        b = button(
            p,
            hits,
            b.right() + gap,
            y,
            label,
            style,
            RemoteButton::Revoke(i),
        );
        y = b.bottom() + p.s(SPACE[5]);
    }
    y - y0
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::Value;

    use super::*;

    fn state() -> SettingsState {
        let mut state = SettingsState::new(SettingsPage::Remote, Instant::now(), Value::Null);
        state.remote.view.devices.push(DeviceView {
            id: "d_1".to_owned(),
            name: "iPhone".to_owned(),
            read_only: false,
            added: String::new(),
            last_seen: String::new(),
            lock: false,
            connected: false,
        });
        state
    }

    fn press(state: &mut SettingsState, button: RemoteButton) -> Vec<SettingsAction> {
        let mut out = Outcome::default();
        press_button(state, button, &mut out);
        out.actions
    }

    #[test]
    fn turning_on_shows_the_command_first() {
        let mut s = state();
        assert!(press(&mut s, RemoteButton::TurnOn).is_empty());
        assert!(s.remote.confirming);
        assert_eq!(
            press(&mut s, RemoteButton::ConfirmOn),
            [SettingsAction::Remote(RemoteCommand::Enable)]
        );
    }

    #[test]
    fn address_and_code_can_be_copied() {
        let mut s = state();
        s.remote.view.status = Status::Ready("pc.ts.net:8443".into());
        s.remote.view.pairing = Some(PairingView {
            code: "ABCDE-12345".into(),
            url: String::new(),
            seconds_left: 60,
        });
        for (button, text) in [
            (RemoteButton::CopyAddress, "pc.ts.net:8443"),
            (RemoteButton::CopyCode, "ABCDE-12345"),
        ] {
            assert_eq!(
                press(&mut s, button).first(),
                Some(&SettingsAction::Copy(text.into()))
            );
        }
    }

    #[test]
    fn revoking_needs_two_clicks() {
        let mut s = state();
        assert!(press(&mut s, RemoteButton::Revoke(0)).is_empty());
        assert_eq!(
            press(&mut s, RemoteButton::Revoke(0)),
            [SettingsAction::Remote(RemoteCommand::Revoke("d_1".into()))]
        );
    }
}
