//! Shell profiles: the detected ones merged with `config.json` → `profiles`,
//! and the choice of the profile to launch.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use portable_pty::CommandBuilder;

use super::detect::{self, RealSystem, System};
use crate::config::{Config, ConfigWarning, IntegrationMode, ProfileConfig};
use crate::ssh::{self, SshTarget, config_file};

/// Shells xlr8 has an integration script for, by executable name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Pwsh,
    PowerShell,
    Bash,
    Zsh,
    Fish,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    /// Variables to set; `None` removes the variable.
    pub env: BTreeMap<String, Option<String>>,
    /// Start directory; `None` is the home directory.
    pub cwd: Option<PathBuf>,
    pub icon: Option<String>,
    pub integration: IntegrationMode,
    pub hidden: bool,
    /// Found on the system rather than defined in `config.json`.
    pub detected: bool,
    /// An SSH host (SPEC 36): `command` is then the `ssh` program.
    pub ssh: Option<Box<SshTarget>>,
}

impl Profile {
    /// A detected profile: `command` without arguments.
    pub fn detected(name: &str, command: PathBuf) -> Self {
        Self {
            name: name.to_owned(),
            command,
            args: Vec::new(),
            env: BTreeMap::new(),
            cwd: None,
            icon: None,
            integration: IntegrationMode::Auto,
            hidden: false,
            detected: true,
            ssh: None,
        }
    }

    /// The shell, from the executable's name without extension. Both `/`
    /// and `\` separate directories, on every OS (a `config.json` may come
    /// from another machine).
    pub fn kind(&self) -> ShellKind {
        let text = self.command.to_string_lossy();
        let name = text.rsplit(['/', '\\']).next().unwrap_or_default();
        let stem = Path::new(name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match stem.as_str() {
            "pwsh" => ShellKind::Pwsh,
            "powershell" => ShellKind::PowerShell,
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            "fish" => ShellKind::Fish,
            _ => ShellKind::Other,
        }
    }

    /// Whether the integration script is injected: `auto`, a known shell
    /// and no arguments of its own.
    pub fn integrates(&self) -> bool {
        // On an SSH host the script is chosen there.
        self.integration == IntegrationMode::Auto
            && (self.ssh.is_some() || (self.kind() != ShellKind::Other && self.args.is_empty()))
    }

    /// The directory the shell starts in: the profile's if it exists, else
    /// the home directory.
    pub fn start_dir(&self, sys: &dyn System) -> Option<PathBuf> {
        if let Some(cwd) = &self.cwd {
            if sys.is_dir(cwd) {
                return Some(cwd.clone());
            }
            log::warn!(
                "profile {:?}: cwd {} is not a directory; using the home directory",
                self.name,
                cwd.display()
            );
        }
        sys.home().filter(|home| sys.is_dir(home))
    }

    /// The command to spawn, without integration: program, arguments,
    /// environment and start directory.
    pub fn command_builder(&self, start_dir: Option<&Path>) -> CommandBuilder {
        let mut cmd = CommandBuilder::new(&self.command);
        cmd.args(&self.args);
        // What the emulator speaks. Without TERM (an app started from the
        // Finder or a desktop launcher, a CI runner) readline and zle fall
        // back to a dumb terminal and do not draw the prompt. The profile's
        // env below can still override both.
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (key, value) in &self.env {
            match value {
                Some(value) => cmd.env(key, value),
                None => cmd.env_remove(key),
            }
        }
        if let Some(dir) = start_dir {
            cmd.cwd(dir);
        }
        cmd
    }

    /// The command line as text, for logs and `--list-profiles`.
    pub fn command_line(&self) -> String {
        let mut line = self.command.display().to_string();
        let ssh_args = self.ssh.as_ref().map(|t| ssh::command::args(t, None));
        for arg in ssh_args.as_deref().unwrap_or(&self.args) {
            line.push(' ');
            if arg.is_empty() || arg.contains(char::is_whitespace) {
                line.push_str(&format!("{arg:?}"));
            } else {
                line.push_str(arg);
            }
        }
        line
    }
}

/// The user's profiles merged into the detected ones: one with the name of
/// a detected profile replaces it in place, the rest follow in config order.
/// Hidden profiles stay (marked) so they can still replace and hide.
pub fn merge(
    detected: Vec<Profile>,
    user: &[ProfileConfig],
    home: Option<&Path>,
    warnings: &mut Vec<ConfigWarning>,
) -> Vec<Profile> {
    let mut profiles = detected;
    for (i, config) in user.iter().enumerate() {
        let existing = profiles
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(&config.name));
        let Some(profile) = user_profile(config, home) else {
            if config.hidden {
                // Hiding a detected profile needs no command.
                match existing {
                    Some(i) => profiles[i].hidden = true,
                    None => log::debug!("hidden profile {:?} matches nothing", config.name),
                }
            } else {
                warnings.push(ConfigWarning::new(
                    format!("profiles[{i}].command"),
                    format!("profile {:?} has no command; ignored", config.name),
                ));
            }
            continue;
        };
        match existing {
            Some(i) => {
                log::info!(
                    "profile {:?} from config.json replaces the detected one",
                    profile.name
                );
                profiles[i] = profile;
            }
            None => profiles.push(profile),
        }
    }
    profiles
}

fn user_profile(config: &ProfileConfig, home: Option<&Path>) -> Option<Profile> {
    if let Some(ssh) = &config.ssh {
        return Some(Profile {
            name: config.name.clone(),
            command: PathBuf::from("ssh"),
            args: Vec::new(),
            env: config.env.clone(),
            cwd: None,
            icon: config.icon.clone(),
            integration: config.integration,
            hidden: config.hidden,
            detected: false,
            ssh: Some(Box::new(SshTarget::from_config(ssh, home))),
        });
    }
    let command = config.command.as_deref().filter(|c| !c.trim().is_empty())?;
    Some(Profile {
        name: config.name.clone(),
        command: PathBuf::from(command),
        args: config.args.clone(),
        env: config.env.clone(),
        cwd: config.cwd.as_deref().map(|cwd| expand_home(cwd, home)),
        icon: config.icon.clone(),
        integration: config.integration,
        hidden: config.hidden,
        detected: false,
        ssh: None,
    })
}

/// The hosts of `~/.ssh/config` as profiles (`SSH: <alias>`), without those
/// an entry of `config.json` with the same name replaces or hides.
pub fn imported(hosts: &[config_file::SshHost], user: &[ProfileConfig]) -> Vec<Profile> {
    hosts
        .iter()
        .filter_map(|host| {
            let name = format!("{}{}", ssh::IMPORTED_PREFIX, host.alias);
            (!user.iter().any(|p| p.name.eq_ignore_ascii_case(&name))).then(|| Profile {
                detected: false,
                ssh: Some(Box::new(SshTarget::imported(host))),
                ..Profile::detected(&name, PathBuf::from("ssh"))
            })
        })
        .collect()
}

/// The host of `~/.ssh/config` that the imported profile `name` is for.
pub fn imported_alias(name: &str) -> Option<&str> {
    let (head, alias) = name.split_at_checked(ssh::IMPORTED_PREFIX.len())?;
    (head.eq_ignore_ascii_case(ssh::IMPORTED_PREFIX) && !alias.is_empty()).then_some(alias)
}

/// The imported profile called `name`. Reads `~/.ssh/config`: only for a
/// name the user asked for.
fn ssh_by_name(name: &str, config: &Config, home: Option<&Path>) -> Option<Profile> {
    imported_alias(name)?;
    if !config.ssh.read_ssh_config {
        return None;
    }
    imported(&config_file::read_hosts(home?), &config.profiles)
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
}

/// `profile` with its `ssh` program found; `None` without one.
fn with_program(mut profile: Profile, config: &Config, home: Option<&Path>) -> Option<Profile> {
    if profile.ssh.is_some() {
        profile.command = config_file::find_program(config.ssh.command.as_deref(), home)?;
    }
    Some(profile)
}

/// `~` and `~/…` (or `~\…`) relative to `home`; other paths as written.
pub fn expand_home(path: &str, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return PathBuf::from(path);
    };
    if path == "~" {
        return home.to_path_buf();
    }
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

/// Profiles found on the system (WSL included). Runs `wsl.exe`: call it
/// off the UI thread.
pub fn detect_all() -> Vec<Profile> {
    let sys = RealSystem;
    let mut detected = detect::detect(&sys);
    detected.extend(detect::detect_wsl(&sys));
    detected
}

/// Every profile, for the profile list: detected (WSL included), merged
/// with the user's, without hidden ones. Runs `wsl.exe`: call it off the UI
/// thread.
pub fn list_all(config: &Config) -> Vec<Profile> {
    let sys = RealSystem;
    let detected = detect_all();
    let mut warnings = Vec::new();
    let mut profiles = merge(
        detected,
        &config.profiles,
        sys.home().as_deref(),
        &mut warnings,
    );
    for warning in &warnings {
        log::debug!("profiles: {warning}");
    }
    profiles.retain(|p| !p.hidden);
    if let Some(home) = sys.home().filter(|_| config.ssh.read_ssh_config) {
        profiles.extend(imported(&config_file::read_hosts(&home), &config.profiles));
    }
    let program = config_file::find_program(config.ssh.command.as_deref(), sys.home().as_deref());
    if let Some(program) = program {
        for profile in profiles.iter_mut().filter(|p| p.ssh.is_some()) {
            profile.command.clone_from(&program);
        }
    }
    profiles
}

/// The profile to launch at startup, without external processes:
/// `requested` (`--profile`) > `default_profile` > the platform rule. A name
/// that matches no profile is warned and the platform rule applies.
pub fn resolve_startup(
    requested: Option<&str>,
    config: &Config,
    ssh_on: bool,
    warnings: &mut Vec<ConfigWarning>,
) -> Profile {
    resolve_with(&RealSystem, requested, config, ssh_on, warnings)
}

pub(crate) fn resolve_with(
    sys: &dyn System,
    requested: Option<&str>,
    config: &Config,
    ssh_on: bool,
    warnings: &mut Vec<ConfigWarning>,
) -> Profile {
    let home = sys.home();
    let profiles = merge(
        detect::detect(sys),
        &config.profiles,
        home.as_deref(),
        warnings,
    );
    let visible: Vec<&Profile> = profiles.iter().filter(|p| !p.hidden).collect();
    // The platform default is never an SSH host.
    let local: Vec<&Profile> = visible
        .iter()
        .copied()
        .filter(|p| p.ssh.is_none())
        .collect();
    let wanted = match requested {
        Some(name) => Some(("--profile", name)),
        None => config
            .default_profile
            .as_deref()
            .map(|name| ("default_profile", name)),
    };
    if let Some((source, name)) = wanted {
        let found = visible
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .map(|p| (*p).clone())
            .or_else(|| wsl_by_name(sys, name));
        // With SSH off `~/.ssh/config` is not read (SPEC 42).
        let is_ssh = found
            .as_ref()
            .map_or_else(|| imported_alias(name).is_some(), |p| p.ssh.is_some());
        if is_ssh && !ssh_on {
            let fallback = platform_default(sys, &local);
            let message = format!("SSH is off: opened {}", fallback.name);
            warnings.push(ConfigWarning::new("", message));
            return fallback;
        }
        let found = found.or_else(|| ssh_by_name(name, config, home.as_deref()));
        let missing = if found.is_some() {
            ssh::NO_PROGRAM
        } else {
            "profile not found"
        };
        if let Some(profile) = found.and_then(|p| with_program(p, config, home.as_deref())) {
            return profile;
        }
        let fallback = platform_default(sys, &local);
        warnings.push(ConfigWarning::new(
            source,
            format!("profile {name:?}: {missing}; launching {:?}", fallback.name),
        ));
        return fallback;
    }
    platform_default(sys, &local)
}

/// The profiles of the saved tabs (SPEC 14), with one detection for all of
/// them: `None` where the saved name is no longer a visible profile.
pub fn resolve_saved(names: &[&str], config: &Config, ssh_on: bool) -> Vec<Option<Profile>> {
    resolve_saved_with(&RealSystem, names, config, ssh_on)
}

pub(crate) fn resolve_saved_with(
    sys: &dyn System,
    names: &[&str],
    config: &Config,
    ssh_on: bool,
) -> Vec<Option<Profile>> {
    let home = sys.home();
    let profiles = merge(
        detect::detect(sys),
        &config.profiles,
        home.as_deref(),
        &mut Vec::new(),
    );
    names
        .iter()
        .map(|name| {
            profiles
                .iter()
                .filter(|p| !p.hidden)
                .find(|p| p.name.eq_ignore_ascii_case(name))
                .cloned()
                .or_else(|| wsl_by_name(sys, name))
                .or_else(|| match ssh_on {
                    true => ssh_by_name(name, config, home.as_deref()),
                    false => None,
                })
        })
        .collect()
}

/// `WSL: <distro>` launches `wsl.exe -d <distro>` without checking that the
/// distribution exists (listing them takes a process).
#[cfg(windows)]
fn wsl_by_name(sys: &dyn System, name: &str) -> Option<Profile> {
    let prefix = detect::WSL_PREFIX;
    let distro = name
        .get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| name[prefix.len()..].trim())
        .filter(|distro| !distro.is_empty())?;
    Some(detect::wsl_profile(&detect::wsl_exe(sys)?, distro))
}

#[cfg(not(windows))]
fn wsl_by_name(_sys: &dyn System, _name: &str) -> Option<Profile> {
    None
}

/// The shell that every system has, whatever the profiles say.
pub fn system_shell() -> Profile {
    platform_default(&super::detect::RealSystem, &[])
}

/// Windows: `PowerShell` → `Windows PowerShell` → `Command Prompt`
/// (`cmd.exe` if none is listed).
#[cfg(windows)]
fn platform_default(_sys: &dyn System, visible: &[&Profile]) -> Profile {
    use super::detect::windows_names as names;
    [
        names::POWERSHELL,
        names::WINDOWS_POWERSHELL,
        names::COMMAND_PROMPT,
    ]
    .iter()
    .find_map(|name| visible.iter().find(|p| p.name == *name))
    .map_or_else(
        || Profile::detected(names::COMMAND_PROMPT, PathBuf::from("cmd.exe")),
        |p| (*p).clone(),
    )
}

/// Unix: the profile of `$SHELL`, else `$SHELL` itself, else `/bin/sh`.
#[cfg(not(windows))]
fn platform_default(sys: &dyn System, visible: &[&Profile]) -> Profile {
    let shell = sys
        .var("SHELL")
        .filter(|shell| !shell.is_empty())
        .map(PathBuf::from);
    let Some(shell) = shell else {
        return Profile::detected("sh", PathBuf::from("/bin/sh"));
    };
    let name = shell.file_name().map(|f| f.to_string_lossy().into_owned());
    visible
        .iter()
        .find(|p| p.command == shell)
        .or_else(|| visible.iter().find(|p| Some(&p.name) == name.as_ref()))
        .map_or_else(
            || Profile::detected(name.as_deref().unwrap_or("sh"), shell.clone()),
            |p| (*p).clone(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::detect::tests::{FakeSystem, names};

    fn user(name: &str, command: Option<&str>) -> ProfileConfig {
        ProfileConfig {
            name: name.to_owned(),
            command: command.map(str::to_owned),
            args: Vec::new(),
            env: BTreeMap::new(),
            cwd: None,
            icon: None,
            integration: IntegrationMode::Auto,
            hidden: false,
            ssh: None,
        }
    }

    fn detected() -> Vec<Profile> {
        vec![
            Profile::detected("PowerShell", PathBuf::from("pwsh.exe")),
            Profile::detected("Command Prompt", PathBuf::from("cmd.exe")),
        ]
    }

    #[test]
    fn ssh_profiles_and_imported_hosts() {
        let mut api = user("api", None);
        api.ssh = Some(crate::config::ssh::SshConfig {
            host: "api.example.com".to_owned(),
            user: Some("deploy".to_owned()),
            identity_file: Some("~/key".to_owned()),
            ..Default::default()
        });
        let mut hide = user("ssh: Hidden", None);
        hide.hidden = true;
        let config = [api, hide];
        let mut warnings = Vec::new();
        let merged = merge(
            Vec::new(),
            &config,
            Some(Path::new("/home/me")),
            &mut warnings,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(names(&merged), ["api"]);
        assert!(merged[0].integrates());
        assert!(merged[0].command_line().starts_with("ssh -t -l deploy -i "));
        let target = merged[0].ssh.as_ref().expect("ssh");
        assert_eq!(
            target.identity_file,
            Some(Path::new("/home/me").join("key"))
        );

        let hosts = ["box", "hidden"].map(|alias| config_file::SshHost {
            alias: alias.to_owned(),
            ..Default::default()
        });
        let found = imported(&hosts, &config);
        assert_eq!(names(&found), ["SSH: box"]);
        assert_eq!(found[0].command_line(), "ssh -t box");
    }

    #[test]
    fn kind_and_integration() {
        let mut p = Profile::detected("x", PathBuf::from("/usr/bin/zsh"));
        assert_eq!(p.kind(), ShellKind::Zsh);
        assert!(p.integrates());
        p.command = PathBuf::from(r"C:\Program Files\PowerShell\7\PWSH.EXE");
        assert_eq!(p.kind(), ShellKind::Pwsh);
        p.command = PathBuf::from("powershell.exe");
        assert_eq!(p.kind(), ShellKind::PowerShell);
        p.command = PathBuf::from(r"C:\Program Files\Git\bin\bash.exe");
        assert_eq!(p.kind(), ShellKind::Bash);
        p.command = PathBuf::from("fish");
        assert_eq!(p.kind(), ShellKind::Fish);
        p.args = vec!["-l".to_owned()];
        assert!(!p.integrates(), "own args → classic");
        p.args.clear();
        p.integration = IntegrationMode::Off;
        assert!(!p.integrates());
        for other in ["cmd.exe", "wsl.exe", "nu", "tcsh"] {
            let p = Profile::detected("x", PathBuf::from(other));
            assert_eq!(p.kind(), ShellKind::Other, "{other}");
            assert!(!p.integrates());
        }
    }

    #[test]
    fn user_profile_replaces_detected_in_place() {
        let mut replacement = user("powershell", Some("C:/pwsh/pwsh.exe"));
        replacement.args = vec!["-NoProfile".to_owned()];
        let mut warnings = Vec::new();
        let merged = merge(
            detected(),
            &[user("Mine", Some("bash")), replacement],
            None,
            &mut warnings,
        );
        assert!(warnings.is_empty());
        assert_eq!(names(&merged), ["powershell", "Command Prompt", "Mine"]);
        assert!(!merged[0].detected);
        assert_eq!(merged[0].args, ["-NoProfile"]);
    }

    #[test]
    fn hidden_profiles() {
        let mut hide = user("command prompt", None);
        hide.hidden = true;
        let mut hidden_own = user("Secret", Some("zsh"));
        hidden_own.hidden = true;
        let mut warnings = Vec::new();
        let merged = merge(detected(), &[hide, hidden_own], None, &mut warnings);
        assert!(warnings.is_empty());
        let visible: Vec<_> = merged.iter().filter(|p| !p.hidden).cloned().collect();
        assert_eq!(names(&visible), ["PowerShell"]);
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn visible_profile_without_command_is_ignored() {
        let mut warnings = Vec::new();
        let merged = merge(detected(), &[user("PowerShell", None)], None, &mut warnings);
        assert_eq!(merged, detected());
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "profiles[0].command");
    }

    #[test]
    fn cwd_expands_home() {
        let home = Path::new("/home/me");
        assert_eq!(expand_home("~", Some(home)), PathBuf::from("/home/me"));
        assert_eq!(expand_home("~/dev", Some(home)), home.join("dev"));
        assert_eq!(expand_home("~\\dev", Some(home)), home.join("dev"));
        assert_eq!(expand_home("~dev", Some(home)), PathBuf::from("~dev"));
        assert_eq!(expand_home("/tmp", Some(home)), PathBuf::from("/tmp"));
        assert_eq!(expand_home("~/dev", None), PathBuf::from("~/dev"));
        let mut config = user("x", Some("bash"));
        config.cwd = Some("~/dev".to_owned());
        let merged = merge(Vec::new(), &[config], Some(home), &mut Vec::new());
        assert_eq!(merged[0].cwd, Some(home.join("dev")));
    }

    #[test]
    fn start_dir_falls_back_to_home() {
        let sys = FakeSystem::default().home("/home/me").dir("/work");
        let mut p = Profile::detected("x", PathBuf::from("bash"));
        assert_eq!(p.start_dir(&sys), Some(PathBuf::from("/home/me")));
        p.cwd = Some(PathBuf::from("/work"));
        assert_eq!(p.start_dir(&sys), Some(PathBuf::from("/work")));
        p.cwd = Some(PathBuf::from("/missing"));
        assert_eq!(p.start_dir(&sys), Some(PathBuf::from("/home/me")));
        assert_eq!(p.start_dir(&FakeSystem::default()), None);
    }

    #[test]
    fn command_builder_applies_args_env_and_cwd() {
        let mut p = Profile::detected("x", PathBuf::from("pwsh.exe"));
        p.args = vec!["-NoLogo".to_owned()];
        p.env
            .insert("RUST_LOG".to_owned(), Some("debug".to_owned()));
        p.env.insert("PATH".to_owned(), None);
        let cmd = p.command_builder(Some(Path::new("/work")));
        assert_eq!(cmd.get_argv(), &["pwsh.exe", "-NoLogo"]);
        assert_eq!(cmd.get_env("RUST_LOG"), Some("debug".as_ref()));
        assert_eq!(cmd.get_env("PATH"), None);
        assert_eq!(
            cmd.get_cwd().map(PathBuf::from),
            Some(PathBuf::from("/work"))
        );
        assert_eq!(p.command_line(), "pwsh.exe -NoLogo");
    }

    #[cfg(windows)]
    mod windows {
        use super::*;

        fn sys() -> FakeSystem {
            FakeSystem::default()
                .var("SystemRoot", r"C:\Windows")
                .var("ProgramFiles", r"C:\Program Files")
                .home(r"C:\Users\me")
                .file(r"C:\Windows\System32\cmd.exe")
                .file(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
                .file(r"C:\Program Files\PowerShell\7\pwsh.exe")
                .file(r"C:\Program Files\Git\bin\bash.exe")
        }

        fn resolve(
            sys: &FakeSystem,
            requested: Option<&str>,
            config: &Config,
        ) -> (String, Vec<ConfigWarning>) {
            let mut warnings = Vec::new();
            let p = resolve_with(sys, requested, config, true, &mut warnings);
            (p.name, warnings)
        }

        #[test]
        fn platform_rule() {
            let config = Config::default();
            assert_eq!(resolve(&sys(), None, &config).0, "PowerShell");
            let mut no_pwsh = sys();
            no_pwsh
                .files
                .remove(Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe"));
            assert_eq!(resolve(&no_pwsh, None, &config).0, "Windows PowerShell");
            let bare = FakeSystem::default();
            let mut warnings = Vec::new();
            let p = resolve_with(&bare, None, &config, true, &mut warnings);
            assert_eq!(p.command, PathBuf::from("cmd.exe"));
        }

        #[test]
        fn requested_beats_default_profile() {
            let config = Config {
                default_profile: Some("git bash".to_owned()),
                ..Config::default()
            };
            assert_eq!(resolve(&sys(), None, &config).0, "Git Bash");
            assert_eq!(
                resolve(&sys(), Some("Command Prompt"), &config).0,
                "Command Prompt"
            );
        }

        #[test]
        fn unknown_name_warns_and_uses_the_rule() {
            let (name, warnings) = resolve(&sys(), Some("No existe"), &Config::default());
            assert_eq!(name, "PowerShell");
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0].path, "--profile");
            let config = Config {
                default_profile: Some("Nope".to_owned()),
                ..Config::default()
            };
            let (_, warnings) = resolve(&sys(), None, &config);
            assert_eq!(warnings[0].path, "default_profile");
        }

        #[test]
        fn saved_profiles_resolve_by_name() {
            let config = Config::default();
            let got = resolve_saved_with(
                &sys().file(r"C:\Windows\System32\wsl.exe"),
                &["powershell", "Git Bash", "WSL: Debian", "Gone"],
                &config,
                true,
            );
            let names: Vec<Option<&str>> = got
                .iter()
                .map(|p| p.as_ref().map(|p| p.name.as_str()))
                .collect();
            assert_eq!(
                names,
                [
                    Some("PowerShell"),
                    Some("Git Bash"),
                    Some("WSL: Debian"),
                    None
                ]
            );
        }

        #[test]
        fn wsl_profile_by_name_without_listing() {
            let with_wsl = sys().file(r"C:\Windows\System32\wsl.exe");
            let config = Config {
                default_profile: Some("wsl: Ubuntu".to_owned()),
                ..Config::default()
            };
            let mut warnings = Vec::new();
            let p = resolve_with(&with_wsl, None, &config, true, &mut warnings);
            assert!(warnings.is_empty());
            assert_eq!(p.name, "WSL: Ubuntu");
            assert_eq!(p.command, PathBuf::from(r"C:\Windows\System32\wsl.exe"));
            assert_eq!(p.args, ["-d", "Ubuntu"]);
            assert!(!p.integrates());
            // Without wsl.exe the name is unknown.
            let (name, warnings) = resolve(&sys(), None, &config);
            assert_eq!(name, "PowerShell");
            assert_eq!(warnings.len(), 1);
        }

        #[test]
        fn hidden_profiles_are_skipped() {
            let mut hide = user("PowerShell", None);
            hide.hidden = true;
            let config = Config {
                profiles: vec![hide],
                ..Config::default()
            };
            assert_eq!(resolve(&sys(), None, &config).0, "Windows PowerShell");
            let (name, warnings) = resolve(&sys(), Some("PowerShell"), &config);
            assert_eq!(name, "Windows PowerShell");
            assert_eq!(warnings.len(), 1);
        }

        #[test]
        fn user_profile_named_like_a_detected_one_is_launched() {
            let mut own = user("PowerShell", Some("pwsh.exe"));
            own.cwd = Some("~/dev".to_owned());
            let config = Config {
                profiles: vec![own],
                ..Config::default()
            };
            let mut warnings = Vec::new();
            let p = resolve_with(&sys(), None, &config, true, &mut warnings);
            assert!(!p.detected);
            assert_eq!(p.cwd, Some(PathBuf::from(r"C:\Users\me\dev")));
        }
    }

    #[cfg(not(windows))]
    mod unix {
        use super::*;

        fn sys() -> FakeSystem {
            FakeSystem::default()
                .var("SHELL", "/usr/bin/zsh")
                .text("/etc/shells", "/bin/bash\n/usr/bin/zsh\n")
                .file("/bin/bash")
                .file("/usr/bin/zsh")
                .home("/home/me")
        }

        #[test]
        fn platform_rule_uses_shell() {
            let mut warnings = Vec::new();
            let p = resolve_with(&sys(), None, &Config::default(), true, &mut warnings);
            assert_eq!(p.name, "zsh");
            let bare = FakeSystem::default();
            let p = resolve_with(&bare, None, &Config::default(), true, &mut warnings);
            assert_eq!(p.command, PathBuf::from("/bin/sh"));
            // $SHELL pointing at a file that is gone still launches it.
            let gone = FakeSystem::default().var("SHELL", "/opt/ksh");
            let p = resolve_with(&gone, None, &Config::default(), true, &mut warnings);
            assert_eq!(p.command, PathBuf::from("/opt/ksh"));
            assert!(warnings.is_empty());
        }

        #[test]
        fn default_profile_and_unknown_name() {
            let config = Config {
                default_profile: Some("BASH".to_owned()),
                ..Config::default()
            };
            let mut warnings = Vec::new();
            let p = resolve_with(&sys(), None, &config, true, &mut warnings);
            assert_eq!(p.name, "bash");
            let p = resolve_with(&sys(), Some("No existe"), &config, true, &mut warnings);
            assert_eq!(p.name, "zsh");
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0].path, "--profile");
        }
    }
}
