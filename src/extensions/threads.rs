//! The threads of each extension (SPEC 42): every one is started here, so
//! the app can tell what an extension is using and that nothing of it is left
//! once it is off.

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{Builder, JoinHandle};

use super::ExtensionId;

/// What is alive now.
#[derive(Default)]
struct Counters {
    /// One per extension, and the last one for the shared threads.
    threads: [AtomicUsize; ExtensionId::COUNT + 1],
    processes: Mutex<Vec<(ExtensionId, u32)>>,
}

impl Counters {
    fn processes(&self) -> MutexGuard<'_, Vec<(ExtensionId, u32)>> {
        self.processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

const SHARED: usize = ExtensionId::COUNT;

#[cfg(not(test))]
fn counters() -> Arc<Counters> {
    static LIVE: std::sync::OnceLock<Arc<Counters>> = std::sync::OnceLock::new();
    Arc::clone(LIVE.get_or_init(Arc::default))
}

// Tests run side by side in one process: each one counts the threads that
// it, and the threads it started, started.
#[cfg(test)]
thread_local! {
    static LIVE: std::cell::RefCell<Arc<Counters>> = std::cell::RefCell::default();
}

#[cfg(test)]
fn counters() -> Arc<Counters> {
    LIVE.with_borrow(Arc::clone)
}

/// Counts a thread while it lives.
struct Alive {
    counters: Arc<Counters>,
    slot: usize,
}

impl Alive {
    fn new(slot: usize) -> Self {
        let counters = counters();
        counters.threads[slot].fetch_add(1, Ordering::SeqCst);
        Self { counters, slot }
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        self.counters.threads[self.slot].fetch_sub(1, Ordering::SeqCst);
    }
}

fn spawn_in<T: Send + 'static>(
    slot: usize,
    name: String,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    let alive = Alive::new(slot);
    Builder::new().name(name).spawn(move || {
        #[cfg(test)]
        LIVE.set(Arc::clone(&alive.counters));
        // Dropped after `work` and everything it owned.
        let _alive = alive;
        work()
    })
}

/// Starts a thread of `id`, counted until it ends.
pub fn spawn<T: Send + 'static>(
    id: ExtensionId,
    name: impl Into<String>,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    spawn_in(id as usize, name.into(), work)
}

/// Starts a thread that several extensions use (`port-probe`).
pub fn spawn_shared<T: Send + 'static>(
    name: impl Into<String>,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    spawn_in(SHARED, name.into(), work)
}

/// Starts a thread of no extension. Those that it starts for one are counted
/// with the ones of its own thread.
pub fn spawn_plain<T: Send + 'static>(
    name: impl Into<String>,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    #[cfg(test)]
    let counters = counters();
    Builder::new().name(name.into()).spawn(move || {
        #[cfg(test)]
        LIVE.set(counters);
        work()
    })
}

/// Threads of `id` alive now.
pub fn live(id: ExtensionId) -> usize {
    counters().threads[id as usize].load(Ordering::SeqCst)
}

/// Shared threads alive now.
pub fn live_shared() -> usize {
    counters().threads[SHARED].load(Ordering::SeqCst)
}

/// A process of an extension, known while this lives.
pub struct Held {
    counters: Arc<Counters>,
    process: (ExtensionId, u32),
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut processes = self.counters.processes();
        if let Some(at) = processes.iter().position(|p| *p == self.process) {
            processes.swap_remove(at);
        }
    }
}

/// Says that `pid` works for `id`, with every process it starts.
pub fn hold_process(id: ExtensionId, pid: u32) -> Held {
    let counters = counters();
    counters.processes().push((id, pid));
    Held {
        counters,
        process: (id, pid),
    }
}

/// The processes that the extensions started and did not see end.
pub fn processes() -> Vec<(ExtensionId, u32)> {
    counters().processes().clone()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn extensions_count_their_own_threads() {
        let (hold, held) = channel::<()>();
        let (inner_tx, inner_rx) = channel();
        let outer = spawn(ExtensionId::Api, "api-test", move || {
            // A thread started by a thread counts in the same place.
            let inner = spawn(ExtensionId::Api, "api-test-inner", move || held.recv());
            let _ = inner_tx.send(inner.expect("inner"));
        })
        .expect("outer");
        let inner = inner_rx.recv().expect("inner");
        outer.join().expect("join");
        assert_eq!(live(ExtensionId::Api), 1);
        assert_eq!(live(ExtensionId::Ssh), 0);
        assert_eq!(live_shared(), 0);
        drop(hold);
        let _ = inner.join().expect("join");
        assert_eq!(live(ExtensionId::Api), 0);

        let shared = spawn_shared("shared-test", live_shared).expect("shared");
        assert_eq!(shared.join().expect("join"), 1);
        assert_eq!(live_shared(), 0);
    }
}
