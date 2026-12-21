//! The authentication phase of an SSH tab (SPEC 36): the three questions of
//! `ssh` that a saved secret answers, each at most once per connection.
//!
//! The question is read from the terminal's grid (what the user sees), so
//! escape sequences never matter.

use super::secret::SecretKind;

/// Output after which the phase ends.
pub const MAX_AUTH_BYTES: usize = 64 * 1024;

/// What a password question must name, so a jump host or a remote program
/// cannot ask for this profile's secret.
#[derive(Debug, Clone, Default)]
pub struct Expected {
    /// The host as typed, and the `HostName` `~/.ssh/config` gives it.
    pub hosts: Vec<String>,
    /// The profile's user; `None` accepts any.
    pub user: Option<String>,
}

impl Expected {
    fn matches(&self, account: &str) -> bool {
        let Some((user, host)) = account.rsplit_once('@') else {
            return false;
        };
        !user.is_empty()
            && !user.contains(char::is_whitespace)
            && self.user.as_deref().is_none_or(|wanted| wanted == user)
            && self.hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    }

    /// The secret `line` (the text up to the cursor) asks for:
    /// `<user>@<host>'s password: `, `(<user>@<host>) Password: ` or
    /// `Enter passphrase for key '<path>': `.
    pub fn asks(&self, line: &str) -> Option<SecretKind> {
        if let Some(account) = line.strip_suffix("'s password: ") {
            return self.matches(account).then_some(SecretKind::Password);
        }
        if let Some(rest) = line.strip_suffix(") Password: ") {
            let account = rest.strip_prefix('(')?;
            return self.matches(account).then_some(SecretKind::Password);
        }
        let path = line
            .strip_prefix("Enter passphrase for key '")?
            .strip_suffix("': ")?;
        (!path.is_empty()).then_some(SecretKind::Passphrase)
    }
}

/// Whether `line` looks like a shell prompt: in classic mode, the sign that
/// authentication is over.
pub fn looks_like_prompt(line: &str) -> bool {
    line.trim_end().ends_with(['$', '#', '>', '%'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected() -> Expected {
        Expected {
            hosts: vec!["api".to_owned(), "api.example.com".to_owned()],
            user: Some("deploy".to_owned()),
        }
    }

    #[test]
    fn the_three_questions() {
        let e = expected();
        assert_eq!(
            e.asks("deploy@api's password: "),
            Some(SecretKind::Password)
        );
        assert_eq!(
            e.asks("(deploy@API.example.com) Password: "),
            Some(SecretKind::Password)
        );
        assert_eq!(
            e.asks("Enter passphrase for key '/home/me/.ssh/id_ed25519': "),
            Some(SecretKind::Passphrase)
        );
    }

    #[test]
    fn other_hosts_users_and_shapes_get_nothing() {
        let e = expected();
        for line in [
            "deploy@bastion's password: ",
            "root@api's password: ",
            "@api's password: ",
            "say deploy@api's password: ",
            "deploy@api's password:",
            "deploy@api's password: x",
            "Password: ",
            "Enter passphrase for key '': ",
            "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        ] {
            assert_eq!(e.asks(line), None, "{line:?}");
        }
    }

    #[test]
    fn prompts() {
        for line in ["me@box:~$ ", "# ", "PS C:\\Users\\me> ", "box% "] {
            assert!(looks_like_prompt(line), "{line:?}");
        }
        assert!(!looks_like_prompt("me@box's password: "));
    }
}
