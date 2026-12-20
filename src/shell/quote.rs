//! The text that names a dropped file to a shell (SPEC 35): relative or
//! absolute, as WSL sees it, and quoted for the shell's syntax.

use crate::project::env_ref::Syntax;

/// The text for `file` in a terminal whose folder is `cwd`: relative when
/// the file is inside it and `absolute` is not asked. `None`: a path with a
/// line break or a control character, which is never pasted.
pub fn path_text(
    file: &str,
    cwd: Option<&str>,
    syntax: Syntax,
    wsl: bool,
    absolute: bool,
) -> Option<String> {
    if file.chars().any(char::is_control) {
        return None;
    }
    let (file, cwd) = if wsl {
        (to_wsl(file), cwd.map(to_wsl))
    } else {
        (file.to_owned(), cwd.map(str::to_owned))
    };
    let windows = is_windows(&file);
    // `cmd.exe` and PowerShell read `\`; the other shells on Windows, `/`.
    let backslash = windows && matches!(syntax, Syntax::PowerShell | Syntax::Cmd);
    let relative = cwd
        .filter(|_| !absolute)
        .and_then(|cwd| relative(&file, &cwd));
    let mut path = relative.clone().unwrap_or(file);
    if windows && !backslash {
        path = path.replace('\\', "/");
    } else if backslash {
        path = path.replace('/', "\\");
    }
    // A name starting with `-` would read as an option.
    if relative.is_some() && path.starts_with('-') {
        let here = if matches!(syntax, Syntax::PowerShell | Syntax::Cmd) && windows {
            r".\"
        } else {
            "./"
        };
        path.insert_str(0, here);
    }
    Some(quote(&path, syntax, backslash))
}

/// A drive letter or a UNC path.
fn is_windows(path: &str) -> bool {
    let mut chars = path.chars();
    let drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.next() == Some(':');
    drive || path.starts_with(r"\\")
}

/// `C:\x` is `/mnt/c/x`; a `\\wsl$\<distro>\x` or `\\wsl.localhost\…` path
/// is `/x`. Anything else stays.
pub fn to_wsl(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    for share in [r"\\wsl$\", r"\\wsl.localhost\"] {
        if lower.starts_with(share) {
            let rest = &path[share.len()..];
            let inside = rest.find('\\').map_or("", |i| &rest[i + 1..]);
            return format!("/{}", inside.replace('\\', "/"));
        }
    }
    let mut chars = path.chars();
    if let (Some(drive), Some(':')) = (chars.next(), chars.next())
        && drive.is_ascii_alphabetic()
    {
        let rest = chars.as_str().replace('\\', "/");
        let rest = rest.trim_start_matches('/');
        let drive = drive.to_ascii_lowercase();
        let slash = if rest.is_empty() { "" } else { "/" };
        return format!("/mnt/{drive}{slash}{rest}");
    }
    path.to_owned()
}

/// `file` relative to `cwd`, when it is inside it. Windows paths and drives
/// seen from WSL ignore case.
fn relative(file: &str, cwd: &str) -> Option<String> {
    let windows = is_windows(file);
    let is_separator = |c: char| c == '/' || (windows && c == '\\');
    let cwd = cwd.trim_end_matches(is_separator);
    let head = file.get(..cwd.len())?;
    let same = |a: char, b: char| {
        (is_separator(a) && is_separator(b))
            || if windows || cwd.starts_with("/mnt/") {
                a.to_lowercase().eq(b.to_lowercase())
            } else {
                a == b
            }
    };
    if !head.chars().zip(cwd.chars()).all(|(a, b)| same(a, b)) {
        return None;
    }
    let rest = file[cwd.len()..].strip_prefix(is_separator)?;
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// Quotes `path` unless every character is safe in every place.
fn quote(path: &str, syntax: Syntax, backslash: bool) -> String {
    let safe = |c: char| c.is_alphanumeric() || "_-./:".contains(c) || (backslash && c == '\\');
    if !path.is_empty() && path.chars().all(safe) {
        return path.to_owned();
    }
    match syntax {
        Syntax::PowerShell => {
            let mut out = String::from("'");
            for c in path.chars() {
                // PowerShell also ends the string at typographic quotes.
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                    out.push(c);
                }
                out.push(c);
            }
            out.push('\'');
            out
        }
        Syntax::Cmd => format!("\"{path}\""),
        Syntax::Posix => format!("'{}'", path.replace('\'', r"'\''")),
        Syntax::Fish => format!("'{}'", path.replace('\\', r"\\").replace('\'', r"\'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(file: &str, syntax: Syntax) -> String {
        path_text(file, None, syntax, false, false).expect("path")
    }

    #[test]
    fn each_shell_quotes_what_it_reads() {
        let file = "/tmp/a b's $x & (1) 100%";
        assert_eq!(
            text(file, Syntax::PowerShell),
            "'/tmp/a b''s $x & (1) 100%'"
        );
        assert_eq!(text(file, Syntax::Cmd), "\"/tmp/a b's $x & (1) 100%\"");
        assert_eq!(text(file, Syntax::Posix), r"'/tmp/a b'\''s $x & (1) 100%'");
        assert_eq!(text(file, Syntax::Fish), r"'/tmp/a b\'s $x & (1) 100%'");
        assert_eq!(text("/tmp/a\\b", Syntax::Fish), r"'/tmp/a\\b'");
        assert_eq!(text("/tmp/a’b", Syntax::PowerShell), "'/tmp/a’’b'");
    }

    #[test]
    fn safe_paths_go_without_quotes() {
        assert_eq!(
            text("/home/ana/año-1.txt", Syntax::Posix),
            "/home/ana/año-1.txt"
        );
        assert_eq!(text(r"C:\src\a.rs", Syntax::PowerShell), r"C:\src\a.rs");
        assert_eq!(text(r"C:\src\a.rs", Syntax::Cmd), r"C:\src\a.rs");
        // Git Bash on Windows.
        assert_eq!(text(r"C:\src\a.rs", Syntax::Posix), "C:/src/a.rs");
    }

    #[test]
    fn relative_inside_the_folder_unless_absolute_is_asked() {
        let file = r"C:\Work\app\src\mi archivo.txt";
        let cwd = Some(r"c:\work\app");
        let got = |absolute| path_text(file, cwd, Syntax::PowerShell, false, absolute);
        assert_eq!(got(false).as_deref(), Some(r"'src\mi archivo.txt'"));
        assert_eq!(
            got(true).as_deref(),
            Some(r"'C:\Work\app\src\mi archivo.txt'")
        );
        let outside = path_text("/a/bc/d", Some("/a/b"), Syntax::Posix, false, false);
        assert_eq!(outside.as_deref(), Some("/a/bc/d"));
        let case = path_text("/a/B/d", Some("/a/b"), Syntax::Posix, false, false);
        assert_eq!(case.as_deref(), Some("/a/B/d"));
    }

    #[test]
    fn a_leading_dash_is_not_an_option() {
        let got = |file, cwd, syntax| path_text(file, Some(cwd), syntax, false, false);
        assert_eq!(got("/a/-rf", "/a", Syntax::Posix).as_deref(), Some("./-rf"));
        assert_eq!(
            got(r"C:\a\-x", r"C:\a", Syntax::Cmd).as_deref(),
            Some(r".\-x")
        );
    }

    #[test]
    fn wsl_sees_drives_under_mnt_and_its_own_share_at_the_root() {
        assert_eq!(to_wsl(r"C:\x\y"), "/mnt/c/x/y");
        assert_eq!(to_wsl(r"\\wsl$\Ubuntu\home\a"), "/home/a");
        assert_eq!(to_wsl(r"\\wsl.localhost\Ubuntu\etc"), "/etc");
        let got = path_text(
            r"C:\Work\a b",
            Some("/mnt/c/work"),
            Syntax::Posix,
            true,
            false,
        );
        assert_eq!(got.as_deref(), Some("'a b'"));
        let got = path_text(r"D:\x", Some("/home/a"), Syntax::Posix, true, false);
        assert_eq!(got.as_deref(), Some("/mnt/d/x"));
    }

    #[test]
    fn line_breaks_and_controls_are_refused() {
        assert_eq!(path_text("/a\nb", None, Syntax::Posix, false, false), None);
        assert_eq!(
            path_text("/a\u{7}b", None, Syntax::Posix, false, false),
            None
        );
    }
}
