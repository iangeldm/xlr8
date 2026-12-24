//! What waits to be written to the phone, and the tap the PTY reader feeds
//! (SPEC 29).
//!
//! The reader costs one atomic load per read while nobody watches its
//! terminal. It queues output while it holds the `Term` lock, and a snapshot
//! is taken and the tap activated under that same lock, so no byte is lost or
//! sent twice. A client that reads too slowly overflows the queue: it is
//! dropped and a new snapshot replaces it. Nothing here ever blocks the
//! reader or the UI on the network.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::protocol::{FRAME_DATA, FRAME_SNAPSHOT, ServerMsg, output_frame};
use super::ws;

/// Most queued control messages: a peer that floods without reading.
const CONTROL_LIMIT: usize = 1024;
/// And most bytes of them: an answer to `output` holds up to 256 KB.
const CONTROL_BYTES: usize = 8 * 1024 * 1024;
/// Most queued terminal output.
pub const QUEUE_LIMIT: usize = 1024 * 1024;
/// At most this often a new snapshot.
pub const SNAPSHOT_EVERY: Duration = Duration::from_millis(250);

/// A terminal as it is now.
pub struct Captured {
    pub cols: usize,
    pub rows: usize,
    pub alt_screen: bool,
    /// Escape sequences that reproduce it in an empty terminal.
    pub bytes: Vec<u8>,
}

/// A terminal that can be captured.
pub trait Capture: Send + Sync {
    /// Calls `then` with the terminal locked, so nothing is read between the
    /// capture and whatever `then` does.
    fn capture(&self, then: &mut dyn FnMut(Captured));

    /// Where its PTY reader looks for a watcher.
    fn tap(&self) -> &Arc<RemoteTap>;
}

/// One per terminal.
#[derive(Default)]
pub struct RemoteTap {
    active: AtomicBool,
    sink: Mutex<Option<Sink>>,
}

struct Sink {
    outbox: Arc<Outbox>,
    tab: u64,
    alt_screen: bool,
}

impl RemoteTap {
    /// Whether somebody watches: the only cost with Remote off.
    #[inline]
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Output just parsed, with the `Term` lock held.
    pub fn feed(&self, bytes: &[u8], alt_screen: bool) {
        let sink = lock(&self.sink);
        let Some(sink) = sink.as_ref() else {
            return;
        };
        // Entering or leaving the alternate screen takes a new snapshot: the
        // phone never saw the other screen's content.
        if alt_screen != sink.alt_screen {
            self.active.store(false, Ordering::Relaxed);
            sink.outbox.refresh();
        } else if !sink
            .outbox
            .push_data(output_frame(FRAME_DATA, sink.tab, bytes))
        {
            self.active.store(false, Ordering::Relaxed);
        }
    }

    fn activate(&self, sink: Sink) {
        *lock(&self.sink) = Some(sink);
        self.active.store(true, Ordering::Relaxed);
    }

    fn deactivate(&self) {
        self.active.store(false, Ordering::Relaxed);
        *lock(&self.sink) = None;
    }
}

/// What the writer thread does next.
pub enum Next {
    /// A whole WebSocket frame.
    Frame(Vec<u8>),
    Capture(Arc<dyn Capture>),
    Ping,
    /// Nothing more to send: shut the socket down.
    Close,
}

#[derive(Default)]
struct State {
    control: VecDeque<Vec<u8>>,
    control_bytes: usize,
    data: VecDeque<Vec<u8>>,
    data_bytes: usize,
    watch: Option<(u64, Arc<dyn Capture>)>,
    /// The phone set the size of the watched terminal.
    fitted: bool,
    snapshot_due: bool,
    last_snapshot: Option<Instant>,
    /// The ping's clock: output must not keep putting it off, or a client
    /// that only reads looks dead.
    pinged: Option<Instant>,
    closing: bool,
}

impl State {
    fn push_control(&mut self, frame: Vec<u8>) {
        self.control_bytes += frame.len();
        self.control.push_back(frame);
    }
}

#[derive(Default)]
pub struct Outbox {
    state: Mutex<State>,
    ready: Condvar,
}

impl Outbox {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Queues a control message.
    pub fn send(&self, message: &ServerMsg) {
        self.send_frame(ws::encode_frame(ws::OP_TEXT, message.to_json().as_bytes()));
    }

    pub fn send_frame(&self, frame: Vec<u8>) {
        let mut state = self.state();
        if state.control.len() >= CONTROL_LIMIT || state.control_bytes + frame.len() > CONTROL_BYTES
        {
            state.closing = true;
            self.ready.notify_one();
        } else if !state.closing {
            state.push_control(frame);
            self.ready.notify_one();
        }
    }

    /// `false` when the queue overflowed: it is emptied and a snapshot is due.
    fn push_data(&self, content: Vec<u8>) -> bool {
        let frame = ws::encode_frame(ws::OP_BINARY, &content);
        let mut state = self.state();
        self.ready.notify_one();
        if state.data_bytes + frame.len() > QUEUE_LIMIT {
            state.data.clear();
            state.data_bytes = 0;
            state.snapshot_due = true;
            return false;
        }
        state.data_bytes += frame.len();
        state.data.push_back(frame);
        true
    }

    /// Starts sending `source`, with a snapshot first.
    pub fn watch(&self, tab: u64, source: Arc<dyn Capture>) {
        self.stop_watching();
        let mut state = self.state();
        state.watch = Some((tab, source));
        state.snapshot_due = true;
        state.last_snapshot = None;
        self.ready.notify_one();
    }

    pub fn stop_watching(&self) {
        let old = {
            let mut state = self.state();
            state.data.clear();
            state.data_bytes = 0;
            state.snapshot_due = false;
            state.fitted = false;
            state.watch.take()
        };
        // Outside our lock: the reader takes the tap's lock before ours.
        if let Some((_, source)) = old {
            source.tap().deactivate();
        }
    }

    pub fn watching(&self) -> Option<u64> {
        self.state().watch.as_ref().map(|(tab, _)| *tab)
    }

    pub fn set_fitted(&self, fitted: bool) {
        self.state().fitted = fitted;
    }

    /// The watched terminal changed in a way the output does not tell
    /// (resized, or it switched screens).
    pub fn refresh(&self) {
        let mut state = self.state();
        if state.watch.is_some() {
            state.data.clear();
            state.data_bytes = 0;
            state.snapshot_due = true;
            self.ready.notify_one();
        }
    }

    /// Sends what was queued as control, then closes. Output is dropped.
    pub fn close(&self) {
        self.stop_watching();
        self.state().closing = true;
        self.ready.notify_one();
    }

    /// Blocks until there is something to do; [`Next::Ping`] after
    /// `ping_every` of silence (`None`: no pings).
    pub fn next(&self, ping_every: Option<Duration>) -> Next {
        let mut state = self.state();
        loop {
            if let Some(frame) = state.control.pop_front() {
                state.control_bytes -= frame.len();
                return Next::Frame(frame);
            }
            if state.closing {
                return Next::Close;
            }
            let now = Instant::now();
            let ping_at = ping_every.map(|every| *state.pinged.get_or_insert(now) + every);
            if ping_at.is_some_and(|at| at <= now) {
                state.pinged = Some(now);
                return Next::Ping;
            }
            let mut wake = ping_at;
            if state.snapshot_due
                && let Some((_, source)) = &state.watch
            {
                let due = state.last_snapshot.map_or(now, |at| at + SNAPSHOT_EVERY);
                if due <= now {
                    let source = Arc::clone(source);
                    state.snapshot_due = false;
                    state.last_snapshot = Some(now);
                    return Next::Capture(source);
                }
                wake = Some(wake.map_or(due, |at| at.min(due)));
            } else if let Some(frame) = state.data.pop_front() {
                state.data_bytes -= frame.len();
                return Next::Frame(frame);
            }
            state = match wake {
                Some(at) => {
                    self.ready
                        .wait_timeout(state, at.saturating_duration_since(now))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .ready
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    /// Takes the snapshot `source` was asked for and lets its reader queue
    /// what comes after it.
    pub fn capture(self: &Arc<Self>, source: &Arc<dyn Capture>) {
        source.capture(&mut |captured| {
            let mut state = self.state();
            // The phone may have left meanwhile.
            let Some((tab, watched)) = &state.watch else {
                return;
            };
            if !Arc::ptr_eq(watched, source) {
                return;
            }
            let tab = *tab;
            state.data.clear();
            state.data_bytes = 0;
            let size = ServerMsg::Size {
                tab,
                cols: captured.cols,
                rows: captured.rows,
                fitted: state.fitted,
            };
            state.push_control(ws::encode_frame(ws::OP_TEXT, size.to_json().as_bytes()));
            state.push_control(ws::encode_frame(
                ws::OP_BINARY,
                &output_frame(FRAME_SNAPSHOT, tab, &captured.bytes),
            ));
            drop(state);
            source.tap().activate(Sink {
                outbox: Arc::clone(self),
                tab,
                alt_screen: captured.alt_screen,
            });
            // It stopped watching before the tap was on.
            let watched = matches!(&self.state().watch, Some((_, w)) if Arc::ptr_eq(w, source));
            if !watched {
                source.tap().deactivate();
            }
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Arc<RemoteTap>);

    impl Capture for Fixed {
        fn capture(&self, then: &mut dyn FnMut(Captured)) {
            then(Captured {
                cols: 80,
                rows: 24,
                alt_screen: false,
                bytes: b"snap".to_vec(),
            });
        }

        fn tap(&self) -> &Arc<RemoteTap> {
            &self.0
        }
    }

    /// Runs the writer's side until nothing is left; returns the frames.
    fn drain(outbox: &Arc<Outbox>) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        loop {
            match outbox.next(Some(Duration::from_millis(400))) {
                Next::Frame(frame) => frames.push(frame),
                Next::Capture(source) => outbox.capture(&source),
                Next::Ping | Next::Close => return frames,
            }
        }
    }

    #[test]
    fn inactive_until_the_snapshot_and_after_leaving() {
        let tap = Arc::new(RemoteTap::default());
        let outbox = Arc::new(Outbox::default());
        outbox.watch(7, Arc::new(Fixed(Arc::clone(&tap))));
        assert!(!tap.active());
        assert_eq!(drain(&outbox).len(), 2);
        assert!(tap.active());
        tap.feed(b"abc", false);
        assert_eq!(drain(&outbox).len(), 1);
        outbox.stop_watching();
        assert!(!tap.active());
    }

    /// A phone that leaves between the snapshot and the start of its tap.
    struct Leaving {
        tap: Arc<RemoteTap>,
        outbox: Arc<Outbox>,
        captured: std::sync::atomic::AtomicBool,
    }

    impl Capture for Leaving {
        fn capture(&self, then: &mut dyn FnMut(Captured)) {
            self.captured.store(true, Ordering::SeqCst);
            Fixed(Arc::clone(&self.tap)).capture(then);
        }

        fn tap(&self) -> &Arc<RemoteTap> {
            if self.captured.swap(false, Ordering::SeqCst) {
                self.outbox.stop_watching();
            }
            &self.tap
        }
    }

    #[test]
    fn leaving_during_the_snapshot_leaves_the_tap_off() {
        let tap = Arc::new(RemoteTap::default());
        let outbox = Arc::new(Outbox::default());
        let source = Leaving {
            tap: Arc::clone(&tap),
            outbox: Arc::clone(&outbox),
            captured: false.into(),
        };
        outbox.watch(1, Arc::new(source));
        drain(&outbox);
        assert!(!tap.active());
    }

    #[test]
    fn a_slow_client_gets_a_new_snapshot_instead() {
        let tap = Arc::new(RemoteTap::default());
        let outbox = Arc::new(Outbox::default());
        outbox.watch(1, Arc::new(Fixed(Arc::clone(&tap))));
        drain(&outbox);
        let chunk = vec![b'x'; 64 * 1024];
        for _ in 0..40 {
            if tap.active() {
                tap.feed(&chunk, false);
            }
        }
        assert!(!tap.active(), "the queue is bounded");
        let frames = drain(&outbox);
        assert_eq!(frames.len(), 2, "size and snapshot only");
        assert!(tap.active());
    }

    #[test]
    fn unread_answers_are_bounded_in_bytes() {
        let outbox = Outbox::default();
        for _ in 0..40 {
            outbox.send_frame(vec![0; 256 * 1024]);
        }
        let mut sent = 0;
        while let Next::Frame(frame) = outbox.next(None) {
            sent += frame.len();
        }
        assert!(sent <= CONTROL_BYTES, "{sent}");
    }

    #[test]
    fn continuous_output_does_not_put_off_the_ping() {
        let outbox = Outbox::default();
        let every = Duration::from_millis(50);
        let started = Instant::now();
        loop {
            assert!(outbox.push_data(vec![b'x']));
            if matches!(outbox.next(Some(every)), Next::Ping) {
                break;
            }
            assert!(started.elapsed() < every * 20, "no ping");
        }
    }

    #[test]
    fn switching_screens_takes_a_new_snapshot() {
        let tap = Arc::new(RemoteTap::default());
        let outbox = Arc::new(Outbox::default());
        outbox.watch(1, Arc::new(Fixed(Arc::clone(&tap))));
        drain(&outbox);
        tap.feed(b"\x1b[?1049h", true);
        assert!(!tap.active());
        assert_eq!(drain(&outbox).len(), 2);
    }
}
