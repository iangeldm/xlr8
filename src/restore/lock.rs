//! `data_dir/session.lock` (SPEC 14): only one xlr8 instance owns the saved
//! session. The first one to take the lock restores and saves it; the others
//! start clean and never read nor write it.
//!
//! The lock is an open file: Windows opens it with `share_mode(0)` (no other
//! handle can open it), Unix takes `flock(LOCK_EX | LOCK_NB)`. Either way the
//! OS releases it when the process exits, even if it crashes. `File::try_lock`
//! would do both.

use std::fs::File;
use std::io;
use std::path::Path;

/// Held for the life of the process; dropping it releases the lock.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

/// Takes the lock at `path`, creating the file (and its folder) if needed.
/// `Err` with [`io::ErrorKind::WouldBlock`] when another instance holds it;
/// any other error (read-only folder, a network file system without
/// `flock`…) also means "not the owner", so it fails safe.
pub fn acquire(path: &Path) -> io::Result<InstanceLock> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    open_locked(path).map(|file| InstanceLock { _file: file })
}

#[cfg(windows)]
fn open_locked(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    /// `ERROR_SHARING_VIOLATION`: another handle has the file open.
    const SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(path)
        .map_err(|err| {
            if err.raw_os_error() == Some(SHARING_VIOLATION) {
                io::Error::new(io::ErrorKind::WouldBlock, err)
            } else {
                err
            }
        })
}

#[cfg(unix)]
fn open_locked(path: &Path) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    // SAFETY: `file` owns a valid descriptor for the duration of the call.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Ok(file)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(windows, unix)))]
fn open_locked(path: &Path) -> io::Result<File> {
    // No portable lock: this instance owns the session.
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::temp_dir;

    #[test]
    fn second_lock_fails_until_the_first_is_dropped() {
        let dir = temp_dir("session-lock");
        // The folder does not exist yet: `acquire` creates it.
        let path = dir.join("data").join("session.lock");

        let first = acquire(&path).expect("first lock");
        let second = acquire(&path).expect_err("second lock while the first is held");
        assert_eq!(second.kind(), io::ErrorKind::WouldBlock, "{second}");

        drop(first);
        let third = acquire(&path).expect("lock again after the first is released");
        drop(third);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
