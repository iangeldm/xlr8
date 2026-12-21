//! Shell integration injection: the scripts embedded in the binary are
//! written to `<data_dir>/shell-integration/` and the shell is launched so it
//! loads them after the user's own rc files, without touching those files.
//!
//! - pwsh / powershell: `-NoLogo -NoExit -Command ". '<script>'"` (`-Login`
//!   first on Linux and macOS).
//! - bash: `--rcfile <script> -i`; `XLR8_BASH_LOGIN=1` on macOS and Git Bash,
//!   where bash is a login shell (the script emulates the login files).
//! - zsh: `ZDOTDIR=<dir>/zsh`, `XLR8_USER_ZDOTDIR` = the user's; `-l` on
//!   macOS.
//! - fish: `--init-command "source '<script>'"`; `-l` on macOS.
//!
//! Every integrated shell gets `XLR8_NONCE`, which the script moves to an
//! unexported variable.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use portable_pty::CommandBuilder;

use super::profiles::{Profile, ShellKind};

/// Subdirectory of the data directory that holds the scripts.
pub const SCRIPT_DIR: &str = "shell-integration";

const PWSH_SCRIPT: &str = include_str!("../../assets/shell-integration/xlr8.ps1");
const BASH_SCRIPT: &str = include_str!("../../assets/shell-integration/xlr8.bash");
const FISH_SCRIPT: &str = include_str!("../../assets/shell-integration/xlr8.fish");
const ZSH_FILES: [(&str, &str); 4] = [
    (
        "zsh/.zshenv",
        include_str!("../../assets/shell-integration/zsh/.zshenv"),
    ),
    (
        "zsh/.zprofile",
        include_str!("../../assets/shell-integration/zsh/.zprofile"),
    ),
    (
        "zsh/.zshrc",
        include_str!("../../assets/shell-integration/zsh/.zshrc"),
    ),
    (
        "zsh/.zlogin",
        include_str!("../../assets/shell-integration/zsh/.zlogin"),
    ),
];

/// A fresh nonce for `OSC 633;E`: 128 bits as 32 hex digits, from two
/// randomly keyed hashers fed the time and the process id.
pub fn new_nonce() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let half = |salt: u64| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(now);
        hasher.write_u32(std::process::id());
        hasher.write_u64(salt);
        hasher.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// The command for `profile`, started in `start_dir`: with the integration
/// injected when the profile integrates and its script could be written to
/// `data_dir`, else classic. When `blocks_enabled` is true, `XLR8_BLOCKS=1` is
/// passed so the script uses a minimal single-line prompt. Returns whether it
/// is integrated.
pub fn build_command(
    profile: &Profile,
    data_dir: Option<&Path>,
    nonce: &str,
    start_dir: Option<&Path>,
    blocks_enabled: bool,
) -> (CommandBuilder, bool) {
    let mut cmd = profile.command_builder(start_dir);
    if let Some(target) = &profile.ssh {
        let dir = target.remote_cwd.as_deref();
        let integrated = profile.integrates();
        let remote = if integrated {
            Some(crate::ssh::bootstrap::command(dir, blocks_enabled))
        } else {
            crate::ssh::command::classic_command(dir)
        };
        cmd.args(crate::ssh::command::args(target, remote.as_deref()));
        return (cmd, integrated);
    }
    if !profile.integrates() || is_wsl_bash(profile) {
        return (cmd, false);
    }
    let Some(data_dir) = data_dir else {
        log::warn!("shell integration: no data directory; classic mode");
        return (cmd, false);
    };
    let kind = profile.kind();
    let dir = data_dir.join(SCRIPT_DIR);
    if let Err(err) = write_scripts(kind, &dir) {
        log::warn!(
            "shell integration: cannot write the scripts to {}: {err}; classic mode",
            dir.display()
        );
        return (cmd, false);
    }
    cmd.env("XLR8_NONCE", nonce);
    if blocks_enabled {
        cmd.env("XLR8_BLOCKS", "1");
    }
    let mac = cfg!(target_os = "macos");
    match kind {
        ShellKind::Pwsh | ShellKind::PowerShell => {
            // `-Login` is only accepted as the first argument.
            if cfg!(unix) {
                cmd.arg("-Login");
            }
            let script = dir.join("xlr8.ps1");
            let quoted = script.to_string_lossy().replace('\'', "''");
            cmd.args(["-NoLogo", "-NoExit", "-Command"]);
            cmd.arg(format!(". '{quoted}'"));
        }
        ShellKind::Bash => {
            let git_bash = cfg!(windows);
            let script = dir.join("xlr8.bash");
            let script = if git_bash {
                msys_path(&script)
            } else {
                script.to_string_lossy().into_owned()
            };
            if mac || git_bash {
                cmd.env("XLR8_BASH_LOGIN", "1");
            }
            cmd.args(["--rcfile", &script, "-i"]);
        }
        ShellKind::Zsh => {
            // The profile's own env wins over xlr8's (`null` removes).
            let var = |key: &str| match profile.env.get(key) {
                Some(value) => value.clone().map(std::ffi::OsString::from),
                None => std::env::var_os(key),
            };
            let user_zdotdir = var("ZDOTDIR")
                .filter(|dir| !dir.is_empty())
                .or_else(|| var("HOME"));
            if let Some(user_zdotdir) = user_zdotdir {
                cmd.env("XLR8_USER_ZDOTDIR", user_zdotdir);
            }
            cmd.env("ZDOTDIR", dir.join("zsh"));
            if mac {
                cmd.arg("-l");
            }
        }
        ShellKind::Fish => {
            if mac {
                cmd.arg("-l");
            }
            let script = dir.join("xlr8.fish").to_string_lossy().into_owned();
            let quoted = script.replace('\\', "\\\\").replace('\'', "\\'");
            cmd.args(["--init-command", &format!("source '{quoted}'")]);
        }
        ShellKind::Other => return (cmd, false),
    }
    (cmd, true)
}

/// `System32\bash.exe` is the WSL launcher, not Git Bash: classic.
fn is_wsl_bash(profile: &Profile) -> bool {
    cfg!(windows)
        && profile.kind() == ShellKind::Bash
        && profile
            .command
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|dir| dir.eq_ignore_ascii_case("System32"))
}

/// `C:\Users\me\x` → `/c/Users/me/x`, the form MSYS bash expects.
fn msys_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        format!("/{}{}", (bytes[0] as char).to_ascii_lowercase(), &text[2..])
    } else {
        text
    }
}

/// The script files of `kind`: path relative to the script directory and
/// content.
fn scripts(kind: ShellKind) -> Vec<(&'static str, &'static str)> {
    match kind {
        ShellKind::Pwsh | ShellKind::PowerShell => vec![("xlr8.ps1", PWSH_SCRIPT)],
        ShellKind::Bash => vec![("xlr8.bash", BASH_SCRIPT)],
        ShellKind::Zsh => ZSH_FILES.to_vec(),
        ShellKind::Fish => vec![("xlr8.fish", FISH_SCRIPT)],
        ShellKind::Other => Vec::new(),
    }
}

/// Writes the scripts of `kind` under `dir`, each only if its content
/// changed (`.tmp` + rename). Returns how many files were written.
fn write_scripts(kind: ShellKind, dir: &Path) -> io::Result<usize> {
    let mut written = 0;
    for (name, content) in scripts(kind) {
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|old| old == content.as_bytes()) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = tmp_path(&path);
        std::fs::write(&tmp, content)?;
        if let Err(err) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        written += 1;
    }
    Ok(written)
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlr8-int-{tag}-{}", new_nonce()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn argv(cmd: &CommandBuilder) -> Vec<String> {
        cmd.get_argv()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn profile(command: &str) -> Profile {
        Profile::detected("x", PathBuf::from(command))
    }

    #[test]
    fn nonce_is_128_bit_hex_and_fresh() {
        let a = new_nonce();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, new_nonce());
    }

    #[test]
    fn scripts_are_written_only_when_they_change() {
        let data = temp_dir("write");
        let dir = data.join(SCRIPT_DIR);
        assert_eq!(write_scripts(ShellKind::Zsh, &dir).ok(), Some(4));
        assert_eq!(write_scripts(ShellKind::Zsh, &dir).ok(), Some(0));
        // Only the launched shell's script is written.
        assert!(!dir.join("xlr8.bash").exists());
        assert_eq!(write_scripts(ShellKind::Bash, &dir).ok(), Some(1));
        std::fs::write(dir.join("xlr8.bash"), "edited").expect("edit");
        assert_eq!(write_scripts(ShellKind::Bash, &dir).ok(), Some(1));
        assert_eq!(
            std::fs::read_to_string(dir.join("xlr8.bash"))
                .ok()
                .as_deref(),
            Some(BASH_SCRIPT)
        );
        assert!(!dir.join("xlr8.bash.tmp").exists());
        // Two builds in a row do not rewrite either.
        let (_, integrated) = build_command(&profile("pwsh"), Some(&data), "n", None, true);
        assert!(integrated);
        let before = std::fs::metadata(dir.join("xlr8.ps1"))
            .and_then(|m| m.modified())
            .ok();
        let (_, integrated) = build_command(&profile("pwsh"), Some(&data), "n", None, true);
        assert!(integrated);
        let after = std::fs::metadata(dir.join("xlr8.ps1"))
            .and_then(|m| m.modified())
            .ok();
        assert_eq!(before, after);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn without_data_dir_the_shell_is_classic() {
        let (cmd, integrated) = build_command(&profile("pwsh"), None, "n", None, true);
        assert!(!integrated);
        assert_eq!(argv(&cmd), ["pwsh"]);
        assert_eq!(cmd.get_env("XLR8_NONCE"), None);
        assert_eq!(cmd.get_env("XLR8_BLOCKS"), None);
    }

    #[test]
    fn unwritable_data_dir_is_classic() {
        let data = temp_dir("ro");
        // A file where the script directory should be.
        std::fs::write(data.join(SCRIPT_DIR), "not a dir").expect("file");
        let (_, integrated) = build_command(&profile("bash"), Some(&data), "n", None, true);
        assert!(!integrated);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn classic_profiles_are_not_injected() {
        let data = temp_dir("classic");
        let mut own_args = profile("pwsh");
        own_args.args = vec!["-NoProfile".to_owned()];
        for p in [profile("cmd.exe"), profile("nu"), own_args] {
            let (cmd, integrated) = build_command(&p, Some(&data), "n", None, true);
            assert!(!integrated, "{}", p.command.display());
            assert_eq!(cmd.get_env("XLR8_NONCE"), None);
            assert_eq!(cmd.get_env("XLR8_BLOCKS"), None);
        }
        assert!(!data.join(SCRIPT_DIR).exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn injection_per_shell() {
        let data = temp_dir("args");
        let dir = data.join(SCRIPT_DIR);
        let start = data.join("start");

        let (cmd, _) = build_command(&profile("pwsh"), Some(&data), "abc", Some(&start), true);
        let script = dir.join("xlr8.ps1").to_string_lossy().replace('\'', "''");
        let mut expected = vec!["pwsh".to_owned()];
        if cfg!(unix) {
            expected.push("-Login".to_owned());
        }
        expected.extend(["-NoLogo", "-NoExit", "-Command"].map(str::to_owned));
        expected.push(format!(". '{script}'"));
        assert_eq!(argv(&cmd), expected);
        assert_eq!(cmd.get_env("XLR8_NONCE"), Some("abc".as_ref()));
        assert_eq!(cmd.get_env("XLR8_BLOCKS"), Some("1".as_ref()));
        assert_eq!(cmd.get_cwd().map(PathBuf::from), Some(start.clone()));

        let (cmd, _) = build_command(&profile("bash"), Some(&data), "abc", None, false);
        let args = argv(&cmd);
        assert_eq!(args[1], "--rcfile");
        assert_eq!(args[3], "-i");
        assert_eq!(cmd.get_env("XLR8_BLOCKS"), None);
        if cfg!(windows) {
            assert!(
                args[2].starts_with('/') && args[2].ends_with("/xlr8.bash"),
                "{}",
                args[2]
            );
            assert_eq!(cmd.get_env("XLR8_BASH_LOGIN"), Some("1".as_ref()));
        } else {
            assert_eq!(PathBuf::from(&args[2]), dir.join("xlr8.bash"));
        }

        let (cmd, _) = build_command(&profile("zsh"), Some(&data), "abc", None, true);
        assert_eq!(
            cmd.get_env("ZDOTDIR").map(PathBuf::from),
            Some(dir.join("zsh"))
        );
        assert_eq!(cmd.get_env("XLR8_BLOCKS"), Some("1".as_ref()));

        let (cmd, _) = build_command(&profile("fish"), Some(&data), "abc", None, true);
        let args = argv(&cmd);
        let init = args
            .iter()
            .position(|a| a == "--init-command")
            .expect("flag");
        assert!(args[init + 1].starts_with("source '"));
        assert_eq!(cmd.get_env("XLR8_BLOCKS"), Some("1".as_ref()));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn msys_paths() {
        assert_eq!(
            msys_path(Path::new(r"C:\Users\me\AppData\Local\xlr8\x.bash")),
            "/c/Users/me/AppData/Local/xlr8/x.bash"
        );
        assert_eq!(msys_path(Path::new("/already/unix")), "/already/unix");
    }

    #[cfg(windows)]
    #[test]
    fn wsl_bash_launcher_is_classic() {
        let data = temp_dir("wslbash");
        let p = profile(r"C:\Windows\System32\bash.exe");
        let (_, integrated) = build_command(&p, Some(&data), "n", None, true);
        assert!(!integrated);
        let _ = std::fs::remove_dir_all(&data);
    }
}
