//! `{{env.NAME}}` in a command line (SPEC 32): the value is never written in
//! the terminal. It goes in the new terminal's environment and the line holds
//! the shell's own reference to it.

use crate::api::vars::tokens;
use crate::shell::profiles::{Profile, ShellKind};

pub const PREFIX: &str = "env.";

/// How a shell names an environment variable and quotes text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    PowerShell,
    Cmd,
    Fish,
    Posix,
}

fn stem(profile: &Profile) -> String {
    let text = profile.command.to_string_lossy();
    let name = text.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

impl Syntax {
    pub fn of(profile: &Profile) -> Self {
        match profile.kind() {
            ShellKind::Pwsh | ShellKind::PowerShell => Syntax::PowerShell,
            ShellKind::Fish => Syntax::Fish,
            _ if stem(profile) == "cmd" => Syntax::Cmd,
            _ => Syntax::Posix,
        }
    }
}

/// A shell inside WSL only sees the Windows variables listed in `WSLENV`.
pub fn is_wsl(profile: &Profile) -> bool {
    let system32 = profile
        .command
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains("system32");
    match stem(profile).as_str() {
        "wsl" => true,
        "bash" => cfg!(windows) && system32,
        _ => false,
    }
}

/// `WSLENV` with `keys` added to what it already lists.
pub fn wslenv(current: Option<&str>, keys: &[String]) -> String {
    let mut out: Vec<&str> = current
        .into_iter()
        .flat_map(|c| c.split(':'))
        .filter(|e| !e.is_empty())
        .collect();
    for key in keys {
        if !out.iter().any(|e| e.split('/').next() == Some(key)) {
            out.push(key);
        }
    }
    out.join(":")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// The quoting at the end of `text`.
fn quote_at(text: &str, syntax: Syntax) -> Quote {
    let mut quote = Quote::None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let escape = match syntax {
            Syntax::Posix => quote != Quote::Single && c == '\\',
            Syntax::Fish => c == '\\',
            Syntax::PowerShell => quote != Quote::Single && c == '`',
            Syntax::Cmd => quote == Quote::None && c == '^',
        };
        if escape {
            chars.next();
            continue;
        }
        quote = match (quote, c) {
            (Quote::None, '"') => Quote::Double,
            (Quote::Double, '"') => Quote::None,
            (Quote::None, '\'') if syntax != Syntax::Cmd => Quote::Single,
            (Quote::Single, '\'') => Quote::None,
            _ => quote,
        };
    }
    quote
}

/// `line` with each `{{env.NAME}}` replaced by the shell's reference, and the
/// names used. A reference inside single quotes would not expand: an error.
pub fn references(line: &str, syntax: Syntax) -> Result<(String, Vec<String>), String> {
    let mut out = String::with_capacity(line.len());
    let mut keys: Vec<String> = Vec::new();
    let mut at = 0;
    for token in tokens(line) {
        let Some(key) = token.name.and_then(|n| n.strip_prefix(PREFIX)) else {
            continue;
        };
        let valid = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return Err(format!(
                "{{{{env.{key}}}}} is not a variable name a shell accepts"
            ));
        }
        let quote = quote_at(&line[..token.range.start], syntax);
        if quote == Quote::Single {
            return Err(format!(
                "{{{{env.{key}}}}} is inside single quotes, where the shell does not expand it"
            ));
        }
        out.push_str(&line[at..token.range.start]);
        at = token.range.end;
        let quoted = quote == Quote::Double;
        let joined = line[at..].starts_with(|c: char| c.is_alphanumeric() || "_[".contains(c));
        let reference = match syntax {
            Syntax::PowerShell => format!("${{env:{key}}}"),
            Syntax::Cmd if quoted => format!("%{key}%"),
            Syntax::Cmd => format!("\"%{key}%\""),
            Syntax::Posix if quoted => format!("${{{key}}}"),
            Syntax::Posix => format!("\"${{{key}}}\""),
            // Fish has no `${NAME}`: the quotes end the name.
            Syntax::Fish if quoted && joined => format!("${key}\"\""),
            Syntax::Fish if quoted => format!("${key}"),
            Syntax::Fish => format!("\"${key}\""),
        };
        out.push_str(&reference);
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_owned());
        }
    }
    out.push_str(&line[at..]);
    Ok((out, keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs(line: &str, syntax: Syntax) -> String {
        references(line, syntax).unwrap().0
    }

    #[test]
    fn each_shell_names_and_quotes_its_way() {
        let line = r#"x {{env.A}} "b {{env.A}}c" --t={{env.B}}"#;
        assert_eq!(
            refs(line, Syntax::PowerShell),
            r#"x ${env:A} "b ${env:A}c" --t=${env:B}"#
        );
        assert_eq!(
            refs(line, Syntax::Posix),
            r#"x "${A}" "b ${A}c" --t="${B}""#
        );
        assert_eq!(refs(line, Syntax::Cmd), r#"x "%A%" "b %A%c" --t="%B%""#);
        assert_eq!(refs(line, Syntax::Fish), r#"x "$A" "b $A""c" --t="$B""#);
        assert_eq!(references(line, Syntax::Posix).unwrap().1, ["A", "B"]);
    }

    #[test]
    fn single_quotes_and_bad_names_are_refused() {
        for syntax in [Syntax::PowerShell, Syntax::Posix, Syntax::Fish] {
            assert!(references("a '{{env.X}}'", syntax).is_err());
            assert!(references(r#"a "it's {{env.X}}""#, syntax).is_ok());
        }
        assert!(references("a '{{env.X}}'", Syntax::Cmd).is_ok());
        assert!(references("{{env.a-b}}", Syntax::Posix).is_err());
        // Escaped braces and other variables stay.
        let line = r"\{{env.X}} {{port}}";
        assert_eq!(refs(line, Syntax::Posix), line);
    }

    #[test]
    fn wslenv_keeps_what_was_there() {
        assert_eq!(
            wslenv(Some("A/p:B"), &["B".into(), "A".into(), "C".into()]),
            "A/p:B:C"
        );
        assert_eq!(wslenv(None, &["X".into()]), "X");
    }

    /// `cmd` expands `%NAME%` once: a `%` inside the value stays.
    #[cfg(windows)]
    fn cmd_echoes(value: &str) {
        use std::os::windows::process::CommandExt;
        let line = refs("echo {{env.XLR8_T}}", Syntax::Cmd);
        let out = std::process::Command::new("cmd")
            .raw_arg(format!("/d /c {line}"))
            .env("XLR8_T", value)
            .output()
            .unwrap();
        let got = String::from_utf8_lossy(&out.stdout);
        assert_eq!(got.trim_end(), format!("\"{value}\""));
    }

    #[cfg(not(windows))]
    fn cmd_echoes(_value: &str) {}

    /// The reference gives the program the value as it is, spaces, `$`,
    /// quotes and `%` included.
    #[test]
    fn a_shell_expands_the_reference_to_the_exact_value() {
        use std::process::Command;
        let value = r#"two  words $HOME 'q' %PATH%"#;
        let run = |program: &str, args: &[&str], line: &str| {
            let out = Command::new(program)
                .args(args)
                .arg(line)
                .env("XLR8_T", value)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
        };
        if cfg!(windows) {
            let line = refs("Write-Output {{env.XLR8_T}}", Syntax::PowerShell);
            let got = run("powershell", &["-NoProfile", "-Command"], &line);
            assert_eq!(got, value);
            cmd_echoes(value);
        } else {
            let line = refs("printf %s {{env.XLR8_T}}", Syntax::Posix);
            assert_eq!(run("sh", &["-c"], &line), value);
        }
    }
}
