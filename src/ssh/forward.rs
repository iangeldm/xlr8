//! The state of a connection's port forwardings (SPEC 36): requested with
//! the command line, checked only when the popover opens, and failed when
//! `ssh` says so.

use super::SshTarget;
use crate::config::ssh::{ForwardConfig, ForwardKind, listen_port};

/// What is known about one forwarding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardStatus {
    /// A local port not checked yet.
    Unknown,
    Listening,
    NotListening,
    /// A remote forwarding: only the host knows.
    Requested,
    Failed,
}

impl ForwardStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Checking…",
            Self::Listening => "Listening",
            Self::NotListening => "Not listening",
            Self::Requested => "Requested",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardState {
    pub config: ForwardConfig,
    pub status: ForwardStatus,
}

pub fn initial(target: &SshTarget) -> Vec<ForwardState> {
    target
        .forwards
        .iter()
        .map(|config| ForwardState {
            status: match config.kind {
                ForwardKind::Remote => ForwardStatus::Requested,
                _ => ForwardStatus::Unknown,
            },
            config: config.clone(),
        })
        .collect()
}

impl ForwardState {
    pub fn port(&self) -> Option<u16> {
        listen_port(&self.config.listen)
    }

    /// `L 5432 → localhost:5432`.
    pub fn label(&self) -> String {
        let listen = &self.config.listen;
        match (self.config.kind, &self.config.target) {
            (ForwardKind::Local, Some(to)) => format!("Local {listen} → {to}"),
            (ForwardKind::Remote, Some(to)) => format!("Remote {listen} → {to}"),
            _ => format!("Dynamic {listen} (SOCKS)"),
        }
    }

    /// What «Copy address» puts on the clipboard: where to connect.
    pub fn address(&self) -> String {
        match (self.config.listen.contains(':'), self.config.kind) {
            (true, _) => self.config.listen.clone(),
            (false, ForwardKind::Remote) => format!("localhost:{}", self.config.listen),
            (false, _) => format!("127.0.0.1:{}", self.config.listen),
        }
    }

    /// The page «Open in Browser» opens: local forwardings only.
    pub fn url(&self) -> Option<String> {
        if self.config.kind != ForwardKind::Local {
            return None;
        }
        Some(format!("http://127.0.0.1:{}", self.port()?))
    }
}

/// A forwarding `ssh` could not set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    /// A `-R` one; else `-L` or `-D`.
    pub remote: bool,
    pub port: u16,
}

/// The failure a line of `ssh`'s output reports:
/// `… remote port forwarding failed for listen port N`,
/// `bind [<address>]:N: Address already in use` or
/// `… cannot listen to port: N`.
pub fn failure(line: &str) -> Option<Failure> {
    let line = line.trim_end();
    let number = |text: &str| text.trim().parse::<u16>().ok();
    if let Some((_, port)) = line.split_once("remote port forwarding failed for listen port ") {
        return Some(Failure {
            remote: true,
            port: number(port)?,
        });
    }
    if let Some((_, port)) = line.split_once("cannot listen to port: ") {
        return Some(Failure {
            remote: false,
            port: number(port)?,
        });
    }
    let bind = line.strip_suffix(": Address already in use")?;
    let bind = &bind[bind.find("bind ")? + 5..];
    let (_, port) = bind.rsplit_once(':')?;
    Some(Failure {
        remote: false,
        port: number(port)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_of_ssh() {
        let local = Some(Failure {
            remote: false,
            port: 5432,
        });
        assert_eq!(
            failure("bind [127.0.0.1]:5432: Address already in use\r"),
            local
        );
        assert_eq!(
            failure("channel_setup_fwd_listener_tcpip: cannot listen to port: 5432"),
            local
        );
        assert_eq!(
            failure("Warning: remote port forwarding failed for listen port 9000"),
            Some(Failure {
                remote: true,
                port: 9000
            })
        );
        assert_eq!(failure("server: Address already in use"), None);
        assert_eq!(failure("hello"), None);
    }

    #[test]
    fn addresses_and_pages() {
        let forward = |kind, listen: &str| ForwardState {
            config: ForwardConfig {
                kind,
                listen: listen.to_owned(),
                target: Some("web:80".to_owned()),
            },
            status: ForwardStatus::Unknown,
        };
        let local = forward(ForwardKind::Local, "8080");
        assert_eq!(local.address(), "127.0.0.1:8080");
        assert_eq!(local.url().as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(local.label(), "Local 8080 → web:80");
        assert_eq!(forward(ForwardKind::Remote, "9000").url(), None);
    }
}
