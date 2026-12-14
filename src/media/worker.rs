//! `media-worker` (SPEC 23): decodes, rasterizes and reads metadata off the
//! UI thread. Spawned when the first media file is opened; it blocks in
//! `recv` while there is nothing to do.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use winit::event_loop::EventLoopProxy;

use super::details::{self, FileDetails, MediaDetails};
use super::{DecodedImage, MediaContent, MediaKind, pdf, raster, svg};
use crate::event::UserEvent;
use crate::files::document::{DocId, HARD_CAP};
use crate::renderer::VRAM_BUDGET;
use crate::ui::toast::ToastKind;

/// What «Copy image» copies.
#[derive(Debug, Clone)]
pub enum CopySource {
    /// A still image, at the size of its file.
    File(PathBuf),
    /// The frame of an animation on screen.
    Frame(DecodedImage),
    Svg {
        source: Arc<str>,
        scale: f32,
    },
    PdfPage {
        page: u32,
        scale: f32,
    },
}

/// Name of the thread: its panics are caught (see `main`).
pub const THREAD: &str = "media-worker";

/// Work for `media-worker`.
#[derive(Debug, Clone)]
pub enum MediaRequest {
    Open {
        doc: DocId,
        path: PathBuf,
        kind: MediaKind,
    },
    RasterizeSvg {
        doc: DocId,
        request: u64,
        source: Arc<str>,
        scale: f32,
    },
    RenderPdfPage {
        doc: DocId,
        request: u64,
        page: u32,
        scale: f32,
        thumbnail: bool,
    },
    ExtractPdfText {
        doc: DocId,
        page: u32,
    },
    /// «Copy image»: its pixels, for the clipboard.
    Copy {
        doc: DocId,
        source: CopySource,
    },
    /// The tab of `doc` closed.
    Close {
        doc: DocId,
    },
    /// Decodes a local image (raster or SVG) for the Markdown preview (SPEC 24).
    DecodeMarkdownImage {
        key: crate::markdown::ImageKey,
        path: PathBuf,
        max_side: u32,
    },
}

impl MediaRequest {
    pub fn doc(&self) -> DocId {
        match self {
            Self::Open { doc, .. }
            | Self::RasterizeSvg { doc, .. }
            | Self::RenderPdfPage { doc, .. }
            | Self::ExtractPdfText { doc, .. }
            | Self::Copy { doc, .. }
            | Self::Close { doc } => *doc,
            Self::DecodeMarkdownImage { .. } => 0,
        }
    }
}

/// What to answer when a decoder panics on `request`: a page fails alone, a
/// file as a whole.
fn failure_of(request: &MediaRequest) -> UserEvent {
    let doc = request.doc();
    match request {
        MediaRequest::RenderPdfPage {
            request,
            page,
            thumbnail,
            ..
        } => UserEvent::PdfPageRendered {
            doc,
            request: *request,
            page: *page,
            thumbnail: *thumbnail,
            image: DecodedImage {
                width: 0,
                height: 0,
                pixels: Arc::from([]),
            },
        },
        MediaRequest::ExtractPdfText { page, .. } => UserEvent::PdfTextReady {
            doc,
            page: *page,
            runs: Arc::from([]),
        },
        MediaRequest::Copy { .. } => UserEvent::Toast {
            kind: ToastKind::Warning,
            message: "Cannot copy the image".to_owned(),
        },
        MediaRequest::DecodeMarkdownImage { key, .. } => UserEvent::MarkdownImageReady {
            key: key.clone(),
            result: Err("Cannot decode image".to_owned()),
        },
        _ => UserEvent::MediaFailed {
            doc,
            error: "This file could not be read".to_owned(),
        },
    }
}

/// Documents whose tab closed. Ids are never reused, so it only grows by one
/// entry per closed tab.
#[derive(Clone, Default)]
struct Closed(Arc<Mutex<HashSet<DocId>>>);

impl Closed {
    fn insert(&self, doc: DocId) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(doc);
    }

    fn contains(&self, doc: DocId) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&doc)
    }
}

/// Handle of the `media-worker` thread. Dropping it ends the thread.
pub struct MediaWorker {
    tx: mpsc::Sender<MediaRequest>,
    closed: Closed,
}

impl MediaWorker {
    /// Starts `media-worker`, answering through `proxy`. `max_side` is the
    /// longest side a texture may have.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>, max_side: u32) -> Self {
        // Loaded by the first drawing that needs them.
        let mut fonts = None;
        // The open documents, until their tab closes.
        let mut documents = HashMap::new();
        Self::spawn_with(
            move |request, cancelled: &dyn Fn() -> bool, emit: &mut dyn FnMut(UserEvent)| {
                match request {
                    MediaRequest::RasterizeSvg {
                        doc,
                        request,
                        source,
                        scale,
                    } => {
                        let fonts = fonts.get_or_insert_with(svg::system_fonts);
                        emit(
                            match svg::rasterize(&source, scale, fonts, max_side, VRAM_BUDGET) {
                                Ok((image, size)) => UserEvent::SvgRasterized {
                                    doc,
                                    request,
                                    image,
                                    size,
                                },
                                Err(error) => UserEvent::MediaFailed { doc, error },
                            },
                        );
                    }
                    MediaRequest::Open {
                        doc,
                        path,
                        kind: MediaKind::Pdf,
                    } => emit(match pdf::open(&path) {
                        Ok((opened, content, details)) => {
                            if let Some(opened) = opened {
                                documents.insert(doc, opened);
                            }
                            UserEvent::MediaOpened {
                                doc,
                                details: Box::new(details),
                                content,
                            }
                        }
                        Err(error) => UserEvent::MediaFailed { doc, error },
                    }),
                    MediaRequest::RenderPdfPage {
                        doc,
                        request,
                        page,
                        scale,
                        thumbnail,
                    } => {
                        let image = documents.get(&doc).and_then(|opened| {
                            pdf::render(opened, page, scale, max_side, VRAM_BUDGET / 4)
                        });
                        // A page that fails answers with no pixels: the rest
                        // of the document still shows.
                        let image = image.unwrap_or_else(|| DecodedImage {
                            width: 0,
                            height: 0,
                            pixels: Arc::from([]),
                        });
                        emit(UserEvent::PdfPageRendered {
                            doc,
                            request,
                            page,
                            thumbnail,
                            image,
                        });
                    }
                    MediaRequest::ExtractPdfText { doc, page } => {
                        if let Some(opened) = documents.get(&doc) {
                            emit(UserEvent::PdfTextReady {
                                doc,
                                page,
                                runs: pdf::text(opened, page).into(),
                            });
                        }
                    }
                    MediaRequest::Copy { doc, source } => {
                        let image = match source {
                            CopySource::File(path) => {
                                match raster::load(&path, u32::MAX, u64::MAX, cancelled) {
                                    Ok((MediaContent::Still(image), _)) => Some(image),
                                    Ok((MediaContent::Animated(animation), _)) => {
                                        animation.frames.into_iter().next()
                                    }
                                    _ => None,
                                }
                            }
                            CopySource::Frame(image) => Some(image),
                            CopySource::Svg { source, scale } => {
                                let fonts = fonts.get_or_insert_with(svg::system_fonts);
                                svg::rasterize(&source, scale, fonts, max_side, VRAM_BUDGET)
                                    .ok()
                                    .map(|(image, _)| image)
                            }
                            CopySource::PdfPage { page, scale } => {
                                documents.get(&doc).and_then(|opened| {
                                    pdf::render(opened, page, scale, max_side, VRAM_BUDGET)
                                })
                            }
                        };
                        emit(match image {
                            Some(image) => UserEvent::CopiedImage {
                                width: image.width,
                                height: image.height,
                                pixels: straight_alpha(&image.pixels),
                            },
                            None => UserEvent::Toast {
                                kind: ToastKind::Warning,
                                message: "Cannot copy the image".to_owned(),
                            },
                        });
                    }
                    MediaRequest::Close { doc } => {
                        documents.remove(&doc);
                    }
                    MediaRequest::DecodeMarkdownImage {
                        key,
                        path,
                        max_side: req_max,
                    } => {
                        let cap = req_max.clamp(64, max_side);
                        let is_svg = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
                        let result = if is_svg {
                            match std::fs::read_to_string(&path) {
                                Ok(source) => {
                                    let fonts = fonts.get_or_insert_with(svg::system_fonts);
                                    svg::rasterize(&source, 2.0, fonts, cap, VRAM_BUDGET)
                                        .map(|(img, _)| img)
                                }
                                Err(err) => Err(err.to_string()),
                            }
                        } else {
                            match raster::load(&path, cap, VRAM_BUDGET, cancelled) {
                                Ok((MediaContent::Still(img), _)) => Ok(img),
                                Ok((MediaContent::Animated(anim), _)) => anim
                                    .frames
                                    .into_iter()
                                    .next()
                                    .ok_or_else(|| "Empty animation".to_owned()),
                                Ok(_) => Err("Unsupported image format".to_owned()),
                                Err(err) => Err(err),
                            }
                        };
                        emit(UserEvent::MarkdownImageReady { key, result });
                    }
                    other => run(other, max_side, cancelled, emit),
                }
            },
            move |event| {
                let _ = proxy.send_event(event);
            },
        )
    }

    /// `run` does one request; `cancelled` turns true when its tab closes,
    /// so long work can give up.
    fn spawn_with<R, E>(mut run: R, mut emit: E) -> Self
    where
        R: FnMut(MediaRequest, &dyn Fn() -> bool, &mut dyn FnMut(UserEvent)) + Send + 'static,
        E: FnMut(UserEvent) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<MediaRequest>();
        let closed = Closed::default();
        let gone = closed.clone();
        let spawned = thread::Builder::new().name(THREAD.into()).spawn(move || {
            while let Ok(request) = rx.recv() {
                let doc = request.doc();
                // Closing is how what was kept for it gets dropped.
                let closing = matches!(request, MediaRequest::Close { .. });
                let cancelled = || !closing && gone.contains(doc);
                if cancelled() {
                    continue;
                }
                let failed = failure_of(&request);
                let mut send = |event| {
                    // The tab may have closed during the work.
                    if !cancelled() {
                        emit(event);
                    }
                };
                let done = catch_unwind(AssertUnwindSafe(|| {
                    run(request, &cancelled, &mut send);
                }));
                if done.is_err() {
                    send(failed);
                }
            }
        });
        if let Err(err) = spawned {
            log::warn!("media-worker thread failed to start: {err}");
        }
        Self { tx, closed }
    }

    /// Queues `request`. [`MediaRequest::Close`] takes effect at once, also
    /// on the work in progress.
    pub fn request(&self, request: MediaRequest) {
        if let MediaRequest::Close { doc } = request {
            self.closed.insert(doc);
        }
        if self.tx.send(request).is_err() {
            log::warn!("media-worker is not running; request dropped");
        }
    }
}

/// Does one request. The other decoders arrive with the next steps of
/// SPEC 23.
fn run(
    request: MediaRequest,
    max_side: u32,
    cancelled: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(UserEvent),
) {
    let doc = request.doc();
    let result = match request {
        MediaRequest::Open {
            path,
            kind: MediaKind::Raster(_),
            ..
        } => raster::load(&path, max_side, VRAM_BUDGET, cancelled),
        // Drawn apart, from the text in the editor: here only its details.
        MediaRequest::Open {
            path,
            kind: MediaKind::Svg,
            ..
        } => drawing_details(&path).map(|details| (MediaContent::Svg, details)),
        _ => Err("Not supported yet".to_owned()),
    };
    emit(match result {
        Ok((content, details)) => UserEvent::MediaOpened {
            doc,
            details: Box::new(details),
            content,
        },
        Err(error) => UserEvent::MediaFailed { doc, error },
    });
}

/// The clipboard takes colors not multiplied by their alpha.
fn straight_alpha(pixels: &[u8]) -> Vec<u8> {
    let mut out = pixels.to_vec();
    for pixel in out.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    out
}

fn drawing_details(path: &std::path::Path) -> Result<MediaDetails, String> {
    let file = FileDetails::read(path, "image/svg+xml").map_err(|err| err.to_string())?;
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(HARD_CAP).read_to_end(&mut bytes));
    read.map_err(|err| err.to_string())?;
    if bytes.starts_with(&[0x1F, 0x8B]) {
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .take(HARD_CAP)
            .read_to_end(&mut unpacked)
            .map_err(|err| err.to_string())?;
        bytes = unpacked;
    }
    Ok(MediaDetails {
        svg: details::svg(&String::from_utf8_lossy(&bytes)),
        file,
        ..MediaDetails::default()
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    fn extract(doc: DocId, page: u32) -> MediaRequest {
        MediaRequest::ExtractPdfText { doc, page }
    }

    fn page_of(event: UserEvent) -> (DocId, u32) {
        match event {
            UserEvent::PdfTextReady { doc, page, .. } => (doc, page),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn copied_pixels_are_not_premultiplied() {
        assert_eq!(straight_alpha(&[128, 0, 0, 128]), [255, 0, 0, 128]);
        assert_eq!(
            straight_alpha(&[10, 20, 30, 255, 0, 0, 0, 0]),
            [10, 20, 30, 255, 0, 0, 0, 0]
        );
    }

    #[test]
    fn a_panic_fails_one_file_and_the_worker_goes_on() {
        let (events_tx, events) = mpsc::channel();
        let worker = MediaWorker::spawn_with(
            |request, _: &dyn Fn() -> bool, emit: &mut dyn FnMut(UserEvent)| {
                assert!(request.doc() != 1, "a file no decoder takes");
                emit(UserEvent::MediaFailed {
                    doc: request.doc(),
                    error: "fine".to_owned(),
                });
            },
            move |event| events_tx.send(event).unwrap(),
        );
        worker.request(extract(1, 0));
        worker.request(extract(2, 0));
        assert_eq!(page_of(events.recv_timeout(WAIT).unwrap()), (1, 0));
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            UserEvent::MediaFailed { doc: 2, .. }
        ));
    }

    #[test]
    fn closing_a_tab_cancels_its_work_and_drops_what_waits() {
        let (events_tx, events) = mpsc::channel();
        let (started_tx, started) = mpsc::channel();
        let (release_tx, release) = mpsc::channel::<()>();
        let worker = MediaWorker::spawn_with(
            move |request, cancelled, emit| {
                let MediaRequest::ExtractPdfText { doc, page } = request else {
                    return;
                };
                started_tx.send((doc, page)).unwrap();
                if page == 0 {
                    release.recv_timeout(WAIT).unwrap();
                    assert!(cancelled());
                }
                emit(UserEvent::PdfTextReady {
                    doc,
                    page,
                    runs: Arc::from([]),
                });
            },
            move |event| events_tx.send(event).unwrap(),
        );
        worker.request(extract(1, 0));
        worker.request(extract(1, 1));
        worker.request(extract(2, 2));
        assert_eq!(started.recv_timeout(WAIT).unwrap(), (1, 0));
        worker.request(MediaRequest::Close { doc: 1 });
        release_tx.send(()).unwrap();
        // Nothing of document 1: neither the running job nor the queued one.
        assert_eq!(page_of(events.recv_timeout(WAIT).unwrap()), (2, 2));
        assert_eq!(started.recv_timeout(WAIT).unwrap(), (2, 2));
        drop(worker);
        assert!(events.recv_timeout(WAIT).is_err());
    }
}
