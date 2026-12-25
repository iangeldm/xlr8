//! SSH tabs in the window (SPEC 36): the bar of a connection that is not
//! up, and reconnecting.

use winit::event_loop::ActiveEventLoop;

use super::extensions_ui::Release;
use super::*;
use crate::config::IntegrationMode;
use crate::config::patch::ConfigPatch;
use crate::config::ssh::ForwardKind;
use crate::extensions::{ExtensionId, threads};
use crate::ports::Probe;
use crate::ssh::SshTarget;
use crate::ssh::config_file;
use crate::ssh::forward::ForwardState;
use crate::ssh::secret::{self, SecretKind};
use crate::ssh::session::{SshSession, SshState};
use crate::ssh::test;
use crate::ui::forwards_menu::ForwardsMenu;
use crate::ui::layout::{Rect, rgba};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::ssh::{SecretStatus, SshCommand};
use crate::ui::state::{HitRegion, SshButton, WidgetId};
use crate::ui::widgets::{self, Painter};

/// The bar over the window of an SSH tab that is not connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SshBar {
    pub text: String,
    pub buttons: &'static [(SshButton, &'static str)],
}

const NONE: &[(SshButton, &str)] = &[];
const TURN_ON: &[(SshButton, &str)] = &[(SshButton::TurnOn, "Turn on")];
const RECONNECT: &[(SshButton, &str)] = &[(SshButton::Reconnect, "Reconnect")];
const BOOT_FAILED: &[(SshButton, &str)] = &[
    (
        SshButton::WithoutIntegration,
        "Reconnect without integration",
    ),
    (
        SshButton::AlwaysClassic,
        "Always use classic mode for this host",
    ),
];

/// The bar for a tab in `state` connected (or not) to `host`, with the SSH
/// extension `on` or off.
pub(super) fn bar_for(state: SshState, host: &str, on: bool) -> Option<SshBar> {
    let (text, buttons) = match state {
        SshState::Connecting | SshState::Open => return None,
        _ if !on => ("SSH is off".to_owned(), TURN_ON),
        SshState::BootFailed => ("Shell integration did not start".to_owned(), BOOT_FAILED),
        SshState::Closed { code } => (
            format!("Connection to {host} closed (code {code})"),
            RECONNECT,
        ),
        // A restored tab whose profile is gone has no host to go back to.
        SshState::Restored if host.is_empty() => ("Profile not found".to_owned(), NONE),
        SshState::Restored => (format!("Disconnected from {host}"), RECONNECT),
    };
    Some(SshBar { text, buttons })
}

fn is_running(tab: &crate::tabs::Tab) -> bool {
    tab.session.ssh().is_some() && !is_down(&tab.session)
}

/// Whether nothing runs behind the tab: the keyboard belongs to the bar.
pub(super) fn is_down(session: &TermSession) -> bool {
    session
        .ssh()
        .is_some_and(|ssh| !matches!(ssh.state(), SshState::Connecting | SshState::Open))
}

/// Draws `bar` in `area`, along its top or bottom edge.
pub(super) fn draw_bar(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    tab: TabId,
    bar: &SshBar,
    area: Rect,
    at_top: bool,
) {
    let height = p
        .s(crate::ui::design::metric_row_compact_h() + 8.0)
        .min(area.h);
    if height <= 1.0 || area.w <= 1.0 {
        return;
    }
    let y = if at_top {
        area.y
    } else {
        area.bottom() - height
    };
    let rect = Rect::new(area.x, y, area.w, height);
    let tokens = *p.tokens();
    p.rect(rect, rgba(tokens.surface, 1.0), None, 0.0, rect);
    p.rect(rect, rgba(tokens.warning, 0.14), None, 0.0, rect);
    let pad = p.s(crate::ui::design::SPACE[3]);
    let mut right = rect.right() - pad;
    let button_h = (height - pad).max(1.0);
    let button_y = rect.y + ((height - button_h) * 0.5).floor();
    for &(button, label) in bar.buttons.iter().rev() {
        let shaped = p.styled(label, crate::ui::design::CAPTION, None);
        let width = (shaped.width + pad * 2.0).ceil();
        let slot = Rect::new(right - width, button_y, width, button_h);
        if slot.x < rect.x + pad {
            break;
        }
        let id = WidgetId::SshBar { tab: tab.0, button };
        widgets::list_row(p, ui, hits, slot, true, Some(id), rect);
        let fg = p.fg(1.0);
        p.emit_centered_y(&shaped, slot.x + pad, slot.y, slot.h, fg, rect);
        right = slot.x - pad;
    }
    let width = (right - rect.x - pad).max(0.0);
    if width > 4.0 {
        let shaped = p.styled(&bar.text, crate::ui::design::BODY, Some(width));
        let fg = p.fg(1.0);
        p.emit_centered_y(&shaped, rect.x + pad, rect.y, rect.h, fg, rect);
    }
}

/// Whether the profile's forwardings changed since `ssh` was started with
/// them.
pub(super) fn forwards_changed(config: &crate::config::Config, ssh: &SshSession) -> bool {
    config
        .profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(&ssh.profile))
        .and_then(|p| p.ssh.as_ref())
        .is_some_and(|current| current.forwards != ssh.target.forwards)
}

fn secret_status(profile: String) -> SecretStatus {
    let mut status = SecretStatus {
        profile,
        ..SecretStatus::default()
    };
    for kind in SecretKind::ALL {
        match secret::load(&status.profile, kind) {
            Ok(found) => match kind {
                SecretKind::Password => status.password = found.is_some(),
                SecretKind::Passphrase => status.passphrase = found.is_some(),
            },
            Err(err) => status.error = Some(err),
        }
    }
    status
}

/// Runs `work` on a short-lived thread of the SSH extension.
fn spawn_ssh(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(err) = threads::spawn(ExtensionId::Ssh, name, work) {
        log::warn!("{name} thread failed to start: {err}");
    }
}

impl App {
    /// Runs what the SSH page asks for, always off the UI thread.
    pub(super) fn ssh_command(&mut self, command: SshCommand) {
        let proxy = self.proxy.clone();
        let global = self.settings.config.ssh.clone();
        let home = self.home_dir.clone();
        match command {
            SshCommand::Test { profile, config } => {
                spawn_ssh("ssh-test", move || {
                    let target = SshTarget::from_config(&config, home.as_deref());
                    let program =
                        config_file::find_program(global.command.as_deref(), home.as_deref());
                    let result = test::connect(program.as_deref(), &target);
                    let _ = proxy.send_event(UserEvent::SshTestDone(profile, result));
                });
            }
            SshCommand::CheckSecrets(profile) => {
                spawn_ssh("ssh-keyring", move || {
                    let _ = proxy.send_event(UserEvent::SshSecretsChecked(secret_status(profile)));
                });
            }
            SshCommand::StoreSecret {
                profile,
                kind,
                secret,
            } => {
                spawn_ssh("ssh-keyring", move || {
                    let stored = secret::store(&profile, kind, &secret);
                    let mut status = secret_status(profile);
                    status.error = stored.err().or(status.error);
                    let _ = proxy.send_event(UserEvent::SshSecretsChecked(status));
                });
            }
            SshCommand::DeleteSecrets(profile) => {
                spawn_ssh("ssh-keyring", move || {
                    if let Err(err) = secret::delete_all(&profile) {
                        log::warn!("ssh: the keyring entries were not removed: {err}");
                    }
                });
            }
            SshCommand::RenameSecrets { from, to } => {
                spawn_ssh("ssh-keyring", move || {
                    if let Err(err) = secret::rename(&from, &to) {
                        log::warn!("ssh: the keyring entries were not moved: {err}");
                    }
                });
            }
            SshCommand::PickKey(profile) => {
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Private key")
                    .set_directory(home.unwrap_or_default().join(".ssh"));
                // Created here, waited for on its own thread.
                let picked = dialog.pick_file();
                spawn_ssh("ssh-dialog", move || {
                    if let Some(file) = pollster::block_on(picked) {
                        let _ = proxy.send_event(UserEvent::SshKeyPicked {
                            profile,
                            path: file.path().to_path_buf(),
                        });
                    }
                });
            }
        }
    }

    pub(super) fn on_ssh_test(&mut self, profile: String, result: String) {
        if let Some(state) = self.settings_ui.as_mut()
            && state.page == SettingsPage::Ssh
        {
            state.ssh.test = Some((profile, Some(result)));
            self.schedule_redraw();
        }
    }

    pub(super) fn on_ssh_secrets(&mut self, status: SecretStatus) {
        if let Some(state) = self.settings_ui.as_mut()
            && state.ssh.selected.as_deref() == Some(status.profile.as_str())
        {
            state.ssh.secrets = status;
            self.schedule_redraw();
        }
    }

    pub(super) fn on_ssh_key(&mut self, profile: &str, path: std::path::PathBuf) {
        let Some(state) = self.settings_ui.as_mut() else {
            return;
        };
        let mut out = crate::ui::settings::Outcome::default();
        crate::ui::settings::ssh::set_identity_file(state, profile, path, &mut out);
        for action in out.actions {
            if let crate::ui::settings::SettingsAction::Patch(patch) = action {
                self.send_settings_job(crate::ui::settings::worker::SettingsJob::Patch(patch));
            }
        }
        self.schedule_redraw();
    }

    /// The status bar's `⇄ N`: the popover, checking the local ports once.
    pub(super) fn open_forwards(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let Some(ssh) = tab.session.ssh() else {
            return;
        };
        let id = tab.id;
        let ports: Vec<u16> = ssh
            .forwards
            .iter()
            .filter(|f| f.config.kind != ForwardKind::Remote)
            .filter_map(ForwardState::port)
            .collect();
        // Opened above the pointer, which is on `⇄ N`.
        let position = self.pointer.position;
        let anchor = Rect::new(position.x as f32, position.y as f32, 0.0, 0.0);
        self.prompt = Prompt::Forwards(ForwardsMenu {
            tab: id,
            anchor,
            rect: Rect::default(),
        });
        for port in ports {
            self.probe(Probe {
                tab: id,
                port,
                ipv6: false,
                retries: 0,
            });
        }
        self.schedule_redraw();
    }

    /// A press while the popover is open.
    pub(super) fn forwards_press(&mut self, pos: [f32; 2]) {
        let Prompt::Forwards(menu) = &self.prompt else {
            return;
        };
        let (id, rect) = (menu.tab, menu.rect);
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        let forward = |index: u16| {
            let ssh = self.tabs.get(id)?.session.ssh()?;
            ssh.forwards.get(usize::from(index))
        };
        match hit {
            Some(WidgetId::ForwardCopy(index)) => {
                if let Some(address) = forward(index).map(ForwardState::address) {
                    self.clipboard.store(ClipboardKind::Clipboard, address);
                }
                self.prompt = Prompt::None;
            }
            Some(WidgetId::ForwardOpen(index)) => {
                let url = forward(index).and_then(ForwardState::url);
                self.prompt = Prompt::None;
                if let Some(url) = url {
                    self.open_url_in_panel(url);
                }
            }
            _ if !rect.contains(pos[0], pos[1]) => self.prompt = Prompt::None,
            _ => {}
        }
        self.schedule_redraw();
    }

    /// `ssh` ended in tab `id`: a clean `exit` closes it like a local one;
    /// anything else keeps its output and shows the bar.
    pub(super) fn on_ssh_exit(&mut self, id: TabId, event_loop: &ActiveEventLoop) {
        let Some(state) = self
            .tabs
            .get(id)
            .and_then(|tab| tab.session.ssh())
            .map(|ssh| ssh.state())
        else {
            return;
        };
        // The tabs that SSH ended by turning off keep their output.
        if state == (SshState::Closed { code: 0 }) && self.ssh_usable() {
            self.close_tab(id, event_loop);
        } else {
            self.mark_session_dirty();
            self.schedule_redraw();
        }
    }

    /// Whether tabs may connect: on, and not turning off.
    pub(super) fn ssh_usable(&self) -> bool {
        let ssh = ExtensionId::Ssh;
        self.extension_on(ssh) && !self.extensions_stopping.contains(ssh)
    }

    /// What turning SSH off closes.
    pub(super) fn ssh_work(&self) -> Vec<String> {
        const SHOWN: usize = 5;
        let running = self.tabs.tabs().iter().filter(|t| is_running(t));
        let mut work: Vec<String> = running
            .map(|tab| {
                let host = tab.session.ssh().map_or("", |s| s.target.host.as_str());
                if super::shutdown_ui::runs_something(&tab.session) {
                    format!("Connection to {host}, running a command")
                } else {
                    format!("Connection to {host}")
                }
            })
            .collect();
        if work.len() > SHOWN + 1 {
            let more = work.len() - SHOWN;
            work.truncate(SHOWN);
            work.push(format!("{more} more connections"));
        }
        work
    }

    /// Turns SSH off: its tabs stop as when xlr8 closes, and stay with
    /// their output. [`Self::ssh_stop_tick`] says when they are down.
    pub(super) fn ssh_off(&mut self) -> Release {
        if matches!(self.prompt, Prompt::Forwards(_)) {
            self.prompt = Prompt::None;
        }
        let running = self.tabs.tabs().iter().filter(|t| is_running(t));
        let running: Vec<TabId> = running.map(|t| t.id).collect();
        if running.is_empty() {
            return Release::Done;
        }
        let now = Instant::now();
        for id in running {
            let Some(tab) = self.tabs.get_mut(id) else {
                continue;
            };
            if super::shutdown_ui::is_idle(&tab.session) {
                tab.session.close_pty();
            } else {
                tab.session.interrupt();
                self.ssh_stopping.push(id, now);
            }
        }
        Release::Later
    }

    /// Advances the stop of the SSH tabs; returns when to come back.
    pub(super) fn ssh_stop_tick(&mut self, now: Instant) -> Option<Instant> {
        if !self.extensions_stopping.contains(ExtensionId::Ssh) {
            // Turned on again meanwhile.
            if self.ssh_stopping.len() > 0 {
                self.ssh_stopping = Default::default();
            }
            return None;
        }
        let timeout = self.settings.config.session.close_timeout_ms;
        let tabs = std::cell::RefCell::new(&mut self.tabs);
        let next = self.ssh_stopping.tick(
            now,
            Duration::from_millis(timeout.into()),
            |&id, second| {
                let mut tabs = tabs.borrow_mut();
                let Some(tab) = tabs.get_mut(id) else {
                    return true;
                };
                let stopped = super::shutdown_ui::has_stopped(&tab.session, second);
                if stopped {
                    // Its command ended: the connection goes too.
                    tab.session.close_pty();
                }
                stopped
            },
            |&id| {
                if let Some(tab) = tabs.borrow().get(id) {
                    tab.session.interrupt();
                }
            },
            |&mut id| {
                if let Some(tab) = tabs.borrow_mut().get_mut(id) {
                    tab.session.close_pty();
                }
            },
        );
        // The end of each process wakes the loop.
        if !self.tabs.tabs().iter().any(is_running) {
            self.extension_released(ExtensionId::Ssh, Ok(()));
            self.mark_session_dirty();
        }
        next
    }

    /// A connection that was on its way when SSH turned off ends at once.
    pub(super) fn ssh_stop_late(&self, session: &mut TermSession) {
        if session.ssh().is_some() && !is_down(session) && !self.ssh_usable() {
            session.close_pty();
        }
    }

    pub(super) fn ssh_button(&mut self, id: TabId, button: SshButton) {
        match button {
            SshButton::TurnOn => self.set_extension(ExtensionId::Ssh, true),
            SshButton::Reconnect => self.ssh_reconnect(id, false),
            SshButton::WithoutIntegration => self.ssh_reconnect(id, true),
            SshButton::AlwaysClassic => {
                self.ssh_always_classic(id);
                self.ssh_reconnect(id, true);
            }
        }
    }

    /// Connects tab `id` again in its last cwd on the host.
    pub(super) fn ssh_reconnect(&mut self, id: TabId, classic: bool) {
        if !self.ssh_usable() {
            return;
        }
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        if !is_down(&tab.session) || tab.profile.ssh.as_ref().is_some_and(|t| t.host.is_empty()) {
            return;
        }
        let mut profile = tab.relaunch_profile();
        // The connection settings as `config.json` has them now.
        if let Some(current) = self
            .visible_profiles()
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(&profile.name) && p.ssh.is_some())
        {
            let cwd = profile.ssh.as_ref().and_then(|t| t.remote_cwd.clone());
            profile = current;
            if let Some(target) = &mut profile.ssh
                && cwd.is_some()
            {
                target.remote_cwd = cwd;
            }
        }
        if classic {
            profile.integration = IntegrationMode::Off;
        }
        let start_dir = profile.start_dir(&RealSystem);
        let launch = self.launch_in(&profile, start_dir);
        let settings = self.settings.config.clone();
        let proxy = self.proxy.clone();
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.profile = profile;
            tab.session.reconnect(launch, proxy, settings);
        }
    }

    pub(super) fn on_ssh_reconnected(
        &mut self,
        id: TabId,
        session: Result<Box<TermSession>, String>,
    ) {
        match session {
            Ok(mut session) => {
                self.ssh_stop_late(&mut session);
                let size = self.tabs.get(id).map(|tab| tab.session.size());
                if let (Some(size), Some(tab)) = (size, self.tabs.get_mut(id)) {
                    session.resize(size);
                    tab.session = *session;
                    self.relayout();
                }
            }
            Err(error) => self.push_toast(ToastKind::Error, format!("Cannot reconnect: {error}")),
        }
        self.schedule_redraw();
    }

    /// «Always use classic mode for this host»: `integration: "off"` in the
    /// profile; an imported host gets its entry in `config.json`.
    fn ssh_always_classic(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let (name, Some(target)) = (tab.profile.name.clone(), tab.profile.ssh.as_deref()) else {
            return;
        };
        let patch = ConfigPatch::SetProfiles(classic_profiles(
            &self.settings.config.profiles,
            &name,
            &target.host,
        ));
        self.send_settings_job(crate::ui::settings::worker::SettingsJob::Patch(patch));
    }
}

/// `profiles` with `integration: "off"` on `name`, adding its entry when it
/// only comes from `~/.ssh/config`.
fn classic_profiles(
    profiles: &[crate::config::ProfileConfig],
    name: &str,
    host: &str,
) -> Vec<serde_json::Value> {
    let mut profiles = profiles.to_vec();
    match profiles
        .iter_mut()
        .find(|p| p.name.eq_ignore_ascii_case(name))
    {
        Some(profile) => profile.integration = IntegrationMode::Off,
        None => profiles.push(crate::config::ProfileConfig {
            name: name.to_owned(),
            command: None,
            args: Vec::new(),
            env: Default::default(),
            cwd: None,
            icon: None,
            integration: IntegrationMode::Off,
            hidden: false,
            ssh: Some(crate::config::ssh::SshConfig {
                host: host.to_owned(),
                ..Default::default()
            }),
        }),
    }
    profiles
        .iter()
        .map(crate::ui::settings::profiles::profile_value)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars() {
        assert_eq!(bar_for(SshState::Open, "api", true), None);
        assert_eq!(bar_for(SshState::Connecting, "api", true), None);
        let closed = bar_for(SshState::Closed { code: 255 }, "api", true).expect("bar");
        assert_eq!(closed.text, "Connection to api closed (code 255)");
        assert_eq!(closed.buttons, RECONNECT);
        let gone = bar_for(SshState::Restored, "", true).expect("bar");
        assert_eq!(
            (gone.text.as_str(), gone.buttons),
            ("Profile not found", NONE)
        );
        let failed = bar_for(SshState::BootFailed, "api", true).expect("bar");
        assert_eq!(failed.buttons.len(), 2);
        let off = bar_for(SshState::Closed { code: 0 }, "api", false).expect("bar");
        assert_eq!((off.text.as_str(), off.buttons), ("SSH is off", TURN_ON));
        assert_eq!(bar_for(SshState::Open, "api", false), None);
    }

    #[test]
    fn classic_mode_for_an_imported_host_writes_its_entry() {
        let values = classic_profiles(&[], "SSH: win", "win");
        assert_eq!(
            values,
            [serde_json::json!({
                "name": "SSH: win",
                "integration": "off",
                "ssh": { "host": "win" }
            })]
        );
    }
}
