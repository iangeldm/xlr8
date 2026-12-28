//! The native webview of the browser panel (SPEC 14): a child of xlr8's
//! window placed over the panel's page area (`wry`: WebView2 on Windows,
//! WKWebView on macOS, WebKitGTK on Linux under X11). It draws above the
//! GPU surface, so the app hides it while an overlay covers it.
//!
//! Built without the `browser` feature, [`WebPane::create`] always fails
//! and pages go to the system browser.

use std::path::Path;

use winit::event_loop::EventLoopProxy;
use winit::window::Window;

use crate::event::UserEvent;
use crate::ui::layout::Rect;

/// What the webview reports to the event loop (on the UI thread).
#[cfg_attr(not(feature = "browser"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserEvent {
    /// A navigation of the main frame started.
    Loading(String),
    /// The page finished loading.
    Loaded(String),
    Title(String),
    /// A message posted by the page script (`browser::PageMessage`).
    Message(String),
    /// `target="_blank"` / `window.open`: loaded in the panel instead.
    OpenHere(String),
    /// A link the webview does not handle (`mailto:`, editor links…).
    External(String),
}

#[cfg_attr(not(feature = "browser"), allow(dead_code))]
/// Where a webview's events go, with its number: those of a view already
/// destroyed are told apart (`BrowserPanel::is_current`).
#[derive(Clone)]
pub struct Events {
    pub proxy: EventLoopProxy<UserEvent>,
    pub view: u64,
}

#[cfg_attr(not(feature = "browser"), allow(dead_code))]
fn send(to: &Events, event: BrowserEvent) {
    let _ = to.proxy.send_event(UserEvent::Browser(to.view, event));
}

#[cfg(feature = "browser")]
mod imp {
    use super::{BrowserEvent, Events, send};
    use std::path::Path;

    use winit::window::Window;
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder};

    use crate::ui::layout::Rect;

    pub struct WebPane {
        view: WebView,
        _context: WebContext,
        visible: bool,
        panel_open: bool,
        bounds: Option<[i32; 4]>,
    }

    fn wry_rect(r: Rect) -> wry::Rect {
        wry::Rect {
            position: PhysicalPosition::new(r.x.round() as i32, r.y.round() as i32).into(),
            size: PhysicalSize::new(r.w.round().max(1.0) as u32, r.h.round().max(1.0) as u32)
                .into(),
        }
    }

    impl WebPane {
        pub fn create(
            window: &Window,
            url: &str,
            bounds: Rect,
            background: (u8, u8, u8),
            data_dir: Option<&Path>,
            events: Events,
        ) -> Result<Self, String> {
            #[cfg(target_os = "linux")]
            super::linux::init(window)?;
            let mut context = WebContext::new(data_dir.map(Path::to_path_buf));
            let (p_load, p_title, p_ipc, p_nav, p_new) = (
                events.clone(),
                events.clone(),
                events.clone(),
                events.clone(),
                events,
            );
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_url(url)
                .with_bounds(wry_rect(bounds))
                .with_background_color((background.0, background.1, background.2, 255))
                .with_devtools(true)
                // The terminal keeps the keyboard until the page is clicked.
                .with_focused(false)
                .with_hotkeys_zoom(true)
                .with_clipboard(true)
                .with_accept_first_mouse(true)
                .with_initialization_script_for_main_only(crate::browser::PAGE_SCRIPT, true)
                .with_on_page_load_handler(move |event, url| {
                    let event = match event {
                        PageLoadEvent::Started => BrowserEvent::Loading(url),
                        PageLoadEvent::Finished => BrowserEvent::Loaded(url),
                    };
                    send(&p_load, event);
                })
                .with_document_title_changed_handler(move |title| {
                    send(&p_title, BrowserEvent::Title(title));
                })
                .with_ipc_handler(move |request| {
                    send(&p_ipc, BrowserEvent::Message(request.into_body()));
                })
                .with_navigation_handler(move |url| {
                    if crate::browser::browsable(&url) {
                        true
                    } else {
                        send(&p_nav, BrowserEvent::External(url));
                        false
                    }
                })
                .with_new_window_req_handler(move |url, _features| {
                    send(&p_new, BrowserEvent::OpenHere(url));
                    NewWindowResponse::Deny
                })
                .build_as_child(window)
                .map_err(|e| e.to_string())?;
            Ok(Self {
                view,
                _context: context,
                visible: true,
                panel_open: true,
                bounds: None,
            })
        }

        /// Places the page (physical pixels); a no-op when unchanged.
        pub fn set_bounds(&mut self, r: Rect) {
            let key = [
                r.x.round() as i32,
                r.y.round() as i32,
                r.w.round() as i32,
                r.h.round() as i32,
            ];
            if self.bounds == Some(key) {
                return;
            }
            self.bounds = Some(key);
            if let Err(err) = self.view.set_bounds(wry_rect(r)) {
                log::warn!("browser: set_bounds: {err}");
            }
        }

        pub fn set_visible(&mut self, visible: bool) {
            if self.visible == visible {
                return;
            }
            self.visible = visible;
            if let Err(err) = self.view.set_visible(visible) {
                log::warn!("browser: set_visible: {err}");
            }
        }

        /// With its panel closed the page stays, with less memory.
        pub fn set_panel_open(&mut self, open: bool) {
            let changed = std::mem::replace(&mut self.panel_open, open) != open;
            // Only WebView2 can be asked for it.
            #[cfg(not(windows))]
            let _ = changed;
            #[cfg(windows)]
            if changed {
                use wry::{MemoryUsageLevel, WebViewExtWindows};
                let level = match open {
                    true => MemoryUsageLevel::Normal,
                    false => MemoryUsageLevel::Low,
                };
                if let Err(err) = self.view.set_memory_usage_level(level) {
                    log::warn!("browser: memory usage level: {err}");
                }
            }
        }

        pub fn load(&self, url: &str) {
            if let Err(err) = self.view.load_url(url) {
                log::warn!("browser: load {url}: {err}");
            }
        }

        pub fn reload(&self) {
            if let Err(err) = self.view.reload() {
                log::warn!("browser: reload: {err}");
            }
        }

        pub fn back(&self) {
            let _ = self.view.go_back();
        }

        pub fn forward(&self) {
            let _ = self.view.go_forward();
        }

        /// `(can_back, can_forward)`.
        pub fn history(&self) -> (bool, bool) {
            (
                self.view.can_go_back().unwrap_or(true),
                self.view.can_go_forward().unwrap_or(false),
            )
        }

        pub fn stop(&self) {
            let _ = self.view.evaluate_script("window.stop()");
        }

        pub fn zoom(&self, factor: f64) {
            if let Err(err) = self.view.zoom(factor) {
                log::warn!("browser: zoom: {err}");
            }
        }

        pub fn devtools(&self) {
            self.view.open_devtools();
        }

        /// Clears cookies, storage and cache, then reloads.
        pub fn clear_data(&self) {
            if let Err(err) = self.view.clear_all_browsing_data() {
                log::warn!("browser: clear data: {err}");
            }
            self.reload();
        }

        pub fn focus(&self) {
            let _ = self.view.focus();
        }

        /// Gives the keyboard back to xlr8's window.
        pub fn focus_parent(&self) {
            let _ = self.view.focus_parent();
        }
    }
}

#[cfg(not(feature = "browser"))]
mod imp {
    use std::path::Path;

    use winit::window::Window;

    use super::Events;
    use crate::ui::layout::Rect;

    /// Stand-in without the `browser` feature: never created.
    pub struct WebPane(());

    #[allow(clippy::unused_self)]
    impl WebPane {
        pub fn create(
            _window: &Window,
            _url: &str,
            _bounds: Rect,
            _background: (u8, u8, u8),
            _data_dir: Option<&Path>,
            _events: Events,
        ) -> Result<Self, String> {
            Err("this build of xlr8 has no built-in browser".to_owned())
        }
        pub fn set_bounds(&mut self, _r: Rect) {}
        pub fn set_visible(&mut self, _visible: bool) {}
        pub fn set_panel_open(&mut self, _open: bool) {}
        pub fn load(&self, _url: &str) {}
        pub fn reload(&self) {}
        pub fn back(&self) {}
        pub fn forward(&self) {}
        pub fn history(&self) -> (bool, bool) {
            (false, false)
        }
        pub fn stop(&self) {}
        pub fn zoom(&self, _factor: f64) {}
        pub fn devtools(&self) {}
        pub fn clear_data(&self) {}
        pub fn focus(&self) {}
        pub fn focus_parent(&self) {}
    }
}

pub use imp::WebPane;

/// Creates the webview (see [`imp::WebPane::create`]).
pub fn create(
    window: &Window,
    url: &str,
    bounds: Rect,
    background: (u8, u8, u8),
    data_dir: Option<&Path>,
    events: Events,
) -> Result<WebPane, String> {
    WebPane::create(window, url, bounds, background, data_dir, events)
}

/// Runs GTK's pending events (Linux): WebKitGTK needs its loop to run next
/// to winit's. A no-op elsewhere and before the first webview.
pub fn pump() {
    #[cfg(all(feature = "browser", target_os = "linux"))]
    linux::pump();
}

/// Whether [`pump`] must run on a timer while a page shows (Linux: GTK's
/// events do not wake winit's loop).
pub const NEEDS_PUMP: bool = cfg!(all(feature = "browser", target_os = "linux"));

#[cfg(all(feature = "browser", target_os = "linux"))]
mod linux {
    use std::cell::Cell;

    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    thread_local! {
        static READY: Cell<bool> = const { Cell::new(false) };
    }

    /// `XErrorEvent` (Xlib), to read its error code in the hook.
    #[repr(C)]
    struct XErrorEvent {
        kind: i32,
        display: *mut std::ffi::c_void,
        resource_id: std::ffi::c_ulong,
        serial: std::ffi::c_ulong,
        error_code: u8,
        request_code: u8,
        minor_code: u8,
    }

    /// GTK on X11, once. The child webview needs an X11 parent: under
    /// Wayland it fails and the system browser is used.
    pub fn init(window: &Window) -> Result<(), String> {
        if READY.with(Cell::get) {
            return Ok(());
        }
        let handle = window.window_handle().map_err(|e| e.to_string())?;
        if !matches!(
            handle.as_raw(),
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)
        ) {
            return Err(
                "the built-in browser needs X11 on Linux (Wayland is not supported)".to_owned(),
            );
        }
        gtk::gdk::set_allowed_backends("x11");
        gtk::init().map_err(|e| format!("cannot start GTK: {e}"))?;
        // WebKitGTK's GL setup can raise a harmless BadMatch-like error
        // (170) that winit would otherwise report.
        winit::platform::x11::register_xlib_error_hook(Box::new(|_display, error| {
            let error = error.cast::<XErrorEvent>();
            // SAFETY: Xlib passes a valid `XErrorEvent` to the hook.
            unsafe { (*error).error_code == 170 }
        }));
        READY.with(|r| r.set(true));
        Ok(())
    }

    pub fn pump() {
        if !READY.with(Cell::get) {
            return;
        }
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
    }
}
