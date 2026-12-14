//! `media-worker` (SPEC 23): decodes, rasterizes and reads metadata off the
//! UI thread. Spawned when the first media file is opened; it blocks in
//! `recv` while there is nothing to do.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use winit::event_loop::EventLoopProxy;

use super::details::{self, FileDetails, MediaDetails};
use super::{DecodedImage, MediaContent, MediaKind, RasterFormat, pdf, raster, svg};
use crate::event::UserEvent;
use crate::files::document::{DocId, HARD_CAP};
use crate::renderer::VRAM_BUDGET;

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
    /// The tab of `doc` closed.
    Close {
        doc: DocId,
    },
}

impl MediaRequest {
    pub fn doc(&self) -> DocId {
        match self {
            Self::Open { doc, .. }
            | Self::RasterizeSvg { doc, .. }
            | Self::RenderPdfPage { doc, .. }
            | Self::ExtractPdfText { doc, .. }
            | Self::Close { doc } => *doc,
        }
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
                    MediaRequest::Close { doc } => {
                        documents.remove(&doc);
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
        let spawned = thread::Builder::new()
            .name("media-worker".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    let doc = request.doc();
                    // Closing is how what was kept for it gets dropped.
                    let closing = matches!(request, MediaRequest::Close { .. });
                    let cancelled = || !closing && gone.contains(doc);
                    if cancelled() {
                        continue;
                    }
                    run(request, &cancelled, &mut |event| {
                        // The tab may have closed during the work.
                        if !cancelled() {
                            emit(event);
                        }
                    });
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
            kind: MediaKind::Raster(format),
            ..
        } if format != RasterFormat::Avif => raster::load(&path, max_side, VRAM_BUDGET, cancelled),
        // Drawn apart, from the text in the editor: here only its details.
        MediaRequest::Open {
            path,
            kind: MediaKind::Svg,
            ..
        } => drawing_details(&path).map(|details| (MediaContent::Svg, details)),
        // Not decoded yet (SPEC 23 step 6): its details still show.
        MediaRequest::Open { path, .. } => FileDetails::read(&path, "image/avif")
            .map(|file| {
                let details = MediaDetails {
                    exif: details::exif(&path),
                    file,
                    ..MediaDetails::default()
                };
                let content = MediaContent::Unavailable("AVIF is not supported yet".to_owned());
                (content, details)
            })
            .map_err(|err| err.to_string()),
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
