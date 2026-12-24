//! The window itself: its events, its decorations and buttons, the room of
//! the terminals and of the side panels.

use std::time::{Duration, Instant};

use alacritty_terminal::term::TermMode;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::blocks::InputMode;
use crate::config::{Decorations, LayoutMode};
use crate::editor::render::compute_editor_height_px;
use crate::input::focus_report;
use crate::pointer::MULTI_CLICK_MS;
use crate::renderer::{Renderer, ViewportInsets};
use crate::ui::anim::AnimKey;
use crate::ui::chrome::{self, ChromeHit, WindowButton};
use crate::ui::layout::Rect;
use crate::ui::sidebar::SidebarSection;
use crate::ui::state::FADE_ANIM_DURATION;
use crate::ui::statusbar;
use crate::ui::toast::ToastKind;
use crate::ui::topbar::{self, WindowButtons};

use super::{APP_NAME, App, detach_ui, zoom_factor};

/// Window title for a title set by the child: an empty one falls back to
/// the app name.
pub(super) fn window_title(title: &str) -> &str {
    if title.is_empty() { APP_NAME } else { title }
}

impl App {
    /// Applies `appearance.opacity` and `appearance.backdrop` to every window.
    pub(super) fn sync_transparency(&mut self) {
        let opacity = self.settings.config.appearance.opacity;
        let mut used = opacity;
        if let Some(renderer) = &mut self.renderer {
            used = renderer.set_opacity(opacity);
        }
        if used > opacity {
            log::warn!("appearance.opacity: the GPU driver cannot composite the window");
        }
        crate::ui::design::set_window_opacity(used);
        if let Some(window) = &self.window {
            self.style_window(window, used < 1.0);
        }
        let mut detached = std::mem::take(&mut self.detached);
        for d in &mut detached {
            if let Some((window, renderer)) = d.window_and_renderer() {
                renderer.set_opacity(opacity);
                self.style_window(window, used < 1.0);
            }
        }
        self.detached = detached;
        self.schedule_redraw();
    }

    /// What the system draws behind a `translucent` window.
    pub(super) fn style_window(&self, window: &Window, translucent: bool) {
        let backdrop = self.settings.config.appearance.backdrop;
        #[cfg(windows)]
        {
            let dark = self.settings.theme.variant == crate::config::theme::Variant::Dark;
            chrome::win::set_translucent(window, translucent, backdrop, dark);
        }
        #[cfg(not(windows))]
        {
            window.set_transparent(translucent);
            let blur = backdrop != crate::config::appearance::Backdrop::None;
            window.set_blur(translucent && blur);
        }
    }

    /// Whether a side panel may show at all: Sessions not in
    /// `layout.mode: "tabs"` (the top tabs list the sessions), Files and
    /// Changes not while they float.
    pub(super) fn dock_shown(&self, section: SidebarSection) -> bool {
        match section {
            SidebarSection::Sessions => self.layout_mode != LayoutMode::Tabs,
            SidebarSection::Files | SidebarSection::Changes => {
                self.explorer_mode == crate::ui::float::PanelMode::Docked && !self.tools_detached()
            }
        }
    }

    /// Whether `section`'s docked panel is on screen.
    pub(super) fn panel_visible(&self, section: SidebarSection) -> bool {
        self.dock.is_open(section) && self.dock_shown(section)
    }

    /// Target logical width of the panels of `side`.
    pub(super) fn dock_target_logical(
        &self,
        side: crate::ui::dock::DockSide,
        surface_w: u32,
        eff_scale: f32,
    ) -> f32 {
        let window_w = surface_w as f32 / eff_scale.max(0.1);
        self.dock.side_width(side, window_w, |s| self.dock_shown(s))
    }

    /// Animated physical widths of the left and right panels at `now`.
    pub(super) fn dock_px(&self, surface_w: u32, eff_scale: f32, now: Instant) -> (f32, f32) {
        use crate::ui::dock::DockSide;
        // A detached window has no side panels; the tools panel's window is
        // its panel.
        match self.solo {
            Some(detach_ui::DetachKind::Tools) => return (0.0, surface_w as f32),
            Some(detach_ui::DetachKind::Tab(_)) => return (0.0, 0.0),
            None => {}
        }
        let px = |key, side| {
            let target = self.dock_target_logical(side, surface_w, eff_scale);
            (self.ui_state.anims.value(key, target, now) * eff_scale)
                .round()
                .max(0.0)
        };
        (
            px(AnimKey::SidebarWidth, DockSide::Left),
            px(AnimKey::DockRightWidth, DockSide::Right),
        )
    }

    /// The panels' widths at once for a new window size or scale (unless
    /// they are sliding), in physical pixels.
    pub(super) fn snap_dock(&mut self, surface_w: u32, eff_scale: f32, now: Instant) -> (f32, f32) {
        for (key, side) in [
            (AnimKey::SidebarWidth, crate::ui::dock::DockSide::Left),
            (AnimKey::DockRightWidth, crate::ui::dock::DockSide::Right),
        ] {
            if !self.ui_state.anims.is_key_active(key, now) {
                let target = self.dock_target_logical(side, surface_w, eff_scale);
                self.ui_state.anims.set_immediate(key, target, now);
            }
        }
        self.dock_px(surface_w, eff_scale, now)
    }

    /// Retargets the horizontal tab bar opacity and the panels' widths to
    /// match the current layout state.
    pub(super) fn sync_layout_anims(&mut self) {
        use crate::ui::dock::DockSide;
        let now = Instant::now();
        let tab_target = if self.show_tabs() { 1.0 } else { 0.0 };
        self.ui_state
            .anims
            .set_target(AnimKey::TabBarOpacity, tab_target, FADE_ANIM_DURATION, now);
        let (surface_w, eff_scale) = self.renderer.as_ref().map_or((1024, 1.0), |r| {
            (
                r.surface_size()[0],
                self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom)
                    * r.scale(),
            )
        });
        for (key, side) in [
            (AnimKey::SidebarWidth, DockSide::Left),
            (AnimKey::DockRightWidth, DockSide::Right),
        ] {
            let target = self.dock_target_logical(side, surface_w, eff_scale);
            self.ui_state
                .anims
                .set_target(key, target, FADE_ANIM_DURATION, now);
        }
        self.sidebar_resize_pending = true;
        self.session_meta_dirty = true;
    }

    /// Synchronizes the OS window title with the active tab's OSC title.
    pub(super) fn sync_window_title(&mut self) {
        let title = self
            .active_tab()
            .and_then(|t| t.osc_title.as_deref())
            .map_or(APP_NAME, window_title)
            .to_owned();
        self.set_title(&title);
    }

    /// Physical pixel insets reserved for the top bar, the side panels
    /// (`dock` = left and right panels, physical), the docked browser, the
    /// status line and the built-in input editor, clamped so the terminal
    /// viewport keeps at least 1×1 px.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chrome_insets(
        ui_scale: f32,
        window_scale: f32,
        surface_w: u32,
        surface_h: u32,
        dock: (f32, f32),
        editor_height_px: f32,
        dock_right_logical: f32,
        bars: bool,
    ) -> ViewportInsets {
        let eff = ui_scale * window_scale;
        // A detached window (v0.19.0) has its own title bar, as high as the
        // top bar, and no status line or docked browser.
        let (top, bottom) = if bars {
            (
                topbar::height_px(eff),
                statusbar::height_px(eff) + editor_height_px.max(0.0),
            )
        } else {
            (topbar::height_px(eff), editor_height_px.max(0.0))
        };
        let dock_right_logical = if bars { dock_right_logical } else { 0.0 };
        let max_h = (surface_h as f32 - 1.0).max(0.0);
        let top_clamped = top.min(max_h);
        let bottom_clamped = bottom.min((max_h - top_clamped).max(0.0));
        let max_w = (surface_w as f32 - 1.0).max(0.0);
        let left_clamped = dock.0.clamp(0.0, max_w);
        let panels_right = dock.1.clamp(0.0, (max_w - left_clamped).max(0.0));
        // The docked browser (SPEC 14), inside the right panels: clamped so
        // the terminal keeps its minimum width.
        let browser = if dock_right_logical > 0.0 && eff > 0.0 {
            let logical = crate::browser::clamp_dock_width(
                dock_right_logical,
                (surface_w as f32 - left_clamped - panels_right) / eff,
            );
            (logical * eff).round()
        } else {
            0.0
        };
        let right = panels_right + browser;
        let right_clamped = right.clamp(0.0, (max_w - left_clamped).max(0.0));
        ViewportInsets {
            left: left_clamped,
            top: top_clamped,
            bottom: bottom_clamped,
            right: right_clamped,
        }
    }

    /// Dynamic physical pixel height of the input editor panel for `mode` (`0` in
    /// `DirectTui` and `Classic`).
    pub(super) fn active_editor_height_px(
        &self,
        mode: InputMode,
        cell_h: f32,
        ui_scale: f32,
    ) -> f32 {
        match mode {
            InputMode::Editor => {
                let lines = self.tabs.active().map_or(1, |t| t.editor.line_count());
                compute_editor_height_px(
                    lines,
                    self.settings.config.editor.max_height_lines,
                    cell_h,
                    ui_scale,
                    false,
                )
            }
            InputMode::DirectCommand => compute_editor_height_px(1, 1, cell_h, ui_scale, true),
            InputMode::DirectTui | InputMode::Classic => 0.0,
        }
    }

    /// Physical pixel rectangle of the block viewport area.
    pub(super) fn block_viewport_rect(&self) -> Rect {
        let Some(renderer) = &self.renderer else {
            return Rect::default();
        };
        let [w, h] = renderer.surface_size();
        let insets = renderer.insets();
        Rect::new(
            insets.left,
            insets.top,
            (w as f32 - insets.left - insets.right).max(0.0),
            (h as f32 - insets.top - insets.bottom).max(0.0),
        )
    }

    /// Whether physical coordinate `(x, y)` lies inside the chrome bars or
    /// sidebar.
    pub(super) fn in_chrome_bars(&self, x: f32, y: f32) -> bool {
        let Some(renderer) = &self.renderer else {
            return false;
        };
        let insets = renderer.insets();
        let [w, h] = renderer.surface_size();
        x < insets.left
            || y < insets.top
            || (insets.bottom > 0.0 && y >= h as f32 - insets.bottom)
            || (insets.right > 0.0 && x >= w as f32 - insets.right)
    }

    /// Whether xlr8 draws the window's title bar: Windows and Linux with
    /// `window.decorations: "custom"`, unless it failed in this session.
    pub(super) fn custom_chrome(&self) -> bool {
        cfg!(not(target_os = "macos"))
            && self.settings.config.window.decorations == Decorations::Custom
            && !self.chrome_fallback
    }

    /// Window buttons of the custom title bar this frame.
    pub(super) fn window_buttons_state(&self) -> Option<WindowButtons> {
        if !self.custom_chrome() {
            return None;
        }
        let maximized = self.window.as_ref().is_some_and(|w| w.is_maximized());
        #[cfg(windows)]
        let max_hovered = self.snap.as_ref().is_some_and(|s| s.hovered());
        #[cfg(not(windows))]
        let max_hovered = false;
        Some(WindowButtons {
            maximized,
            max_hovered,
        })
    }

    /// Applies `window.decorations` (or the fallback) to every window.
    pub(super) fn apply_decorations(&mut self) {
        let custom = self.custom_chrome();
        if let Some(window) = &self.window {
            window.set_decorations(!custom);
        }
        #[cfg(windows)]
        if let Some(snap) = &self.snap {
            snap.set_enabled(custom);
        }
        for d in &self.detached {
            d.set_custom_chrome(custom);
        }
        self.last_titlebar_click = None;
        self.schedule_redraw();
    }

    /// The compositor refused a move or resize: native decorations for the
    /// rest of the session, with a warning in the log and one toast.
    pub(super) fn chrome_failed(&mut self, what: &str, err: &dyn std::fmt::Display) {
        log::warn!("chrome: {what} failed ({err}); using the system title bar");
        if self.chrome_fallback {
            return;
        }
        self.chrome_fallback = true;
        self.apply_decorations();
        self.push_toast(
            ToastKind::Warning,
            "This desktop cannot move a window with a custom title bar; using the system one"
                .to_owned(),
        );
    }

    /// Whether `pos` is on a resize handle (a side panel's edge, the docked
    /// browser's, a gutter between terminals, the commit graph's): they
    /// take the pointer before the scrollbars that share their edge.
    pub(super) fn resize_handle_at(&self, pos: [f32; 2]) -> bool {
        self.ui_state
            .hit_test(pos[0], pos[1])
            .is_some_and(|h| h.id.is_resize_handle())
    }

    /// What a point is for the custom decorations (`None` without them).
    pub(super) fn chrome_hit(&self, pos: [f32; 2]) -> ChromeHit {
        if !self.custom_chrome() {
            return ChromeHit::None;
        }
        let (Some(window), Some(renderer)) = (&self.window, &self.renderer) else {
            return ChromeHit::None;
        };
        let [w, h] = renderer.surface_size();
        let full = Rect::new(0.0, 0.0, w as f32, h as f32);
        // The title bar only: the renderer's insets are the focused
        // terminal's content, whose top sits below its window header, and
        // would stretch the window buttons over whatever is below the bar
        // (the Settings close button closed the app).
        let top = topbar::height_px(self.effective_ui_scale()).min(h as f32);
        let bar = Rect::new(0.0, 0.0, w as f32, top);
        chrome::hit_test((pos[0], pos[1]), full, bar, window.is_maximized())
    }

    /// Minimize, maximize/restore or close from the custom title bar.
    pub(super) fn window_button(&mut self, button: WindowButton, event_loop: &ActiveEventLoop) {
        let Some(window) = &self.window else {
            return;
        };
        match button {
            WindowButton::Minimize => window.set_minimized(true),
            WindowButton::MaximizeRestore => window.set_maximized(!window.is_maximized()),
            // A window of its own docks back: nothing is lost.
            WindowButton::Close => match self.solo {
                Some(kind) => self.request_detach(kind),
                None => self.request_close(event_loop),
            },
        }
    }

    /// Left press on the custom title bar where no widget is, or on a resize
    /// border: moves, maximizes/restores (double click) or resizes the
    /// window. Returns whether the press was taken.
    pub(super) fn chrome_press(&mut self, hit: ChromeHit, now: Instant) -> bool {
        let Some(window) = self.window.clone() else {
            return false;
        };
        match hit {
            ChromeHit::Resize(dir) => {
                if let Err(err) = window.drag_resize_window(dir) {
                    self.chrome_failed("resizing", &err);
                }
                true
            }
            ChromeHit::Drag => {
                let double = self.last_titlebar_click.is_some_and(|t| {
                    now.saturating_duration_since(t) < Duration::from_millis(MULTI_CLICK_MS)
                });
                if double {
                    self.last_titlebar_click = None;
                    window.set_maximized(!window.is_maximized());
                } else {
                    self.last_titlebar_click = Some(now);
                    if let Err(err) = window.drag_window() {
                        self.chrome_failed("moving", &err);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Resizes every tab's terminal grid and PTY to fit `size` physical pixels
    /// with the current cell metrics. Zero sizes (minimized window) are ignored.
    pub(super) fn resize_session(&mut self, size: PhysicalSize<u32>) {
        // The cell under the pointer belongs to the old grid.
        self.pointer.cell = None;
        if size.width > 0 && size.height > 0 {
            self.resize_panes(size.width, size.height);
        }
    }

    /// Sets the window title, skipping the call when it is unchanged
    /// (prompts may set it on every command).
    pub(super) fn set_title(&mut self, title: &str) {
        if self.title == title {
            return;
        }
        self.title = title.to_owned();
        if let Some(window) = &self.window {
            window.set_title(title);
        }
    }

    /// The events of the window whose context is swapped in.
    pub(super) fn handle_window_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        // What the saved session holds changes with the window and with
        // what the user does (tabs, sidebar, folders, views: SPEC 14).
        if matches!(
            event,
            WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
        ) {
            self.mark_session_dirty();
        }
        match &event {
            WindowEvent::KeyboardInput { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorMoved { .. } => self.note_activity(),
            &WindowEvent::Focused(focused) => {
                self.active_timer.set_focused(focused, Instant::now());
                self.flush_active_time();
            }
            _ => {}
        }
        match event {
            WindowEvent::CloseRequested => self.request_close(event_loop),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers;
                // Pressing or releasing Ctrl/Cmd with the pointer still.
                self.update_hover_link();
            }
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.pending_tab = None;
                }
                self.clear_attention();
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_focused(focused);
                }
                if let Some(session) = self.active_session() {
                    let focus_in_out = session.mode().contains(TermMode::FOCUS_IN_OUT);
                    if let Some(bytes) = focus_report(focused, focus_in_out) {
                        session.write_remote(bytes);
                    }
                }
                if focused {
                    self.alerts_changed();
                    self.refresh_all_git_statuses();
                }
                self.schedule_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => self.handle_key(&event, event_loop),
            WindowEvent::MouseWheel { delta, .. } => self.handle_wheel(delta),
            WindowEvent::DroppedFile(path) => self.files_drop_from_system(path),
            WindowEvent::CursorMoved { position, .. } => self.pointer_moved(position),
            WindowEvent::CursorLeft { .. } => {
                let now = Instant::now();
                self.toasts.set_hovered(None, now);
                if self.ui_state.on_cursor_leave(now) | self.hovered_block.take().is_some() {
                    self.schedule_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_input(state, button, event_loop)
            }
            WindowEvent::Resized(size) => {
                let ui_scale = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom);
                let now = Instant::now();
                let win_scale = self.renderer.as_ref().map_or(1.0, Renderer::scale);
                let eff = ui_scale * win_scale;
                let sb_w = self.snap_dock(size.width, eff, now);
                let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                    self.active_editor_height_px(self.active_input_mode(), r.cell().height, eff)
                });
                let insets = self.pane_insets(
                    ui_scale,
                    win_scale,
                    size.width,
                    size.height,
                    sb_w,
                    ed_h,
                    self.dock_right_logical,
                );
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size);
                    renderer.set_insets(insets);
                }
                // Coalesce transient pre-first-frame OS resize events so ConPTY
                // isn't spammed before the initial frame settles (SPEC 20).
                if self.first_frame.is_some() {
                    self.resize_session(size);
                }
                self.schedule_redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let new_scale = scale_factor as f32;
                if self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| (r.scale() - new_scale).abs() < f32::EPSILON)
                {
                    return;
                }
                let ui_scale = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom);
                let now = Instant::now();
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_scale(new_scale);
                }
                let (w, h, win_scale) = self.renderer.as_ref().map_or((0, 0, 1.0), |r| {
                    let [w, h] = r.surface_size();
                    (w, h, r.scale())
                });
                let sb_w = self.snap_dock(w, ui_scale * win_scale, now);
                let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                    self.active_editor_height_px(
                        self.active_input_mode(),
                        r.cell().height,
                        ui_scale * win_scale,
                    )
                });
                let insets = self.pane_insets(
                    ui_scale,
                    win_scale,
                    w,
                    h,
                    sb_w,
                    ed_h,
                    self.dock_right_logical,
                );
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_insets(insets);
                }
                // The cell size changed: refit the grid to the current window.
                // winit sends `Resized` next if the window size changes too.
                if let Some(size) = self.window.as_ref().map(|window| window.inner_size()) {
                    self.resize_session(size);
                }
                self.schedule_redraw();
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_title_falls_back_to_app_name() {
        assert_eq!(window_title(""), "xlr8");
        assert_eq!(window_title("hola"), "hola");
        assert_eq!(window_title(" "), " ");
    }
}
