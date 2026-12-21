//! SSH profiles (SPEC 36): a host of `config.json` or of `~/.ssh/config`
//! opened with the system's `ssh`.
//!
//! Nothing here exists until a list of hosts opens or an SSH tab starts: a
//! local profile and a local session each carry one null pointer.

// Removed once every step of SPEC 36 is wired.
#![allow(dead_code)]

pub mod auth;
pub mod bootstrap;
pub mod command;
pub mod config_file;
pub mod forward;
#[cfg(test)]
mod live_tests;
pub mod secret;
pub mod session;
pub mod test;

use std::path::{Path, PathBuf};

use crate::config::ssh::{ForwardConfig, SshConfig, SshGlobal};
use crate::event::UserEvent;
use crate::shell::SessionNotifier;

/// Start of the name of a profile imported from `~/.ssh/config`.
pub const IMPORTED_PREFIX: &str = "SSH: ";

/// Shown where an SSH profile cannot run.
pub const NO_PROGRAM: &str = "OpenSSH client not found";
/// The guide the «no ssh» notices link to.
pub const GUIDE_URL: &str = "https://github.com/iangelmanuel/xlr8/blob/main/docs/ssh.md";

/// Runs [`config_file::scan`] on the `ssh-config` thread, which answers with
/// [`UserEvent::SshConfigLoaded`] and ends.
pub fn spawn_scan<N: SessionNotifier>(global: SshGlobal, home: Option<PathBuf>, notifier: N) {
    let spawned = std::thread::Builder::new()
        .name("ssh-config".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let scan = config_file::scan(&global, home.as_deref());
            log::debug!(
                "ssh-config: {} hosts, ssh {:?}, in {:?}",
                scan.hosts.len(),
                scan.program,
                started.elapsed()
            );
            notifier.notify(UserEvent::SshConfigLoaded(scan));
        });
    if let Err(err) = spawned {
        log::warn!("ssh-config thread failed to start: {err}");
    }
}

/// What a password question of this connection must name. Reads
/// `~/.ssh/config` for an alias's `HostName`: not for the UI thread.
pub fn expected(target: &SshTarget, home: Option<&Path>) -> auth::Expected {
    let mut hosts = vec![target.host.clone()];
    let alias = home.and_then(|home| {
        config_file::read_hosts(home)
            .into_iter()
            .find(|host| host.alias == target.host)
    });
    let mut user = target.user.clone();
    if let Some(alias) = alias {
        hosts.extend(alias.host_name);
        user = user.filter(|_| !target.imported).or(alias.user);
    }
    auth::Expected { hosts, user }
}

/// What an SSH profile connects to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SshTarget {
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<PathBuf>,
    pub remote_cwd: Option<String>,
    pub forwards: Vec<ForwardConfig>,
    pub remember_password: bool,
    /// From `~/.ssh/config`: read-only, launched as `ssh -t <alias>`.
    pub imported: bool,
}

impl SshTarget {
    pub fn from_config(config: &SshConfig, home: Option<&Path>) -> Self {
        Self {
            host: config.host.clone(),
            user: config.user.clone(),
            port: config.port,
            identity_file: config
                .identity_file
                .as_deref()
                .map(|path| crate::shell::profiles::expand_home(path, home)),
            remote_cwd: config.remote_cwd.clone(),
            forwards: config.forwards.clone(),
            remember_password: config.remember_password,
            imported: false,
        }
    }

    /// A host of `~/.ssh/config`: `user`, `port` are only shown.
    pub fn imported(host: &config_file::SshHost) -> Self {
        Self {
            host: host.alias.clone(),
            user: host.user.clone(),
            port: host.port,
            imported: true,
            ..Self::default()
        }
    }

    /// `user@host`, or just the host: the tab's first title.
    pub fn address(&self) -> String {
        match &self.user {
            Some(user) if !self.imported => format!("{user}@{}", self.host),
            _ => self.host.clone(),
        }
    }
}
