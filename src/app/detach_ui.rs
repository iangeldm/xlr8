//! Windows of their own (v0.19.0): a terminal, a file or diff window, or
//! the tools panel (Source Control and Files) leaves xlr8's window for a
//! window of the system, moved anywhere (another monitor too), and comes
//! back from its header button, its close button or by dropping it on the
//! main window.
//!
//! Each detached window has its own surface and renderer. Everything else
//! is shared: its events and frames run the main window's code with the
//! window's own context swapped in ([`WinCtx`]), the tab shown alone and
//! without the top bar, the side panels or the status line. Its title bar is
//! xlr8's own (`ui::window_bar`), with `window.decorations: "custom"`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

use super::frame_ui::FrameKey;
use super::{App, Prompt};
use crate::blocks::BlockId;
use crate::event::TabId;
use crate::links::Link;
use crate::pointer::PointerState;
use crate::renderer::Renderer;
use crate::renderer::ViewportInsets;
use crate::ui::layout::Rect;
use crate::ui::motion::OverlayMotion;
use crate::ui::primitives::UiDrawList;
use crate::ui::scrollbars::Scrollbars;
use crate::ui::sidebar::SidebarSection;
use crate::ui::state::UiState;
use crate::ui::surface::Reuse;
use crate::ui::text::TextCache;

/// How long a detached window must rest after a move before a drop on the
/// main window docks it, where the system does not say when a drag ends.
const DROP_SETTLE: Duration = Duration::from_millis(350);
/// How often a drag is checked for its end (Windows).
#[cfg(windows)]
const DRAG_POLL: Duration = Duration::from_millis(50);
/// Size of a new window for the tools panel, logical pixels.
const TOOLS_SIZE: (f64, f64) = (420.0, 720.0);
/// Smallest new window, logical pixels.
const MIN_SIZE: (f64, f64) = (360.0, 240.0);
/// Size of the drop zone drawn on the main window, logical pixels.
pub(super) const DROP_ZONE: (f32, f32) = (300.0, 120.0);

/// What a detached window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DetachKind {
    /// A terminal, file or diff window.
    Tab(TabId),
    /// The tools panel (Source Control, Files).
    Tools,
}

/// The per-window part of [`App`]: swapped in while one of the detached
/// windows handles an event or draws a frame.
pub(super) struct WinCtx {
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    pointer: PointerState,
    ui_state: UiState,
    text_cache: TextCache,
    ui_draw: UiDrawList,
    reuse: Reuse<FrameKey>,
    pane_place: (ViewportInsets, f32),
    scrollbars: Scrollbars,
    overlay_motion: OverlayMotion,
    mosaic: crate::ui::mosaic::MosaicState,
    pane_drag: Option<super::mosaic_ui::PaneDrag>,
    gutter_drag: Option<crate::ui::mosaic::Gutter>,
    last_frame: Option<Instant>,
    redraw_at: Option<Instant>,
    hover_link: Option<Link>,
    hovered_block: Option<BlockId>,
    pointer_over_chrome: bool,
    window_focused: bool,
    editor_area: Rect,
    editor_dragging: bool,
    editor_last_click: Option<(Instant, (usize, usize), u8)>,
    viewer_dragging: bool,
    title: String,
    last_titlebar_click: Option<Instant>,
    #[cfg(windows)]
    snap: Option<Arc<crate::ui::chrome::win::SnapState>>,
    panel_rects: Vec<(SidebarSection, Rect)>,
    panel_resizing: Option<(SidebarSection, f32, f32)>,
    scm_graph_drag: Option<(f32, f32)>,
}

impl WinCtx {
    fn new(window: Arc<Window>, renderer: Renderer, ui_state: UiState, title: String) -> Self {
        Self {
            window: Some(window),
            renderer: Some(renderer),
            pointer: PointerState::default(),
            ui_state,
            text_cache: TextCache::new(),
            ui_draw: UiDrawList::default(),
            reuse: Reuse::default(),
            pane_place: Default::default(),
            scrollbars: Scrollbars::default(),
            overlay_motion: OverlayMotion::default(),
            mosaic: Default::default(),
            pane_drag: None,
            gutter_drag: None,
            last_frame: None,
            redraw_at: None,
            hover_link: None,
            hovered_block: None,
            pointer_over_chrome: false,
            window_focused: true,
            editor_area: Rect::default(),
            editor_dragging: false,
            editor_last_click: None,
            viewer_dragging: false,
            title,
            last_titlebar_click: None,
            #[cfg(windows)]
            snap: None,
            panel_rects: Vec::new(),
            panel_resizing: None,
            scm_graph_drag: None,
        }
    }
}

/// A window of its own.
pub(super) struct Detached {
    pub kind: DetachKind,
    ctx: WinCtx,
    /// Font and theme generation its renderer has (see `App::render_gen`).
    render_gen: u64,
    /// Last move of the window (dropping it on the main window docks it).
    moved_at: Option<Instant>,
    /// Whether its title bar was over the drop zone at its last move.
    over_zone: bool,
    /// Created at: the moves the system makes while placing it are not
    /// the user's.
    created: Instant,
}

impl Detached {
    pub(super) fn window_and_renderer(&mut self) -> Option<(&Window, &mut Renderer)> {
        Some((self.ctx.window.as_deref()?, self.ctx.renderer.as_mut()?))
    }

    pub(super) fn window_id(&self) -> Option<WindowId> {
        self.ctx.window.as_ref().map(|w| w.id())
    }

    pub(super) fn window(&self) -> Option<&Arc<Window>> {
        self.ctx.window.as_ref()
    }

    /// Whether the user is dragging the window by its title bar right now;
    /// `None` where the system does not say.
    fn dragging(&self) -> Option<bool> {
        #[cfg(windows)]
        return self.ctx.snap.as_ref().map(|s| s.moving());
        #[cfg(not(windows))]
        None
    }

    /// Applies `window.decorations`: xlr8's title bar or the system's.
    pub(super) fn set_custom_chrome(&mut self, custom: bool) {
        self.ctx.reuse.ask_all();
        if let Some(window) = self.window() {
            window.set_decorations(!custom);
            window.request_redraw();
        }
        #[cfg(windows)]
        if let Some(snap) = &self.ctx.snap {
            snap.set_enabled(custom);
        }
    }

    /// The point that drops: the middle of the title bar, physical screen
    /// pixels.
    fn drop_point(&self) -> Option<PhysicalPosition<f64>> {
        let window = self.window()?;
        let at = window.outer_position().ok()?;
        let size = window.outer_size();
        let inner = window.inner_position().ok()?;
        let bar = if window.is_decorated() {
            (inner.y - at.y).max(16)
        } else {
            let logical = f64::from(crate::ui::design::metric_titlebar_h());
            (logical * window.scale_factor()) as i32
        };
        Some(PhysicalPosition::new(
            f64::from(at.x) + f64::from(size.width) / 2.0,
            f64::from(at.y) + f64::from(bar) / 2.0,
        ))
    }

    /// Brings this window to the front with the keyboard.
    pub(super) fn focus(&self) {
        if let Some(window) = self.window() {
            window.set_minimized(false);
            window.focus_window();
        }
    }

    /// Asks for a frame of this window.
    pub(super) fn request_redraw(&mut self) {
        self.ctx.reuse.ask_all();
        if let Some(window) = self.window() {
            window.request_redraw();
        }
    }
}

/// A prompt a detached window can show: the others belong to the main
/// window (the palette, Settings, the top bar's menus…).
fn prompt_allowed(kind: DetachKind, prompt: &Prompt) -> bool {
    match kind {
        DetachKind::Tab(_) => {
            matches!(
                prompt,
                Prompt::None
                    | Prompt::Search
                    | Prompt::PasteConfirm(_)
                    | Prompt::HistorySearch(_)
                    | Prompt::ContextMenu(_)
                    | Prompt::ApiMenu(_)
                    | Prompt::ApiConfirm(_)
                    | Prompt::ApiDialog(_)
            ) || sql_prompt(prompt)
        }
        DetachKind::Tools => matches!(
            prompt,
            Prompt::None
                | Prompt::SidebarSearch
                | Prompt::FilesTree
                | Prompt::FilesInlineEdit
                | Prompt::ScmList
                | Prompt::ScmMessage
                | Prompt::ContextMenu(_)
                | Prompt::BranchPicker(_)
                | Prompt::ScmConfirm(_)
        ),
    }
}

impl App {
    /// Swaps the window context of `self` and `ctx`.
    fn swap_ctx(&mut self, ctx: &mut WinCtx) {
        use std::mem::swap;
        swap(&mut self.window, &mut ctx.window);
        swap(&mut self.renderer, &mut ctx.renderer);
        swap(&mut self.pointer, &mut ctx.pointer);
        swap(&mut self.ui_state, &mut ctx.ui_state);
        swap(&mut self.text_cache, &mut ctx.text_cache);
        swap(&mut self.ui_draw, &mut ctx.ui_draw);
        swap(&mut self.reuse, &mut ctx.reuse);
        swap(&mut self.pane_place, &mut ctx.pane_place);
        swap(&mut self.scrollbars, &mut ctx.scrollbars);
        swap(&mut self.overlay_motion, &mut ctx.overlay_motion);
        swap(&mut self.mosaic, &mut ctx.mosaic);
        swap(&mut self.pane_drag, &mut ctx.pane_drag);
        swap(&mut self.gutter_drag, &mut ctx.gutter_drag);
        swap(&mut self.last_frame, &mut ctx.last_frame);
        swap(&mut self.redraw_at, &mut ctx.redraw_at);
        swap(&mut self.hover_link, &mut ctx.hover_link);
        swap(&mut self.hovered_block, &mut ctx.hovered_block);
        swap(&mut self.pointer_over_chrome, &mut ctx.pointer_over_chrome);
        swap(&mut self.window_focused, &mut ctx.window_focused);
        swap(&mut self.editor_area, &mut ctx.editor_area);
        swap(&mut self.editor_dragging, &mut ctx.editor_dragging);
        swap(&mut self.editor_last_click, &mut ctx.editor_last_click);
        swap(&mut self.viewer_dragging, &mut ctx.viewer_dragging);
        swap(&mut self.title, &mut ctx.title);
        swap(&mut self.last_titlebar_click, &mut ctx.last_titlebar_click);
        #[cfg(windows)]
        swap(&mut self.snap, &mut ctx.snap);
        swap(&mut self.panel_rects, &mut ctx.panel_rects);
        swap(&mut self.panel_resizing, &mut ctx.panel_resizing);
        swap(&mut self.scm_graph_drag, &mut ctx.scm_graph_drag);
    }

    /// The detached window with this id.
    pub(super) fn detached_index(&self, id: WindowId) -> Option<usize> {
        self.detached.iter().position(|d| d.window_id() == Some(id))
    }

    /// The detached window showing `kind`.
    pub(super) fn detached_of(&self, kind: DetachKind) -> Option<usize> {
        self.detached.iter().position(|d| d.kind == kind)
    }

    /// Whether the tab `id` has a window of its own.
    pub(super) fn is_detached(&self, id: TabId) -> bool {
        self.detached.iter().any(|d| d.kind == DetachKind::Tab(id))
    }

    /// Whether the tools panel has a window of its own.
    pub(super) fn tools_detached(&self) -> bool {
        self.detached_of(DetachKind::Tools).is_some()
    }

    /// Whether a frame or event belongs to a detached tools window.
    pub(super) fn solo_tools(&self) -> bool {
        self.solo == Some(DetachKind::Tools)
    }

    /// Whether the tab `id` is laid out in the current window: the one a
    /// detached window shows, or in the main window every tab without a
    /// window of its own.
    pub(super) fn tab_in_context(&self, id: TabId) -> bool {
        match self.solo {
            Some(DetachKind::Tab(solo)) => solo == id,
            Some(DetachKind::Tools) => false,
            None => !self.is_detached(id),
        }
    }

    /// The prompt and the completion popup belong to the window that had
    /// the last input; another window's frame does not show them.
    fn owns_prompt(&self) -> bool {
        self.prompt_ctx == self.solo
    }

    /// Runs `f` as the detached window `index`: its context swapped in,
    /// its tab the active one, the Settings screen and another window's
    /// prompt out of the way. Afterwards a prompt it cannot show moves to
    /// the main window, which takes the focus.
    pub(super) fn in_detached<R>(&mut self, index: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        let mut d = self.detached.remove(index);
        let kind = d.kind;
        self.swap_ctx(&mut d.ctx);
        let outer_solo = self.solo.replace(kind);
        let main_active = self.tabs.active_id();
        if let DetachKind::Tab(id) = kind {
            self.tabs.activate_id(id);
        }
        let main_settings = self.settings_ui.take();
        let foreign = (!self.owns_prompt()).then(|| {
            (
                std::mem::replace(&mut self.prompt, Prompt::None),
                self.completion.take(),
            )
        });
        let before_prompt = std::mem::discriminant(&self.prompt);
        // Font and theme changes reach this renderer at its next use.
        if d.render_gen != self.render_gen {
            d.render_gen = self.render_gen;
            self.catch_up_renderer();
        }

        let out = f(self);

        let mut focus_main = false;
        let opened = std::mem::discriminant(&self.prompt) != before_prompt;
        if !matches!(self.prompt, Prompt::None) {
            if prompt_allowed(kind, &self.prompt) {
                if opened {
                    self.prompt_ctx = Some(kind);
                }
            } else {
                // The palette, Stats… show in the main window.
                self.prompt_ctx = None;
                focus_main = true;
            }
        }
        if let Some((prompt, completion)) = foreign {
            if matches!(self.prompt, Prompt::None) {
                self.prompt = prompt;
            }
            if self.completion.is_none() {
                self.completion = completion;
            }
        }
        if self.settings_ui.is_some() {
            // Opened from this window: Settings live in the main one.
            focus_main = true;
        } else {
            self.settings_ui = main_settings;
        }
        let solo_active = self.tabs.active_id();
        self.solo = outer_solo;
        self.swap_ctx(&mut d.ctx);
        if let DetachKind::Tab(id) = kind {
            // A tab it opened (a file from a link…) shows in the main
            // window; otherwise the main window's own comes back.
            let opened_tab = solo_active.filter(|&a| a != id && !self.is_detached(a));
            match opened_tab.or(main_active.filter(|&a| self.tabs.get(a).is_some())) {
                Some(a) => {
                    self.tabs.activate_id(a);
                    if opened_tab.is_some() {
                        focus_main = true;
                    }
                }
                None => self.fix_main_active(),
            }
        }
        let alive = match kind {
            DetachKind::Tab(id) => self.tabs.get(id).is_some(),
            DetachKind::Tools => true,
        };
        if alive {
            self.detached.insert(index.min(self.detached.len()), d);
        } else {
            // Its tab closed: the window goes with it.
            self.relayout();
        }
        if focus_main {
            if let Some(window) = &self.window {
                window.focus_window();
            }
            self.schedule_redraw();
        }
        out
    }

    /// The theme, font and zoom changed elsewhere: the next frame of every
    /// other window applies them.
    pub(super) fn renderers_changed(&mut self) {
        self.render_gen += 1;
        // The main window applied it already when it happened there.
        if self.solo.is_none() {
            self.main_render_gen = self.render_gen;
        }
        for d in &mut self.detached {
            d.request_redraw();
        }
        self.reuse.ask_all();
        if self.solo.is_some()
            && let Some(window) = &self.window
        {
            window.request_redraw();
        }
    }

    /// Applies the current theme and font to the current window's renderer.
    pub(super) fn catch_up_renderer(&mut self) {
        let params = self.font_params();
        let padding = self.settings.config.padding;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_theme(&self.settings.theme);
            renderer.set_font(&params, padding);
            renderer.damage_all();
        }
        self.text_cache.clear();
        self.ui_state
            .anims
            .set_mode(self.settings.config.ui.animations);
        self.refit_window();
    }

    /// The main window's active tab is never one with a window of its own:
    /// another of the main window takes its place.
    pub(super) fn fix_main_active(&mut self) {
        let Some(active) = self.tabs.active_id() else {
            return;
        };
        if !self.is_detached(active) {
            return;
        }
        let group = self.tabs.get(active).map(|t| t.group);
        let pick = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| !self.is_detached(t.id))
            .min_by_key(|t| u8::from(Some(t.group) != group))
            .map(|t| t.id);
        if let Some(id) = pick {
            self.tabs.activate_id(id);
            self.on_active_tab_changed();
        }
    }

    /// Whether a tab may leave the main window: another stays.
    pub(super) fn can_detach(&self, id: TabId) -> bool {
        !self.is_detached(id)
            && self
                .tabs
                .tabs()
                .iter()
                .any(|t| t.id != id && !self.is_detached(t.id))
    }

    /// Moves a tab, or the tools panel, to a window of its own, or brings
    /// it back when it already has one: after the current event (a window
    /// cannot go while it handles one; opening needs the event loop).
    pub(super) fn request_detach(&mut self, kind: DetachKind) {
        if !self.pending_detach.contains(&kind) {
            self.pending_detach.push(kind);
        }
    }

    /// Runs the requests of [`Self::request_detach`].
    pub(super) fn run_pending_detach(&mut self, event_loop: &ActiveEventLoop) {
        if self.solo.is_some() {
            return;
        }
        for kind in std::mem::take(&mut self.pending_detach) {
            match self.detached_of(kind) {
                Some(index) => self.reattach(index),
                None => self.detach(kind, event_loop),
            }
        }
    }

    /// Opens the window of its own for `kind`.
    fn detach(&mut self, kind: DetachKind, event_loop: &ActiveEventLoop) {
        if let DetachKind::Tab(id) = kind
            && !self.can_detach(id)
        {
            self.push_toast(
                crate::ui::toast::ToastKind::Info,
                "The last window of xlr8 stays in it".to_owned(),
            );
            return;
        }
        let Some(main) = self.window.clone() else {
            return;
        };
        let scale = main.scale_factor();
        // The size it had in the mosaic (or in its panel), placed where it
        // was, a little offset so the move shows.
        let (size, at) = match kind {
            DetachKind::Tab(id) => {
                let frame = self
                    .mosaic
                    .panes
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.frame);
                let size = frame.map_or((900.0, 600.0), |f| {
                    (f64::from(f.w) / scale, f64::from(f.h) / scale)
                });
                (size, frame.map(|f| (f.x, f.y)))
            }
            DetachKind::Tools => {
                let rect = self
                    .panel_rects
                    .iter()
                    .find(|(s, _)| *s == SidebarSection::Files)
                    .map(|(_, r)| *r);
                let size = rect.map_or(TOOLS_SIZE, |r| {
                    (f64::from(r.w) / scale, f64::from(r.h) / scale)
                });
                (size, rect.map(|r| (r.x, r.y)))
            }
        };
        let size = LogicalSize::new(size.0.max(MIN_SIZE.0), size.1.max(MIN_SIZE.1));
        let title = match kind {
            DetachKind::Tab(id) => self
                .tabs
                .get(id)
                .map(|t| t.display_title())
                .unwrap_or_default(),
            DetachKind::Tools => "Source Control and Files".to_owned(),
        };
        let custom = self.custom_chrome();
        let mut attrs = Window::default_attributes()
            .with_decorations(!custom)
            .with_title(format!("{title} \u{2014} {}", super::APP_NAME))
            .with_window_icon(crate::ui::logo::window_icon())
            .with_inner_size(size)
            .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1));
        if let (Some((x, y)), Ok(inner)) = (at, main.inner_position()) {
            let offset = 32.0 * scale;
            attrs = attrs.with_position(PhysicalPosition::new(
                f64::from(inner.x) + f64::from(x) + offset,
                f64::from(inner.y) + f64::from(y) + offset,
            ));
        }
        #[cfg(windows)]
        let attrs = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs.with_undecorated_shadow(true)
        };
        #[cfg(target_os = "macos")]
        let attrs = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attrs
                .with_option_as_alt(super::option_as_alt(
                    self.settings.config.behavior.option_as_meta,
                ))
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(true)
        };
        let window = match event_loop.create_window(attrs) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                log::warn!("detach: cannot create a window: {err}");
                self.push_toast(
                    crate::ui::toast::ToastKind::Error,
                    "Cannot open a new window".to_owned(),
                );
                return;
            }
        };
        let renderer = match Renderer::new(
            Arc::clone(&window),
            &self.settings.theme,
            &self.font_params(),
            self.settings.config.padding,
            self.settings.config.gpu.power_preference,
            false,
        ) {
            Ok(renderer) => renderer,
            Err(err) => {
                log::warn!("detach: cannot start a renderer: {err}");
                self.push_toast(
                    crate::ui::toast::ToastKind::Error,
                    "Cannot open a new window".to_owned(),
                );
                return;
            }
        };
        let mut ui_state = UiState::new();
        ui_state.anims.set_mode(self.settings.config.ui.animations);
        // The same subclass as the main window: snap layouts, and a drag to a
        // monitor of another scale resizes once, when it ends.
        #[cfg(windows)]
        let snap = {
            crate::ui::chrome::win::round_corners(&window);
            let snap = crate::ui::chrome::win::install(&window);
            if let Some(snap) = &snap {
                snap.set_enabled(custom);
            }
            snap
        };
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut ctx = WinCtx::new(window, renderer, ui_state, title);
        #[cfg(windows)]
        {
            ctx.snap = snap;
        }
        // Out of the main window's layout.
        if kind == DetachKind::Tools {
            if matches!(
                self.prompt,
                Prompt::FilesTree
                    | Prompt::FilesInlineEdit
                    | Prompt::ScmList
                    | Prompt::ScmMessage
                    | Prompt::SidebarSearch
            ) {
                self.prompt = Prompt::None;
            }
            // The browser cannot leave the main window.
            if matches!(
                self.tools_tab,
                crate::ui::sidebar::ToolsTab::Browser
                    | crate::ui::sidebar::ToolsTab::Api
                    | crate::ui::sidebar::ToolsTab::Project
            ) {
                self.tools_tab = crate::ui::sidebar::ToolsTab::Changes;
                self.sidebar.section = SidebarSection::Changes;
            }
        }
        self.detached.push(Detached {
            kind,
            ctx,
            render_gen: self.render_gen,
            moved_at: None,
            over_zone: false,
            created: Instant::now(),
        });
        if self.settings.config.appearance.opacity < 1.0 {
            self.sync_transparency();
        }
        self.fix_main_active();
        let index = self.detached.len() - 1;
        self.in_detached(index, |app| {
            app.refit_window();
            app.schedule_redraw();
        });
        self.after_layout_change();
        log::info!("detach: {kind:?} has a window of its own");
    }

    /// Back in the main window: the window of `index` closes.
    pub(super) fn reattach(&mut self, index: usize) {
        if index >= self.detached.len() {
            return;
        }
        if self.prompt_ctx == Some(self.detached[index].kind) {
            self.dismiss_prompt();
        }
        let d = self.detached.remove(index);
        let kind = d.kind;
        match kind {
            DetachKind::Tab(id) => {
                if self.tabs.activate_id(id) {
                    self.on_active_tab_changed();
                }
            }
            DetachKind::Tools => {
                self.dock.set_open(SidebarSection::Files, true);
            }
        }
        drop(d);
        if kind == DetachKind::Tools {
            // Its Browser tab may show again.
            self.sync_tools_browser();
        }
        if let Some(window) = &self.window {
            window.focus_window();
        }
        self.after_layout_change();
    }

    /// The main window's layout changed: panels, terminals and the saved
    /// session follow.
    fn after_layout_change(&mut self) {
        self.session_meta_dirty = true;
        self.sync_tools_browser();
        self.sync_watch();
        self.sync_layout_anims();
        self.relayout();
        for d in &mut self.detached {
            d.request_redraw();
        }
    }

    /// The current window's renderer insets and terminal sizes for its
    /// current size (what `Resized` does).
    pub(super) fn refit_window(&mut self) {
        let Some(size) = self.window.as_ref().map(|w| w.inner_size()) else {
            return;
        };
        let ui_scale = self.interface_scale();
        let now = Instant::now();
        let win_scale = self.renderer.as_ref().map_or(1.0, Renderer::scale);
        let eff = ui_scale * win_scale;
        let sb_w = self.dock_px(size.width, eff, now);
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
        self.resize_session(size);
        self.schedule_redraw();
    }

    /// Closes the open prompt in the window it belongs to.
    pub(super) fn dismiss_prompt(&mut self) {
        let owner = self.prompt_ctx;
        if owner != self.solo
            && let Some(index) = owner.and_then(|k| self.detached_of(k))
        {
            let prompt = std::mem::replace(&mut self.prompt, Prompt::None);
            self.in_detached(index, |app| {
                app.prompt = prompt;
                app.dismiss_prompt_here();
            });
        } else {
            self.dismiss_prompt_here();
        }
        self.completion = None;
        self.prompt_ctx = self.solo;
    }

    /// Closes the prompt of the current window.
    fn dismiss_prompt_here(&mut self) {
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        if matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.commit_rename_tab();
        }
        // The field that names a file, or its menu.
        self.sidebar.files.inline_edit = None;
        self.prompt = Prompt::None;
        self.completion = None;
        self.schedule_redraw();
    }

    /// An input event for the window of `solo` (`None`: the main one): a
    /// prompt of another window closes first.
    pub(super) fn input_in(&mut self, solo: Option<DetachKind>, event: &WindowEvent) {
        let input = match event {
            WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
            WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
            WindowEvent::MouseWheel { .. } => true,
            _ => false,
        };
        if !input || self.prompt_ctx == solo {
            return;
        }
        if !matches!(self.prompt, Prompt::None) || self.completion.is_some() {
            self.dismiss_prompt();
        }
        self.prompt_ctx = solo;
    }

    /// An event of a detached window.
    pub(super) fn detached_event(
        &mut self,
        index: usize,
        event_loop: &ActiveEventLoop,
        event: WindowEvent,
    ) {
        match event {
            // Its close button docks it back (nothing is lost).
            WindowEvent::CloseRequested => {
                self.reattach(index);
                return;
            }
            WindowEvent::Moved(_) => {
                let over = self.drop_zone_hit(index);
                let d = &mut self.detached[index];
                // Only the user's drags dock: not a resize, a shortcut that
                // moves the window or the system placing it.
                if d.dragging()
                    .unwrap_or_else(|| d.created.elapsed() > DROP_SETTLE)
                {
                    let shown = d.moved_at.replace(Instant::now()).is_some();
                    // The drop zone shows on the main window: a frame when it
                    // appears or lights up, not one for every step.
                    if !shown || d.over_zone != over {
                        d.over_zone = over;
                        self.schedule_redraw();
                    }
                }
                return;
            }
            WindowEvent::Destroyed => return,
            _ => {}
        }
        let kind = self.detached[index].kind;
        if let DetachKind::Tab(id) = kind
            && self.tabs.get(id).is_none()
        {
            // Its tab closed: nothing left to show.
            self.detached.remove(index);
            return;
        }
        self.input_in(Some(kind), &event);
        let shortcut = match &event {
            WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
            WindowEvent::KeyboardInput { event, .. } => {
                event.state == ElementState::Pressed
                    && (self.modifiers.state().control_key()
                        || self.modifiers.state().alt_key()
                        || self.modifiers.state().super_key())
            }
            _ => false,
        };
        let redraw = matches!(event, WindowEvent::RedrawRequested);
        let fallback = self.chrome_fallback;
        self.in_detached(index, |app| {
            if redraw {
                app.sync_detached_title();
            }
            app.handle_window_event(event_loop, event);
        });
        if self.chrome_fallback != fallback {
            // It could not be moved: the system's title bar everywhere.
            self.apply_decorations();
        }
        if shortcut || self.main_render_gen != self.render_gen {
            // A click or a shortcut may change what the main window shows
            // (the sessions list, a panel…, a zoom).
            self.schedule_redraw();
        }
        self.run_pending_detach(event_loop);
    }

    /// The window title follows its tab's.
    fn sync_detached_title(&mut self) {
        let Some(DetachKind::Tab(id)) = self.solo else {
            return;
        };
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let title = if let Some(title) = sql_title(&tab.view) {
            title
        } else if let crate::ui::viewer::TabView::Api(window) = &tab.view {
            window.title()
        } else if tab.is_viewer() {
            tab.view
                .path()
                .map(|p| self.viewer_relative(p))
                .unwrap_or_else(|| tab.display_title())
        } else {
            tab.display_title()
        };
        if title != self.title {
            if let Some(window) = &self.window {
                window.set_title(&format!("{title} \u{2014} {}", super::APP_NAME));
            }
            self.title = title;
        }
    }

    /// Redraws every detached window (something they show changed).
    pub(super) fn redraw_detached(&mut self) {
        for d in &mut self.detached {
            d.request_redraw();
        }
    }

    /// The detached window that handles `event`: a tab's output in the
    /// window of that tab, a paste answer in the window that asked for it.
    pub(super) fn detached_route(&self, event: &crate::event::UserEvent) -> Option<usize> {
        use crate::event::UserEvent;
        if self.solo.is_some() {
            return None;
        }
        match event {
            UserEvent::PtyOutput(tab) => self.detached_of(DetachKind::Tab(*tab)),
            UserEvent::Paste(..) => self.prompt_ctx.and_then(|k| self.detached_of(k)),
            _ => None,
        }
    }

    /// Between events: windows whose tab closed go, frames and drops come
    /// due. Returns the next instant a detached window needs.
    pub(super) fn detached_tick(&mut self, now: Instant) -> Option<Instant> {
        self.detached.retain(|d| match d.kind {
            DetachKind::Tab(id) => self.tabs.get(id).is_some(),
            DetachKind::Tools => true,
        });
        self.fix_main_active();
        let mut next: Option<Instant> = None;
        let mut drop = None;
        for (i, d) in self.detached.iter_mut().enumerate() {
            if let Some(at) = d.moved_at {
                // Held still over the main window it is not dropped yet.
                #[cfg(windows)]
                let due = match d.ctx.snap.as_ref().map(|s| s.moving()) {
                    Some(true) => now + DRAG_POLL,
                    Some(false) => now,
                    None => at + DROP_SETTLE,
                };
                #[cfg(not(windows))]
                let due = at + DROP_SETTLE;
                if now >= due {
                    d.moved_at = None;
                    drop = Some(i);
                } else {
                    next = Some(next.map_or(due, |n| n.min(due)));
                }
            }
            let ctx = &mut d.ctx;
            let blink = ctx.renderer.as_ref().and_then(Renderer::next_blink);
            let shown = ctx.last_frame.unwrap_or(now);
            let ui = ctx.ui_state.next_frame_at(shown, self.frame_interval);
            let bars = ctx.scrollbars.next_hide(now);
            let wake = [ctx.redraw_at, blink, ui, bars].into_iter().flatten().min();
            match wake {
                Some(at) if now >= at => {
                    // The redraw put off said what changes.
                    if ctx.redraw_at.is_none_or(|at| now < at) {
                        ctx.reuse.ask_all();
                    }
                    ctx.redraw_at = None;
                    if let Some(window) = &ctx.window {
                        window.request_redraw();
                    }
                }
                Some(at) => next = Some(next.map_or(at, |n| n.min(at))),
                None => {}
            }
        }
        if let Some(i) = drop {
            let over = self.drop_zone_hit(i);
            // The drop zone goes either way.
            self.schedule_redraw();
            if over {
                self.reattach(i);
            }
        }
        next
    }

    /// The drop zone on the main window while a detached window moves
    /// (physical pixels of the main window), and whether it is over it.
    pub(super) fn drop_zone(&self) -> Option<(Rect, bool)> {
        let i = self.detached.iter().position(|d| d.moved_at.is_some())?;
        let rect = self.drop_zone_rect()?;
        Some((rect, self.drop_zone_hit(i)))
    }

    fn drop_zone_rect(&self) -> Option<Rect> {
        let area = self.mosaic.area;
        if area.is_empty() {
            return None;
        }
        let eff = self.effective_ui_scale();
        let w = (DROP_ZONE.0 * eff).min(area.w);
        let h = (DROP_ZONE.1 * eff).min(area.h);
        Some(Rect::new(
            (area.x + (area.w - w) * 0.5).round(),
            (area.y + (area.h - h) * 0.5).round(),
            w,
            h,
        ))
    }

    /// Whether the title bar of detached window `i` is over the drop zone.
    fn drop_zone_hit(&self, i: usize) -> bool {
        let (Some(zone), Some(main)) = (self.drop_zone_rect(), &self.window) else {
            return false;
        };
        let Some(point) = self.detached.get(i).and_then(Detached::drop_point) else {
            return false;
        };
        let Ok(origin) = main.inner_position() else {
            return false;
        };
        let x = (point.x - f64::from(origin.x)) as f32;
        let y = (point.y - f64::from(origin.y)) as f32;
        zone.contains(x, y)
    }
}

/// The menu and dialogs of a query window (SPEC 37).
fn sql_prompt(prompt: &Prompt) -> bool {
    match prompt {
        #[cfg(feature = "sql")]
        Prompt::SqlMenu(_) | Prompt::SqlConfirm(_) | Prompt::SqlPassword(_) => true,
        _ => false,
    }
}

/// A query window's title, as its header shows it (SPEC 37).
fn sql_title(view: &crate::ui::viewer::TabView) -> Option<String> {
    match view {
        #[cfg(feature = "sql")]
        crate::ui::viewer::TabView::Sql(window) => Some(window.title()),
        _ => None,
    }
}
