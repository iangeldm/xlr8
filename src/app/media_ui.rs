//! The image viewer's side of `App` (SPEC 23): the work asked of
//! `media-worker`, its answers, the textures to free and the input.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use winit::event::{KeyEvent, MouseScrollDelta};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::App;
use super::detach_ui::DetachKind;
use crate::bindings::Action;
use crate::clipboard::ClipboardKind;
use crate::files::document::DocId;
use crate::input::Mods;
use crate::media::details::MediaDetails;
use crate::media::worker::{MediaRequest, MediaWorker};
use crate::media::{DecodedImage, MediaContent, MediaKind};
use crate::ui::anim::AnimKey;
use crate::ui::state::WidgetId;
use crate::ui::viewer::details::{self, Row};
use crate::ui::viewer::media::{MediaView, Playback, ZOOM_STEP, Zoom};
use crate::ui::viewer::{FileView, TabView, ViewContent};

/// Pixels an arrow key moves a zoomed image.
const PAN_STEP: f32 = 64.0;
/// Lines of a line-based wheel notch, in pixels.
const NOTCH: f32 = 48.0;

impl App {
    pub(super) fn request_media(&mut self, doc: DocId, path: PathBuf, kind: MediaKind) {
        let Some(max_side) = self.renderer.as_ref().map(|r| r.max_image_side()) else {
            return;
        };
        let proxy = &self.proxy;
        let worker = self
            .media_worker
            .get_or_insert_with(|| MediaWorker::spawn(proxy.clone(), max_side));
        // A drawing comes from the text already loaded: it is asked for once
        // its size on screen is known (see `media_draw`).
        //
        // For a drawing this only gives the details.
        worker.request(MediaRequest::Open { doc, path, kind });
    }

    pub(super) fn on_svg_rasterized(
        &mut self,
        doc: DocId,
        request: u64,
        image: DecodedImage,
        size: (u32, u32),
    ) {
        let Some(media) = self.media_of(doc) else {
            return;
        };
        if media.drawing.request != request {
            return;
        }
        media.natural = Some(size);
        media.pending = Some(image);
        media.error = None;
        self.schedule_redraw();
    }

    /// Asks for the drawings whose text or zoom changed and returns when the
    /// next one is due.
    pub(super) fn media_draw(&mut self, now: Instant) -> Option<Instant> {
        self.media_worker.as_ref()?;
        let mut next: Option<Instant> = None;
        let mut requests = Vec::new();
        let views = self
            .tabs
            .tabs_mut()
            .iter_mut()
            .filter_map(|t| match &mut t.view {
                TabView::File(editor) => Some(editor),
                _ => None,
            })
            .flat_map(|editor| editor.tabs.iter_mut());
        for view in views {
            let ViewContent::Media(media) = &mut view.content else {
                continue;
            };
            // Not painted yet: its size on screen is unknown.
            if media.kind != MediaKind::Svg || media.show_source || media.body.w <= 0.0 {
                continue;
            }
            let version = view.buffer.as_ref().map_or(0, |b| b.version);
            let scale = media.scale();
            let (request, due) = media.drawing.want(version, scale, now);
            if let Some(due) = due {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
            let Some(request) = request else {
                continue;
            };
            let source: Arc<str> = match (&view.buffer, &view.doc) {
                (Some(buffer), _) => buffer.to_arc_text_and_line_starts().0,
                (None, Some(doc)) => Arc::clone(&doc.text),
                (None, None) => continue,
            };
            media.error = None;
            requests.push(MediaRequest::RasterizeSvg {
                doc: media.doc,
                request,
                source,
                scale,
            });
        }
        if let Some(worker) = &self.media_worker {
            for request in requests {
                worker.request(request);
            }
        }
        next
    }

    /// Whether the focused window shows an SVG, as image or as code.
    pub(super) fn drawing_active(&self) -> bool {
        self.active_tab()
            .and_then(|t| t.view.file())
            .and_then(FileView::media)
            .is_some_and(|m| m.kind == MediaKind::Svg)
    }

    /// Switches the focused SVG between image and code.
    pub(super) fn media_toggle_source(&mut self) -> bool {
        if !self.drawing_active() {
            return false;
        }
        if let Some(view) = self.active_tab_mut().and_then(|t| t.view.file_mut()) {
            view.search = None;
            view.goto = None;
            view.completion = None;
            if let Some(media) = view.media_mut() {
                media.show_source = !media.show_source;
                media.drag = None;
            }
        }
        self.viewer_dragging = false;
        self.schedule_redraw();
        true
    }

    /// The media view of the focused window.
    fn active_media_mut(&mut self) -> Option<&mut MediaView> {
        self.active_tab_mut()
            .and_then(|t| t.view.file_mut())
            .and_then(FileView::media_mut)
            .filter(|m| !m.show_source)
    }

    pub(super) fn media_active(&self) -> bool {
        self.active_tab()
            .and_then(|t| t.view.file())
            .is_some_and(FileView::showing_image)
    }

    /// Sets the zoom of the focused image; `false` without one.
    pub(super) fn media_zoom(&mut self, zoom: Zoom) -> bool {
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        media.set_zoom(zoom);
        self.schedule_redraw();
        true
    }

    /// The rows of the panel as painted for the focused image.
    fn detail_row(&self, index: u16) -> Option<Row> {
        let view = self.active_tab().and_then(|t| t.view.file())?;
        let sent = view.media()?.details.as_deref();
        details::rows(&view.file_name(), &view.relative, sent)
            .into_iter()
            .nth(usize::from(index))
    }

    fn details_panel(&mut self) -> Option<&mut details::Panel> {
        self.active_tab_mut()
            .and_then(|t| t.view.editor_mut())
            .map(|e| &mut e.details)
    }

    /// A click on a row, its copy button or its map button.
    pub(super) fn media_detail(&mut self, id: WidgetId) {
        match id {
            WidgetId::DetailRow(index) => {
                if let Some(panel) = self.details_panel() {
                    panel.selected = Some(index);
                }
            }
            WidgetId::DetailCopy(index) => {
                if let Some(row) = self.detail_row(index) {
                    self.clipboard.store(ClipboardKind::Clipboard, row.value);
                }
            }
            // The only place the viewer reaches the network, on request.
            WidgetId::DetailMap(index) => {
                if let Some(url) = self.detail_row(index).and_then(|r| r.map) {
                    super::open_link(&url);
                }
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    pub(super) fn media_toggle_details(&mut self) -> bool {
        if !self.media_active() {
            return false;
        }
        if let Some(panel) = self.details_panel() {
            panel.open = !panel.open;
        }
        self.schedule_redraw();
        true
    }

    /// Every media view, of every tab.
    fn media_views(&mut self) -> impl Iterator<Item = (&PathBuf, &mut MediaView)> {
        self.tabs
            .tabs_mut()
            .iter_mut()
            .filter_map(|t| match &mut t.view {
                TabView::File(editor) => Some(editor),
                _ => None,
            })
            .flat_map(|editor| editor.tabs.iter_mut())
            .filter_map(|view| match &mut view.content {
                ViewContent::Media(media) => Some((&view.path, &mut **media)),
                ViewContent::Code => None,
            })
    }

    /// The view that asked for `doc`; an older read finds none.
    fn media_of(&mut self, doc: DocId) -> Option<&mut MediaView> {
        self.media_views()
            .map(|(_, media)| media)
            .find(|media| media.doc == doc)
    }

    pub(super) fn on_media_opened(
        &mut self,
        doc: DocId,
        details: Box<MediaDetails>,
        content: MediaContent,
    ) {
        let Some(media) = self.media_of(doc) else {
            return;
        };
        let size = details.image.as_ref().map(|i| (i.width, i.height));
        let omitted = details.image.as_ref().is_some_and(|i| i.frames_omitted);
        media.details = Some(details);
        let (first, playback) = match content {
            MediaContent::Still(image) => (Some(image), None),
            MediaContent::Animated(animation) => {
                let playback = Playback::new(animation);
                (playback.frame().cloned(), Some(playback))
            }
            // Drawn apart, see `media_draw`.
            MediaContent::Svg => {
                self.schedule_redraw();
                return;
            }
            MediaContent::Unavailable(error) => {
                media.error = Some(error);
                self.schedule_redraw();
                return;
            }
            // PDF: the next steps of SPEC 23.
            MediaContent::Pdf { .. } => (None, None),
        };
        match (first, size) {
            (Some(image), Some(size)) => {
                media.natural = Some(size);
                media.pending = Some(image);
                media.playback = playback;
                media.frames_omitted = omitted;
                media.error = None;
            }
            _ => media.error = Some("Not supported yet".to_owned()),
        }
        self.schedule_redraw();
    }

    pub(super) fn on_media_failed(&mut self, doc: DocId, error: String) {
        if let Some(media) = self.media_of(doc) {
            media.error = Some(error);
            self.schedule_redraw();
        }
    }

    pub(super) fn media_play_pause(&mut self) {
        if let Some(playback) = self.active_media_mut().and_then(|m| m.playback.as_mut()) {
            playback.toggle();
        }
    }

    /// Moves on the animations that are due and returns when the next one
    /// is. A minimized window's animations stop until it paints again.
    pub(super) fn media_animate(&mut self, now: Instant) -> Option<Instant> {
        // No media was ever opened.
        self.media_worker.as_ref()?;
        let minimized = |window: Option<&std::sync::Arc<winit::window::Window>>| {
            window.and_then(|w| w.is_minimized()) == Some(true)
        };
        let main = minimized(self.window.as_ref());
        let detached: HashMap<_, _> = self
            .detached
            .iter()
            .filter_map(|d| match d.kind {
                DetachKind::Tab(id) => Some((id, minimized(d.window()))),
                DetachKind::Tools => None,
            })
            .collect();
        let mut next: Option<Instant> = None;
        let mut advanced = false;
        for tab in self.tabs.tabs_mut() {
            let hidden = detached.get(&tab.id).copied().unwrap_or(main);
            let TabView::File(editor) = &mut tab.view else {
                continue;
            };
            for view in &mut editor.tabs {
                let ViewContent::Media(media) = &mut view.content else {
                    continue;
                };
                if hidden {
                    if let Some(playback) = &mut media.playback {
                        playback.stop();
                    }
                    continue;
                }
                advanced |= media.tick(now);
                if let Some(due) = media.playback.as_ref().and_then(Playback::due) {
                    next = Some(next.map_or(due, |n| n.min(due)));
                }
            }
        }
        if advanced {
            self.schedule_redraw();
            self.redraw_detached();
        }
        next
    }

    /// Before sleeping: frees what no tab shows any more, cancels its work
    /// and decodes again what lost its texture. `true` while something is
    /// loading (its spinner turns).
    pub(super) fn media_tick(&mut self) -> bool {
        // Nothing to do, and no walk over the tabs, until media opens.
        if self.media_worker.is_none() {
            return false;
        }
        let mut shown = HashMap::new();
        let mut again = Vec::new();
        for (path, media) in self.media_views() {
            shown.insert(media.image, media.doc);
            if std::mem::take(&mut media.reload) {
                if media.kind == MediaKind::Svg {
                    media.drawing.reset();
                } else {
                    again.push((media.doc, path.clone(), media.kind));
                }
            }
        }
        let loading = self
            .active_tab()
            .and_then(|t| t.view.file())
            .and_then(FileView::media)
            .is_some_and(|m| !m.show_source && m.loading());
        let gone: Vec<_> = self
            .media_shown
            .iter()
            .filter(|&(image, doc)| shown.get(image) != Some(doc))
            .map(|(&image, &doc)| (image, doc))
            .collect();
        for (image, doc) in gone {
            // A reload keeps the texture until the new one arrives.
            if !shown.contains_key(&image)
                && let Some(renderer) = &mut self.renderer
            {
                renderer.free_image(image);
            }
            if let Some(worker) = &self.media_worker {
                worker.request(MediaRequest::Close { doc });
            }
        }
        self.media_shown = shown;
        for (doc, path, kind) in again {
            self.request_media(doc, path, kind);
        }
        loading
    }

    /// Wheel over the image: with Ctrl (Cmd) zooms around the pointer, else
    /// moves it.
    pub(super) fn media_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        let mods = Mods::from_winit(&self.modifiers);
        let zooms = primary(mods);
        if let Some(panel) = self.details_panel()
            && panel.rect.contains(x, y)
        {
            panel.scroll -= match delta {
                MouseScrollDelta::LineDelta(_, dy) => dy * NOTCH,
                MouseScrollDelta::PixelDelta(p) => p.y as f32,
            };
            self.schedule_redraw();
            return self.media_active();
        }
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        if !media.body.contains(x, y) {
            return false;
        }
        let (dx, dy, notches) = match delta {
            MouseScrollDelta::LineDelta(dx, dy) => (dx * NOTCH, dy * NOTCH, dy),
            MouseScrollDelta::PixelDelta(p) => (p.x as f32, p.y as f32, p.y as f32 / NOTCH),
        };
        if zooms {
            media.zoom_by(ZOOM_STEP.powf(notches), Some([x, y]));
        } else if mods.shift() && dx == 0.0 {
            media.pan_by(dy, 0.0);
        } else {
            media.pan_by(dx, dy);
        }
        self.schedule_redraw();
        true
    }

    /// A press on the image starts dragging it.
    pub(super) fn media_press(&mut self, pos: [f32; 2]) {
        if let Some(media) = self.active_media_mut() {
            media.drag = Some(pos);
            self.viewer_dragging = true;
            self.schedule_redraw();
        }
    }

    /// `true` when the pointer was dragging an image.
    pub(super) fn media_drag(&mut self, pos: [f32; 2]) -> bool {
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        if let Some(last) = media.drag.replace(pos) {
            media.pan_by(pos[0] - last[0], pos[1] - last[1]);
        }
        self.schedule_redraw();
        true
    }

    pub(super) fn is_preview_key(&self, event: &KeyEvent, mods: Mods) -> bool {
        let bound = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods);
        bound == Some(Action::ViewerTogglePreview)
            || (primary(mods)
                && mods.shift()
                && !mods.alt()
                && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v")))
    }

    /// Keys of the image viewer. `false` leaves the key to the keymap.
    pub(super) fn media_key(&mut self, event: &KeyEvent) -> bool {
        let mods = Mods::from_winit(&self.modifiers);
        let primary = primary(mods);
        let bound = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods);
        let plain = !mods.alt() && !mods.shift();
        let is = |text: &str| matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case(text));
        // The font zoom keys zoom the image here; Ctrl+1 is not a tab.
        let zoom = match bound {
            Some(Action::ViewerZoomFit | Action::ZoomReset) => Some(Some(Zoom::Fit)),
            Some(Action::ViewerZoomActual) => Some(Some(Zoom::Factor(1.0))),
            Some(Action::ZoomIn | Action::ZoomOut) => Some(None),
            _ if primary && plain && is("1") => Some(Some(Zoom::Factor(1.0))),
            _ => None,
        };
        if let Some(zoom) = zoom {
            if let Some(media) = self.active_media_mut() {
                match zoom {
                    Some(zoom) => media.set_zoom(zoom),
                    None if bound == Some(Action::ZoomOut) => media.zoom_by(1.0 / ZOOM_STEP, None),
                    None => media.zoom_by(ZOOM_STEP, None),
                }
            }
            self.schedule_redraw();
            return true;
        }
        let details = bound == Some(Action::ViewerToggleDetails)
            || (primary && mods.shift() && !mods.alt() && is("i"));
        if details {
            return self.media_toggle_details();
        }
        if primary && plain && is("c") {
            let selected = self.details_panel().and_then(|p| p.selected);
            if let Some(row) = selected.and_then(|i| self.detail_row(i)) {
                let text = format!("{}: {}", row.label, row.value);
                self.clipboard.store(ClipboardKind::Clipboard, text);
            }
            return true;
        }
        let pan = |dx: f32, dy: f32| Some((dx * PAN_STEP, dy * PAN_STEP));
        let step = match &event.logical_key {
            Key::Named(NamedKey::ArrowLeft) => pan(1.0, 0.0),
            Key::Named(NamedKey::ArrowRight) => pan(-1.0, 0.0),
            Key::Named(NamedKey::ArrowUp) => pan(0.0, 1.0),
            Key::Named(NamedKey::ArrowDown) => pan(0.0, -1.0),
            _ => None,
        };
        if let Some((dx, dy)) = step
            && !primary
            && plain
        {
            if let Some(media) = self.active_media_mut() {
                media.pan_by(dx, dy);
            }
            self.schedule_redraw();
            return true;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => self.close_viewer(),
            Key::Named(NamedKey::Tab) if mods.ctrl() && !mods.alt() && !mods.super_key() => {
                let delta = if mods.shift() { -1 } else { 1 };
                if let Some(tab) = self.active_tab_mut() {
                    let id = tab.id.0;
                    if let Some(editor) = tab.view.editor_mut()
                        && editor.cycle(delta)
                    {
                        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
                    }
                }
                self.schedule_redraw();
            }
            _ if primary && plain && is("w") => self.editor_close_active_tab(),
            // An edited SVG saves from its image too.
            _ if primary && plain && is("s") => self.editor_save_active(),
            _ => return false,
        }
        true
    }
}

/// Ctrl, or Cmd on macOS.
fn primary(mods: Mods) -> bool {
    if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.ctrl()
    }
}
