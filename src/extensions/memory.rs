//! Gives the memory that an extension freed back to the system (SPEC 42).
//! The allocator keeps it otherwise, a little more each time the extension
//! is turned on and off.

use std::time::{Duration, Instant};

use super::{ExtensionId, threads};

const POLL: Duration = Duration::from_millis(250);
/// Its windows close and the next frames are drawn: that frees memory too.
const QUIET: Duration = Duration::from_secs(1);
/// What a thread of an extension may take to end; its memory stays with it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Once the threads of `id` end and the app settles. It walks the whole heap,
/// so it has a thread of its own.
pub fn give_back_after(id: ExtensionId) {
    let spawned = threads::spawn_plain("extension-memory", move || {
        let start = Instant::now();
        loop {
            std::thread::sleep(POLL);
            if threads::live(id) == 0 || start.elapsed() >= PATIENCE {
                break;
            }
        }
        std::thread::sleep(QUIET);
        let start = Instant::now();
        give_back();
        log::debug!("extensions: memory given back in {:?}", start.elapsed());
    });
    if let Err(err) = spawned {
        log::warn!("extensions: cannot give the memory back: {err}");
    }
}

#[cfg(windows)]
fn give_back() {
    use windows_sys::Win32::System::Memory::{
        GetProcessHeap, HeapCompact, HeapOptimizeResources, HeapSetInformation,
    };

    // HEAP_OPTIMIZE_RESOURCES_INFORMATION: version 1, no flags. It empties
    // the caches of the heaps, which HeapCompact leaves alone.
    let info = [1u32, 0];
    // SAFETY: `info` has the size and layout that this class expects, and
    // both calls take the lock of the heap.
    unsafe {
        HeapSetInformation(
            0,
            HeapOptimizeResources,
            info.as_ptr().cast(),
            std::mem::size_of_val(&info),
        );
        HeapCompact(GetProcessHeap(), 0);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back() {
    // SAFETY: no arguments to get wrong, and safe from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Elsewhere (macOS, musl) it is left to the allocator.
#[cfg(not(any(windows, all(target_os = "linux", target_env = "gnu"))))]
fn give_back() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_in_use_survives() {
        let kept: Vec<Vec<u8>> = (0..200u8).map(|i| vec![i; 5_000]).collect();
        drop((0..200).map(|_| vec![1u8; 9_000]).collect::<Vec<_>>());
        give_back();
        for (i, block) in kept.iter().enumerate() {
            assert!(block.iter().all(|&b| usize::from(b) == i));
        }
    }
}
