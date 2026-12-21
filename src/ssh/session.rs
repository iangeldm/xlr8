//! The state of an SSH tab (SPEC 36): what the interface reads, and what the
//! `pty-reader` does with the output until the connection is up.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::SshTarget;
use crate::session::SharedWriter;

/// Where the connection stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshState {
    /// `ssh` runs; the host has not answered the bootstrap (or, without
    /// integration, shown a prompt).
    Connecting,
    Open,
    /// `ssh` ended without its own error before the bootstrap ran.
    BootFailed,
    Closed {
        code: i32,
    },
    /// A restored tab: nothing was launched.
    Restored,
}

/// A cwd on the host, from `OSC 7`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCwd {
    pub host: String,
    pub path: String,
}

/// What a session needs to know to launch an SSH tab.
#[derive(Debug, Clone)]
pub struct SshLaunch {
    /// Name of the profile: the keyring's account and the saved session's.
    pub profile: String,
    pub target: SshTarget,
    /// The command carries the bootstrap.
    pub integrate: bool,
}

/// Exit code not known yet.
const RUNNING: i64 = i64::MIN;

/// What the session, its reader and its waiter share.
#[derive(Debug)]
pub struct SshShared {
    /// The user sent input: the authentication phase is over.
    pub typed: AtomicBool,
    /// The bootstrap asked for the nonce.
    booted: AtomicBool,
    /// Connected.
    open: AtomicBool,
    exit_code: AtomicI64,
    /// Host of the last `OSC 7`.
    cwd_host: Mutex<String>,
}

impl Default for SshShared {
    fn default() -> Self {
        Self {
            typed: AtomicBool::new(false),
            booted: AtomicBool::new(false),
            open: AtomicBool::new(false),
            exit_code: AtomicI64::new(RUNNING),
            cwd_host: Mutex::new(String::new()),
        }
    }
}

impl SshShared {
    /// Called by the waiter before it reports the exit.
    pub fn exited(&self, code: u32) {
        self.exit_code.store(i64::from(code), Ordering::Release);
    }

    pub fn cwd_host(&self) -> String {
        self.cwd_host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Only in SSH sessions: `TermSession.ssh`.
#[derive(Debug)]
pub struct SshSession {
    pub profile: String,
    pub target: SshTarget,
    pub integrate: bool,
    /// Restored from the saved session and not reconnected yet.
    pub restored: bool,
    pub shared: Arc<SshShared>,
}

impl SshSession {
    pub fn new(launch: SshLaunch) -> Self {
        Self {
            profile: launch.profile,
            target: launch.target,
            integrate: launch.integrate,
            restored: false,
            shared: Arc::default(),
        }
    }

    pub fn state(&self) -> SshState {
        if self.restored {
            return SshState::Restored;
        }
        let code = self.shared.exit_code.load(Ordering::Acquire);
        if code != RUNNING {
            // `ssh` itself fails with 255: anything else before the marker
            // means the host could not run the bootstrap.
            if self.integrate && !self.shared.booted.load(Ordering::Acquire) && code != 255 {
                return SshState::BootFailed;
            }
            return SshState::Closed {
                code: i32::try_from(code).unwrap_or(-1),
            };
        }
        if self.shared.open.load(Ordering::Acquire) {
            SshState::Open
        } else {
            SshState::Connecting
        }
    }
}

/// What the output of one read showed.
#[derive(Debug, Default)]
pub struct Seen {
    /// The bootstrap's marker.
    pub boot: bool,
    /// An `OSC 133` or `OSC 7`.
    pub mark: bool,
    /// Host of an `OSC 7`.
    pub cwd_host: Option<String>,
}

/// The reader's side of an SSH session.
pub struct SshReader {
    pub shared: Arc<SshShared>,
    pub nonce: String,
    pub writer: SharedWriter,
}

impl SshReader {
    /// Handles what a read showed. `true`: the state changed.
    pub fn after(&mut self, seen: Seen) -> bool {
        if let Some(host) = seen.cwd_host {
            *self
                .shared
                .cwd_host
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = host;
        }
        if seen.boot && !self.shared.booted.swap(true, Ordering::AcqRel) {
            // The bootstrap reads this line with the echo off.
            let mut line = self.nonce.clone().into_bytes();
            line.push(b'\r');
            let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
            if let Err(err) = writer.write_all(&line).and_then(|()| writer.flush()) {
                log::warn!("ssh: the nonce was not sent: {err}");
            }
        }
        (seen.boot || seen.mark) && !self.shared.open.swap(true, Ordering::AcqRel)
    }
}
