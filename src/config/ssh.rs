//! `profiles[].ssh` and the global `ssh` section of `config.json` (SPEC 36),
//! with the checks shared by the config reader and the Settings form.

#[cfg(test)]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The `ssh` object of a profile: the host it opens with the system's `ssh`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct SshConfig {
    /// Host name, address or `~/.ssh/config` alias.
    #[cfg_attr(test, schemars(length(min = 1)))]
    pub host: String,
    /// User to log in as (`-l`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Port (`-p`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(range(min = 1, max = 65535)))]
    pub port: Option<u16>,
    /// Private key (`-i`); `~` expands to the home directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    /// Directory on the host the shell starts in; `~` is kept as is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_cwd: Option<String>,
    /// Ports forwarded while the tab is connected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<ForwardConfig>,
    /// Keep the password (and the key's passphrase) in the system keyring
    /// and type it when `ssh` asks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember_password: bool,
}

/// Direction of a port forwarding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    /// `-L`: a local port reaches a target as seen from the host.
    #[default]
    Local,
    /// `-R`: a port on the host reaches a target as seen from here.
    Remote,
    /// `-D`: a local SOCKS proxy through the host.
    Dynamic,
}

/// One port forwarding of an SSH profile.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct ForwardConfig {
    pub kind: ForwardKind,
    /// `"8080"` or `"127.0.0.1:8080"`.
    pub listen: String,
    /// `"host:port"`; absent for `dynamic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// The root `ssh` section: settings of every SSH connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct SshGlobal {
    /// Path of the `ssh` program; `null` uses `ssh` from `PATH` (and the
    /// System32 one on Windows).
    pub command: Option<String>,
    /// `false`: do not read `~/.ssh/config`.
    pub read_ssh_config: bool,
}

impl Default for SshGlobal {
    fn default() -> Self {
        Self {
            command: None,
            read_ssh_config: true,
        }
    }
}

/// Whether `text` may be passed to `ssh` as a host or a user name: not
/// empty, no spaces or control characters, and not something `ssh` would
/// read as an option.
pub fn valid_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The port of a `listen` value: `"8080"`, `"127.0.0.1:8080"` or
/// `"[::1]:8080"`.
pub fn listen_port(listen: &str) -> Option<u16> {
    let port = match listen.rsplit_once(':') {
        Some((address, port)) if valid_name(address) => port,
        Some(_) => return None,
        None => listen,
    };
    parse_port(port)
}

/// The port of a `"host:port"` target.
pub fn target_port(target: &str) -> Option<u16> {
    let (host, port) = target.rsplit_once(':')?;
    valid_name(host).then(|| parse_port(port)).flatten()
}

fn parse_port(text: &str) -> Option<u16> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&port| port != 0)
}

impl ForwardConfig {
    /// Why the forwarding cannot be passed to `ssh`; `Ok` if it can.
    pub fn check(&self) -> Result<(), &'static str> {
        if listen_port(&self.listen).is_none() {
            return Err("listen must be a port or address:port");
        }
        match (self.kind, self.target.as_deref()) {
            (ForwardKind::Dynamic, None) => Ok(()),
            (ForwardKind::Dynamic, Some(_)) => Err("a dynamic forwarding has no target"),
            (_, Some(target)) if target_port(target).is_some() => Ok(()),
            _ => Err("target must be host:port"),
        }
    }
}

impl SshConfig {
    /// The first problem, as `(key, message)`; `Ok` if `ssh` can be run.
    pub fn check(&self) -> Result<(), (String, &'static str)> {
        if !valid_name(&self.host) {
            return Err(("host".to_owned(), "a host name is required"));
        }
        if self.user.as_deref().is_some_and(|user| !valid_name(user)) {
            return Err(("user".to_owned(), "not a user name"));
        }
        if self.port == Some(0) {
            return Err(("port".to_owned(), "the port must be 1 to 65535"));
        }
        for (i, forward) in self.forwards.iter().enumerate() {
            forward
                .check()
                .map_err(|message| (format!("forwards[{i}]"), message))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forward(kind: ForwardKind, listen: &str, target: Option<&str>) -> ForwardConfig {
        ForwardConfig {
            kind,
            listen: listen.to_owned(),
            target: target.map(str::to_owned),
        }
    }

    #[test]
    fn forwards() {
        for ok in [
            forward(ForwardKind::Local, "5432", Some("localhost:5432")),
            forward(ForwardKind::Local, "127.0.0.1:8080", Some("web:80")),
            forward(ForwardKind::Remote, "[::1]:9000", Some("[::1]:9000")),
            forward(ForwardKind::Dynamic, "1080", None),
        ] {
            assert_eq!(ok.check(), Ok(()), "{ok:?}");
        }
        for bad in [
            forward(ForwardKind::Local, "0", Some("a:1")),
            forward(ForwardKind::Local, "+80", Some("a:1")),
            forward(ForwardKind::Local, "70000", Some("a:1")),
            forward(ForwardKind::Local, ":80", Some("a:1")),
            forward(ForwardKind::Local, "80", None),
            forward(ForwardKind::Local, "80", Some("web")),
            forward(ForwardKind::Remote, "80", Some(":80")),
            forward(ForwardKind::Dynamic, "1080", Some("a:1")),
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn hosts_that_look_like_options_are_refused() {
        for host in ["", "-oProxyCommand=calc", "a b", "a\nb"] {
            let config = SshConfig {
                host: host.to_owned(),
                ..SshConfig::default()
            };
            assert!(config.check().is_err(), "{host:?}");
        }
    }
}
