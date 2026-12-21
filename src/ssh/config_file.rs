//! `~/.ssh/config`, read when a list of hosts opens (SPEC 36): the aliases
//! become profiles; `ssh` itself applies everything else. Also finds the
//! `ssh` program.
//!
//! Nothing here runs at startup or on the UI thread.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::config::ssh::SshGlobal;

/// Levels of `Include` followed.
const MAX_DEPTH: usize = 8;
/// Bytes read in total, over every file.
const MAX_BYTES: usize = 1024 * 1024;

/// A `Host` alias without wildcards. `host_name`, `user` and `port` are only
/// shown: `ssh` reads them again from the file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SshHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
}

/// What the `ssh-config` thread found.
#[derive(Debug, Clone, Default)]
pub struct SshScan {
    pub hosts: Vec<SshHost>,
    /// The `ssh` program; `None` when there is none.
    pub program: Option<PathBuf>,
}

/// Finds `ssh` and reads the hosts of `~/.ssh/config` (unless
/// `ssh.read_ssh_config` is off).
pub fn scan(global: &SshGlobal, home: Option<&Path>) -> SshScan {
    let program = find_program(global.command.as_deref(), home);
    let hosts = home
        .filter(|_| global.read_ssh_config)
        .map(read_hosts)
        .unwrap_or_default();
    SshScan { hosts, program }
}

/// The `ssh` program: `command` (`ssh.command`) if given, else `ssh` in
/// `PATH`, else on Windows the one of System32.
pub fn find_program(command: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(command) = command {
        let path = crate::shell::profiles::expand_home(command, home);
        if path.components().count() > 1 {
            return path.is_file().then_some(path);
        }
        return in_path(command);
    }
    in_path("ssh").or_else(system_ssh)
}

fn in_path(name: &str) -> Option<PathBuf> {
    let dirs = std::env::var_os("PATH")?;
    let exe = cfg!(windows) && Path::new(name).extension().is_none();
    std::env::split_paths(&dirs)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| {
            if exe {
                dir.join(format!("{name}.exe"))
            } else {
                dir.join(name)
            }
        })
        .find(|path| path.is_file())
}

#[cfg(windows)]
fn system_ssh() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(root).join("System32\\OpenSSH\\ssh.exe");
    path.is_file().then_some(path)
}

#[cfg(not(windows))]
fn system_ssh() -> Option<PathBuf> {
    None
}

/// The hosts of `<home>/.ssh/config` and its `Include`s, in file order, each
/// alias once. No file: none.
pub fn read_hosts(home: &Path) -> Vec<SshHost> {
    let mut parser = Parser {
        home: home.to_path_buf(),
        hosts: Vec::new(),
        block: Vec::new(),
        open: Vec::new(),
        left: MAX_BYTES,
    };
    parser.file(&home.join(".ssh").join("config"), 0);
    parser.hosts
}

struct Parser {
    home: PathBuf,
    hosts: Vec<SshHost>,
    /// Indices in `hosts` of the aliases of the open `Host` block; empty
    /// outside one, in a `Match` block or in one with only patterns.
    block: Vec<usize>,
    /// The files being read: an `Include` of one of them is a cycle.
    open: Vec<PathBuf>,
    left: usize,
}

impl Parser {
    fn file(&mut self, path: &Path, depth: usize) {
        if self.left == 0 || self.open.iter().any(|open| open == path) {
            return;
        }
        let mut bytes = Vec::new();
        let read = fs::File::open(path)
            .and_then(|file| file.take(self.left as u64).read_to_end(&mut bytes));
        if let Err(err) = read {
            log::debug!("ssh config {}: {err}", path.display());
            return;
        }
        self.left -= bytes.len().min(self.left);
        self.open.push(path.to_path_buf());
        for line in String::from_utf8_lossy(&bytes).lines() {
            self.line(line, depth);
        }
        self.open.pop();
    }

    fn line(&mut self, line: &str, depth: usize) {
        let mut words = words(line).into_iter();
        let Some(key) = words.next() else {
            return;
        };
        let values: Vec<String> = words.collect();
        match key.to_ascii_lowercase().as_str() {
            "host" => self.open_block(&values),
            "match" => self.block.clear(),
            "include" if depth < MAX_DEPTH => {
                for value in &values {
                    for path in self.expand(value) {
                        self.file(&path, depth + 1);
                    }
                }
            }
            "hostname" => self.set(&values, |host, value| {
                host.host_name.get_or_insert_with(|| value.to_owned());
            }),
            "user" => self.set(&values, |host, value| {
                host.user.get_or_insert_with(|| value.to_owned());
            }),
            "port" => self.set(&values, |host, value| {
                if host.port.is_none() {
                    host.port = value.parse().ok();
                }
            }),
            _ => {}
        }
    }

    fn open_block(&mut self, patterns: &[String]) {
        self.block.clear();
        for alias in patterns {
            if alias.contains(['*', '?', '!']) || !crate::config::ssh::valid_name(alias) {
                continue;
            }
            let index = self.hosts.iter().position(|h| h.alias == *alias);
            let index = index.unwrap_or_else(|| {
                self.hosts.push(SshHost {
                    alias: alias.clone(),
                    ..SshHost::default()
                });
                self.hosts.len() - 1
            });
            self.block.push(index);
        }
    }

    fn set(&mut self, values: &[String], apply: impl Fn(&mut SshHost, &str)) {
        let Some(value) = values.first() else {
            return;
        };
        for &index in &self.block {
            apply(&mut self.hosts[index], value);
        }
    }

    /// The files of an `Include` argument: relative to `~/.ssh`, with `*`
    /// and `?` in any component, sorted as `ssh` reads them.
    fn expand(&self, value: &str) -> Vec<PathBuf> {
        let path = crate::shell::profiles::expand_home(value, Some(&self.home));
        let path = if path.is_absolute() {
            path
        } else {
            self.home.join(".ssh").join(path)
        };
        let mut found = vec![PathBuf::new()];
        for part in path.components() {
            let name = part.as_os_str().to_string_lossy();
            if !name.contains(['*', '?']) {
                for base in &mut found {
                    base.push(part);
                }
                continue;
            }
            let mut next = Vec::new();
            for base in &found {
                let Ok(entries) = fs::read_dir(base) else {
                    continue;
                };
                let mut matched: Vec<PathBuf> = entries
                    .flatten()
                    .filter(|entry| glob(&name, &entry.file_name().to_string_lossy()))
                    .map(|entry| entry.path())
                    .collect();
                matched.sort();
                next.extend(matched);
            }
            found = next;
        }
        found
    }
}

/// The words of a line: spaces or one `=` separate, `"…"` groups, `#`
/// starts a comment.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted && word.is_empty() => break,
            c if !quoted && (c.is_whitespace() || (c == '=' && words.len() < 2)) => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Whether `name` matches `pattern` (`*` any run, `?` one character). A
/// leading dot only matches a literal one.
fn glob(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j) = (0, 0);
    let mut star = None;
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) && p[i] != '*' {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((at, from)) = star {
            i = at + 1;
            j = from + 1;
            star = Some((at, from + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "xlr8-sshcfg-{tag}-{}",
                crate::shell::integration::new_nonce()
            ));
            fs::create_dir_all(dir.join(".ssh")).expect("temp dir");
            Self(dir)
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(".ssh").join(name);
            fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            fs::write(path, text).expect("write");
        }

        fn aliases(&self) -> Vec<String> {
            read_hosts(&self.0).into_iter().map(|h| h.alias).collect()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn aliases_wildcards_and_match() {
        let home = Home::new("basic");
        home.write(
            "config",
            "# comment\nHost web db\n  HostName 10.0.0.1\n  User=me\n  Port 2200\n\
             Host *.corp !bad q?\n  User all\nMatch host x\n  User nobody\n\
             host \"quoted\" # trailing\n",
        );
        let hosts = read_hosts(&home.0);
        let aliases: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, ["web", "db", "quoted"]);
        assert_eq!(hosts[0].host_name.as_deref(), Some("10.0.0.1"));
        assert_eq!(hosts[1].user.as_deref(), Some("me"));
        assert_eq!(hosts[0].port, Some(2200));
        assert_eq!(hosts[2].user, None);
    }

    #[test]
    fn includes_relative_glob_and_cycle() {
        let home = Home::new("include");
        home.write("config", "Include one conf.d/*.conf missing\nHost last\n");
        home.write("one", "Host one\nInclude config\n");
        home.write("conf.d/b.conf", "Host b\n");
        home.write("conf.d/a.conf", "Host a\n");
        home.write("conf.d/skip.txt", "Host skip\n");
        assert_eq!(home.aliases(), ["one", "a", "b", "last"]);
    }

    #[test]
    fn stops_at_one_megabyte() {
        let home = Home::new("big");
        let mut text = "Host first\n".to_owned();
        text.push_str(&"#".repeat(MAX_BYTES));
        text.push_str("\nHost beyond\n");
        home.write("config", &text);
        assert_eq!(home.aliases(), ["first"]);
    }

    #[test]
    fn no_file_no_hosts() {
        assert!(Home::new("none").aliases().is_empty());
    }
}
