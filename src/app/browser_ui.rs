//! The built-in browser panel in the app (SPEC 14): opening, navigating,
//! the address field, the toolbar, the webview's events and keeping the
//! native view where the panel is drawn.

use std::time::{Duration, Instant};

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::{App, Prompt};
use crate::bindings::Action;
use crate::browser::view::{self, BrowserEvent};
use crate::browser::{PageKey, PageMessage, UrlField, ZOOM_STEP, resolve_input};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::extensions::{ExtensionId, threads};
use crate::input::Mods;
use crate::input::reach::Reach;
use crate::ports::PortState;
use crate::ui::browser_panel::{BrowserPart, Server};
use crate::ui::float::{PanelKind, PanelMode};
use crate::ui::layout::Rect;
use crate::ui::toast::ToastKind;

/// How often GTK's loop runs while a page shows (Linux).
pub(super) const PUMP_EVERY: Duration = Duration::from_millis(16);

impl App {
    /// Pages open in the panel (the extension on, `browser.embedded`, a
    /// webview available, in no `--bench` but the one of the extensions).
    pub(super) fn browser_embedded(&self) -> bool {
        self.extension_on(ExtensionId::Browser)
            && self.settings.config.browser.embedded
            && self.browser.unavailable.is_none()
            && !self.bench_without_extensions()
    }

    /// The docked width the terminal leaves to the panel (logical; 0 when
    /// the panel is closed or floating). Applied on the next frame.
    pub(super) fn sync_dock(&mut self) {
        // Since v0.17.0 the browser lives in the tools panel: it never
        // takes a strip of its own.
        let width = 0.0;
        if (width - self.dock_right_logical).abs() > f32::EPSILON {
            self.dock_right_logical = width;
            self.session_meta_dirty = true;
        }
        self.schedule_redraw();
    }

    /// Listening local servers: the active tab's first (most recent
    /// first), then the other tabs', one per port.
    pub(super) fn browser_servers(&self) -> Vec<Server> {
        let mut out: Vec<Server> = Vec::new();
        let active = self.tabs.active_id();
        let tabs = self.tabs.tabs();
        let order = tabs
            .iter()
            .filter(|t| Some(t.id) == active)
            .chain(tabs.iter().filter(|t| Some(t.id) != active));
        for tab in order {
            for u in tab.ports.urls.iter().rev() {
                if u.state == PortState::Listening && !out.iter().any(|s| s.port == u.port) {
                    out.push(Server {
                        port: u.port,
                        url: u.url.clone(),
                    });
                }
            }
        }
        out
    }

    /// The Browser button and `open_browser`: toggles the panel (with
    /// `browser.embedded: false`, the system browser as before).
    pub(super) fn toggle_browser_panel(&mut self) {
        if !self.browser_embedded() {
            self.browser_button();
            return;
        }
        self.toggle_tools(crate::ui::sidebar::ToolsTab::Browser);
    }

    pub(super) fn close_browser_panel(&mut self) {
        self.live_preview = None;
        self.browser.open = false;
        self.browser.field = None;
        if matches!(self.prompt, Prompt::BrowserUrl) {
            self.prompt = Prompt::None;
        }
        if let Some(web) = &mut self.web {
            web.set_visible(false);
            web.focus_parent();
        }
        self.float_drag = None;
        self.browser_resizing = false;
        if self.tools_visible() && self.tools_tab == crate::ui::sidebar::ToolsTab::Browser {
            self.close_panel(crate::ui::sidebar::SidebarSection::Files);
        }
        self.sync_watch();
        self.sync_dock();
    }

    /// **Close page**: the webview and Live Preview go and the start page
    /// shows, with the panel still open (SPEC 39).
    pub(super) fn browser_close_page(&mut self) {
        if self.browser.page.url.is_empty() {
            return;
        }
        self.live_preview = None;
        if let Some(web) = self.web.take() {
            web.focus_parent();
        }
        self.browser.close_page();
        self.browser_pump_at = None;
        if matches!(self.prompt, Prompt::BrowserUrl) {
            self.prompt = Prompt::None;
        }
        self.session_meta_dirty = true;
        self.sync_watch();
        self.schedule_redraw();
    }

    /// What turning it off closes.
    pub(super) fn browser_work(&self) -> Vec<String> {
        let mut work = Vec::new();
        // The address of the last session alone is not a page.
        let shown = self.web.is_some() || self.browser.open;
        if shown && !self.browser.page.url.is_empty() {
            work.push("The page that is open".to_owned());
        }
        if self.live_preview.is_some() {
            work.push("Live Preview".to_owned());
        }
        work
    }

    /// Turns the browser off: its page, webview and Live Preview go. The
    /// data of the sites stays.
    pub(super) fn browser_release(&mut self) {
        self.browser_close_page();
        // Without a page there may still be a server.
        self.live_preview = None;
        self.browser.open = false;
        self.browser.field = None;
        if matches!(self.prompt, Prompt::BrowserUrl) {
            self.prompt = Prompt::None;
        }
        self.sync_watch();
    }

    /// Starts (or retargets) the local HTTP server on `path`'s folder and opens
    /// it in the integrated browser panel (or system browser fallback).
    pub(super) fn open_html_live_preview(&mut self, path: &std::path::Path) {
        let url = match &self.live_preview {
            Some(server) => server.set_target(path),
            None => match crate::browser::live_preview::LivePreviewServer::start(path) {
                Ok(server) => {
                    let url = server.url();
                    self.live_preview = Some(server);
                    Ok(url)
                }
                Err(err) => Err(err),
            },
        };
        match url {
            Ok(url) => {
                self.open_url_in_panel(url);
                self.sync_watch();
            }
            Err(err) => {
                self.push_toast(
                    crate::ui::toast::ToastKind::Warning,
                    format!("Live Preview failed: {err}"),
                );
            }
        }
    }

    /// Notifies SSE clients and reloads the embedded browser when it is viewing
    /// the active Live Preview origin.
    pub(super) fn reload_live_preview(&mut self) {
        let Some(origin) = self.live_preview.as_ref().map(|lp| {
            lp.notify_reload();
            lp.origin_prefix()
        }) else {
            return;
        };
        if self.browser.open && self.browser.page.url.starts_with(&origin) {
            self.browser.console = Default::default();
            if let Some(web) = &self.web {
                web.reload();
            }
            self.schedule_redraw();
        }
        self.sync_watch();
    }

    /// Opens `url` in the panel (or the system browser when the panel is
    /// not available).
    pub(super) fn open_url_in_panel(&mut self, url: String) {
        if !self.browser_embedded() {
            self.open_external(url);
            return;
        }
        self.navigate(url);
        self.open_tools(crate::ui::sidebar::ToolsTab::Browser);
    }

    /// Loads `url` in the panel; the webview is created on the next frame
    /// when it does not exist yet.
    pub(super) fn navigate(&mut self, url: String) {
        let page = &mut self.browser.page;
        page.url = url.clone();
        page.title.clear();
        page.loading = true;
        self.browser.console = Default::default();
        self.browser.reload_pending = None;
        self.browser.field = None;
        if matches!(self.prompt, Prompt::BrowserUrl) {
            self.prompt = Prompt::None;
        }
        if let Some(web) = &self.web {
            web.load(&url);
        }
        self.session_meta_dirty = true;
        self.schedule_redraw();
    }

    /// The address field takes the keyboard (`Ctrl+L` in the page, a
    /// click on the field, `Open Port in Browser…`).
    pub(super) fn browser_focus_url(&mut self) {
        self.browser.open = true;
        self.browser.field = Some(UrlField::begin(&self.browser.page.url));
        self.prompt = Prompt::BrowserUrl;
        if let Some(web) = &self.web {
            web.focus_parent();
        }
        self.sync_dock();
    }

    /// Opens any `http(s)` URL in the system browser, off the UI thread.
    pub(super) fn open_external(&mut self, url: String) {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            log::warn!("browser: not an http(s) URL, not opened: {url}");
            return;
        }
        // The tests open nothing on the desktop.
        #[cfg(test)]
        if true {
            self.opened_outside.push(url);
            return;
        }
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("open-browser".into())
            .spawn(move || {
                if let Err(err) = open::that_detached(&url) {
                    log::warn!("browser: cannot open {url}: {err}");
                    let _ = proxy.send_event(crate::event::UserEvent::BrowserOpenFailed(format!(
                        "Could not open {url}: {err}"
                    )));
                }
            });
        if let Err(err) = spawned {
            self.push_toast(
                ToastKind::Error,
                format!("Could not open the browser: {err}"),
            );
        }
    }

    /// Keys while the address field has the keyboard.
    pub(super) fn browser_url_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        if matches!(
            self.settings.keymap.lookup(&base, mods),
            Some(Action::Paste | Action::PasteOrLiteral)
        ) {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            return;
        }
        let Some(field) = &mut self.browser.field else {
            self.prompt = Prompt::None;
            return;
        };
        let select_all = (mods.ctrl() || mods.super_key())
            && matches!(&base, Key::Character(c) if c.eq_ignore_ascii_case("a"));
        match &event.logical_key {
            _ if select_all => field.select_all(),
            Key::Named(NamedKey::Escape) => {
                self.browser.field = None;
                self.prompt = Prompt::None;
                if let Some(web) = &self.web {
                    web.focus();
                }
            }
            Key::Named(NamedKey::Enter) => {
                let text = field.text.clone();
                match resolve_input(&text, &self.settings.config.browser.search_url) {
                    Some(url) => {
                        self.navigate(url);
                        // Typed by the user: the page takes the keyboard.
                        if let Some(web) = &self.web {
                            web.focus();
                        }
                    }
                    None => {
                        self.browser.field = None;
                        self.prompt = Prompt::None;
                    }
                }
            }
            Key::Named(NamedKey::Backspace) => field.backspace(Reach::of(mods)),
            Key::Named(NamedKey::Delete) => field.delete(Reach::of(mods)),
            Key::Named(NamedKey::ArrowLeft) => field.left(),
            Key::Named(NamedKey::ArrowRight) => field.right(),
            Key::Named(NamedKey::Home) => field.home(),
            Key::Named(NamedKey::End) => field.end(),
            _ => {
                if let Some(text) = event.text.as_deref()
                    && !text.chars().any(char::is_control)
                    && (!mods.ctrl() || mods.alt())
                {
                    field.insert(text);
                }
            }
        }
        self.schedule_redraw();
    }

    /// Clipboard text pasted into the address field.
    pub(super) fn browser_url_paste(&mut self, text: &str) -> bool {
        if !matches!(self.prompt, Prompt::BrowserUrl) {
            return false;
        }
        if let Some(field) = &mut self.browser.field {
            field.insert(text.lines().next().unwrap_or(""));
        }
        self.schedule_redraw();
        true
    }

    /// A click on a control of the panel.
    pub(super) fn browser_click(&mut self, part: BrowserPart) {
        match part {
            BrowserPart::Back => {
                if let Some(web) = &self.web {
                    web.back();
                }
            }
            BrowserPart::Forward => {
                if let Some(web) = &self.web {
                    web.forward();
                }
            }
            BrowserPart::Reload => self.browser_reload(),
            BrowserPart::Url => {
                if self.browser.field.is_none() {
                    self.browser_focus_url();
                } else {
                    self.prompt = Prompt::BrowserUrl;
                }
            }
            BrowserPart::Device => {
                self.browser.device = self.browser.device.next();
                self.session_meta_dirty = true;
            }
            BrowserPart::Console | BrowserPart::DevTools => self.browser_devtools(),
            BrowserPart::External => {
                let url = self.browser.page.url.clone();
                if !url.is_empty() {
                    self.open_external(url);
                }
            }
            BrowserPart::Detach => self.toggle_browser_float(),
            BrowserPart::Close => self.close_browser_panel(),
            BrowserPart::ClosePage => self.browser_close_page(),
            BrowserPart::Server(port) => {
                if let Some(url) = self
                    .browser_servers()
                    .into_iter()
                    .find(|s| s.port == port)
                    .map(|s| s.url)
                {
                    self.navigate(url);
                }
            }
            BrowserPart::Resize | BrowserPart::Body => {}
        }
        self.schedule_redraw();
    }

    /// Reload, or stop while loading.
    pub(super) fn browser_reload(&mut self) {
        let Some(web) = &self.web else {
            return;
        };
        if self.browser.page.loading {
            web.stop();
            self.browser.page.loading = false;
        } else {
            self.browser.console = Default::default();
            self.browser.page.loading = true;
            web.reload();
        }
        self.schedule_redraw();
    }

    pub(super) fn browser_devtools(&mut self) {
        if let Some(web) = &self.web {
            web.devtools();
            self.browser.console = Default::default();
        }
        self.schedule_redraw();
    }

    pub(super) fn browser_zoom(&mut self, delta: Option<f64>) {
        match delta {
            Some(d) => self.browser.zoom_by(d),
            None => self.browser.zoom = 1.0,
        }
        if let Some(web) = &self.web {
            web.zoom(self.browser.zoom);
        }
        self.push_toast(
            ToastKind::Info,
            format!("Page zoom {:.0} %", self.browser.zoom * 100.0),
        );
    }

    pub(super) fn browser_zoom_step(&mut self, zoom_in: bool) {
        self.browser_zoom(Some(if zoom_in { ZOOM_STEP } else { -ZOOM_STEP }));
    }

    pub(super) fn browser_clear_data(&mut self) {
        if let Some(web) = &self.web {
            web.clear_data();
            self.browser.console = Default::default();
            self.push_toast(
                ToastKind::Info,
                "Browser cookies, storage and cache cleared".to_owned(),
            );
        }
    }

    pub(super) fn browser_copy_url(&mut self) {
        let url = self.browser.page.url.clone();
        if !url.is_empty() {
            self.clipboard.store(ClipboardKind::Clipboard, url);
            self.push_toast(ToastKind::Info, "URL copied".to_owned());
        }
    }

    /// Float ↔ dock.
    pub(super) fn toggle_browser_float(&mut self) {
        // Since v0.17.0 the browser stays in the tools panel.
        self.browser.mode = PanelMode::Docked;
        self.session_meta_dirty = true;
        self.open_tools(crate::ui::sidebar::ToolsTab::Browser);
    }

    /// A webview event (UI thread).
    pub(super) fn on_browser_event(&mut self, event: BrowserEvent) {
        match event {
            BrowserEvent::Loading(url) => {
                self.browser.page.loading = true;
                if !url.is_empty() && url != "about:blank" {
                    if url != self.browser.page.url {
                        self.browser.console = Default::default();
                    }
                    self.browser.page.url = url;
                }
            }
            BrowserEvent::Loaded(url) => {
                self.browser.page.loading = false;
                if !url.is_empty() && url != "about:blank" {
                    self.browser.page.url = url;
                }
                if let Some(web) = &self.web {
                    let (back, forward) = web.history();
                    self.browser.page.can_back = back;
                    self.browser.page.can_forward = forward;
                    if (self.browser.zoom - 1.0).abs() > f64::EPSILON {
                        web.zoom(self.browser.zoom);
                    }
                }
                self.session_meta_dirty = true;
            }
            BrowserEvent::Title(title) => self.browser.page.title = title,
            BrowserEvent::Message(json) => match PageMessage::parse(&json) {
                Some(PageMessage::Console { level, msg }) => {
                    if self.settings.config.browser.capture_console {
                        self.browser.console.push(level == "error", &msg);
                    }
                }
                Some(msg @ PageMessage::Key { .. }) => match msg.key() {
                    Some(PageKey::FocusUrl) => self.browser_focus_url(),
                    Some(PageKey::TogglePanel) => self.close_browser_panel(),
                    Some(PageKey::Sessions) => {
                        self.toggle_panel(crate::ui::sidebar::SidebarSection::Sessions)
                    }
                    Some(PageKey::DevTools) => self.browser_devtools(),
                    Some(PageKey::Reload) => self.browser_reload(),
                    None => {}
                },
                None => log::debug!("browser: unknown page message"),
            },
            BrowserEvent::OpenHere(url) => {
                if crate::browser::browsable(&url) {
                    self.navigate(url);
                }
            }
            BrowserEvent::External(url) => {
                log::info!("browser: handing {url} to the system");
                let spawned = threads::spawn(ExtensionId::Browser, "browser-external", move || {
                    if let Err(err) = open::that_detached(&url) {
                        log::warn!("browser: cannot open {url}: {err}");
                    }
                });
                if let Err(err) = spawned {
                    log::warn!("browser: cannot start the thread that opens a link: {err}");
                }
            }
        }
        self.schedule_redraw();
    }

    /// A server printed its URL again while it listened: with
    /// `browser.reload_on_restart`, the page of that port reloads once the
    /// server answers.
    pub(super) fn browser_server_restarted(&mut self, port: u16) {
        if self.settings.config.browser.reload_on_restart
            && self.browser.open
            && self.browser.local_port() == Some(port)
        {
            self.browser.reload_pending = Some(port);
        }
    }

    /// A port answered (`PortProbed`): a pending reload runs, and with
    /// `browser.open_on_detect` an empty panel opens the new server.
    pub(super) fn browser_port_listening(&mut self, tab: crate::event::TabId, port: u16) {
        if self.browser.reload_pending == Some(port) {
            self.browser.reload_pending = None;
            if let Some(web) = &self.web {
                self.browser.console = Default::default();
                web.reload();
            }
        }
        if self.settings.config.browser.open_on_detect
            && self.browser_embedded()
            && self.tabs.active_id() == Some(tab)
            && self.browser.page.url.is_empty()
        {
            let url = self
                .tabs
                .get(tab)
                .and_then(|t| t.ports.urls.iter().find(|u| u.port == port))
                .map(|u| u.url.clone());
            if let Some(url) = url {
                self.open_url_in_panel(url);
            }
        }
    }

    /// An overlay covers the page: the native view, drawn above xlr8's
    /// surface, hides meanwhile.
    fn web_covered(&self, page: Rect) -> bool {
        // Settings cover the terminals only (v0.19.0): a browser docked
        // beside them stays.
        if let Some(state) = &self.settings_ui
            && (state.area.is_empty() || !state.area.intersect(page).is_empty())
        {
            return true;
        }
        if let Some(menu) = &self.app_menu
            && !menu.rect.intersect(page).is_empty()
        {
            return true;
        }
        let menu = match &self.prompt {
            Prompt::Palette(_)
            | Prompt::RemoteConfirm(_)
            | Prompt::KillConfirm(_)
            | Prompt::Stats(_)
            | Prompt::Extensions(_)
            | Prompt::ExtensionConfirm(_)
            | Prompt::Welcome(_)
            | Prompt::CloseConfirm(_)
            | Prompt::ScmConfirm(_)
            | Prompt::BranchPicker(_) => return true,
            Prompt::ContextMenu(m) => Some(m.menu.rect),
            Prompt::ProfileMenu(m) => Some(m.menu_rect),
            Prompt::BrowserMenu(m) => Some(m.rect),
            Prompt::Forwards(m) => Some(m.rect),
            _ => None,
        };
        if menu.is_some_and(|r| !r.intersect(page).is_empty()) {
            return true;
        }
        self.explorer_floating()
            && self.float_front == PanelKind::Explorer
            && !self.explorer_float_rect.intersect(page).is_empty()
    }

    /// After a frame: creates the webview the first time a page shows,
    /// places it over the page rectangle and hides it when the panel is
    /// closed, on the start page or covered.
    pub(super) fn sync_webview(&mut self) {
        let page = if self.browser.open && self.browser_embedded() {
            self.browser_layout.page
        } else {
            None
        };
        let Some(page) = page else {
            if let Some(web) = &mut self.web {
                web.set_visible(false);
                web.set_panel_open(false);
            }
            return;
        };
        let covered = self.web_covered(page);
        if self.web.is_none() {
            if covered || self.browser.page.url.is_empty() {
                return;
            }
            let Some(window) = self.window.clone() else {
                return;
            };
            let bg = self.settings.theme.background;
            let data_dir = self.data_dir.as_ref().map(|d| d.join("webview"));
            let events = view::Events {
                proxy: self.proxy.clone(),
                view: self.browser.new_view(),
            };
            match view::create(
                &window,
                &self.browser.page.url,
                page,
                (bg.0, bg.1, bg.2),
                data_dir.as_deref(),
                events,
            ) {
                Ok(web) => {
                    log::info!("browser: webview created");
                    self.web = Some(web);
                    self.browser_pump_at = view::NEEDS_PUMP.then(Instant::now);
                }
                Err(err) => {
                    log::warn!("browser: cannot create the webview: {err}");
                    self.browser.unavailable = Some(err.clone());
                    let url = self.browser.page.url.clone();
                    self.push_toast(
                        ToastKind::Warning,
                        format!(
                            "Built-in browser not available ({err}); opening the system browser"
                        ),
                    );
                    self.close_browser_panel();
                    self.open_external(url);
                }
            }
            return;
        }
        if let Some(web) = &mut self.web {
            web.set_panel_open(true);
            web.set_bounds(page);
            web.set_visible(!covered);
        }
    }

    /// The pointer pressed somewhere in xlr8's own surface: the keyboard
    /// comes back from the page.
    pub(super) fn browser_focus_back(&mut self) {
        if let Some(web) = &self.web {
            web.focus_parent();
        }
    }

    /// Runs GTK's loop (Linux) and says when to run it again.
    pub(super) fn browser_pump(&mut self, now: Instant) -> Option<Instant> {
        if !view::NEEDS_PUMP || self.web.is_none() {
            return None;
        }
        view::pump();
        // Often while a page shows; a hidden one is pumped rarely.
        let visible = self.browser.open && self.browser_layout.page.is_some();
        let next = now + if visible { PUMP_EVERY } else { PUMP_EVERY * 30 };
        self.browser_pump_at = Some(next);
        Some(next)
    }

    /// The docked panel's width follows the pointer (`x` physical).
    pub(super) fn browser_resize_to(&mut self, x: f32) {
        let eff = self.effective_ui_scale().max(0.1);
        let w = self
            .renderer
            .as_ref()
            .map_or(1024.0, |r| r.surface_size()[0] as f32);
        let left = self.renderer.as_ref().map_or(0.0, |r| r.insets().left);
        let wanted = (w - x) / eff;
        self.browser.dock_width = crate::browser::clamp_dock_width(wanted, (w - left) / eff);
        self.sync_dock();
    }

    /// A browser command of the palette.
    pub(super) fn browser_command(&mut self, command: crate::ui::palette::BrowserCommand) {
        use crate::ui::palette::BrowserCommand as C;
        if command == C::FloatExplorer {
            self.toggle_explorer_float();
            return;
        }
        if !self.browser_embedded() {
            self.push_toast(
                ToastKind::Info,
                "The built-in browser is off (browser.embedded) or not available".to_owned(),
            );
            return;
        }
        match command {
            C::ToggleFloat => self.toggle_browser_float(),
            C::Reload => self.browser_reload(),
            C::DevTools => self.browser_devtools(),
            C::NextViewport => {
                self.browser.open = true;
                self.browser.device = self.browser.device.next();
                self.session_meta_dirty = true;
                self.sync_dock();
            }
            C::ZoomIn => self.browser_zoom_step(true),
            C::ZoomOut => self.browser_zoom_step(false),
            C::ZoomReset => self.browser_zoom(None),
            C::CopyUrl => self.browser_copy_url(),
            C::OpenExternal => {
                let url = self.browser.page.url.clone();
                if !url.is_empty() {
                    self.open_external(url);
                }
            }
            C::ClearData => self.browser_clear_data(),
            C::ClosePage => self.browser_close_page(),
            C::FloatExplorer => {}
        }
        self.schedule_redraw();
    }
}
