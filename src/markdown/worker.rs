//! `markdown-worker` (SPEC 24): parses Markdown documents off the UI thread
//! with a 200 ms edit debounce and version-based discarding.
//!
//! Guarantees:
//! - Zero CPU when idle (blocks on `mpsc::Receiver::recv()`).
//! - Rapid edits coalesce into a single parse of the latest buffer version.
//! - Older buffer versions are discarded before parsing and before emitting.

use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use winit::event_loop::EventLoopProxy;

use super::parse::parse_markdown;
use crate::event::UserEvent;
use crate::files::document::DocId;

/// Thread name for diagnostics and tests.
pub const THREAD: &str = "markdown-worker";

/// Debounce delay after an edit while preview is visible (SPEC 24).
pub const DEBOUNCE: Duration = Duration::from_millis(200);

/// Requests sent from the UI thread to `markdown-worker`.
pub enum MarkdownRequest {
    /// Parse `text` at buffer `version`. When `immediate` is `true` (opening
    /// preview), parses without waiting for [`DEBOUNCE`].
    Parse {
        doc: DocId,
        version: u64,
        text: Arc<str>,
        is_mdx: bool,
        immediate: bool,
    },
    /// Cancel any pending debounced parse for `doc` (tab closed or preview hidden).
    Cancel { doc: DocId },
}

struct PendingParse {
    version: u64,
    text: Arc<str>,
    is_mdx: bool,
    deadline: Instant,
}

/// Handle to the `markdown-worker` background thread. Dropping it closes the
/// channel and lets the thread exit cleanly.
pub struct MarkdownWorker {
    tx: mpsc::Sender<MarkdownRequest>,
}

impl MarkdownWorker {
    /// Spawns `markdown-worker`, delivering [`UserEvent::MarkdownParsed`] via `proxy`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with(DEBOUNCE, move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    /// Spawns `markdown-worker` with a custom debounce duration and event sink
    /// (used by unit tests).
    pub fn spawn_with<F>(debounce: Duration, emit: F) -> Self
    where
        F: Fn(UserEvent) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<MarkdownRequest>();
        let _ = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || run_loop(rx, debounce, emit));
        Self { tx }
    }

    /// Schedules a parse for `doc`.
    pub fn parse(&self, doc: DocId, version: u64, text: Arc<str>, is_mdx: bool, immediate: bool) {
        let _ = self.tx.send(MarkdownRequest::Parse {
            doc,
            version,
            text,
            is_mdx,
            immediate,
        });
    }

    /// Cancels any pending debounced parse for `doc`.
    pub fn cancel(&self, doc: DocId) {
        let _ = self.tx.send(MarkdownRequest::Cancel { doc });
    }
}

fn run_loop<F>(rx: mpsc::Receiver<MarkdownRequest>, debounce: Duration, emit: F)
where
    F: Fn(UserEvent),
{
    let mut pending: HashMap<DocId, PendingParse> = HashMap::new();
    let mut latest_seen: HashMap<DocId, u64> = HashMap::new();

    loop {
        if pending.is_empty() {
            match rx.recv() {
                Ok(req) => ingest(req, debounce, &mut pending, &mut latest_seen),
                Err(_) => return,
            }
        } else {
            let next_deadline = pending
                .values()
                .map(|p| p.deadline)
                .min()
                .unwrap_or_else(Instant::now);
            let now = Instant::now();
            if next_deadline > now {
                match rx.recv_timeout(next_deadline - now) {
                    Ok(req) => ingest(req, debounce, &mut pending, &mut latest_seen),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        }

        // Drain any burst of queued messages so coalescing sees the newest version.
        loop {
            match rx.try_recv() {
                Ok(req) => ingest(req, debounce, &mut pending, &mut latest_seen),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }

        // Pick all documents whose deadline has elapsed.
        let now = Instant::now();
        let due_docs: Vec<DocId> = pending
            .iter()
            .filter(|(_, p)| p.deadline <= now)
            .map(|(doc, _)| *doc)
            .collect();

        for doc in due_docs {
            let Some(job) = pending.remove(&doc) else {
                continue;
            };
            if latest_seen.get(&doc).is_some_and(|&v| v > job.version) {
                continue;
            }
            let document = Arc::new(parse_markdown(&job.text, job.version, job.is_mdx));

            // Drain again before emitting: if a newer version or Cancel arrived
            // while parsing, discard this stale result.
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(req) => ingest(req, debounce, &mut pending, &mut latest_seen),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if disconnected {
                return;
            }
            let still_current = latest_seen.get(&doc).is_some_and(|&v| v == job.version)
                && !pending.contains_key(&doc);
            if still_current {
                emit(UserEvent::MarkdownParsed { doc, document });
            }
        }
    }
}

fn ingest(
    req: MarkdownRequest,
    debounce: Duration,
    pending: &mut HashMap<DocId, PendingParse>,
    latest_seen: &mut HashMap<DocId, u64>,
) {
    match req {
        MarkdownRequest::Parse {
            doc,
            version,
            text,
            is_mdx,
            immediate,
        } => {
            if latest_seen.get(&doc).is_some_and(|&v| v > version) {
                return;
            }
            latest_seen.insert(doc, version);
            let now = Instant::now();
            let deadline = if immediate { now } else { now + debounce };
            pending.insert(
                doc,
                PendingParse {
                    version,
                    text,
                    is_mdx,
                    deadline,
                },
            );
        }
        MarkdownRequest::Cancel { doc } => {
            pending.remove(&doc);
            latest_seen.remove(&doc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_parse_emits_document() {
        let (tx, rx) = mpsc::channel();
        let worker = MarkdownWorker::spawn_with(Duration::from_millis(40), move |ev| {
            let _ = tx.send(ev);
        });
        worker.parse(1, 1, Arc::from("# Hello\n"), false, true);

        let ev = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("expected MarkdownParsed");
        match ev {
            UserEvent::MarkdownParsed { doc, document } => {
                assert_eq!(doc, 1);
                assert_eq!(document.version, 1);
                assert_eq!(document.blocks.len(), 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn debounce_coalesces_rapid_edits_and_discards_older_versions() {
        let (tx, rx) = mpsc::channel();
        let worker = MarkdownWorker::spawn_with(Duration::from_millis(60), move |ev| {
            let _ = tx.send(ev);
        });
        worker.parse(7, 1, Arc::from("# V1\n"), false, false);
        worker.parse(7, 2, Arc::from("# V2\n"), false, false);
        worker.parse(7, 3, Arc::from("# V3\n"), false, false);
        // Out-of-order stale version must be ignored.
        worker.parse(7, 2, Arc::from("# Stale\n"), false, false);

        let ev = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("expected coalesced MarkdownParsed");
        match ev {
            UserEvent::MarkdownParsed { doc, document } => {
                assert_eq!(doc, 7);
                assert_eq!(document.version, 3);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        // No extra stale event should follow.
        assert!(rx.recv_timeout(Duration::from_millis(120)).is_err());
    }

    #[test]
    fn cancel_drops_pending_debounced_parse() {
        let (tx, rx) = mpsc::channel();
        let worker = MarkdownWorker::spawn_with(Duration::from_millis(80), move |ev| {
            let _ = tx.send(ev);
        });
        worker.parse(9, 1, Arc::from("# Pending\n"), false, false);
        worker.cancel(9);

        assert!(rx.recv_timeout(Duration::from_millis(180)).is_err());
    }
}
