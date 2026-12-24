//! What is written to a terminal's PTY: keys, pastes and the terminal's own
//! answers, from several threads.
//!
//! A program that does not read its input fills the PTY, and then a write
//! waits for it. Only one thread at a time writes, and what the others send
//! meanwhile is left for it: a paste that waits stops neither the keys on
//! the UI thread nor the reader, which answers with the `Term` lock held.

use std::io::Write;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// Most bytes left for the thread that writes, when the program never reads.
const MAX_QUEUED: usize = 1024 * 1024;

#[derive(Default)]
struct Queue {
    bytes: Vec<u8>,
    /// A thread is writing: it takes `bytes` when it ends.
    busy: bool,
}

pub struct PtyWriter {
    queue: Mutex<Queue>,
    /// Nobody writes any more.
    idle: Condvar,
    out: Mutex<Box<dyn Write + Send>>,
}

impl PtyWriter {
    pub fn new(out: Box<dyn Write + Send>) -> Self {
        Self {
            queue: Mutex::default(),
            idle: Condvar::new(),
            out: Mutex::new(out),
        }
    }

    /// From now on writes go to `out`, a new connection (SPEC 36).
    pub fn replace(&self, out: Box<dyn Write + Send>) {
        lock(&self.queue).bytes.clear();
        *lock(&self.out) = out;
    }

    /// Writes `bytes`, or leaves them for the thread that is writing.
    pub fn write(&self, bytes: &[u8]) {
        let mut queue = lock(&self.queue);
        if queue.bytes.len() + bytes.len() > MAX_QUEUED && queue.busy {
            log::warn!("the program does not read its input: dropped");
            return;
        }
        queue.bytes.extend_from_slice(bytes);
        self.drain(queue);
    }

    /// [`Self::write`] for a piece of something long, on its own thread: it
    /// waits for its turn, so no other thread ends up writing it.
    pub fn write_in_turn(&self, bytes: &[u8]) {
        let mut queue = lock(&self.queue);
        while queue.busy {
            queue = self
                .idle
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
        queue.bytes.extend_from_slice(bytes);
        self.drain(queue);
    }

    fn drain<'a>(&'a self, mut queue: MutexGuard<'a, Queue>) {
        if queue.busy {
            return;
        }
        queue.busy = true;
        while !queue.bytes.is_empty() {
            let bytes = std::mem::take(&mut queue.bytes);
            drop(queue);
            {
                let mut out = lock(&self.out);
                if let Err(err) = out.write_all(&bytes).and_then(|()| out.flush()) {
                    log::warn!("PTY write failed: {err}");
                }
            }
            queue = lock(&self.queue);
        }
        queue.busy = false;
        self.idle.notify_one();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::*;

    /// A PTY whose program reads one write each time it is told to.
    struct Slow {
        started: mpsc::Sender<()>,
        read: mpsc::Receiver<()>,
        seen: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Slow {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let _ = self.started.send(());
            let _ = self.read.recv();
            lock(&self.seen).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_paste_that_waits_does_not_stop_the_keys() {
        let (started, starts) = mpsc::channel();
        let (reads, read) = mpsc::channel();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::new(PtyWriter::new(Box::new(Slow {
            started,
            read,
            seen: Arc::clone(&seen),
        })));
        let paste = Arc::clone(&writer);
        let paste = std::thread::spawn(move || {
            paste.write_in_turn(b"one ");
            paste.write_in_turn(b"two ");
        });
        starts
            .recv_timeout(Duration::from_secs(10))
            .expect("the paste writes");

        // The program reads nothing, and the keys return at once.
        let keys = Arc::clone(&writer);
        let (done, ended) = mpsc::channel();
        std::thread::spawn(move || {
            keys.write(b"^C ");
            let _ = done.send(());
        });
        ended
            .recv_timeout(Duration::from_secs(10))
            .expect("the keys do not wait");

        for _ in 0..3 {
            reads.send(()).expect("read");
        }
        paste.join().expect("paste");
        // Between two pieces of the paste, not after all of it.
        assert_eq!(*lock(&seen), b"one ^C two ");
    }

    #[test]
    fn a_new_connection_takes_the_writes() {
        let writer = PtyWriter::new(Box::new(std::io::sink()));
        writer.write(b"lost");
        let (started, _starts) = mpsc::channel();
        let (reads, read) = mpsc::channel();
        let seen = Arc::new(Mutex::new(Vec::new()));
        writer.replace(Box::new(Slow {
            started,
            read,
            seen: Arc::clone(&seen),
        }));
        reads.send(()).expect("read");
        writer.write(b"kept");
        assert_eq!(*lock(&seen), b"kept");
    }
}
