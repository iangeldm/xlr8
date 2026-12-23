//! The image viewer's side of `App` (SPEC 23): the work asked of
//! `media-worker`, its answers, the textures to free and the input.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::Arc;
use std::time::Instant;

use winit::event::{KeyEvent, MouseScrollDelta};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::App;
use super::detach_ui::DetachKind;
use super::files_ui::{FileMenu, FileMenuAction, MenuReturnFocus};
use crate::bindings::Action;
use crate::clipboard::ClipboardKind;
use crate::files::diff::DiffMode;
use crate::files::document::DocId;
use crate::input::Mods;
use crate::media::details::MediaDetails;
use crate::media::worker::{CopySource, MediaRequest, MediaWorker};
use crate::media::{DecodedImage, MediaContent, MediaKind, MediaSource, TextRun};
use crate::ui::anim::AnimKey;
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::state::WidgetId;
use crate::ui::toast::ToastKind;
use crate::ui::viewer::details::{self, Row};
use crate::ui::viewer::media::{MediaView, Playback, ZOOM_STEP, Zoom};
use crate::ui::viewer::pdf::{self, PdfView};
use crate::ui::viewer::{FileView, TabView, ViewContent};

/// Pixels an arrow key moves a zoomed image.
const PAN_STEP: f32 = 64.0;
/// Lines of a line-based wheel notch, in pixels.
const NOTCH: f32 = 48.0;

impl App {
    pub(super) fn request_media(&mut self, doc: DocId, source: MediaSource, kind: MediaKind) {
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
        worker.request(MediaRequest::Open { doc, source, kind });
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

    pub(super) fn on_pdf_page(
        &mut self,
        doc: DocId,
        request: u64,
        page: u32,
        thumbnail: bool,
        image: DecodedImage,
    ) {
        let Some(shown) = self
            .media_of(doc)
            .and_then(|m| m.pdf.as_mut())
            .and_then(|pdf| {
                if thumbnail {
                    pdf.strip.pages.get_mut(&page)
                } else {
                    pdf.pages.get_mut(&page)
                }
            })
        else {
            return;
        };
        if shown.drawing.request != request {
            return;
        }
        shown.waiting = false;
        if image.width == 0 {
            shown.failed = true;
        } else {
            shown.pending = Some(image);
        }
        self.schedule_redraw();
    }

    pub(super) fn on_pdf_text(&mut self, doc: DocId, page: u32, runs: Arc<[TextRun]>) {
        let Some(pdf) = self.media_of(doc).and_then(|m| m.pdf.as_mut()) else {
            return;
        };
        pdf.text.received(page, runs);
        if self
            .active_media_mut()
            .is_some_and(|m| m.doc == doc && m.pdf.is_some())
        {
            self.pdf_search_page(page);
        }
        self.schedule_redraw();
    }

    /// Incremental O(page) search when a newly extracted PDF page arrives.
    fn pdf_search_page(&mut self, page: u32) {
        let Some(view) = self.active_tab_mut().and_then(|t| t.view.file_mut()) else {
            return;
        };
        let ViewContent::Media(media) = &mut view.content else {
            return;
        };
        let Some(pdf) = &mut media.pdf else {
            return;
        };
        let Some(search) = &mut view.search else {
            return;
        };
        let total = pdf.sizes.len();
        search.partial = !search.query.is_empty() && !pdf.text.complete(total);
        search.note = pdf.text.empty(total).then_some("No text in this PDF");
        if search.query.is_empty() {
            return;
        }
        let before = search.current.and_then(|c| search.matches.get(c).copied());
        let page_matches = pdf
            .text
            .find_on_page(page, &search.query, search.case_sensitive);
        crate::ui::viewer::pdf_text::Text::merge_page_matches(
            &mut search.matches,
            page,
            page_matches,
        );
        if let Some(at) = before.and_then(|b| search.matches.iter().position(|&m| m == b)) {
            search.current = Some(at);
        } else if search.current.is_none() && !search.matches.is_empty() {
            search.current = Some(0);
        }
    }

    /// Searches the text read so far; `false` without a PDF focused. A new
    /// query goes to the first match from the page on screen.
    pub(super) fn pdf_search(&mut self, new_query: bool) -> bool {
        let Some(view) = self.active_tab_mut().and_then(|t| t.view.file_mut()) else {
            return false;
        };
        let ViewContent::Media(media) = &mut view.content else {
            return false;
        };
        let body = media.body;
        let Some(pdf) = &mut media.pdf else {
            return false;
        };
        let Some(search) = &mut view.search else {
            return true;
        };
        let total = pdf.sizes.len();
        let before = search.current.and_then(|c| search.matches.get(c).copied());
        let matches = pdf.text.find(&search.query, search.case_sensitive);
        search.partial = !search.query.is_empty() && !pdf.text.complete(total);
        search.note = pdf.text.empty(total).then_some("No text in this PDF");
        search.set_matches(matches, pdf.current(body));
        // More pages arriving do not move the reader.
        if !new_query
            && let Some(at) = before.and_then(|b| search.matches.iter().position(|&m| m == b))
        {
            search.current = Some(at);
            return true;
        }
        if let Some(found) = search.current.and_then(|c| search.matches.get(c).copied()) {
            pdf.reveal(found, body);
        }
        true
    }

    /// Shows the match the search stepped to; `false` without a PDF focused.
    pub(super) fn pdf_reveal(&mut self, found: (u32, u32, u32)) -> bool {
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        let body = media.body;
        let Some(pdf) = &mut media.pdf else {
            return false;
        };
        pdf.reveal(found, body);
        true
    }

    /// Whether the focused window shows a PDF.
    pub(super) fn pdf_active(&self) -> bool {
        self.active_tab()
            .and_then(|t| t.view.file())
            .and_then(FileView::media)
            .is_some_and(|m| m.pdf.is_some())
    }

    /// Copies the selected text of the focused PDF; `false` with none.
    pub(super) fn pdf_copy(&mut self) -> bool {
        let text = self
            .active_media_mut()
            .and_then(|m| m.pdf.as_ref())
            .and_then(|pdf| pdf.text.selected_text());
        let Some(text) = text else {
            return false;
        };
        self.clipboard.store(ClipboardKind::Clipboard, text);
        true
    }

    /// Asks for the drawings and PDF pages whose text, zoom or place changed
    /// and returns when the next one is due.
    pub(super) fn media_draw(&mut self, now: Instant) -> Option<Instant> {
        self.media_worker.as_ref()?;
        let mut next: Option<Instant> = None;
        let mut requests = Vec::new();
        for tab in self.tabs.tabs_mut() {
            match &mut tab.view {
                TabView::File(editor) => {
                    for view in &mut editor.tabs {
                        let ViewContent::Media(media) = &mut view.content else {
                            continue;
                        };
                        let searching = view.search.as_ref().is_some_and(|s| !s.query.is_empty());
                        let version = view.buffer.as_ref().map_or(0, |b| b.version);
                        let source = || match (&view.buffer, &view.doc) {
                            (Some(buffer), _) => Some(buffer.to_arc_text_and_line_starts().0),
                            (None, Some(doc)) => Some(Arc::clone(&doc.text)),
                            (None, None) => None,
                        };
                        let due = draw_work(media, searching, version, source, now, &mut requests);
                        next = [next, due].into_iter().flatten().min();
                    }
                }
                TabView::Diff(diff) => {
                    let sides = diff.media.iter_mut().flat_map(|m| m.sides_mut());
                    for media in sides {
                        let text = media.version.as_ref().and_then(|v| v.text.clone());
                        let due = draw_work(media, false, 0, || text, now, &mut requests);
                        next = [next, due].into_iter().flatten().min();
                    }
                }
                _ => {}
            }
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
        self.active_tab().is_some_and(|t| match &t.view {
            TabView::Diff(diff) => diff.drawing_source().is_some(),
            view => view
                .file()
                .and_then(FileView::media)
                .is_some_and(|m| m.kind == MediaKind::Svg),
        })
    }

    /// Switches the focused SVG between image and code.
    pub(super) fn media_toggle_source(&mut self) -> bool {
        if !self.drawing_active() {
            return false;
        }
        if let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) {
            diff.search = None;
            for media in diff.media.iter_mut().flat_map(|m| m.sides_mut()) {
                media.show_source = !media.show_source;
                media.drag = None;
            }
        } else if let Some(view) = self.active_tab_mut().and_then(|t| t.view.file_mut()) {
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

    /// The media view of the focused window; of a diff, the side in use.
    fn active_media_mut(&mut self) -> Option<&mut MediaView> {
        match &mut self.active_tab_mut()?.view {
            TabView::Diff(diff) => diff.media.as_mut()?.active_mut(),
            view => view.file_mut()?.media_mut(),
        }
        .filter(|m| !m.show_source)
    }

    /// Every media view of the focused window: both sides of a diff, which
    /// zoom and move together.
    fn shown_media_mut(&mut self) -> impl Iterator<Item = &mut MediaView> {
        let (file, diff) = match self.active_tab_mut().map(|t| &mut t.view) {
            Some(TabView::Diff(diff)) => (None, diff.media.as_mut()),
            Some(view) => (view.file_mut().and_then(FileView::media_mut), None),
            None => (None, None),
        };
        file.into_iter()
            .chain(diff.into_iter().flat_map(|m| m.sides_mut()))
            .filter(|m| !m.show_source)
    }

    /// In a diff, the side under `pos` becomes the one in use.
    fn media_aim(&mut self, pos: [f32; 2]) {
        if let Some(diff) = self.active_tab_mut().and_then(|t| t.view.diff_mut()) {
            let area = diff.layout.body;
            if let Some(media) = &mut diff.media {
                media.aim(pos, area);
            }
        }
    }

    pub(super) fn media_active(&self) -> bool {
        self.active_tab().is_some_and(|t| t.view.showing_image())
    }

    /// Sets the zoom of the focused image; `false` without one.
    pub(super) fn media_zoom(&mut self, zoom: Zoom) -> bool {
        if !self.media_active() {
            return false;
        }
        for media in self.shown_media_mut() {
            media.set_zoom(zoom);
        }
        self.schedule_redraw();
        true
    }

    /// The rows of the panel as painted for the focused image.
    fn detail_row(&self, index: u16) -> Option<Row> {
        let view = self.active_tab().and_then(|t| t.view.file())?;
        let sent = view.media()?.details.as_deref();
        let page = view.media()?.page_size();
        details::rows(&view.file_name(), &view.relative, sent, page)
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
                // Ctrl+C copies the row now, not the text selected before.
                if let Some(pdf) = self.active_media_mut().and_then(|m| m.pdf.as_mut()) {
                    pdf.text.selection = None;
                }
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
        // A diff has no panel: each side tells its size under it.
        if !self.media_active() || self.details_panel().is_none() {
            return false;
        }
        self.media_details = !self.media_details;
        self.schedule_redraw();
        true
    }

    /// Every media view, of every tab.
    fn media_views(&mut self) -> impl Iterator<Item = (&PathBuf, &mut MediaView)> {
        self.tabs
            .tabs_mut()
            .iter_mut()
            .flat_map(|t| tab_media(&mut t.view))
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
        if let MediaContent::Pdf { page_sizes } = content {
            // A reload keeps the place.
            let mut view = PdfView::new(page_sizes);
            if let Some(old) = media.pdf.take() {
                view.strip.open = old.strip.open;
                (view.scroll, view.scroll_x, view.scale) = (old.scroll, old.scroll_x, old.scale);
            }
            media.pdf = Some(view);
            // Not loading any more.
            media.natural = Some((0, 0));
            media.error = None;
            self.schedule_redraw();
            return;
        }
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
            // Handled above.
            MediaContent::Pdf { .. } => return,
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
        // Both sides of a diff play or stop.
        let playing = self
            .shown_media_mut()
            .filter_map(|m| m.playback.as_ref())
            .any(|p| p.playing);
        for playback in self.shown_media_mut().filter_map(|m| m.playback.as_mut()) {
            if playback.playing == playing {
                playback.toggle();
            }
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
            for (_, media) in tab_media(&mut tab.view) {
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
            shown.extend(media.textures().map(|image| (image, media.doc)));
            if std::mem::take(&mut media.reload) {
                if media.kind == MediaKind::Svg {
                    media.drawing.reset();
                } else {
                    let source = match &media.version {
                        Some(version) => version.source.clone(),
                        None => MediaSource::File(path.clone()),
                    };
                    again.push((media.doc, source, media.kind));
                }
            }
        }
        let loading = self.shown_media_mut().any(|m| m.loading());
        // Textures of closed tabs and of pages scrolled away. A reload keeps
        // its texture until the new one arrives.
        if let Some(renderer) = &mut self.renderer {
            for &image in self.media_shown.keys() {
                if !shown.contains_key(&image) {
                    renderer.free_image(image);
                }
            }
        }
        let open: HashSet<DocId> = shown.values().copied().collect();
        let closed: HashSet<DocId> = self
            .media_shown
            .values()
            .copied()
            .filter(|doc| !open.contains(doc))
            .collect();
        if let Some(worker) = &self.media_worker {
            for doc in closed {
                worker.request(MediaRequest::Close { doc });
            }
        }
        self.media_shown = shown;
        for (doc, source, kind) in again {
            self.request_media(doc, source, kind);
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
        self.media_aim([x, y]);
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        if let Some(pdf) = &mut media.pdf
            && pdf.strip.open
            && pdf.strip.rect.contains(x, y)
        {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, dy) => dy * NOTCH,
                MouseScrollDelta::PixelDelta(p) => p.y as f32,
            };
            let sizes = Arc::clone(&pdf.sizes);
            pdf.strip.scroll_by(&sizes, -dy);
            self.schedule_redraw();
            return true;
        }
        if !media.body.contains(x, y) {
            return false;
        }
        let from = media.body;
        let (dx, dy, notches) = match delta {
            MouseScrollDelta::LineDelta(dx, dy) => (dx * NOTCH, dy * NOTCH, dy),
            MouseScrollDelta::PixelDelta(p) => (p.x as f32, p.y as f32, p.y as f32 / NOTCH),
        };
        let (dx, dy) = if mods.shift() && dx == 0.0 {
            (dy, 0.0)
        } else {
            (dx, dy)
        };
        for media in self.shown_media_mut() {
            // The same place of the other side.
            let at = [
                x - from.x + media.body.x + (media.body.w - from.w) * 0.5,
                y - from.y + media.body.y + (media.body.h - from.h) * 0.5,
            ];
            if zooms && media.pdf.is_some() {
                pdf::zoom_by(media, ZOOM_STEP.powf(notches), Some(at));
            } else if zooms {
                media.zoom_by(ZOOM_STEP.powf(notches), Some(at));
            } else if let Some(pdf) = &mut media.pdf {
                pdf.scroll_by(-dx, -dy, media.body);
            } else {
                media.pan_by(dx, dy);
            }
        }
        self.schedule_redraw();
        true
    }

    /// A press on the image starts dragging it.
    pub(super) fn media_press(&mut self, pos: [f32; 2]) {
        let extend = Mods::from_winit(&self.modifiers).shift();
        self.media_aim(pos);
        let Some(media) = self.active_media_mut() else {
            return;
        };
        let body = media.body;
        if let Some(pdf) = &mut media.pdf {
            let spot = pdf.spot_at(pos, body);
            let anchor = pdf.text.selection.filter(|_| extend).map_or(spot, |s| s.0);
            pdf.text.selection = Some((anchor, spot));
            pdf.selecting = true;
        }
        media.drag = Some(pos);
        self.viewer_dragging = true;
        // The search field loses the keyboard.
        if let Some(search) = self.active_search_mut() {
            search.focused = false;
        }
        self.schedule_redraw();
    }

    /// `true` when the pointer was dragging an image.
    pub(super) fn media_drag(&mut self, pos: [f32; 2]) -> bool {
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        let body = media.body;
        let last = media.drag.replace(pos);
        if let Some(pdf) = &mut media.pdf {
            // Past an edge: it scrolls.
            let past = (pos[1] - body.bottom()).max(0.0) - (body.y - pos[1]).max(0.0);
            pdf.scroll_by(0.0, past.clamp(-PAN_STEP, PAN_STEP), body);
            if pdf.selecting {
                let spot = pdf.spot_at(pos, body);
                if let Some((_, head)) = &mut pdf.text.selection {
                    *head = spot;
                }
            }
        } else if let Some(last) = last {
            for media in self.shown_media_mut() {
                media.pan_by(pos[0] - last[0], pos[1] - last[1]);
            }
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

    /// The context menu over an image or a PDF page.
    pub(super) fn open_media_menu(&mut self, pos: [f32; 2]) {
        self.media_aim(pos);
        let Some(tab) = self.active_tab() else {
            return;
        };
        // Whether the picture is the file on disk: a side of a diff may be a
        // version only git has.
        let (media, path, relative, on_disk) = match &tab.view {
            TabView::Diff(diff) => {
                let Some(sides) = &diff.media else {
                    return;
                };
                let work = matches!(diff.mode, DiffMode::All | DiffMode::Unstaged);
                let on_disk = work && !sides.old_active();
                (sides.active(), &diff.path, &diff.rel, on_disk)
            }
            view => {
                let Some(file) = view.file() else {
                    return;
                };
                (file.media(), &file.path, &file.relative, true)
            }
        };
        let Some(media) = media else {
            return;
        };
        let (path, relative) = (path.clone(), relative.clone());
        // The page under the pointer.
        let page = media.pdf.as_ref().map(|pdf| pdf.spot_at(pos, media.body).0);
        let selected = media
            .pdf
            .as_ref()
            .is_some_and(|pdf| pdf.text.selected_text().is_some());
        let mut items = Vec::new();
        if selected {
            items.push(MenuItem::new(
                "Copy",
                Some(Icon::Copy),
                FileMenuAction::CopyText,
            ));
        }
        items.extend([
            MenuItem::new("Copy image", None, FileMenuAction::CopyImage),
            MenuItem::new("Copy path", None, FileMenuAction::CopyPath),
        ]);
        if on_disk {
            items.extend([
                MenuItem::new("Reveal in file manager", None, FileMenuAction::Reveal).group(),
                MenuItem::new(
                    "Open with system viewer",
                    Some(Icon::ExternalLink),
                    FileMenuAction::OpenWithSystem,
                ),
            ]);
        }
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, Rect::new(pos[0], pos[1], 0.0, 0.0)),
            path,
            relative,
            is_dir: false,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: page,
            editors: Vec::new(),
            tab: None,
            link: None,
        });
    }

    /// Asks `media-worker` for the pixels of the focused image, or of `page`
    /// of the PDF.
    pub(super) fn media_copy_image(&mut self, page: Option<u32>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let file = tab.view.file();
        let media = match tab.view.diff() {
            Some(diff) => diff.media.as_ref().and_then(|m| m.active()),
            None => file.and_then(FileView::media),
        };
        let Some(media) = media else {
            return;
        };
        let source = if let Some(pdf) = &media.pdf {
            CopySource::PdfPage {
                page: page.unwrap_or_else(|| pdf.current(media.body)),
                // Sharp even from a small window: 144 dpi at least.
                scale: pdf.scale.max(2.0),
            }
        } else if media.kind == MediaKind::Svg {
            let text = match (&media.version, file) {
                (Some(version), _) => version.text.clone(),
                (None, Some(view)) => match (&view.buffer, &view.doc) {
                    (Some(buffer), _) => Some(buffer.to_arc_text_and_line_starts().0),
                    (None, Some(doc)) => Some(Arc::clone(&doc.text)),
                    (None, None) => None,
                },
                (None, None) => None,
            };
            let Some(source) = text else {
                return;
            };
            CopySource::Svg {
                source,
                scale: media.scale(),
            }
        } else if let Some(frame) = media.playback.as_ref().and_then(Playback::frame) {
            CopySource::Frame(frame.clone())
        } else if let Some(version) = &media.version {
            CopySource::File(version.source.clone())
        } else if let Some(view) = file {
            CopySource::File(MediaSource::File(view.path.clone()))
        } else {
            return;
        };
        let doc = media.doc;
        if let Some(worker) = &self.media_worker {
            worker.request(MediaRequest::Copy { doc, source });
        }
    }

    pub(super) fn open_with_system(&mut self, path: &Path) {
        if let Err(err) = open::that_detached(path) {
            self.toasts.push(
                ToastKind::Warning,
                format!("Cannot open the file: {err}"),
                Instant::now(),
            );
        }
    }

    /// The page field and the page keys of a PDF.
    fn pdf_key(&mut self, event: &KeyEvent, primary: bool) -> bool {
        let Some(media) = self.active_media_mut() else {
            return false;
        };
        let body = media.body;
        let Some(pdf) = &mut media.pdf else {
            return false;
        };
        if let Some(field) = &mut pdf.field {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => pdf.field = None,
                Key::Named(NamedKey::Enter) => pdf.submit_field(body),
                Key::Named(NamedKey::Backspace) => {
                    field.pop();
                }
                _ => {
                    if let Some(digits) = event.text.as_deref()
                        && !primary
                    {
                        field.extend(digits.chars().filter(char::is_ascii_digit).take(6));
                    }
                }
            }
            return true;
        }
        for media in self.shown_media_mut() {
            let body = media.body;
            let Some(pdf) = &mut media.pdf else {
                continue;
            };
            let current = pdf.current(body) as usize;
            match &event.logical_key {
                Key::Named(NamedKey::PageUp) => pdf.go_to(current.saturating_sub(1), body),
                Key::Named(NamedKey::PageDown) => pdf.go_to(current + 1, body),
                Key::Named(NamedKey::Home) => pdf.go_to(0, body),
                Key::Named(NamedKey::End) => pdf.go_to(usize::MAX, body),
                Key::Named(NamedKey::ArrowUp) => pdf.scroll_by(0.0, -PAN_STEP, body),
                Key::Named(NamedKey::ArrowDown) => pdf.scroll_by(0.0, PAN_STEP, body),
                Key::Named(NamedKey::ArrowLeft) => pdf.scroll_by(-PAN_STEP, 0.0, body),
                Key::Named(NamedKey::ArrowRight) => pdf.scroll_by(PAN_STEP, 0.0, body),
                _ => return false,
            }
        }
        true
    }

    /// A click on a thumbnail.
    pub(super) fn media_go_to(&mut self, page: u32) {
        for media in self.shown_media_mut() {
            let body = media.body;
            if let Some(pdf) = &mut media.pdf {
                pdf.go_to(page as usize, body);
            }
        }
        self.schedule_redraw();
    }

    pub(super) fn media_thumbnails(&mut self) {
        let pdfs = |m: &mut Self| {
            m.shown_media_mut()
                .filter_map(|m| m.pdf.as_ref())
                .any(|pdf| pdf.strip.open)
        };
        let open = !pdfs(self);
        for pdf in self.shown_media_mut().filter_map(|m| m.pdf.as_mut()) {
            pdf.strip.open = open;
        }
    }

    /// Opens or closes the page number field.
    pub(super) fn media_page_field(&mut self) {
        // Of the side whose button it is.
        let at = self.pointer.position;
        self.media_aim([at.x as f32, at.y as f32]);
        if let Some(pdf) = self.active_media_mut().and_then(|m| m.pdf.as_mut()) {
            pdf.field = match pdf.field {
                Some(_) => None,
                None => Some(String::new()),
            };
        }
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
            let step = if bound == Some(Action::ZoomOut) {
                1.0 / ZOOM_STEP
            } else {
                ZOOM_STEP
            };
            for media in self.shown_media_mut() {
                match zoom {
                    Some(zoom) => media.set_zoom(zoom),
                    None if media.pdf.is_some() => pdf::zoom_by(media, step, None),
                    None => media.zoom_by(step, None),
                }
            }
            self.schedule_redraw();
            return true;
        }
        if self.pdf_key(event, primary) {
            self.schedule_redraw();
            return true;
        }
        let details = bound == Some(Action::ViewerToggleDetails)
            || (primary && mods.shift() && !mods.alt() && is("i"));
        if details {
            return self.media_toggle_details();
        }
        if primary && plain && is("c") {
            if self.pdf_copy() {
                return true;
            }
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
            for media in self.shown_media_mut() {
                media.pan_by(dx, dy);
            }
            self.schedule_redraw();
            return true;
        }
        // The rest is of the file window.
        if self.details_panel().is_none() {
            return false;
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

/// The media views of a tab, with the path of their file.
fn tab_media(view: &mut TabView) -> impl Iterator<Item = (&PathBuf, &mut MediaView)> {
    let (files, diff): (slice::IterMut<FileView>, _) = match view {
        TabView::File(editor) => (editor.tabs.iter_mut(), None),
        TabView::Diff(diff) => {
            let diff = &mut **diff;
            let path = &diff.path;
            (Default::default(), diff.media.as_mut().map(|m| (path, m)))
        }
        _ => (Default::default(), None),
    };
    let files = files.filter_map(|view| match &mut view.content {
        ViewContent::Media(media) => Some((&view.path, &mut **media)),
        ViewContent::Code => None,
    });
    let sides = diff
        .into_iter()
        .flat_map(|(path, media)| media.sides_mut().map(move |side| (path, side)));
    files.chain(sides)
}

/// Adds to `requests` what `media` needs drawn for its text, zoom or place,
/// and returns when it needs something later. `version` and `source` are of
/// the text of a drawing.
fn draw_work(
    media: &mut MediaView,
    searching: bool,
    version: u64,
    source: impl FnOnce() -> Option<Arc<str>>,
    now: Instant,
    requests: &mut Vec<MediaRequest>,
) -> Option<Instant> {
    // Not painted yet: its size on screen is unknown.
    if media.body.w <= 0.0 {
        return None;
    }
    let doc = media.doc;
    if let Some(pdf) = &mut media.pdf {
        let text = pdf.want_text(media.body, searching).into_iter();
        requests.extend(text.map(|page| MediaRequest::ExtractPdfText { doc, page }));
        let (pages, due) = pdf.want(media.body, now);
        requests.extend(
            pages
                .into_iter()
                .map(|(page, request)| MediaRequest::RenderPdfPage {
                    doc,
                    request,
                    page,
                    scale: pdf.scale,
                    thumbnail: false,
                }),
        );
        let thumbnails = pdf.want_thumbnails(now).into_iter();
        requests.extend(
            thumbnails.map(|(page, request, scale)| MediaRequest::RenderPdfPage {
                doc,
                request,
                page,
                scale,
                thumbnail: true,
            }),
        );
        return due;
    }
    let lfs = media.version.as_ref().is_some_and(|v| v.lfs);
    if media.kind != MediaKind::Svg || media.show_source || lfs {
        return None;
    }
    let scale = media.scale();
    let (request, due) = media.drawing.want(version, scale, now);
    if let Some(request) = request
        && let Some(source) = source()
    {
        media.error = None;
        requests.push(MediaRequest::RasterizeSvg {
            doc,
            request,
            source,
            scale,
        });
    }
    due
}

/// Ctrl, or Cmd on macOS.
fn primary(mods: Mods) -> bool {
    if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.ctrl()
    }
}
