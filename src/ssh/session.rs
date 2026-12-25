//! The state of an SSH tab (SPEC 36): what the interface reads, and what the
//! `pty-reader` does with the output until the connection is up.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::SshTarget;
use super::auth::{self, Answer, Auth};
use super::forward::{self, Failure, ForwardState, ForwardStatus};
use super::secret::{self, SecretKind};
use crate::extensions::{ExtensionId, threads};
use crate::ports::PlainLineFilter;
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
    /// `ssh.command`; `None` looks for `ssh`.
    pub program: Option<String>,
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
    /// The forwardings asked for, as the interface knows them.
    pub forwards: Vec<ForwardState>,
}

impl SshSession {
    pub fn new(launch: SshLaunch) -> Self {
        Self {
            forwards: forward::initial(&launch.target),
            profile: launch.profile,
            target: launch.target,
            integrate: launch.integrate,
            restored: false,
            shared: Arc::default(),
        }
    }

    /// `ssh` could not set a forwarding up.
    pub fn forward_failed(&mut self, failure: Failure) {
        use crate::config::ssh::ForwardKind;
        for state in &mut self.forwards {
            if (state.config.kind == ForwardKind::Remote) == failure.remote
                && state.port() == Some(failure.port)
            {
                state.status = ForwardStatus::Failed;
            }
        }
    }

    /// The `port-probe` thread checked a local port.
    pub fn forward_probed(&mut self, port: u16, listening: bool) {
        use crate::config::ssh::ForwardKind;
        for state in &mut self.forwards {
            if state.config.kind != ForwardKind::Remote
                && state.status != ForwardStatus::Failed
                && state.port() == Some(port)
            {
                state.status = if listening {
                    ForwardStatus::Listening
                } else {
                    ForwardStatus::NotListening
                };
            }
        }
    }

    /// Whether a local forwarding waits for its check.
    pub fn checking(&self) -> bool {
        let running = matches!(self.state(), SshState::Connecting | SshState::Open);
        let mut forwards = self.forwards.iter();
        running && forwards.any(|f| f.status == ForwardStatus::Unknown)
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
    /// Bytes read.
    pub bytes: usize,
    /// The text before the cursor, and its absolute line: only filled while
    /// the reader is connecting.
    pub line: Option<(String, u64)>,
    /// An `OSC 133` or `OSC 7`.
    pub mark: bool,
    /// Host of an `OSC 7`.
    pub cwd_host: Option<String>,
}

/// What [`SshReader::after`] has to tell the window.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// The state changed.
    pub state: bool,
    /// The saved secret was asked for twice.
    pub rejected: bool,
    /// Forwardings `ssh` reported as failed.
    pub failures: Vec<Failure>,
}

/// The reader's side of an SSH session.
pub struct SshReader {
    pub shared: Arc<SshShared>,
    pub nonce: String,
    pub writer: SharedWriter,
    pub integrate: bool,
    /// The authentication phase, for a profile that saves its secrets.
    auth: Option<Auth>,
    profile: String,
    /// Looks for `ssh`'s forwarding errors in the first output.
    forwards: Option<Box<(PlainLineFilter, usize)>>,
}

impl SshReader {
    pub fn new(session: &SshSession, nonce: String, writer: SharedWriter) -> Self {
        let auth = session.target.remember_password.then(|| {
            Auth::new(super::expected(
                &session.target,
                dirs::home_dir().as_deref(),
            ))
        });
        Self {
            shared: Arc::clone(&session.shared),
            nonce,
            writer,
            integrate: session.integrate,
            auth,
            profile: session.profile.clone(),
            forwards: (!session.target.forwards.is_empty()).then(Box::default),
        }
    }

    /// Looks for forwarding errors in `bytes`, during the first output of
    /// the connection.
    pub fn scan(&mut self, bytes: &[u8], changes: &mut Changes) {
        let Some(forwards) = &mut self.forwards else {
            return;
        };
        let (filter, read) = &mut **forwards;
        filter.filter(bytes, |line| {
            changes
                .failures
                .extend(forward::failure(&String::from_utf8_lossy(line)));
        });
        *read += bytes.len();
        if *read > auth::MAX_AUTH_BYTES {
            self.forwards = None;
        }
    }

    /// Whether the text before the cursor matters yet.
    pub fn wants_line(&self) -> bool {
        self.auth.as_ref().is_some_and(|auth| !auth.is_over())
            || (!self.integrate && !self.shared.open.load(Ordering::Acquire))
    }

    /// Handles what a read showed.
    pub fn after(&mut self, seen: Seen) -> Changes {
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
            self.writer.write(&line);
        }
        let mut changes = Changes::default();
        // Without integration, a prompt says the host answered.
        let prompt = !self.integrate
            && seen
                .line
                .as_ref()
                .is_some_and(|(line, _)| auth::looks_like_prompt(line));
        let connected = seen.boot || seen.mark || prompt;
        if let Some(auth) = &mut self.auth {
            if connected || self.shared.typed.load(Ordering::Acquire) {
                auth.end();
            } else if let Some((line, at)) = &seen.line {
                match auth.observe(seen.bytes, line, *at) {
                    Some(Answer::Fill(kind)) => self.fill(kind),
                    Some(Answer::Rejected) => changes.rejected = true,
                    None => {}
                }
            }
        }
        changes.state = connected && !self.shared.open.swap(true, Ordering::AcqRel);
        changes
    }

    /// Reads the secret and types it on a thread of its own: a locked
    /// keyring must not stop the output.
    fn fill(&self, kind: SecretKind) {
        let profile = self.profile.clone();
        let writer = Arc::clone(&self.writer);
        let shared = Arc::clone(&self.shared);
        let spawned = threads::spawn(ExtensionId::Ssh, "ssh-keyring", move || match secret::load(
            &profile, kind,
        ) {
            Ok(Some(secret)) if !shared.typed.load(Ordering::Acquire) => {
                let mut bytes = secret.expose().to_vec();
                bytes.push(b'\r');
                writer.write(&bytes);
                secret::SecretBytes::new(bytes).wipe();
            }
            Ok(_) => {}
            Err(err) => log::warn!("ssh: the keyring cannot be read: {err}"),
        });
        if let Err(err) = spawned {
            log::warn!("ssh-keyring thread failed to start: {err}");
        }
    }
}
