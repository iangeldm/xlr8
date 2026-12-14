//! `media-worker` (SPEC 23): decodes, rasterizes and reads metadata off the
//! UI thread. Spawned when the first media file is opened; it blocks in
//! `recv` while there is nothing to do.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use winit::event_loop::EventLoopProxy;

use super::{MediaKind, RasterFormat, raster, svg};
use crate::event::UserEvent;
use crate::files::document::DocId;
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
                    let cancelled = || gone.contains(doc);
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
        } else if self.tx.send(request).is_err() {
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
