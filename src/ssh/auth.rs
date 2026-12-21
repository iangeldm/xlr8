//! The authentication phase of an SSH tab (SPEC 36): the three questions of
//! `ssh` that a saved secret answers, each at most once per connection.
//!
//! The question is read from the terminal's grid (what the user sees), so
//! escape sequences never matter.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;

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

/// Longest question looked for.
const MAX_LINE_CHARS: usize = 1024;

/// The text from the start of the cursor's line (following wraps) to the
/// cursor: what `ssh` just asked, escapes resolved.
pub fn cursor_line<T>(term: &Term<T>) -> String {
    let grid = term.grid();
    let cursor = grid.cursor.point;
    let width = grid.columns();
    let top = -(grid.history_size() as i32);
    let mut first = cursor.line.0;
    while first > top
        && (cursor.line.0 - first) as usize * width < MAX_LINE_CHARS
        && grid[Line(first - 1)][Column(width - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    {
        first -= 1;
    }
    let mut text = String::new();
    for line in first..=cursor.line.0 {
        let end = if line == cursor.line.0 {
            cursor.column.0.min(width)
        } else {
            width
        };
        for column in 0..end {
            let cell = &grid[Line(line)][Column(column)];
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                text.push(cell.c);
            }
        }
    }
    text
}

/// What to do about the line `ssh` is waiting on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Type the saved secret.
    Fill(SecretKind),
    /// The same question again: the saved secret was wrong.
    Rejected,
}

/// One connection's authentication phase.
#[derive(Debug)]
pub struct Auth {
    expected: Expected,
    /// Bytes of output so far.
    bytes: usize,
    /// Line each secret was typed on; `None` while not typed.
    filled: [Option<u64>; 2],
    warned: bool,
    over: bool,
}

impl Auth {
    pub fn new(expected: Expected) -> Self {
        Self {
            expected,
            bytes: 0,
            filled: [None; 2],
            warned: false,
            over: false,
        }
    }

    /// Nothing is typed any more.
    pub fn end(&mut self) {
        self.over = true;
    }

    pub fn is_over(&self) -> bool {
        self.over
    }

    /// `bytes` more of output, leaving `line` (absolute line `at`) before
    /// the cursor. Each secret is typed at most once.
    pub fn observe(&mut self, bytes: usize, line: &str, at: u64) -> Option<Answer> {
        if self.over {
            return None;
        }
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_AUTH_BYTES {
            self.end();
            return None;
        }
        let kind = self.expected.asks(line)?;
        let slot = &mut self.filled[usize::from(kind == SecretKind::Passphrase)];
        match *slot {
            None => {
                *slot = Some(at);
                Some(Answer::Fill(kind))
            }
            // The question still on screen is not a new one.
            Some(line) if line == at || self.warned => None,
            Some(_) => {
                self.warned = true;
                Some(Answer::Rejected)
            }
        }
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
    fn each_secret_once_then_one_warning() {
        let mut auth = Auth::new(expected());
        let ask = "deploy@api's password: ";
        assert_eq!(
            auth.observe(10, ask, 3),
            Some(Answer::Fill(SecretKind::Password))
        );
        assert_eq!(auth.observe(1, ask, 3), None, "still the same question");
        assert_eq!(auth.observe(30, ask, 5), Some(Answer::Rejected));
        assert_eq!(auth.observe(30, ask, 7), None);
    }

    #[test]
    fn a_question_after_the_phase_gets_nothing() {
        let ask = "deploy@api's password: ";
        let mut auth = Auth::new(expected());
        auth.end();
        assert_eq!(auth.observe(10, ask, 3), None);
        let mut auth = Auth::new(expected());
        assert_eq!(auth.observe(MAX_AUTH_BYTES + 1, ask, 3), None);
        assert!(auth.is_over());
    }

    #[test]
    fn the_question_is_read_from_the_grid() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::term::Config;
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

        let size = crate::session::TermSize { cols: 20, rows: 5 };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser = Processor::<StdSyncHandler>::new();
        parser.advance(
            &mut term,
            b"banner\r\n\x1b[1mdeploy\x1b[0m@api.ex\x1b]0;t\x07ample.com's \x1b[32mpassword:\x1b[0m ",
        );
        assert_eq!(
            expected().asks(&cursor_line(&term)),
            Some(SecretKind::Password)
        );
    }

    #[test]
    fn prompts() {
        for line in ["me@box:~$ ", "# ", "PS C:\\Users\\me> ", "box% "] {
            assert!(looks_like_prompt(line), "{line:?}");
        }
        assert!(!looks_like_prompt("me@box's password: "));
    }
}
