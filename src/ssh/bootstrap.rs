//! The remote command of an SSH tab (SPEC 36): a POSIX `sh` bootstrap that
//! unpacks the shell integration into a temporary directory, asks for the
//! nonce over the terminal and starts the login shell with it.
//!
//! The command is one line without `'`, `!` or `\\`, so `sh`, `bash`, `zsh`,
//! `fish`, `tcsh` and `nu` all read `exec /bin/sh -c '…'` the same way.

/// The scripts, without their comments, gzipped and in base64 (`build.rs`).
mod scripts {
    include!(concat!(env!("OUT_DIR"), "/ssh_scripts.rs"));
}

use super::command::{ENTER_DIR, set_dir, wrap};

/// The marker the bootstrap prints when it waits for the nonce, as the
/// payload of `OSC 633`.
pub const BOOT_PAYLOAD: &[u8] = b"P;xlr8-boot";

/// Longest remote command: far below the 32,767 characters of a Windows
/// command line.
#[cfg(test)]
pub const MAX_COMMAND_BYTES: usize = 12_000;

/// The command with integration: `blocks` asks the scripts for the minimal
/// prompt of the blocks view; `dir` is the start directory.
pub fn command(dir: Option<&str>, blocks: bool) -> String {
    let blocks = if blocks { "1" } else { "0" };
    let zsh = scripts::ZSH
        .iter()
        .map(|(name, data)| format!("u {data} $t/{name}"))
        .collect::<Vec<_>>()
        .join("; ");
    let body = [
        set_dir(dir),
        "S=${SHELL:-/bin/sh}".to_owned(),
        format!("c() {{ {ENTER_DIR}; exec \"$S\" -l; }}"),
        "case ${S##*/} in bash|zsh|fish) ;; *) c;; esac".to_owned(),
        "command -v gzip >/dev/null 2>&1 || c".to_owned(),
        "t=$(mktemp -d \"${TMPDIR:-/tmp}/xlr8.XXXXXX\") || c".to_owned(),
        "chmod 700 \"$t\"".to_owned(),
        // macOS before 13 spells it `-D`.
        concat!(
            "u() { { printf %s $1 | base64 -d >$2.gz || printf %s $1 | base64 -D >$2.gz ",
            "|| printf %s $1 | openssl base64 -d -A >$2.gz; } 2>/dev/null ",
            "&& gzip -dc $2.gz >$2 && rm -f $2.gz; }"
        )
        .to_owned(),
        format!(
            "case ${{S##*/}} in bash) u {bash} $t/xlr8.bash;; fish) u {fish} $t/xlr8.fish;; \
             zsh) {zsh};; esac || {{ rm -rf \"$t\"; c; }}",
            bash = scripts::BASH,
            fish = scripts::FISH,
        ),
        // The nonce travels over the terminal: `ps` would show it here.
        "o=$(stty -g 2>/dev/null)".to_owned(),
        "stty -echo 2>/dev/null".to_owned(),
        "printf \"\\033]633;P;xlr8-boot\\007\"".to_owned(),
        "IFS= read -r n".to_owned(),
        "[ -n \"$o\" ] && stty \"$o\"".to_owned(),
        ENTER_DIR.to_owned(),
        format!("XLR8_NONCE=$n XLR8_BLOCKS={blocks} XLR8_REMOTE_DIR=$t"),
        "export XLR8_NONCE XLR8_BLOCKS XLR8_REMOTE_DIR".to_owned(),
        concat!(
            "case ${S##*/} in ",
            "bash) XLR8_BASH_LOGIN=1; export XLR8_BASH_LOGIN; ",
            "exec \"$S\" --rcfile \"$t/xlr8.bash\" -i;; ",
            "zsh) XLR8_USER_ZDOTDIR=${ZDOTDIR:-$HOME}; ZDOTDIR=$t; ",
            "export XLR8_USER_ZDOTDIR ZDOTDIR; exec \"$S\" -l;; ",
            "fish) exec \"$S\" -l --init-command \"source \\\"$t/xlr8.fish\\\"\";; ",
            "esac"
        )
        .to_owned(),
    ]
    .join("; ");
    wrap(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::command::classic_command;

    /// What the login shells' quoting cannot carry. A backslash is only
    /// special to fish inside `'…'` before another one or a quote.
    fn assert_portable(command: &str) {
        let body = command
            .strip_prefix("exec /bin/sh -c '")
            .and_then(|rest| rest.strip_suffix('\''))
            .expect("wrapped in exec /bin/sh -c");
        assert!(!body.contains(['\'', '!', '\n', '\r']), "{body}");
        assert!(!body.contains("\\\\"), "{body}");
    }

    #[test]
    fn one_portable_line_under_the_limit() {
        let dir = "/srv/it's here! \\now\n";
        for command in [
            command(Some(dir), true),
            command(None, false),
            classic_command(Some(dir)).expect("a command"),
        ] {
            assert_portable(&command);
            assert!(command.len() <= MAX_COMMAND_BYTES, "{}", command.len());
        }
    }

    #[test]
    fn scripts_fit_with_room_to_spare() {
        let command = command(Some("/srv/api"), true);
        println!("remote command: {} bytes", command.len());
        assert!(command.len() > 1000);
    }

    #[test]
    fn the_nonce_is_not_in_the_command() {
        let command = command(None, true);
        assert!(command.contains("IFS= read -r n"));
        assert!(command.contains("XLR8_NONCE=$n"));
    }
}
