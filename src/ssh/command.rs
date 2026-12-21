//! The arguments of the system's `ssh` for an [`SshTarget`] (SPEC 36).

use std::path::Path;

use super::SshTarget;
use crate::config::ssh::ForwardKind;

/// `ssh -t …`: the options of `target`, its host and `remote`, the command
/// to run there (none: the login shell). An imported host only gets `-t`
/// and its alias, so `~/.ssh/config` applies as written.
pub fn args(target: &SshTarget, remote: Option<&str>) -> Vec<String> {
    let mut args = vec!["-t".to_owned()];
    if !target.imported {
        args.extend(options(target));
    }
    args.push(target.host.clone());
    if let Some(remote) = remote {
        args.push(remote.to_owned());
    }
    args
}

/// Leaves `$d` (empty: nothing to do) as the current directory. `~` and
/// `~/…` are relative to the remote home.
pub(super) const ENTER_DIR: &str = concat!(
    "if [ -n \"$d\" ]; then ",
    "case $d in \"~\") d=$HOME;; \"~/\"*) d=$HOME/${d#??};; esac; ",
    "cd \"$d\" 2>/dev/null || { printf \"xlr8: cannot cd to %s\\n\" \"$d\"; cd; }; ",
    "fi",
);

/// `$d` set to `dir`, byte by byte through `printf`, so any path survives
/// the quoting. Empty without one.
pub(super) fn set_dir(dir: Option<&str>) -> String {
    let Some(dir) = dir.filter(|dir| !dir.is_empty()) else {
        return "d=".to_owned();
    };
    let mut octal = String::with_capacity(dir.len() * 4);
    for byte in dir.bytes() {
        octal.push('\\');
        octal.push_str(&format!("{byte:03o}"));
    }
    format!("d=$(printf \"{octal}\")")
}

/// `body` run by the host's `/bin/sh`, whatever its login shell is.
pub(super) fn wrap(body: &str) -> String {
    format!("exec /bin/sh -c '{body}'")
}

/// The command with integration off: only the `cd`, when there is a
/// directory; else none, and `ssh` opens the login shell by itself.
pub fn classic_command(dir: Option<&str>) -> Option<String> {
    let dir = dir.filter(|dir| !dir.is_empty())?;
    Some(wrap(&format!(
        "{}; {ENTER_DIR}; exec \"${{SHELL:-/bin/sh}}\" -l",
        set_dir(Some(dir))
    )))
}

/// The connection options of a `config.json` profile: port, user, key and
/// forwardings.
pub fn options(target: &SshTarget) -> Vec<String> {
    let mut args = Vec::new();
    let mut push = |flag: &str, value: String| {
        args.push(flag.to_owned());
        args.push(value);
    };
    if let Some(port) = target.port {
        push("-p", port.to_string());
    }
    if let Some(user) = &target.user {
        push("-l", user.clone());
    }
    if let Some(key) = &target.identity_file {
        push("-i", path_text(key));
        push("-o", "IdentitiesOnly=yes".to_owned());
    }
    for forward in &target.forwards {
        let listen = forward.listen.clone();
        match (forward.kind, &forward.target) {
            (ForwardKind::Local, Some(to)) => push("-L", format!("{listen}:{to}")),
            (ForwardKind::Remote, Some(to)) => push("-R", format!("{listen}:{to}")),
            (ForwardKind::Dynamic, _) => push("-D", listen),
            _ => {}
        }
    }
    args
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::config::ssh::ForwardConfig;

    fn forward(kind: ForwardKind, listen: &str, target: Option<&str>) -> ForwardConfig {
        ForwardConfig {
            kind,
            listen: listen.to_owned(),
            target: target.map(str::to_owned),
        }
    }

    #[test]
    fn every_option() {
        let target = SshTarget {
            host: "api.example.com".to_owned(),
            user: Some("deploy".to_owned()),
            port: Some(2222),
            identity_file: Some(PathBuf::from("/home/me/my keys/id")),
            forwards: vec![
                forward(ForwardKind::Local, "5432", Some("localhost:5432")),
                forward(ForwardKind::Remote, "9000", Some("127.0.0.1:9000")),
                forward(ForwardKind::Dynamic, "1080", None),
            ],
            ..SshTarget::default()
        };
        assert_eq!(
            args(&target, Some("cmd")),
            [
                "-t",
                "-p",
                "2222",
                "-l",
                "deploy",
                "-i",
                "/home/me/my keys/id",
                "-o",
                "IdentitiesOnly=yes",
                "-L",
                "5432:localhost:5432",
                "-R",
                "9000:127.0.0.1:9000",
                "-D",
                "1080",
                "api.example.com",
                "cmd",
            ]
        );
    }

    #[test]
    fn classic_start_directory_survives_quoting() {
        assert_eq!(classic_command(None), None);
        assert_eq!(classic_command(Some("")), None);
        let command = classic_command(Some("/srv/my app's \"x\"!")).expect("command");
        let body = command
            .strip_prefix("exec /bin/sh -c '")
            .and_then(|rest| rest.strip_suffix('\''))
            .expect("wrapped");
        assert!(!body.contains(['\'', '!', '\n']), "{body}");
        assert!(body.contains("d=$(printf \"\\057\\163"), "{body}");
    }

    #[test]
    fn imported_hosts_leave_options_to_ssh_config() {
        let target = SshTarget {
            host: "box".to_owned(),
            user: Some("shown only".to_owned()),
            port: Some(22),
            imported: true,
            ..SshTarget::default()
        };
        assert_eq!(args(&target, None), ["-t", "box"]);
    }
}
