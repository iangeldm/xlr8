//! `api-io` (SPEC 28): loading, saving, history and imports, off the UI
//! thread. The thread starts with the first job and ends after 5 s without
//! one, so an idle client has no threads.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::extensions::{ExtensionId, threads};

const API_IO: &str = "api-io";
/// How long `api-io` waits for more work.
pub const IDLE: Duration = Duration::from_secs(5);

type Job = Box<dyn FnOnce() + Send>;

/// Handle of the (possibly not running) `api-io` thread.
#[derive(Clone)]
pub struct IoHandle {
    name: &'static str,
    slot: Arc<Mutex<Option<Sender<Job>>>>,
    idle: Duration,
}

impl std::fmt::Debug for IoHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IoHandle")
            .field("running", &self.running())
            .finish()
    }
}

impl Default for IoHandle {
    fn default() -> Self {
        Self::new(IDLE)
    }
}

impl IoHandle {
    pub fn new(idle: Duration) -> Self {
        Self::named(API_IO, idle)
    }

    /// The same kind of worker under another thread name (SPEC 32).
    pub fn named(name: &'static str, idle: Duration) -> Self {
        Self {
            name,
            slot: Arc::default(),
            idle,
        }
    }

    pub fn running(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Ends the thread after what is queued, without waiting for `idle`.
    pub fn finish(&self) {
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Queues `job`, starting the thread if needed. Jobs run in order.
    pub fn submit(&self, job: impl FnOnce() + Send + 'static) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let mut job: Job = Box::new(job);
        if let Some(tx) = slot.as_ref() {
            match tx.send(job) {
                Ok(()) => return,
                // The thread died (a job panicked): start another.
                Err(back) => job = back.0,
            }
        }
        let (tx, rx) = channel();
        let shared = Arc::clone(&self.slot);
        let idle = self.idle;
        if tx.send(job).is_err() {
            return;
        }
        let name = self.name;
        let work = move || run(&rx, &shared, idle);
        // The project's own workers share the type, not the extension.
        let spawned = if name == API_IO {
            threads::spawn(ExtensionId::Api, name, work)
        } else {
            thread::Builder::new().name(name.to_owned()).spawn(work)
        };
        match spawned {
            Ok(_) => *slot = Some(tx),
            Err(err) => log::warn!("cannot start {name}: {err}"),
        }
    }
}

fn run(rx: &Receiver<Job>, slot: &Mutex<Option<Sender<Job>>>, idle: Duration) {
    loop {
        match rx.recv_timeout(idle) {
            Ok(job) => job(),
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
                // A job queued between the timeout and the lock still runs.
                match rx.try_recv() {
                    Ok(job) => {
                        drop(slot);
                        job();
                    }
                    // Told to finish: the slot may be of another thread.
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => {
                        *slot = None;
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finishing_runs_what_is_queued_and_does_not_wait() {
        let io = IoHandle::new(Duration::from_secs(60));
        let (tx, rx) = channel();
        for n in 0..3 {
            let tx = tx.clone();
            io.submit(move || {
                thread::sleep(Duration::from_millis(10));
                let _ = tx.send(n);
            });
        }
        drop(tx);
        io.finish();
        assert!(!io.running());
        assert_eq!(rx.iter().collect::<Vec<_>>(), [0, 1, 2]);
        let limit = std::time::Instant::now() + Duration::from_secs(5);
        while threads::live(ExtensionId::Api) > 0 {
            assert!(std::time::Instant::now() < limit, "the thread stays");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn jobs_run_in_order_and_the_thread_ends_when_idle() {
        let io = IoHandle::new(Duration::from_millis(30));
        assert!(!io.running());
        let (tx, rx) = channel();
        for n in 0..3 {
            let tx = tx.clone();
            io.submit(move || {
                let name = thread::current().name().map(str::to_owned);
                let _ = tx.send((n, name));
            });
        }
        for n in 0..3 {
            let got = rx.recv_timeout(Duration::from_secs(5)).expect("job");
            assert_eq!(got, (n, Some("api-io".to_owned())));
        }
        for _ in 0..200 {
            if !io.running() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!io.running(), "ends when idle");
        io.submit(move || {
            let _ = tx.send((9, None));
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).map(|g| g.0), Ok(9));
    }
}
