//! Remote in the app (SPEC 29): life cycle, the approval dialog, what the
//! phone sees and what it does. The UI thread never waits for the network,
//! the disk or Tailscale: those run on the `remote-*` threads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, KeyCode, KeyLocation, NamedKey, SmolStr};
use winit::window::UserAttentionType;

use super::{App, Prompt};
use crate::clipboard::paste_bytes;
use crate::config::RemoteConfig;
use crate::config::patch::ConfigPatch;
use crate::editor::{format_for_pty, guard_after_resize};
use crate::event::{TabId, UserEvent};
use crate::extensions::ExtensionId;
use crate::extensions::migrate::Step;
use crate::history::History;
use crate::input::mouse::{MouseAction, MouseButton, MouseReport, encode_mouse};
use crate::input::{KeyInput, KeyState, KeyboardMode, Mods, encode_key};
use crate::remote::devices::{DeviceBook, Permission, clean_name};
use crate::remote::protocol::{
    COLS_RANGE, ClientMsg, GroupInfo, HISTORY_ENTRIES, HistoryItem, KeyPress, QUERY_CHARS,
    ROWS_RANGE, ServerMsg, SessionInfo, ThemeColors,
};
use crate::remote::server::{ServerConfig, ServerEvent, ServerHandle};
use crate::remote::snapshot::TermCapture;
use crate::remote::tap::Outbox;
use crate::remote::{self, Ready, blocks, jobs, tailscale, web};
use crate::renderer::ProjectedRow;
use crate::scroll::alternate_scroll_bytes;
use crate::session::{TermSession, TermSize};
use crate::shell::profiles::Profile;
use crate::shell::record::AbsLine;
use crate::tabs::{Tab, TabActivity};
use crate::ui::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::ui::design::{LABEL, SPACE, metric_control_h, radius_lg};
use crate::ui::history_search::search;
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::remote::{DeviceView, PairingView, RemoteCommand, RemoteView, Status};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::toast::ToastKind;
use crate::ui::widgets::{self, ButtonKind, Painter};

/// What the confirmation dialog is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteAsk {
    /// Allow a new device.
    Pair,
    /// The title bar's indicator.
    Indicator,
    /// Installing a newer release (v1.7.1), which restarts xlr8.
    Update,
    /// About xlr8 (SPEC 40).
    About,
}

/// The indicator's buttons.
const CLOSE: u8 = 0;
const OPEN_SETTINGS: u8 = 1;
const DISCONNECT: u8 = 2;
const STOP: u8 = 3;

/// How often the phone's session list is compared, at most.
const SESSIONS_EVERY: Duration = Duration::from_millis(100);
/// Lines of wheel taken from one `scroll`.
const MAX_WHEEL: i32 = 20;
/// How often an open block list is sent again, at most.
const BLOCKS_EVERY: Duration = Duration::from_millis(500);
/// How long the approval dialog waits.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

const DENY: u8 = 0;
const READ_ONLY: u8 = 1;
const FULL: u8 = 2;

pub enum RemoteEvent {
    /// `remote-ts` finished, for the start with this generation.
    Prepared(u64, Result<Ready, String>),
    Server(u64, ServerEvent),
}

impl RemoteEvent {
    /// Whether it only asks for something: no window has to draw for it.
    pub fn is_query(&self) -> bool {
        matches!(self, Self::Server(_, ServerEvent::Message { msg, .. }) if is_query(msg))
    }
}

fn is_query(msg: &ClientMsg) -> bool {
    matches!(
        msg,
        ClientMsg::History { .. }
            | ClientMsg::Blocks { .. }
            | ClientMsg::Output { .. }
            | ClientMsg::List { .. }
            | ClientMsg::Read { .. }
            | ClientMsg::Changes { .. }
            | ClientMsg::Diff { .. }
            | ClientMsg::Log { .. }
            | ClientMsg::Commit { .. }
            | ClientMsg::Project { .. }
            | ClientMsg::Ports { .. }
            | ClientMsg::Share { .. }
            | ClientMsg::Unshare { .. }
            | ClientMsg::Kill { .. }
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteStatus {
    Starting,
    Ready { host: String },
    Failed(String),
}

/// The connected device.
pub struct Client {
    conn: u64,
    device_id: String,
    pub name: String,
    outbox: Arc<Outbox>,
}

/// A pairing request waiting for the user.
struct Ask {
    name: String,
    reply: SyncSender<Option<Permission>>,
    until: Instant,
}

/// The pairing offer shown in Settings.
#[derive(Debug, Clone)]
pub struct Offer {
    pub code: String,
    pub expires: Instant,
}

/// The block list the phone has open.
struct BlockWatch {
    tab: TabId,
    sent: Option<ServerMsg>,
    compared_at: Option<Instant>,
}

/// Exists only while Remote is on.
pub struct RemoteState {
    pub status: RemoteStatus,
    /// The configuration it was started with.
    config: RemoteConfig,
    generation: u64,
    server: Option<ServerHandle>,
    pub book: Option<DeviceBook>,
    pub client: Option<Client>,
    pub pairing: Option<Offer>,
    /// The terminal sized by the phone.
    sized: Option<TabId>,
    ask: Option<Ask>,
    sessions_sent: Option<ServerMsg>,
    theme_sent: Option<ServerMsg>,
    compared_at: Option<Instant>,
    size_sent: Option<TermSize>,
    blocks: Option<BlockWatch>,
    /// The `remote-files` thread, started by the first request.
    jobs: jobs::Jobs,
    /// Terminals whose shell line holds text the phone typed and did not run.
    typed: HashSet<TabId>,
    /// Terminals the phone asked for, still spawning.
    spawning: HashSet<TabId>,
}

/// The bytes of a key pressed on the phone, for the terminal's mode.
pub fn key_bytes(press: &KeyPress, mode: &KeyboardMode) -> Option<Vec<u8>> {
    let named = match press.key.as_str() {
        "Enter" => Some((NamedKey::Enter, KeyCode::Enter)),
        "Tab" => Some((NamedKey::Tab, KeyCode::Tab)),
        "Escape" => Some((NamedKey::Escape, KeyCode::Escape)),
        "Backspace" => Some((NamedKey::Backspace, KeyCode::Backspace)),
        "Delete" => Some((NamedKey::Delete, KeyCode::Delete)),
        "Insert" => Some((NamedKey::Insert, KeyCode::Insert)),
        "Home" => Some((NamedKey::Home, KeyCode::Home)),
        "End" => Some((NamedKey::End, KeyCode::End)),
        "PageUp" => Some((NamedKey::PageUp, KeyCode::PageUp)),
        "PageDown" => Some((NamedKey::PageDown, KeyCode::PageDown)),
        "ArrowUp" => Some((NamedKey::ArrowUp, KeyCode::ArrowUp)),
        "ArrowDown" => Some((NamedKey::ArrowDown, KeyCode::ArrowDown)),
        "ArrowLeft" => Some((NamedKey::ArrowLeft, KeyCode::ArrowLeft)),
        "ArrowRight" => Some((NamedKey::ArrowRight, KeyCode::ArrowRight)),
        "F1" => Some((NamedKey::F1, KeyCode::F1)),
        "F2" => Some((NamedKey::F2, KeyCode::F2)),
        "F3" => Some((NamedKey::F3, KeyCode::F3)),
        "F4" => Some((NamedKey::F4, KeyCode::F4)),
        "F5" => Some((NamedKey::F5, KeyCode::F5)),
        "F6" => Some((NamedKey::F6, KeyCode::F6)),
        "F7" => Some((NamedKey::F7, KeyCode::F7)),
        "F8" => Some((NamedKey::F8, KeyCode::F8)),
        "F9" => Some((NamedKey::F9, KeyCode::F9)),
        "F10" => Some((NamedKey::F10, KeyCode::F10)),
        "F11" => Some((NamedKey::F11, KeyCode::F11)),
        "F12" => Some((NamedKey::F12, KeyCode::F12)),
        _ => None,
    };
    let mods = Mods {
        lctrl: press.ctrl,
        lalt: press.alt,
        lshift: press.shift,
        ..Mods::default()
    };
    let (key, physical, text) = match named {
        Some((name, code)) => {
            let text = match name {
                NamedKey::Enter => Some("\r"),
                NamedKey::Tab => Some("\t"),
                NamedKey::Escape => Some("\x1b"),
                NamedKey::Backspace => Some("\x08"),
                _ => None,
            };
            (Key::Named(name), Some(code), text.map(str::to_owned))
        }
        None => {
            let mut chars = press.key.chars();
            let (c, None) = (chars.next()?, chars.next()) else {
                return None;
            };
            if c.is_control() {
                return None;
            }
            if c == ' ' {
                let text = if press.ctrl { "\0" } else { " " };
                (
                    Key::Named(NamedKey::Space),
                    Some(KeyCode::Space),
                    Some(text.to_owned()),
                )
            } else {
                // Ctrl+letter types the control character, as a keyboard does.
                let typed = if press.ctrl && c.is_ascii_alphabetic() {
                    char::from(c.to_ascii_lowercase() as u8 & 0x1f)
                } else {
                    c
                };
                (
                    Key::Character(SmolStr::new(c.to_string())),
                    physical_key(c),
                    Some(typed.to_string()),
                )
            }
        }
    };
    let input = KeyInput {
        key: &key,
        text: text.as_deref(),
        physical,
        key_without_mods: Some(&key),
        location: KeyLocation::Standard,
        mods,
        state: KeyState::Press,
    };
    let mut bytes = encode_key(&input, mode)?;
    // A phone's Alt is always Meta. On macOS the keyboard's Option composes
    // characters instead, so the encoder leaves the prefix out there.
    if press.alt && !bytes.starts_with(b"\x1b") {
        bytes.insert(0, 0x1b);
    }
    // Programs that asked for key releases get one too.
    if let Some(release) = encode_key(
        &KeyInput {
            state: KeyState::Release,
            text: None,
            ..input
        },
        mode,
    ) {
        bytes.extend(release);
    }
    Some(bytes)
}

/// The US-layout position of a letter or digit, for win32-input-mode.
fn physical_key(c: char) -> Option<KeyCode> {
    const LETTERS: [KeyCode; 26] = [
        KeyCode::KeyA,
        KeyCode::KeyB,
        KeyCode::KeyC,
        KeyCode::KeyD,
        KeyCode::KeyE,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyI,
        KeyCode::KeyJ,
        KeyCode::KeyK,
        KeyCode::KeyL,
        KeyCode::KeyM,
        KeyCode::KeyN,
        KeyCode::KeyO,
        KeyCode::KeyP,
        KeyCode::KeyQ,
        KeyCode::KeyR,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyU,
        KeyCode::KeyV,
        KeyCode::KeyW,
        KeyCode::KeyX,
        KeyCode::KeyY,
        KeyCode::KeyZ,
    ];
    const DIGITS: [KeyCode; 10] = [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    if c.is_ascii_alphabetic() {
        LETTERS
            .get(usize::from(c.to_ascii_lowercase() as u8 - b'a'))
            .copied()
    } else {
        c.to_digit(10).and_then(|d| DIGITS.get(d as usize).copied())
    }
}

/// What the wheel over the middle of the screen types: mouse reports for a
/// program that asked for the mouse, arrows for one in the alternate screen
/// with alternate scroll, nothing otherwise. As the PC's wheel.
fn wheel_bytes(lines: i32, mode: TermMode, size: TermSize) -> Vec<u8> {
    let lines = lines.clamp(-MAX_WHEEL, MAX_WHEEL);
    if mode.intersects(TermMode::MOUSE_MODE) {
        let button = if lines > 0 {
            MouseButton::WheelUp
        } else {
            MouseButton::WheelDown
        };
        let report = MouseReport {
            button: Some(button),
            action: MouseAction::Press,
            col: size.cols / 2,
            line: size.rows / 2,
            mods: Mods::default(),
        };
        return encode_mouse(&report, mode)
            .map_or_else(Vec::new, |b| b.repeat(lines.unsigned_abs() as usize));
    }
    if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        return alternate_scroll_bytes(lines, mode.contains(TermMode::APP_CURSOR));
    }
    Vec::new()
}

/// Erases the shell's input line, for the next whole command.
fn erase_line(shell: crate::shell::profiles::ShellKind, mode: &KeyboardMode) -> Vec<u8> {
    use crate::shell::profiles::ShellKind;
    match shell {
        ShellKind::Bash | ShellKind::Zsh | ShellKind::Fish => b"\x05\x15".to_vec(),
        // PSReadLine's `RevertLine`, and `cmd`.
        _ => key_bytes(
            &KeyPress {
                key: "Escape".to_owned(),
                ctrl: false,
                alt: false,
                shift: false,
            },
            mode,
        )
        .unwrap_or_default(),
    }
}

fn history_items(
    history: &History,
    query: &str,
    project: Option<&Path>,
    now: u64,
) -> Vec<HistoryItem> {
    search(history, query, project, now, HISTORY_ENTRIES)
        .into_iter()
        .map(|entry| HistoryItem {
            command: entry.command.clone(),
            project: project.is_some_and(|root| entry.projects.iter().any(|u| u.root == root)),
        })
        .collect()
}

fn theme_colors(theme: &crate::config::theme::Theme) -> ThemeColors {
    let a = &theme.ansi;
    let background = theme.background;
    ThemeColors {
        background: background.to_string(),
        foreground: theme
            .terminal_foreground
            .unwrap_or(theme.foreground)
            .to_string(),
        cursor: theme.cursor.to_string(),
        selection: theme.selection_background.to_string(),
        ansi: [
            a.black,
            a.red,
            a.green,
            a.yellow,
            a.blue,
            a.magenta,
            a.cyan,
            a.white,
            a.bright_black,
            a.bright_red,
            a.bright_green,
            a.bright_yellow,
            a.bright_blue,
            a.bright_magenta,
            a.bright_cyan,
            a.bright_white,
        ]
        .map(|c| c.to_string())
        .to_vec(),
        panel: theme.ui.surface.to_string(),
        border: theme.ui.border.to_string(),
        muted: theme.ui.text_muted.to_string(),
        accent: theme.ui.accent.to_string(),
        dark: u32::from(background.0) + u32::from(background.1) + u32::from(background.2) < 382,
    }
}

impl App {
    /// Starts or stops Remote to match the configuration. Cheap when nothing
    /// changed; never starts in a bench or without owning the session.
    pub(super) fn remote_sync(&mut self) {
        // `--bench remote` runs its own server.
        if self.bench.is_some() {
            return;
        }
        let mut wanted = self.settings.config.remote;
        // While `config.json` does not parse, nobody said that it is on.
        wanted.enabled &=
            self.extension_on(ExtensionId::Remote) && self.extensions_step != Step::Broken;
        let running = self.remote.as_ref().map(|r| r.config);
        match (wanted.enabled, running) {
            (false, None) => {}
            (true, Some(config)) if config == wanted => {}
            // Only the sharing switch: the phone stays connected.
            (true, Some(config))
                if RemoteConfig {
                    share_ports: wanted.share_ports,
                    ..config
                } == wanted =>
            {
                if let Some(state) = &mut self.remote {
                    state.config = wanted;
                    if !wanted.share_ports
                        && let Some(book) = &state.book
                    {
                        remote::remove_shares(book.clone());
                    }
                }
            }
            (false, Some(_)) => self.remote_shutdown(true),
            (true, Some(_)) => {
                self.remote_shutdown(false);
                self.remote_start(wanted);
            }
            (true, None) => self.remote_start(wanted),
        }
    }

    /// Why this window cannot run Remote, if it cannot.
    pub(super) fn remote_blocked(&self) -> Option<&'static str> {
        if self.session_store.is_none() {
            Some("Remote is owned by another xlr8 window")
        } else if self.data_dir.is_none() {
            Some("No data directory: Remote is not available")
        } else {
            None
        }
    }

    fn new_remote_state(&mut self, config: RemoteConfig) -> RemoteState {
        self.remote_generation += 1;
        RemoteState {
            status: RemoteStatus::Starting,
            config,
            generation: self.remote_generation,
            server: None,
            book: None,
            client: None,
            pairing: None,
            sized: None,
            ask: None,
            sessions_sent: None,
            theme_sent: None,
            compared_at: None,
            size_sent: None,
            blocks: None,
            jobs: jobs::Jobs::default(),
            typed: HashSet::new(),
            spawning: HashSet::new(),
        }
    }

    /// `--bench remote`: a server on a free port, without Tailscale.
    pub(super) fn remote_bench_server(&mut self, book: DeviceBook) -> Option<u16> {
        let mut state = self.new_remote_state(self.settings.config.remote);
        state.config.local_port = 0;
        let ready = Ready {
            book,
            host: crate::bench_remote::HOST.to_owned(),
        };
        let generation = state.generation;
        self.remote = Some(Box::new(state));
        self.on_remote_ready(generation, Ok(ready));
        self.remote
            .as_ref()?
            .server
            .as_ref()
            .map(ServerHandle::port)
    }

    fn remote_start(&mut self, config: RemoteConfig) {
        let mut state = self.new_remote_state(config);
        let generation = state.generation;
        if let Some(why) = self.remote_blocked() {
            state.status = RemoteStatus::Failed(why.to_owned());
        } else if let Some(data_dir) = self.data_dir.clone() {
            let proxy = self.proxy.clone();
            let started = remote::prepare(data_dir, config, move |result| {
                let _ = proxy.send_event(UserEvent::Remote(Box::new(RemoteEvent::Prepared(
                    generation, result,
                ))));
            });
            if let Err(err) = started {
                state.status = RemoteStatus::Failed(format!("Cannot start Remote: {err}"));
            }
        }
        self.remote = Some(Box::new(state));
        self.schedule_redraw();
    }

    /// Stops everything; with `route`, also removes the Serve route.
    fn remote_shutdown(&mut self, route: bool) {
        self.remote_release_size();
        let Some(mut state) = self.remote.take() else {
            return;
        };
        if let Some(mut server) = state.server.take() {
            server.stop();
        }
        if route && let Some(book) = state.book.take() {
            remote::remove_route(book, state.config.local_port);
        }
        if matches!(self.prompt, Prompt::RemoteConfirm(_)) {
            self.prompt = Prompt::None;
        }
        self.schedule_redraw();
    }

    /// Writes `remote.enabled` and applies it at once.
    pub(super) fn set_remote_enabled(&mut self, enabled: bool) {
        self.settings.config.remote.enabled = enabled;
        self.remote_kept_closed = false;
        let patch = ConfigPatch::for_value(
            vec!["remote".to_owned(), "enabled".to_owned()],
            serde_json::Value::Bool(enabled),
        );
        self.send_settings_job(crate::ui::settings::worker::SettingsJob::Patch(patch));
        self.remote_sync();
        self.schedule_redraw();
    }

    /// What turning the extension off closes.
    pub(super) fn remote_work(&self) -> Vec<String> {
        let state = self.remote.as_ref();
        let Some(state) = state.filter(|s| !matches!(s.status, RemoteStatus::Failed(_))) else {
            return Vec::new();
        };
        vec![match &state.client {
            Some(client) => format!("Remote access, with 1 device connected: {}", client.name),
            None => "Remote access, with no device connected".to_owned(),
        }]
    }

    /// Turns the access off with the extension. The approved devices stay.
    pub(super) fn remote_off(&mut self) {
        self.remote_keep_closed();
        self.remote_shutdown(true);
    }

    /// The extension never opens the access by itself: the user does.
    pub(super) fn remote_keep_closed(&mut self) {
        if self.settings.config.remote.enabled {
            self.set_remote_enabled(false);
            self.remote_kept_closed = true;
        }
    }

    /// Whether the `remote.enabled` just read is the one from before
    /// [`Self::remote_keep_closed`], which the file still has.
    pub(super) fn remote_held(&mut self, enabled: bool) -> bool {
        self.remote_kept_closed &= enabled;
        self.remote_kept_closed
    }

    /// Settings' retry after a failed start.
    pub(super) fn remote_retry(&mut self) {
        self.remote_shutdown(false);
        self.remote_sync();
    }

    pub(super) fn on_remote_event(&mut self, event: RemoteEvent) {
        match event {
            RemoteEvent::Prepared(generation, result) => self.on_remote_ready(generation, result),
            RemoteEvent::Server(generation, event) => {
                if self
                    .remote
                    .as_ref()
                    .is_some_and(|r| r.generation == generation)
                {
                    self.on_server_event(event);
                }
            }
        }
    }

    fn on_remote_ready(&mut self, generation: u64, result: Result<Ready, String>) {
        let proxy = self.proxy.clone();
        let Some(state) = self.remote.as_mut().filter(|r| r.generation == generation) else {
            return;
        };
        let started = result.and_then(|ready| {
            let config = ServerConfig {
                port: state.config.local_port,
                host: ready.host.clone(),
                origins: remote::origins(),
                pc: crate::shell::marks::local_hostname(),
            };
            let sink = remote::sink(move |event| {
                let _ = proxy.send_event(UserEvent::Remote(Box::new(RemoteEvent::Server(
                    generation, event,
                ))));
            });
            state.book = Some(ready.book.clone());
            ServerHandle::start(config, ready.book, sink)
                .map(|server| (server, ready.host))
                .map_err(|err| format!("Cannot listen on port {}: {err}", state.config.local_port))
        });
        match started {
            Ok((server, host)) => {
                log::info!("remote: listening");
                state.server = Some(server);
                state.status = RemoteStatus::Ready { host };
            }
            Err(why) => {
                log::warn!("remote: {why}");
                state.status = RemoteStatus::Failed(why.clone());
                self.push_toast(ToastKind::Error, format!("Remote: {why}"));
            }
        }
        self.schedule_redraw();
    }

    fn on_server_event(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::PairRequest { name, reply, .. } => {
                if let Some(state) = &mut self.remote {
                    state.pairing = None;
                    state.ask = Some(Ask {
                        name,
                        reply,
                        until: Instant::now() + ANSWER_WITHIN,
                    });
                }
                if let Some(window) = &self.window {
                    window.request_user_attention(Some(UserAttentionType::Informational));
                }
                self.remote_show_ask();
            }
            ServerEvent::Connected {
                conn,
                device_id,
                name,
                outbox,
                ..
            } => {
                self.remote_release_size();
                let toast = format!("{name} connected");
                if let Some(state) = &mut self.remote {
                    state.client = Some(Client {
                        conn,
                        device_id,
                        name,
                        outbox,
                    });
                    state.sessions_sent = None;
                    state.theme_sent = None;
                    state.compared_at = None;
                    state.blocks = None;
                }
                self.push_toast(ToastKind::Info, toast);
            }
            ServerEvent::Message { conn, msg } => {
                let query = is_query(&msg);
                self.on_remote_message(conn, msg);
                // Answering the phone changes nothing on this screen.
                if query {
                    return;
                }
            }
            ServerEvent::Disconnected { conn } => {
                if self.client_outbox(conn).is_some() {
                    self.remote_release_size();
                    if let Some(state) = &mut self.remote {
                        state.client = None;
                        state.blocks = None;
                    }
                }
            }
            ServerEvent::Changed => {
                // A revoke or downgrade done while the phone held a size.
                let read_only = self.remote.as_ref().is_some_and(|r| {
                    let (Some(client), Some(book)) = (&r.client, &r.book) else {
                        return false;
                    };
                    book.read(|s| {
                        s.get(&client.device_id)
                            .is_none_or(|d| d.permission == Permission::ReadOnly)
                    })
                });
                if read_only {
                    self.remote_release_size();
                }
            }
        }
        self.schedule_redraw();
    }

    /// The connected device's permission now.
    fn remote_permission(&self) -> Option<Permission> {
        let state = self.remote.as_ref()?;
        let id = &state.client.as_ref()?.device_id;
        state
            .book
            .as_ref()?
            .read(|s| s.get(id).map(|d| d.permission))
    }

    fn client_outbox(&self, conn: u64) -> Option<Arc<Outbox>> {
        self.remote
            .as_ref()?
            .client
            .as_ref()
            .filter(|c| c.conn == conn)
            .map(|c| Arc::clone(&c.outbox))
    }

    /// Shows the approval dialog once no other prompt is up.
    fn remote_show_ask(&mut self) {
        if !matches!(self.prompt, Prompt::None) {
            return;
        }
        let Some(ask) = self.remote.as_ref().and_then(|r| r.ask.as_ref()) else {
            return;
        };
        self.prompt = Prompt::RemoteConfirm(Box::new(ConfirmDialog {
            title: format!("Allow \"{}\" to control this computer?", ask.name),
            message: Some(
                "With full control it can run any command. Only allow a phone you hold.".to_owned(),
            ),
            warning: None,
            // The first is the default: Deny.
            buttons: vec![
                DialogButton::new("Deny", ButtonKind::Secondary),
                DialogButton::new("Read only", ButtonKind::Secondary),
                DialogButton::new("Full control", ButtonKind::Primary),
            ],
            cancel: DENY,
            dont_ask: None,
            purpose: RemoteAsk::Pair,
        }));
        self.schedule_redraw();
    }

    /// The title bar's indicator: what can be done with the connection.
    pub(super) fn open_remote_indicator(&mut self) {
        let Some(name) = self.remote_client_name() else {
            return;
        };
        let title = format!("{name} is connected");
        self.prompt = Prompt::RemoteConfirm(Box::new(ConfirmDialog {
            title,
            message: None,
            warning: None,
            buttons: vec![
                DialogButton::new("Close", ButtonKind::Secondary),
                DialogButton::new("Remote settings", ButtonKind::Secondary),
                DialogButton::new("Disconnect", ButtonKind::Secondary),
                DialogButton::new("Stop Remote", ButtonKind::Danger),
            ],
            cancel: CLOSE,
            dont_ask: None,
            purpose: RemoteAsk::Indicator,
        }));
        self.schedule_redraw();
    }

    /// A button of either Remote dialog.
    pub(super) fn remote_confirm_button(&mut self, button: u8, event_loop: &ActiveEventLoop) {
        let purpose = match &self.prompt {
            Prompt::RemoteConfirm(dialog) => dialog.purpose,
            _ => return,
        };
        if purpose == RemoteAsk::Update {
            self.answer_update(button, event_loop);
            return;
        }
        if purpose == RemoteAsk::About {
            self.answer_about(button);
            return;
        }
        if purpose == RemoteAsk::Indicator {
            if button > STOP {
                return;
            }
            self.prompt = Prompt::None;
            match button {
                OPEN_SETTINGS => self.open_settings(SettingsPage::Remote),
                DISCONNECT => self.remote_disconnect(),
                STOP => self.set_remote_enabled(false),
                _ => {}
            }
            self.schedule_redraw();
            return;
        }
        let permission = match button {
            DENY => None,
            READ_ONLY => Some(Permission::ReadOnly),
            FULL => Some(Permission::Full),
            _ => return,
        };
        self.prompt = Prompt::None;
        if let Some(ask) = self.remote.as_mut().and_then(|r| r.ask.take()) {
            let _ = ask.reply.try_send(permission);
        }
        self.schedule_redraw();
    }

    /// «Pair a device» and its cancel.
    pub(super) fn remote_pair(&mut self, open: bool) {
        let Some(state) = &mut self.remote else {
            return;
        };
        let Some(server) = &state.server else {
            return;
        };
        if open {
            state.pairing = server.start_pairing().map(|p| Offer {
                code: p.code,
                expires: p.expires,
            });
        } else {
            server.cancel_pairing();
            state.pairing = None;
        }
        self.schedule_redraw();
    }

    /// Ends the phone's session, keeping Remote on.
    pub(super) fn remote_disconnect(&mut self) {
        if let Some(server) = self.remote.as_ref().and_then(|r| r.server.as_ref()) {
            server.disconnect();
        }
    }

    /// Applies an edit of the device list to the open connection.
    pub(super) fn remote_edit_devices(
        &mut self,
        edit: impl FnOnce(&mut crate::remote::devices::DeviceStore),
    ) {
        let Some(state) = &self.remote else {
            return;
        };
        let Some(book) = &state.book else {
            return;
        };
        book.update(edit);
        if let Some(server) = &state.server {
            server.devices_changed();
        }
        self.on_server_event(ServerEvent::Changed);
    }

    /// The name of the connected device, for the title bar.
    pub(super) fn remote_client_name(&self) -> Option<&str> {
        self.remote
            .as_ref()?
            .client
            .as_ref()
            .map(|c| c.name.as_str())
    }

    /// The terminal the phone sized, for the window's notice.
    pub(super) fn remote_sized_tab(&self) -> Option<TabId> {
        self.remote.as_ref()?.sized
    }

    /// Gives the sized terminal back its PC size, with one resize.
    pub(super) fn remote_release_size(&mut self) {
        let Some(id) = self.remote.as_mut().and_then(|r| r.sized.take()) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.session.release_remote_size();
        }
        if let Some(client) = self.remote.as_ref().and_then(|r| r.client.as_ref()) {
            client.outbox.set_fitted(false);
            client.outbox.refresh();
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.damage_all();
        }
        self.schedule_redraw();
    }

    /// Housekeeping after each batch of events. Returns when to run again.
    pub(super) fn remote_tick(&mut self, now: Instant) -> Option<Instant> {
        if self.first_frame.is_some() {
            self.remote_sync();
        }
        let countdown = self.remote_settings_sync(now);
        let Some(state) = self.remote.as_mut() else {
            return countdown;
        };
        if state.ask.as_ref().is_some_and(|a| now >= a.until) {
            state.ask = None;
            if matches!(self.prompt, Prompt::RemoteConfirm(_)) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
        }
        self.remote_show_ask();
        let state = self.remote.as_mut()?;
        let mut wake = [countdown, state.ask.as_ref().map(|a| a.until)]
            .into_iter()
            .flatten()
            .min();
        if let Some(offer) = &state.pairing {
            if now >= offer.expires {
                state.pairing = None;
                self.schedule_redraw();
            } else {
                wake = [wake, Some(offer.expires)].into_iter().flatten().min();
            }
        }
        // Typed in from the PC: the size is the PC's again.
        let sized = self.remote.as_ref()?.sized;
        if let Some(id) = sized
            && self
                .tabs
                .get(id)
                .is_none_or(|t| t.session.take_local_input())
        {
            self.remote_release_size();
        }
        let again = self.remote_publish(now);
        let blocks = self.remote_publish_blocks(now);
        [wake, again, blocks].into_iter().flatten().min()
    }

    /// Sends the session list, the theme and size changes when they differ.
    fn remote_publish(&mut self, now: Instant) -> Option<Instant> {
        let state = self.remote.as_ref()?;
        let client = state.client.as_ref()?;
        let outbox = Arc::clone(&client.outbox);
        if let Some(id) = outbox.watching() {
            let size = self.tabs.get(TabId(id)).map(|t| t.session.size());
            match size {
                None => outbox.stop_watching(),
                Some(size) if state.size_sent != Some(size) => {
                    outbox.refresh();
                    self.remote.as_mut()?.size_sent = Some(size);
                }
                Some(_) => {}
            }
        }
        let state = self.remote.as_ref()?;
        if let Some(at) = state.compared_at
            && now < at + SESSIONS_EVERY
        {
            return Some(at + SESSIONS_EVERY);
        }
        let theme = ServerMsg::Theme(theme_colors(&self.settings.theme));
        let sessions = self.remote_sessions();
        let state = self.remote.as_mut()?;
        state.compared_at = Some(now);
        for (message, sent) in [
            (theme, &mut state.theme_sent),
            (sessions, &mut state.sessions_sent),
        ] {
            if sent.as_ref() != Some(&message) {
                outbox.send(&message);
                *sent = Some(message);
            }
        }
        None
    }

    /// The open block list, when it changed: at most every 500 ms.
    fn remote_publish_blocks(&mut self, now: Instant) -> Option<Instant> {
        let state = self.remote.as_ref()?;
        let outbox = Arc::clone(&state.client.as_ref()?.outbox);
        let watch = state.blocks.as_ref()?;
        if let Some(at) = watch.compared_at
            && now < at + BLOCKS_EVERY
        {
            return Some(at + BLOCKS_EVERY);
        }
        let message = self.remote_blocks(watch.tab);
        let state = self.remote.as_mut()?;
        // The terminal was closed.
        let Some(message) = message else {
            state.blocks = None;
            return None;
        };
        let watch = state.blocks.as_mut()?;
        watch.compared_at = Some(now);
        if watch.sent.as_ref() != Some(&message) {
            outbox.send(&message);
            watch.sent = Some(message);
        }
        None
    }

    fn remote_blocks(&self, id: TabId) -> Option<ServerMsg> {
        let tab = self.remote_terminal(id.0)?;
        let home = self.home_dir.as_deref();
        let log = tab
            .session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(ServerMsg::Blocks {
            tab: id.0,
            integrated: log.is_integrated(),
            items: blocks::items(log.records().iter(), |cwd| {
                crate::ui::statusbar::abbreviate_cwd(cwd, home, 60)
            }),
        })
    }

    /// The answer to `output`, or why there is none.
    fn remote_output(&self, seq: u64, tab: &Tab, block: u64) -> ServerMsg {
        // A full-screen program hides the grid the commands printed on.
        if tab.session.mode().contains(TermMode::ALT_SCREEN) {
            return ServerMsg::error(
                Some(seq),
                "full_screen",
                "Not available while a full-screen program runs",
            );
        }
        let record = tab
            .session
            .command_log()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records()
            .iter()
            .rev()
            .find(|r| r.id == block)
            .cloned();
        let output = match record {
            Some(record) => tab
                .session
                .with_grid(|term, lines| blocks::output(term, &record, lines)),
            None => blocks::Output {
                gone: true,
                ..blocks::Output::default()
            },
        };
        ServerMsg::Output {
            seq,
            tab: tab.id.0,
            block,
            text: output.text,
            truncated: output.truncated,
            gone: output.gone,
        }
    }

    fn remote_sessions(&self) -> ServerMsg {
        let home = self.home_dir.as_deref();
        let info = |tab: &Tab| SessionInfo {
            tab: tab.id.0,
            title: tab.display_title(),
            profile: tab.profile.name.clone(),
            // An SSH tab shows its `host:~/dir`, not a folder here.
            cwd: tab.cwd.as_deref().map_or_else(
                || tab.remote_title.clone().unwrap_or_default(),
                |cwd| crate::ui::statusbar::abbreviate_cwd(cwd, home, 60),
            ),
            command: tab.running_command.clone(),
            activity: tab.activity != TabActivity::None,
            brand: tab.brand().map(|b| b.name()),
            ssh: tab.session.ssh().is_some(),
        };
        let groups = self
            .groups
            .iter()
            .map(|g| GroupInfo {
                group: g.id,
                name: g.name.clone(),
                sessions: self
                    .tabs
                    .tabs()
                    .iter()
                    .filter(|t| t.group == g.id && !t.is_viewer())
                    .map(info)
                    .collect(),
            })
            .filter(|g| !g.sessions.is_empty())
            .collect();
        ServerMsg::Sessions {
            groups,
            profiles: self
                .visible_profiles()
                .into_iter()
                .map(|p| p.name)
                .collect(),
        }
    }

    fn remote_terminal(&self, tab: u64) -> Option<&Tab> {
        self.tabs.get(TabId(tab)).filter(|t| !t.is_viewer())
    }

    /// A message the server already allowed for the device's permission.
    fn on_remote_message(&mut self, conn: u64, msg: ClientMsg) {
        let Some(outbox) = self.client_outbox(conn) else {
            return;
        };
        let seq = msg.seq();
        let reject = |code: &str, message: &str| {
            outbox.send(&ServerMsg::error(seq, code, message));
        };
        // Asked again here: a revoke or downgrade may have happened while the
        // message waited for the UI thread.
        if !msg.read_only_allowed() && self.remote_permission() != Some(Permission::Full) {
            reject("read_only", "This device can only watch");
            return;
        }
        let gone = || reject("no_terminal", "That terminal is closed");
        match msg {
            ClientMsg::Pair { .. }
            | ClientMsg::Auth { .. }
            | ClientMsg::Unlock { .. }
            | ClientMsg::LockSet { .. } => {}
            ClientMsg::Open { tab, .. } => {
                if let Some(state) = &mut self.remote
                    && state.blocks.as_ref().is_some_and(|b| b.tab.0 != tab)
                {
                    state.blocks = None;
                }
                if self.remote_sized_tab().is_some_and(|id| id.0 != tab) {
                    self.remote_release_size();
                }
                let Some(t) = self.remote_terminal(tab) else {
                    gone();
                    return;
                };
                let source = Arc::new(TermCapture {
                    term: t.session.shared_term(),
                    tap: t.session.remote_tap(),
                });
                let size = t.session.size();
                outbox.watch(tab, source);
                if let Some(state) = &mut self.remote {
                    state.size_sent = Some(size);
                }
            }
            ClientMsg::Leave { .. } => {
                if let Some(state) = &mut self.remote {
                    state.blocks = None;
                }
                self.remote_release_size();
                outbox.stop_watching();
            }
            ClientMsg::Key { tab, press, .. } => {
                let Some(t) = self.remote_terminal(tab) else {
                    gone();
                    return;
                };
                let Some(bytes) = key_bytes(&press, &t.session.keyboard_mode()) else {
                    reject("bad_key", "That key is not supported");
                    return;
                };
                let ends_line = press.key == "Enter" || (press.ctrl && press.key == "c");
                t.session.write_remote(&bytes);
                self.remote_note_typed(tab, !ends_line);
            }
            ClientMsg::Run { tab, text, .. } => {
                if self.remote_terminal(tab).is_none() {
                    gone();
                    return;
                }
                self.remote_run(TabId(tab), &text);
            }
            ClientMsg::Paste { tab, text, .. } => {
                let Some(t) = self.remote_terminal(tab) else {
                    gone();
                    return;
                };
                let bracketed = t.session.mode().contains(TermMode::BRACKETED_PASTE);
                t.session
                    .write_remote_in_background(paste_bytes(&text, bracketed));
                self.remote_note_typed(tab, true);
            }
            ClientMsg::Fit {
                tab, cols, rows, ..
            } => {
                if self.remote_terminal(tab).is_none() {
                    gone();
                    return;
                }
                if self.remote_sized_tab().is_some_and(|id| id.0 != tab) {
                    self.remote_release_size();
                }
                let size = TermSize {
                    cols: cols.clamp(COLS_RANGE.0, COLS_RANGE.1),
                    rows: rows.clamp(ROWS_RANGE.0, ROWS_RANGE.1),
                };
                if let Some(t) = self.tabs.get_mut(TabId(tab)) {
                    t.session.set_remote_size(size);
                }
                if let Some(state) = &mut self.remote {
                    state.sized = Some(TabId(tab));
                    state.size_sent = Some(size);
                }
                outbox.set_fitted(true);
                outbox.refresh();
                if let Some(renderer) = &mut self.renderer {
                    renderer.damage_all();
                }
                self.schedule_redraw();
            }
            ClientMsg::History { seq, tab, query } => {
                let Some(t) = self.remote_terminal(tab) else {
                    gone();
                    return;
                };
                outbox.send(&self.remote_history(seq, t.project_root.as_deref(), &query));
            }
            ClientMsg::Blocks { tab, on, .. } => {
                if on && self.remote_terminal(tab).is_none() {
                    gone();
                    return;
                }
                if let Some(state) = &mut self.remote {
                    // The list itself goes out with the next publish.
                    state.blocks = on.then_some(BlockWatch {
                        tab: TabId(tab),
                        sent: None,
                        compared_at: None,
                    });
                }
            }
            ClientMsg::Output {
                seq, tab, block, ..
            } => {
                let Some(t) = self.remote_terminal(tab) else {
                    gone();
                    return;
                };
                outbox.send(&self.remote_output(seq, t, block));
            }
            ClientMsg::Scroll { tab, lines, .. } => {
                let Some(t) = self.remote_terminal(tab) else {
                    gone();
                    return;
                };
                let bytes = wheel_bytes(lines, t.session.mode(), t.session.size());
                if !bytes.is_empty() {
                    t.session.write_remote(&bytes);
                }
            }
            ClientMsg::List { seq, tab, path } => {
                self.remote_job(&outbox, seq, tab, jobs::Kind::List { path });
            }
            ClientMsg::Read {
                seq,
                tab,
                path,
                offset,
            } => {
                self.remote_job(&outbox, seq, tab, jobs::Kind::Read { path, offset });
            }
            ClientMsg::Changes { seq, tab } => {
                self.remote_job(&outbox, seq, tab, jobs::Kind::Changes);
            }
            ClientMsg::Diff {
                seq,
                tab,
                path,
                staged,
                commit,
            } => {
                let kind = jobs::Kind::Diff {
                    path,
                    staged,
                    commit,
                };
                self.remote_job(&outbox, seq, tab, kind);
            }
            ClientMsg::Log { seq, tab } => self.remote_job(&outbox, seq, tab, jobs::Kind::Log),
            ClientMsg::Commit { seq, tab, hash } => {
                self.remote_job(&outbox, seq, tab, jobs::Kind::Commit { hash });
            }
            ClientMsg::Project { seq, tab } => {
                let cwd = self.remote_terminal(tab).and_then(|t| t.cwd.clone());
                let (Some(cwd), Some(data_dir)) = (cwd, self.data_dir.clone()) else {
                    reject("no_folder", "This terminal has no folder to show");
                    return;
                };
                self.remote_job(&outbox, seq, tab, jobs::Kind::Project { cwd, data_dir });
            }
            ClientMsg::Ports { seq } => self.remote_web(&outbox, seq, web::Action::List),
            ClientMsg::Share { seq, port } => {
                self.remote_web(&outbox, seq, web::Action::Share(port));
            }
            ClientMsg::Unshare { seq, port } => {
                self.remote_web(&outbox, seq, web::Action::Unshare(port));
            }
            ClientMsg::Kill { seq, port } => {
                self.remote_web(&outbox, seq, web::Action::Kill(port));
            }
            ClientMsg::Unfit { .. } => self.remote_release_size(),
            ClientMsg::New { group, profile, .. } => {
                let Some(profile) = self
                    .visible_profiles()
                    .into_iter()
                    .find(|p| p.name == profile)
                else {
                    reject("no_profile", "That profile does not exist");
                    return;
                };
                let cwd = outbox
                    .watching()
                    .and_then(|id| self.tabs.get(TabId(id)))
                    .or_else(|| self.tabs.active())
                    .and_then(|t| t.cwd.clone());
                let group = match group {
                    Some(g) if self.groups.iter().any(|x| x.id == g) => g,
                    Some(_) => {
                        reject("no_group", "That group does not exist");
                        return;
                    }
                    None => self.new_group(),
                };
                self.spawn_unfocused(profile, group, cwd);
            }
            ClientMsg::Close { tab, .. } => {
                if self.remote_terminal(tab).is_none() {
                    gone();
                    return;
                }
                let terminals = self.tabs.tabs().iter().filter(|t| !t.is_viewer()).count();
                if terminals <= 1 {
                    reject("last_terminal", "The last terminal cannot be closed");
                    return;
                }
                if self.remote_sized_tab() == Some(TabId(tab)) {
                    self.remote_release_size();
                }
                if outbox.watching() == Some(tab) {
                    outbox.stop_watching();
                }
                self.pending_force_closes.push(TabId(tab));
            }
        }
    }

    /// The answer to `history`: the filter and the order are xlr8's.
    fn remote_history(&self, seq: u64, project: Option<&Path>, query: &str) -> ServerMsg {
        let history = self.suggest.history();
        let query = query
            .char_indices()
            .nth(QUERY_CHARS)
            .map_or(query, |(end, _)| &query[..end]);
        let now = crate::history::unix_secs(std::time::SystemTime::now());
        ServerMsg::History {
            seq,
            entries: history_items(history, query, project, now),
            paused: history.is_paused() || !self.settings.config.history.enabled,
        }
    }

    /// Hands a request that touches the disk to the `remote-files` thread,
    /// with the folder it is confined to: the terminal's project, else its
    /// own.
    fn remote_job(&mut self, outbox: &Arc<Outbox>, seq: u64, tab: u64, kind: jobs::Kind) {
        let refuse = |code: &str, message: &str| {
            outbox.send(&ServerMsg::error(Some(seq), code, message));
        };
        let Some(root) = self
            .remote_terminal(tab)
            .and_then(|t| t.project_root.clone().or_else(|| t.cwd.clone()))
        else {
            refuse("no_folder", "This terminal has no folder to show");
            return;
        };
        let Some(state) = &mut self.remote else {
            return;
        };
        let job = jobs::Job {
            outbox: Arc::clone(outbox),
            seq,
            root,
            kind,
        };
        if !state.jobs.send(job) {
            refuse("busy", "The computer is busy. Try again");
        }
    }

    /// A request of the Web view, with what only the UI thread knows.
    fn remote_web(&mut self, outbox: &Arc<Outbox>, seq: u64, action: web::Action) {
        let terminals = self.terminals();
        let titles = self
            .tabs
            .tabs()
            .iter()
            .map(|t| (t.id, t.display_title()))
            .collect();
        let config = self.settings.config.remote;
        let Some(state) = &mut self.remote else {
            return;
        };
        let (Some(book), RemoteStatus::Ready { host }) = (&state.book, &state.status) else {
            return;
        };
        let context = web::Context {
            terminals,
            titles,
            book: book.clone(),
            sharing: config.share_ports,
            host: host.split(':').next().unwrap_or_default().to_owned(),
            own: [config.local_port, config.https_port],
        };
        let job = jobs::Job {
            outbox: Arc::clone(outbox),
            seq,
            root: PathBuf::new(),
            kind: jobs::Kind::Web {
                context: Box::new(context),
                action,
            },
        };
        if !state.jobs.send(job) {
            outbox.send(&ServerMsg::error(
                Some(seq),
                "busy",
                "The computer is busy. Try again",
            ));
        }
    }

    fn remote_note_typed(&mut self, tab: u64, typed: bool) {
        let at_prompt = self.at_prompt(TabId(tab));
        if let Some(state) = &mut self.remote {
            if typed && at_prompt {
                state.typed.insert(TabId(tab));
            } else if !typed {
                state.typed.remove(&TabId(tab));
            }
        }
    }

    /// Whether the shell with integration is waiting for a command.
    pub(super) fn at_prompt(&self, id: TabId) -> bool {
        self.tabs.get(id).is_some_and(|t| {
            t.running_command.is_none()
                && !t.session.mode().contains(TermMode::ALT_SCREEN)
                && t.session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_integrated()
        })
    }

    /// The command field: as the PC's editor at a prompt, a paste and Enter
    /// inside a program. The PC editor's draft is not touched.
    fn remote_run(&mut self, id: TabId, text: &str) {
        let at_prompt = self.at_prompt(id);
        let dirty = self.remote.as_mut().is_some_and(|r| r.typed.remove(&id));
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let session: &TermSession = &tab.session;
        let mode = session.keyboard_mode();
        let shell = tab.profile.kind();
        let bytes = if at_prompt {
            let mut bytes = format_for_pty(text, mode.bracketed_paste, shell);
            guard_after_resize(&mut bytes, shell, session.take_resized());
            if dirty {
                let mut erased = erase_line(shell, &mode);
                erased.extend(bytes);
                erased
            } else {
                bytes
            }
        } else {
            let mut bytes = paste_bytes(text, mode.bracketed_paste);
            let enter = KeyPress {
                key: "Enter".to_owned(),
                ctrl: false,
                alt: false,
                shift: false,
            };
            bytes.extend(key_bytes(&enter, &mode).unwrap_or_else(|| b"\r".to_vec()));
            bytes
        };
        session.write_remote_in_background(bytes);
    }
}

impl App {
    /// A terminal created by the phone: the PC keeps its focus and view.
    fn spawn_unfocused(&mut self, profile: Profile, group: u64, cwd: Option<PathBuf>) {
        let id = self.tabs.allocate_id();
        self.spawn_groups.insert(id, group);
        if let Some(state) = &mut self.remote {
            state.spawning.insert(id);
        }
        let mut launch = self.build_launch(&profile, cwd.as_ref());
        launch.ports = self.port_scanner(id);
        TermSession::spawn_async(
            id,
            profile,
            launch,
            self.current_term_size(),
            self.proxy.clone(),
            self.settings.config.clone(),
        );
    }

    /// Whether `id` was asked for by the phone (and forgets it).
    pub(super) fn take_remote_spawn(&mut self, id: TabId) -> bool {
        self.remote.as_mut().is_some_and(|r| r.spawning.remove(&id))
    }

    fn remote_view(&self) -> RemoteView {
        let now = Instant::now();
        let enabled = self.settings.config.remote;
        let mut view = RemoteView {
            enabled: enabled.enabled,
            command: tailscale::serve_command(enabled.https_port, enabled.local_port),
            ..RemoteView::default()
        };
        let Some(state) = &self.remote else {
            return view;
        };
        view.status = match &state.status {
            RemoteStatus::Starting => Status::Starting,
            RemoteStatus::Ready { host } => Status::Ready(host.clone()),
            RemoteStatus::Failed(why) => Status::Failed(why.clone()),
        };
        if let (Some(offer), RemoteStatus::Ready { host }) = (&state.pairing, &state.status) {
            view.pairing = Some(PairingView {
                code: remote::spaced_code(&offer.code),
                url: remote::pairing_url(host, &offer.code),
                seconds_left: offer.expires.saturating_duration_since(now).as_secs(),
            });
        }
        if let Some(book) = &state.book {
            let connected = state.client.as_ref().map(|c| c.device_id.as_str());
            let today = crate::history::unix_secs(std::time::SystemTime::now()) as i64;
            let ago = |then: i64| match (today - then).max(0) / 86_400 {
                0 => "today".to_owned(),
                1 => "yesterday".to_owned(),
                days => format!("{days} days ago"),
            };
            view.devices = book.read(|s| {
                s.devices
                    .iter()
                    .map(|d| DeviceView {
                        id: d.id.clone(),
                        name: d.name.clone(),
                        read_only: d.permission == Permission::ReadOnly,
                        added: ago(d.created_unix),
                        last_seen: d.last_seen_unix.map_or_else(|| "never".to_owned(), ago),
                        lock: d.lock.is_some(),
                        connected: connected == Some(d.id.as_str()),
                    })
                    .collect()
            });
        }
        view
    }

    /// Refreshes the Settings page. Returns when the countdown changes.
    fn remote_settings_sync(&mut self, now: Instant) -> Option<Instant> {
        if !self
            .settings_ui
            .as_ref()
            .is_some_and(|s| s.page == SettingsPage::Remote)
        {
            return None;
        }
        let view = self.remote_view();
        let counting = view.pairing.is_some();
        if let Some(settings) = &mut self.settings_ui
            && settings.remote.view != view
        {
            settings.remote.view = view;
            self.schedule_redraw();
        }
        counting.then(|| now + Duration::from_secs(1))
    }

    /// What a button of the Settings page asks.
    pub(super) fn remote_command(&mut self, command: RemoteCommand) {
        match command {
            RemoteCommand::Enable => self.set_remote_enabled(true),
            RemoteCommand::Disable => self.set_remote_enabled(false),
            RemoteCommand::Retry => self.remote_retry(),
            RemoteCommand::Disconnect => self.remote_disconnect(),
            RemoteCommand::Pair => self.remote_pair(true),
            RemoteCommand::CancelPair => self.remote_pair(false),
            RemoteCommand::Rename(id, name) => self.remote_edit_devices(|s| {
                if let Some(d) = s.get_mut(&id) {
                    d.name = clean_name(&name);
                }
            }),
            RemoteCommand::TogglePermission(id) => self.remote_edit_devices(|s| {
                if let Some(d) = s.get_mut(&id) {
                    d.permission = match d.permission {
                        Permission::Full => Permission::ReadOnly,
                        Permission::ReadOnly => Permission::Full,
                    };
                }
            }),
            RemoteCommand::Revoke(id) => {
                log::info!("remote: a device was revoked");
                self.remote_edit_devices(|s| {
                    s.remove(&id);
                });
            }
            RemoteCommand::RemoveLock(id) => self.remote_edit_devices(|s| {
                if let Some(d) = s.get_mut(&id) {
                    d.lock = None;
                }
            }),
        }
        self.schedule_redraw();
    }
}

/// Where the grid of a terminal sized by the phone goes: a column of its own
/// size in the middle of the window. A grid taller than the window keeps its
/// bottom, where the prompt is.
pub(super) fn phone_area<T>(
    term: &Term<T>,
    content: Rect,
    padding: f32,
    cell_w: f32,
    cell_h: f32,
) -> Rect {
    let w = term.columns() as f32 * cell_w;
    let h = term.screen_lines() as f32 * cell_h;
    let x = content.x + ((content.w - w) * 0.5).max(padding).floor();
    let spare = content.h - h - 2.0 * padding;
    let y = if spare >= 0.0 {
        content.y + padding + (spare * 0.5).floor()
    } else {
        content.bottom() - padding - h
    };
    Rect::new(x, y, w, h)
}

/// The visible rows of a terminal sized by the phone, in [`phone_area`] and
/// clipped to its window.
pub(super) fn phone_rows<T>(
    term: &Term<T>,
    lines_to_history: u64,
    content: Rect,
    area: Rect,
    cell_h: f32,
) -> Vec<ProjectedRow> {
    let display = term.grid().display_offset().min(term.grid().history_size()) as i64;
    (0..term.screen_lines())
        .filter_map(|r| {
            let abs = i64::try_from(lines_to_history).ok()? + r as i64 - display;
            let y_px = area.y + r as f32 * cell_h;
            (y_px + cell_h > content.y).then_some(ProjectedRow {
                abs_line: AbsLine(u64::try_from(abs).ok()?),
                x_px: area.x,
                y_px,
                clip: content.clip_array(),
            })
        })
        .collect()
}

/// The cursor of a terminal drawn with [`phone_rows`].
pub(super) fn phone_cursor<T>(
    term: &Term<T>,
    content: Rect,
    area: Rect,
    cell_w: f32,
    cell_h: f32,
) -> Option<Rect> {
    if !term.mode().contains(TermMode::SHOW_CURSOR) || term.grid().display_offset() > 0 {
        return None;
    }
    let point = term.grid().cursor.point;
    let rect = Rect::new(
        area.x + point.column.0 as f32 * cell_w,
        area.y + point.line.0 as f32 * cell_h,
        cell_w,
        cell_h,
    );
    (rect.y >= content.y && rect.right() <= content.right()).then_some(rect)
}

/// Frames the phone's column: the rest of the window takes the bars' color,
/// so the narrow grid reads as the phone's screen and not as a cut one.
pub(super) fn draw_phone_frame(p: &mut Painter, content: Rect, area: Rect, padding: f32) {
    let t = *p.tokens();
    p.rect(content, rgba(t.chrome, 1.0), None, 0.0, content);
    let frame = Rect::new(
        area.x - padding,
        area.y - padding,
        area.w + 2.0 * padding,
        area.h + 2.0 * padding,
    );
    let background = rgba(p.theme.background, 1.0);
    let border = Some(rgba(t.border, 1.0));
    p.rect(frame, background, border, p.s(radius_lg()), content);
}

/// A chip in the top right corner of `area`: a label and one button.
pub(super) fn draw_chip(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
    label: &str,
    action: &str,
    id: WidgetId,
) {
    let t = *p.tokens();
    let text = p.styled(label, LABEL, None);
    let pad = p.s(SPACE[3]);
    let height = p.s(metric_control_h()) + 2.0 * pad;
    let button_w = p.styled(action, LABEL, None).width + p.s(SPACE[4]) * 2.0;
    let width = text.width + button_w + 3.0 * pad;
    let rect = Rect::new(
        (area.right() - width - pad).max(area.x),
        area.y + pad,
        width,
        height,
    );
    p.rect(
        rect,
        rgba(t.surface_elevated, 1.0),
        Some(rgba(t.accent, 1.0)),
        p.s(8.0),
        area,
    );
    let color = rgba(p.theme.foreground, 1.0);
    p.emit_centered_y(&text, rect.x + pad, rect.y, rect.h, color, area);
    widgets::button(
        p,
        ui,
        hits,
        rect.x + 2.0 * pad + text.width,
        rect.y + pad,
        action,
        None,
        ButtonKind::Secondary,
        id,
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Vec<u8>> {
        key_bytes(
            &KeyPress {
                key: key.to_owned(),
                ctrl,
                alt,
                shift,
            },
            &KeyboardMode::default(),
        )
    }

    #[test]
    fn keys_are_encoded_like_the_keyboard() {
        assert_eq!(press("a", false, false, false), Some(b"a".to_vec()));
        assert_eq!(press("é", false, false, false), Some("é".into()));
        assert_eq!(press("c", true, false, false), Some(vec![3]));
        assert_eq!(press("b", false, true, false), Some(b"\x1bb".to_vec()));
        assert_eq!(press("Enter", false, false, false), Some(b"\r".to_vec()));
        assert_eq!(press("Tab", false, false, true), Some(b"\x1b[Z".to_vec()));
        assert_eq!(press("Escape", false, false, false), Some(b"\x1b".to_vec()));
        assert_eq!(
            press("ArrowUp", false, false, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(press("nope", false, false, false), None);
        assert_eq!(press("\x1b", false, false, false), None);
    }

    #[test]
    fn arrows_follow_the_cursor_mode() {
        let mode = KeyboardMode {
            app_cursor: true,
            ..KeyboardMode::default()
        };
        let up = KeyPress {
            key: "ArrowUp".to_owned(),
            ctrl: false,
            alt: false,
            shift: false,
        };
        assert_eq!(key_bytes(&up, &mode), Some(b"\x1bOA".to_vec()));
    }

    #[test]
    fn the_wheel_types_what_the_program_asked_for() {
        let size = TermSize { cols: 80, rows: 24 };
        assert!(wheel_bytes(3, TermMode::empty(), size).is_empty());
        let less = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        assert_eq!(wheel_bytes(2, less, size), b"\x1b[A\x1b[A");
        let mouse = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(wheel_bytes(-1, mouse, size), b"\x1b[<65;41;13M");
        assert_eq!(wheel_bytes(999, less, size).len(), 3 * MAX_WHEEL as usize);
    }

    #[test]
    fn the_history_is_filtered_ordered_and_capped() {
        use crate::history::{HistoryEntry, ProjectUse};
        let root = PathBuf::from("/work/app");
        let entry = |command: &str, count: u32, project: bool| HistoryEntry {
            command: command.to_owned(),
            count,
            last_used: 1_000,
            projects: if project {
                vec![ProjectUse {
                    root: root.clone(),
                    count,
                    last_used: 1_000,
                }]
            } else {
                Vec::new()
            },
        };
        let mut entries: Vec<_> = (0..150)
            .map(|i| entry(&format!("echo {i}"), 1, false))
            .collect();
        entries.push(entry("cargo test", 3, false));
        entries.push(entry("cargo run", 2, true));
        let history = History::from_entries(entries, 1_000);

        let all = history_items(&history, "", Some(&root), 1_000);
        assert_eq!(all.len(), HISTORY_ENTRIES);
        // The project's bonus puts 2 uses over 3.
        assert_eq!(all[0].command, "cargo run");
        assert!(all[0].project);
        assert_eq!(all[1].command, "cargo test");
        assert!(!all[1].project);

        let filtered = history_items(&history, "cargo", None, 1_000);
        let commands: Vec<_> = filtered.iter().map(|i| i.command.as_str()).collect();
        assert_eq!(commands, ["cargo test", "cargo run"]);
    }

    #[test]
    fn the_line_is_erased_the_shells_way() {
        use crate::shell::profiles::ShellKind;
        let mode = KeyboardMode::default();
        assert_eq!(erase_line(ShellKind::Bash, &mode), b"\x05\x15");
        assert_eq!(erase_line(ShellKind::Zsh, &mode), b"\x05\x15");
        assert_eq!(erase_line(ShellKind::Fish, &mode), b"\x05\x15");
        assert_eq!(erase_line(ShellKind::Pwsh, &mode), b"\x1b");
        assert_eq!(erase_line(ShellKind::PowerShell, &mode), b"\x1b");
        assert_eq!(erase_line(ShellKind::Other, &mode), b"\x1b");
    }
}
