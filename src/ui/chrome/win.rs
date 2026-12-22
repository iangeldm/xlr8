//! Windows part of the custom decorations (SPEC 12):
//!
//! - Rounded corners from DWM (`DWMWA_WINDOW_CORNER_PREFERENCE`).
//! - A window subclass that answers `HTMAXBUTTON` to `WM_NCHITTEST` over the
//!   maximize button, the only way Windows 11 shows the snap layouts menu
//!   for a custom title bar. Over that button the mouse is non-client, so
//!   the subclass also tracks its hover (for the button's look) and toggles
//!   maximize on click. Every other message goes on to winit untouched.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_NONE,
    DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmEnableBlurBehindWindow,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateRectRgn, DeleteObject, InvalidateRect, ScreenToClient,
};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, HTMAXBUTTON, IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindow,
    WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_MOUSEMOVE, WM_MOVING, WM_NCDESTROY,
    WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::config::appearance::Backdrop;
use crate::ui::layout::Rect;

/// Id of xlr8's subclass on the window.
const SUBCLASS_ID: usize = 0x786c_7238; // "xlr8"

/// State shared between the UI thread and the subclass (which runs on the
/// same thread, inside winit's message dispatch).
#[derive(Debug, Default)]
pub struct SnapState {
    /// Custom decorations on: otherwise the subclass does nothing.
    enabled: AtomicBool,
    /// Maximize button in client physical pixels: x, y, w, h.
    rect: [AtomicI32; 4],
    hovered: AtomicBool,
    pressed: AtomicBool,
    /// Window is inside Windows' modal move/resize loop (`WM_ENTERSIZEMOVE`..`WM_EXITSIZEMOVE`).
    in_size_move: AtomicBool,
    /// That loop is moving the window, not resizing it (`WM_MOVING`).
    moving: AtomicBool,
    /// Last DPI forwarded to winit (`96` = 100%).
    applied_dpi: AtomicU32,
    /// Deferred `WM_DPICHANGED` wparam while dragging across monitors of
    /// different DPIs, preventing Windows' border ping-pong oscillation.
    pending_dpi_wparam: AtomicUsize,
    pending_dpi_w: AtomicI32,
    pending_dpi_h: AtomicI32,
}

impl SnapState {
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            self.hovered.store(false, Ordering::Relaxed);
            self.pressed.store(false, Ordering::Relaxed);
        }
    }

    /// Where the maximize button is this frame.
    pub fn set_button(&self, r: Rect) {
        let v = [r.x, r.y, r.w, r.h].map(|f| f.round() as i32);
        for (slot, value) in self.rect.iter().zip(v) {
            slot.store(value, Ordering::Relaxed);
        }
    }

    /// The pointer is over the maximize button (non-client hover).
    pub fn hovered(&self) -> bool {
        self.hovered.load(Ordering::Relaxed)
    }

    /// The user is dragging the window and has not let go yet.
    pub fn moving(&self) -> bool {
        self.moving.load(Ordering::Relaxed)
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        let [rx, ry, rw, rh] = self.rect.each_ref().map(|a| a.load(Ordering::Relaxed));
        rw > 0 && rh > 0 && x >= rx && x < rx + rw && y >= ry && y < ry + rh
    }
}

/// The pointer in `window`'s physical pixels, wherever it was last moved.
pub fn cursor_in(window: &Window) -> Option<[f32; 2]> {
    let hwnd = hwnd_of(window)?;
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is a valid, writable `POINT` and `hwnd` is the live
    // window of this thread.
    let ok = unsafe { GetCursorPos(&mut point) != 0 && ScreenToClient(hwnd, &mut point) != 0 };
    ok.then_some([point.x as f32, point.y as f32])
}

fn hwnd_of(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// Asks DWM for rounded corners (Windows 11; ignored before).
pub fn round_corners(window: &Window) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let pref = DWMWCP_ROUND;
    // SAFETY: valid window handle, pointer to a live i32 of the size given.
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            std::ptr::from_ref(&pref).cast(),
            std::mem::size_of_val(&pref) as u32,
        )
    };
    if hr != 0 {
        log::debug!("chrome: DWM corner preference not applied ({hr:#x})");
    }
}

/// Makes the window's transparent pixels show the desktop, or the system's
/// `backdrop` (Windows 11; ignored before), in the dark or light tone.
pub fn set_translucent(window: &Window, translucent: bool, backdrop: Backdrop, dark: bool) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let kind = match backdrop {
        _ if !translucent => DWMSBT_AUTO,
        Backdrop::None => DWMSBT_NONE,
        Backdrop::Blur => DWMSBT_TRANSIENTWINDOW,
        Backdrop::Mica => DWMSBT_MAINWINDOW,
    };
    let effect = translucent && backdrop != Backdrop::None;
    // The backdrop is drawn where the frame reaches: all of the window.
    // Without it, the 1 px that keeps the shadow of an undecorated window.
    let margin = if effect {
        -1
    } else {
        i32::from(!window.is_decorated())
    };
    let margins = MARGINS {
        cxLeftWidth: margin,
        cxRightWidth: margin,
        cyTopHeight: margin,
        cyBottomHeight: margin,
    };
    let dark = i32::from(dark);
    // SAFETY: a valid window handle, pointers to live values of the sizes
    // given, and a region this function creates and frees.
    unsafe {
        // An empty region: no blur, only the alpha of the window's pixels.
        let region = CreateRectRgn(0, 0, -1, -1);
        let behind = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: i32::from(translucent),
            hRgnBlur: region,
            fTransitionOnMaximized: 0,
        };
        let hr = DwmEnableBlurBehindWindow(hwnd, &behind);
        if hr != 0 {
            log::debug!("chrome: window transparency not applied ({hr:#x})");
        }
        DeleteObject(region);
        for (attribute, value) in [
            (DWMWA_USE_IMMERSIVE_DARK_MODE, dark),
            (DWMWA_SYSTEMBACKDROP_TYPE, kind),
        ] {
            DwmSetWindowAttribute(
                hwnd,
                attribute as u32,
                std::ptr::from_ref(&value).cast(),
                std::mem::size_of_val(&value) as u32,
            );
        }
        DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

/// Installs the snap layouts subclass. `None` (logged) if it fails: only the
/// snap layouts menu is lost.
pub fn install(window: &Window) -> Option<Arc<SnapState>> {
    let hwnd = hwnd_of(window)?;
    let state = Arc::new(SnapState::default());
    let initial_dpi = (window.scale_factor() * 96.0).round().max(96.0) as u32;
    state.applied_dpi.store(initial_dpi, Ordering::Relaxed);
    let data = Arc::into_raw(Arc::clone(&state)) as usize;
    // SAFETY: valid window handle on this (its own) thread; `data` keeps one
    // strong count alive until `WM_NCDESTROY` releases it.
    let ok = unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, data) };
    if ok == 0 {
        // SAFETY: the subclass was not installed, so this is the only owner
        // of the count taken above.
        drop(unsafe { Arc::from_raw(data as *const SnapState) });
        log::warn!("chrome: cannot subclass the window, no snap layouts menu");
        return None;
    }
    Some(state)
}

fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE | TME_NONCLIENT,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: a properly sized struct for a valid window.
    unsafe { TrackMouseEvent(&mut tme) };
}

fn set_hover(hwnd: HWND, state: &SnapState, on: bool) {
    if state.hovered.swap(on, Ordering::Relaxed) != on {
        // Repaint: winit turns WM_PAINT into RedrawRequested.
        // SAFETY: valid window handle; a null rect invalidates it all.
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the pointer `install` leaked; it lives until
    // `WM_NCDESTROY` below.
    let state = unsafe { &*(data as *const SnapState) };
    if msg == WM_NCDESTROY {
        // SAFETY: removing our own subclass and releasing the count `install`
        // took, once, as the window goes away.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
            drop(Arc::from_raw(data as *const SnapState));
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
    }
    match msg {
        WM_ENTERSIZEMOVE => {
            state.in_size_move.store(true, Ordering::Relaxed);
            state.moving.store(false, Ordering::Relaxed);
            state.pending_dpi_wparam.store(0, Ordering::Relaxed);
        }
        WM_MOVING => state.moving.store(true, Ordering::Relaxed),
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xffff) as u32;
            if state.in_size_move.load(Ordering::Relaxed) {
                // Defer DPI resize until the user finishes dragging so the
                // window never resizes under the cursor and ping-pongs back
                // and forth across the monitor boundary.
                if new_dpi == state.applied_dpi.load(Ordering::Relaxed) {
                    state.pending_dpi_wparam.store(0, Ordering::Relaxed);
                } else if lparam != 0 {
                    // SAFETY: Windows passes a valid `*const RECT` in lparam for WM_DPICHANGED.
                    let suggested = unsafe { *(lparam as *const RECT) };
                    state
                        .pending_dpi_w
                        .store(suggested.right - suggested.left, Ordering::Relaxed);
                    state
                        .pending_dpi_h
                        .store(suggested.bottom - suggested.top, Ordering::Relaxed);
                    state.pending_dpi_wparam.store(wparam, Ordering::Relaxed);
                }
                return 0;
            }
            if new_dpi != 0 {
                state.applied_dpi.store(new_dpi, Ordering::Relaxed);
            }
        }
        WM_EXITSIZEMOVE => {
            state.in_size_move.store(false, Ordering::Relaxed);
            state.moving.store(false, Ordering::Relaxed);
            // SAFETY: exit the modal move loop first before applying any deferred DPI change.
            let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            let pending = state.pending_dpi_wparam.swap(0, Ordering::Relaxed);
            if pending != 0 {
                let new_dpi = (pending & 0xffff) as u32;
                if new_dpi != 0 && new_dpi != state.applied_dpi.load(Ordering::Relaxed) {
                    state.applied_dpi.store(new_dpi, Ordering::Relaxed);
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    // SAFETY: valid hwnd and writable RECT.
                    if unsafe { GetWindowRect(hwnd, &mut rect) } != 0 {
                        let w = state.pending_dpi_w.load(Ordering::Relaxed);
                        let h = state.pending_dpi_h.load(Ordering::Relaxed);
                        if w > 0 && h > 0 {
                            rect.right = rect.left + w;
                            rect.bottom = rect.top + h;
                        }
                        // SAFETY: forward one clean WM_DPICHANGED to winit at the drop position.
                        unsafe {
                            DefSubclassProc(
                                hwnd,
                                WM_DPICHANGED,
                                pending,
                                std::ptr::from_ref(&rect) as LPARAM,
                            );
                        }
                    }
                }
            }
            return res;
        }
        _ => {}
    }
    if state.enabled.load(Ordering::Relaxed) {
        let is_max = wparam == HTMAXBUTTON as usize;
        match msg {
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: i32::from((lparam & 0xffff) as u16 as i16),
                    y: i32::from(((lparam >> 16) & 0xffff) as u16 as i16),
                };
                // SAFETY: valid window handle and point.
                unsafe { ScreenToClient(hwnd, &mut pt) };
                if state.contains(pt.x, pt.y) {
                    return HTMAXBUTTON as LRESULT;
                }
            }
            WM_NCMOUSEMOVE => {
                set_hover(hwnd, state, is_max);
                if is_max {
                    track_leave(hwnd);
                }
            }
            WM_NCMOUSELEAVE | WM_MOUSEMOVE => set_hover(hwnd, state, false),
            WM_NCLBUTTONDOWN if is_max => {
                state.pressed.store(true, Ordering::Relaxed);
                return 0;
            }
            WM_NCLBUTTONUP if is_max => {
                if state.pressed.swap(false, Ordering::Relaxed) {
                    // SAFETY: valid window handle.
                    unsafe {
                        let cmd = if IsZoomed(hwnd) != 0 {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        };
                        ShowWindow(hwnd, cmd);
                    }
                }
                return 0;
            }
            _ => {}
        }
    }
    // SAFETY: forwarding the message unchanged to the next handler (winit).
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_rect_is_hit_tested_in_client_pixels() {
        let s = SnapState::default();
        assert!(!s.contains(0, 0));
        s.set_button(Rect::new(100.0, 0.0, 46.0, 40.0));
        assert!(s.contains(100, 0));
        assert!(s.contains(145, 39));
        assert!(!s.contains(146, 10));
        assert!(!s.contains(99, 10));
        s.set_enabled(false);
        assert!(!s.hovered());
    }
}
