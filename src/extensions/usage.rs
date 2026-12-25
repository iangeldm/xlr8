//! What each extension is using now (SPEC 42): its threads, processes and
//! their memory, connections and data. Measured on a short-lived thread,
//! only while the Extensions view shows it.

use std::collections::HashMap;

use super::{ExtensionId, threads};
use crate::project::ports::{self, Process};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessUsage {
    pub name: String,
    pub pid: u32,
    /// `None`: the system does not let xlr8 read it.
    pub rss_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionUsage {
    pub threads: u32,
    pub processes: Vec<ProcessUsage>,
    pub connections: u32,
    pub data_bytes: u64,
}

/// What only the app knows, taken before measuring.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// Processes of an extension that it did not start through
    /// [`threads::hold_process`].
    pub processes: Vec<(ExtensionId, u32)>,
    pub connections: [u32; ExtensionId::COUNT],
    pub data_bytes: [u64; ExtensionId::COUNT],
    /// The browser panel has a page.
    pub page_open: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    of: [ExtensionUsage; ExtensionId::COUNT],
    /// Threads that several extensions use.
    shared_threads: u32,
    page_open: bool,
}

/// The processes of the system's webview.
fn is_webview(name: &str) -> bool {
    name.eq_ignore_ascii_case("msedgewebview2.exe") || name.starts_with("WebKit")
}

/// Measures now. It lists the processes of the machine: not for the UI
/// thread.
pub fn measure(known: Known) -> Usage {
    let mut usage = Usage {
        shared_threads: threads::live_shared() as u32,
        page_open: known.page_open,
        ..Usage::default()
    };
    for &id in ExtensionId::ALL {
        let of = &mut usage.of[id as usize];
        of.threads = threads::live(id) as u32;
        of.connections = known.connections[id as usize];
        of.data_bytes = known.data_bytes[id as usize];
    }
    let mut roots = known.processes;
    roots.extend(threads::processes());
    if roots.is_empty() && !known.page_open {
        return usage;
    }
    match ports::processes() {
        Ok(mut processes) => {
            for (id, process) in trees(&mut processes, roots, std::process::id()) {
                usage.of[id as usize].processes.push(process);
            }
        }
        Err(err) => log::debug!("extensions: {err}"),
    }
    for of in &mut usage.of {
        for process in &mut of.processes {
            process.rss_bytes = crate::usage::memory_of(process.pid);
        }
        of.processes
            .sort_by(|a, b| (&a.name, a.pid).cmp(&(&b.name, b.pid)));
    }
    usage
}

/// The processes of `roots` with everything they started, and those of the
/// webview, which `app` starts itself.
fn trees(
    processes: &mut HashMap<u32, Process>,
    mut roots: Vec<(ExtensionId, u32)>,
    app: u32,
) -> Vec<(ExtensionId, ProcessUsage)> {
    let of_app = processes.iter().filter(|(_, p)| p.parent == app);
    let webview = of_app.filter(|(_, p)| is_webview(&p.name));
    roots.extend(webview.map(|(&pid, _)| (ExtensionId::Browser, pid)));
    let root = |pid| roots.iter().find(|(_, at)| *at == pid).map(|(id, _)| *id);
    let found: Vec<u32> = processes
        .keys()
        .copied()
        .filter(|&pid| ports::ancestor(pid, processes, root).is_some())
        .collect();
    // When each one started tells a parent from one that took its number.
    for &pid in &found {
        ports::date(processes, pid);
    }
    found
        .into_iter()
        .filter_map(|pid| {
            let id = ports::ancestor(pid, processes, root)?;
            let name = processes.get(&pid)?.name.clone();
            let process = ProcessUsage {
                name,
                pid,
                rss_bytes: None,
            };
            Some((id, process))
        })
        .collect()
}

fn count(n: u32, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        _ => format!("{n} {one}s"),
    }
}

impl Usage {
    pub fn of(&self, id: ExtensionId) -> &ExtensionUsage {
        &self.of[id as usize]
    }

    /// What the view says about `id`; nothing when it is idle.
    pub fn lines(&self, id: ExtensionId) -> Vec<String> {
        let of = self.of(id);
        let mut lines = Vec::new();
        if of.threads > 0 {
            lines.push(count(of.threads, "thread"));
        }
        // Several with one name go together.
        for group in of.processes.chunk_by(|a, b| a.name == b.name) {
            let mut line = group[0].name.clone();
            if group.len() > 1 {
                line = format!("{} processes of {line}", group.len());
            }
            let known: Vec<u64> = group.iter().filter_map(|p| p.rss_bytes).collect();
            if !known.is_empty() {
                let memory = crate::usage::format_bytes(known.iter().sum());
                line = format!("{line} \u{b7} {memory} of memory");
            }
            lines.push(line);
        }
        if of.connections > 0 {
            lines.push(match id {
                // One at a time.
                ExtensionId::Remote => "1 device connected".to_owned(),
                _ => count(of.connections, "open connection"),
            });
        }
        if of.data_bytes > 0 {
            let size = crate::usage::format_bytes(of.data_bytes);
            lines.push(match id {
                ExtensionId::Sql => format!("{size} of results"),
                _ => format!("{size} of responses"),
            });
        }
        // The webview of macOS is not among the children of xlr8.
        if id == ExtensionId::Browser && self.page_open && of.processes.is_empty() {
            lines.push("Page open".to_owned());
        }
        let shares = matches!(
            id,
            ExtensionId::Api | ExtensionId::Browser | ExtensionId::Ssh
        );
        if shares && self.shared_threads > 0 {
            let threads = count(self.shared_threads, "thread");
            lines.push(format!("{threads} that looks for local servers, shared"));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(parent: u32, name: &str, started: u64) -> Process {
        Process {
            parent,
            name: name.to_owned(),
            started: Some(started),
        }
    }

    #[test]
    fn extension_usage_finds_the_processes_of_each_one() {
        // Numbers no real process has: nothing is asked about them.
        const APP: u32 = 4_000_000_000;
        let mut processes: HashMap<u32, Process> = [
            (APP, process(1, "xlr8", 10)),
            (APP + 1, process(APP, "cmd.exe", 20)),
            (APP + 2, process(APP + 1, "node.exe", 21)),
            // Its parent's number belongs to the server now.
            (APP + 3, process(APP + 1, "old", 5)),
            (APP + 4, process(APP, "msedgewebview2.exe", 30)),
            (APP + 5, process(APP + 4, "msedgewebview2.exe", 31)),
            // The user's own, in a terminal.
            (APP + 6, process(APP, "pwsh.exe", 11)),
            (APP + 7, process(APP + 6, "msedgewebview2.exe", 12)),
        ]
        .into();
        let roots = vec![(ExtensionId::LanguageServers, APP + 1)];
        let mut found: Vec<(ExtensionId, u32)> = trees(&mut processes, roots, APP)
            .into_iter()
            .map(|(id, p)| (id, p.pid - APP))
            .collect();
        found.sort_by_key(|(_, pid)| *pid);
        let (lsp, web) = (ExtensionId::LanguageServers, ExtensionId::Browser);
        assert_eq!(found, [(lsp, 1), (lsp, 2), (web, 4), (web, 5)]);
    }

    #[test]
    fn extension_usage_measures_a_real_process() {
        let mut command = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" });
        let args: &[&str] = if cfg!(windows) {
            &["-n", "30", "127.0.0.1"]
        } else {
            &["30"]
        };
        command.args(args).stdout(std::process::Stdio::null());
        let mut child = command.spawn().expect("a process");
        let held = threads::hold_process(ExtensionId::Linters, child.id());
        let usage = measure(Known::default());
        let of = usage.of(ExtensionId::Linters);
        let found = of.processes.iter().find(|p| p.pid == child.id());
        let memory = found.expect("the process").rss_bytes;
        let _ = child.kill();
        let _ = child.wait();
        drop(held);
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            assert!(memory.is_some_and(|bytes| bytes > 0), "{memory:?}");
        }
        assert_eq!(measure(Known::default()), Usage::default());
    }

    #[test]
    fn extension_usage_says_it_in_words() {
        assert!(Usage::default().lines(ExtensionId::Sql).is_empty());
        let mut usage = Usage {
            shared_threads: 1,
            ..Usage::default()
        };
        assert!(usage.lines(ExtensionId::Sql).is_empty());
        let shared = "1 thread that looks for local servers, shared";
        assert_eq!(usage.lines(ExtensionId::Api), [shared]);
        let web = |pid, rss_bytes| ProcessUsage {
            name: "web".to_owned(),
            pid,
            rss_bytes,
        };
        let mb = 1024 * 1024;
        usage.of[ExtensionId::Sql as usize] = ExtensionUsage {
            threads: 2,
            processes: vec![web(1, Some(3 * mb)), web(2, None), web(3, Some(mb))],
            connections: 1,
            data_bytes: 5 * mb,
        };
        let expected = [
            "2 threads",
            "3 processes of web \u{b7} 4 MB of memory",
            "1 open connection",
            "5 MB of results",
        ];
        assert_eq!(usage.lines(ExtensionId::Sql), expected);
        usage.of[ExtensionId::Remote as usize].connections = 1;
        assert_eq!(usage.lines(ExtensionId::Remote), ["1 device connected"]);
        usage.page_open = true;
        assert_eq!(usage.lines(ExtensionId::Browser), ["Page open", shared]);
    }
}
