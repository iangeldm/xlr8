//! The app side of the browser preview's detection (SPEC 14): each reader
//! reports the local server URLs it sees; the app keeps them per tab and
//! has the `port-probe` thread check that something listens.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};

use super::{App, Prompt};
use crate::event::{TabId, UserEvent};
use crate::extensions::ExtensionId;
use crate::ports::{PROBE_RETRIES, PROBE_RETRY_EVERY, PortProber, PortScanner, Probe};
use crate::ui::browser_menu::{BrowserMenu, openable, port_url};
use crate::ui::state::WidgetId;

/// How long after a resize a URL printed again is taken as the console's
/// repaint and not as a server restart.
const RESIZE_REPAINT: std::time::Duration = std::time::Duration::from_secs(2);

impl App {
    /// The detection for a new tab's reader; `None` with `--bench`.
    pub(super) fn port_scanner(&self, tab: TabId) -> Option<PortScanner> {
        if self.bench.is_some() {
            return None;
        }
        let proxy = self.proxy.clone();
        Some(PortScanner::new(
            tab,
            Arc::clone(&self.ports_enabled),
            Box::new(move |tab, url, port| {
                let _ = proxy.send_event(UserEvent::PortDetected { tab, url, port });
            }),
        ))
    }

    /// `browser.detect_ports` or the extensions changed (or startup). Only
    /// the browser and the API client use the ports (SPEC 42).
    pub(super) fn sync_port_detection(&mut self) {
        let used = [ExtensionId::Browser, ExtensionId::Api];
        let on = self.settings.config.browser.detect_ports
            && used.into_iter().any(|id| self.extension_on(id));
        self.ports_enabled.store(on, Ordering::Relaxed);
        if !on {
            for tab in self.tabs.tabs_mut() {
                tab.ports = crate::ports::TabPorts::default();
            }
            self.drop_idle_prober();
        }
    }

    /// Without port detection, `port-probe` lives while a forwarding of an
    /// SSH tab waits for its check.
    fn drop_idle_prober(&mut self) {
        let detecting = self.ports_enabled.load(Ordering::Relaxed);
        let mut tabs = self.tabs.tabs().iter();
        if !detecting && !tabs.any(|t| t.session.ssh().is_some_and(|s| s.checking())) {
            self.port_prober = None;
        }
    }

    /// `UserEvent::PortDetected`.
    pub(super) fn on_port_detected(&mut self, tab: TabId, url: String, port: u16) {
        if !self.ports_enabled.load(Ordering::Relaxed) {
            return;
        }
        let now = std::time::Instant::now();
        let ipv6 = crate::ports::ipv6_fallback(&url);
        let Some(entry) = self.tabs.get_mut(tab) else {
            return;
        };
        // A resize makes the console repaint its screen (ConPTY reprints
        // every line): a URL already on screen comes back without any
        // restart, and reloading the page then flashed it each time a
        // terminal opened or the layout changed.
        let repaint = entry.session.resized_within(now, RESIZE_REPAINT);
        if entry.ports.detected(url, port, now) {
            self.probe(Probe {
                tab,
                port,
                ipv6,
                retries: PROBE_RETRIES,
            });
        } else if !repaint {
            // Printed again while it listened: a restart (`--watch`,
            // nodemon, `cargo watch`). The built-in browser reloads once it
            // answers (SPEC 14).
            self.browser_server_restarted(port);
            if self.browser.reload_pending == Some(port) {
                self.probe(Probe {
                    tab,
                    port,
                    ipv6,
                    retries: PROBE_RETRIES,
                });
            }
        }
        if self.tabs.active_id() == Some(tab) {
            self.schedule_redraw();
        }
    }

    /// `UserEvent::PortProbed`.
    pub(super) fn on_port_probed(&mut self, tab: TabId, port: u16, listening: bool) {
        // A local forwarding of an SSH tab (SPEC 36).
        if let Some(ssh) = self.tabs.get_mut(tab).and_then(|t| t.session.ssh_mut()) {
            ssh.forward_probed(port, listening);
            self.drop_idle_prober();
            self.schedule_redraw();
            return;
        }
        // Its tab may have closed meanwhile.
        self.drop_idle_prober();
        let changed = self
            .tabs
            .get_mut(tab)
            .is_some_and(|t| t.ports.probed(port, listening));
        if listening {
            self.browser_port_listening(tab, port);
        }
        if changed && self.tabs.active_id() == Some(tab) {
            self.schedule_redraw();
        }
    }

    /// Checks again that the ports of `tab` listen (once each): after a
    /// command ended (`OSC 133;D`) and when the Browser menu opens. A port
    /// that stopped goes.
    pub(super) fn recheck_ports(&mut self, tab: TabId) {
        let Some(ports) = self.tabs.get(tab).map(|t| t.ports.ports()) else {
            return;
        };
        for (port, ipv6) in ports {
            self.probe(Probe {
                tab,
                port,
                ipv6,
                retries: 0,
            });
        }
    }

    pub(super) fn probe(&mut self, probe: Probe) {
        if self.port_prober.is_none() {
            let proxy = self.proxy.clone();
            match PortProber::spawn(PROBE_RETRY_EVERY, move |tab, port, listening| {
                let _ = proxy.send_event(UserEvent::PortProbed {
                    tab,
                    port,
                    listening,
                });
            }) {
                Ok(prober) => self.port_prober = Some(prober),
                Err(err) => {
                    log::warn!("ports: cannot start the port-probe thread: {err}");
                    return;
                }
            }
        }
        if let Some(prober) = &self.port_prober {
            prober.probe(probe);
        }
    }
}

impl App {
    /// The top bar's Browser button and `open_browser`: with one server
    /// listening it opens; with none or several, the menu.
    pub(super) fn browser_button(&mut self) {
        let listening: Vec<String> = self
            .active_tab()
            .map(|t| {
                t.ports
                    .urls
                    .iter()
                    .filter(|u| u.state == crate::ports::PortState::Listening)
                    .map(|u| u.url.clone())
                    .collect()
            })
            .unwrap_or_default();
        if let [url] = listening.as_slice() {
            let url = url.clone();
            self.open_in_browser(url);
            return;
        }
        self.open_browser_menu(false);
    }

    /// Opens the Browser menu under its button (`field`: with the port
    /// field selected) and checks its ports again.
    pub(super) fn open_browser_menu(&mut self, field: bool) {
        let anchor = self.ui_state.rect_of(WidgetId::AppMenu).unwrap_or_default();
        let urls = self.active_tab().map_or(0, |t| t.ports.urls.len());
        self.prompt = Prompt::BrowserMenu(BrowserMenu::new(anchor, urls, field));
        if let Some(id) = self.tabs.active_id() {
            self.recheck_ports(id);
        }
        self.schedule_redraw();
    }

    /// The active tab's URLs, most recent first (as the menu lists them).
    fn menu_urls(&self) -> Vec<String> {
        self.active_tab()
            .map(|t| t.ports.urls.iter().rev().map(|u| u.url.clone()).collect())
            .unwrap_or_default()
    }

    pub(super) fn browser_menu_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let urls = self.menu_urls();
        let n = urls.len();
        let Prompt::BrowserMenu(menu) = &mut self.prompt else {
            return;
        };
        match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => menu.move_by(-1, n),
            Key::Named(NamedKey::ArrowDown) => menu.move_by(1, n),
            Key::Named(NamedKey::Escape) => self.prompt = Prompt::None,
            Key::Named(NamedKey::Backspace) if menu.field_selected(n) => {
                menu.port_text.pop();
            }
            Key::Named(NamedKey::Enter) => {
                let target = if menu.field_selected(n) {
                    menu.port().map(port_url)
                } else {
                    urls.get(menu.selected).cloned()
                };
                if let Some(url) = target {
                    self.prompt = Prompt::None;
                    self.open_in_browser(url);
                }
            }
            _ => {
                if let Some(text) = event.text.as_deref() {
                    for c in text.chars() {
                        menu.type_digit(c, n);
                    }
                }
            }
        }
        self.schedule_redraw();
    }

    /// A press while the menu is open: a URL opens, the field takes the
    /// keyboard, anywhere else closes the menu.
    pub(super) fn browser_menu_press(&mut self, pos: [f32; 2], left: bool) {
        let urls = self.menu_urls();
        let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
        let Prompt::BrowserMenu(menu) = &mut self.prompt else {
            return;
        };
        match hit {
            Some(WidgetId::BrowserMenuItem(i)) if left => {
                if let Some(url) = urls.get(usize::from(i)).cloned() {
                    self.prompt = Prompt::None;
                    self.open_in_browser(url);
                }
            }
            Some(WidgetId::BrowserPortField) => menu.selected = urls.len(),
            _ if !menu.rect.contains(pos[0], pos[1]) => self.prompt = Prompt::None,
            _ => {}
        }
        self.schedule_redraw();
    }

    /// Opens `url` in the system browser; only `http`/`https` URLs to this
    /// machine.
    pub(super) fn open_in_browser(&mut self, url: String) {
        if !openable(&url) {
            log::warn!("browser: not a local http(s) URL, not opened: {url}");
            return;
        }
        self.open_external(url);
    }
}
