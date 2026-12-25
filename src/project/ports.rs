//! Listening TCP ports and their processes (SPEC 32). Read with each
//! system's own API on `project-io`; no crate, no shell.

use std::collections::HashMap;
use std::net::IpAddr;

use crate::event::TabId;

/// A socket in the listen state, as the system reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub port: u16,
    pub address: IpAddr,
    /// `None`: not readable with this user's permissions.
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Process {
    pub parent: u32,
    pub name: String,
    /// When it started, in the system's own units; it guards against a PID
    /// being reused.
    pub started: Option<u64>,
}

/// What one scan saw.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub listeners: Vec<Listener>,
    pub processes: HashMap<u32, Process>,
}

/// One row of the Ports section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListeningPort {
    pub port: u16,
    pub address: IpAddr,
    pub pid: Option<u32>,
    pub started: Option<u64>,
    /// `Unknown process` without permission to read it.
    pub process: String,
    /// The xlr8 terminal that launched it.
    pub tab: Option<TabId>,
}

/// The terminals a port may belong to.
#[derive(Debug, Clone, Default)]
pub struct Terminals {
    /// Each terminal's shell process.
    pub shells: Vec<(TabId, u32)>,
    /// Ports whose URL a terminal printed.
    pub detected: Vec<(TabId, u16)>,
}

/// Parents followed before giving up.
const MAX_DEPTH: usize = 64;

/// The terminal whose shell `pid` descends from.
fn owner(pid: u32, snapshot: &Snapshot, terminals: &Terminals) -> Option<TabId> {
    let shells = &terminals.shells;
    ancestor(pid, &snapshot.processes, |at| {
        shells
            .iter()
            .find(|(_, shell)| *shell == at)
            .map(|(tab, _)| *tab)
    })
}

/// What `found` says of `pid` or of the closest process it descends from. A
/// parent younger than its child is a reused PID and ends the chain.
pub fn ancestor<T>(
    pid: u32,
    processes: &HashMap<u32, Process>,
    found: impl Fn(u32) -> Option<T>,
) -> Option<T> {
    let mut at = pid;
    for _ in 0..MAX_DEPTH {
        if let Some(found) = found(at) {
            return Some(found);
        }
        let process = processes.get(&at)?;
        let parent = processes.get(&process.parent);
        let reused = parent
            .and_then(|p| p.started)
            .zip(process.started)
            .is_some_and(|(parent, child)| parent > child);
        if reused || process.parent == at || process.parent == 0 {
            return None;
        }
        at = process.parent;
    }
    None
}

/// The rows: one per port and process (IPv4 and IPv6 together), by port.
/// Without `show_all`, only those of xlr8's terminals.
pub fn rows(snapshot: &Snapshot, terminals: &Terminals, show_all: bool) -> Vec<ListeningPort> {
    let mut out: Vec<ListeningPort> = Vec::new();
    let mut listeners: Vec<&Listener> = snapshot.listeners.iter().collect();
    // IPv4 first: its address is the one shown.
    listeners.sort_by_key(|l| (l.port, l.pid, l.address));
    for listener in listeners {
        if out
            .iter()
            .any(|r| r.port == listener.port && r.pid == listener.pid)
        {
            continue;
        }
        let process = listener.pid.and_then(|pid| snapshot.processes.get(&pid));
        let tab = listener
            .pid
            .and_then(|pid| owner(pid, snapshot, terminals))
            .or_else(|| {
                terminals
                    .detected
                    .iter()
                    .find(|(_, port)| *port == listener.port)
                    .map(|(tab, _)| *tab)
            });
        if tab.is_none() && !show_all {
            continue;
        }
        out.push(ListeningPort {
            port: listener.port,
            address: listener.address,
            pid: listener.pid,
            started: process.and_then(|p| p.started),
            process: process.map_or_else(|| "Unknown process".to_owned(), |p| p.name.clone()),
            tab,
        });
    }
    out
}

/// A listening socket of `/proc/net/tcp` or `tcp6`.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
struct ProcSocket {
    port: u16,
    address: IpAddr,
    inode: u64,
}

/// The listeners (state `0A`) of a `/proc/net/tcp{,6}` table. Addresses are
/// hex words in the machine's byte order.
#[cfg(any(target_os = "linux", test))]
fn parse_proc_tcp(text: &str) -> Vec<ProcSocket> {
    let address = |hex: &str| -> Option<IpAddr> {
        let word = |i: usize| {
            let part = hex.get(i * 8..i * 8 + 8)?;
            u32::from_str_radix(part, 16).ok().map(u32::to_le_bytes)
        };
        match hex.len() {
            8 => Some(IpAddr::from(word(0)?)),
            32 => {
                let mut bytes = [0u8; 16];
                for i in 0..4 {
                    bytes[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
                }
                Some(IpAddr::from(bytes))
            }
            _ => None,
        }
    };
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.get(3) != Some(&"0A") {
                return None;
            }
            let (host, port) = fields.get(1)?.split_once(':')?;
            Some(ProcSocket {
                port: u16::from_str_radix(port, 16).ok()?,
                address: address(host)?,
                inode: fields.get(9)?.parse().ok()?,
            })
        })
        .collect()
}

/// `pid (name) state ppid … starttime …`; the name may hold spaces and
/// parentheses.
#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat(text: &str) -> Option<Process> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let name = text.get(open + 1..close)?.to_owned();
    let mut rest = text.get(close + 1..)?.split_whitespace();
    let parent = rest.nth(1)?.parse().ok()?;
    // Field 22; the parent was field 4.
    let started = rest.nth(17).and_then(|s| s.parse().ok());
    Some(Process {
        parent,
        name,
        started,
    })
}

/// `lsof -F pn`: `p<pid>` lines, each followed by its `n<address>:<port>`.
#[cfg(any(all(unix, not(target_os = "linux")), test))]
fn parse_lsof(text: &str) -> Vec<Listener> {
    let mut pid = None;
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse().ok();
        } else if let Some(value) = line.strip_prefix('n')
            && let Some((host, port)) = value.rsplit_once(':')
            && let Ok(port) = port.parse()
        {
            let host = host.trim_start_matches('[').trim_end_matches(']');
            // `*` is every address of either family.
            let address = host
                .parse()
                .unwrap_or(IpAddr::from(std::net::Ipv4Addr::UNSPECIFIED));
            out.push(Listener { port, address, pid });
        }
    }
    out
}

/// `ps -A -o pid=,ppid=,lstart=,comm=` in the C locale: `lstart` is
/// `Mon Dec  7 10:00:00 2026`.
#[cfg(any(all(unix, not(target_os = "linux")), test))]
fn parse_ps(text: &str) -> HashMap<u32, Process> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let line_of = |line: &str| -> Option<(u32, Process)> {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let pid = fields.first()?.parse().ok()?;
        let parent = fields.get(1)?.parse().ok()?;
        let month = MONTHS.iter().position(|m| Some(m) == fields.get(3))? as u64 + 1;
        let day: u64 = fields.get(4)?.parse().ok()?;
        let time: String = fields.get(5)?.split(':').collect();
        let time: u64 = time.parse().ok()?;
        let year: u64 = fields.get(6)?.parse().ok()?;
        // Comparable and unique to the second: YYYYMMDDhhmmss.
        let started = (year * 10_000 + month * 100 + day) * 1_000_000 + time;
        // The command is the rest of the line, a path that may hold spaces.
        let command = fields.get(7..)?.join(" ");
        let name = command.rsplit('/').next().unwrap_or_default().to_owned();
        Some((
            pid,
            Process {
                parent,
                name,
                started: Some(started),
            },
        ))
    };
    text.lines().filter_map(line_of).collect()
}

/// Processes `Kill` is never offered for: the system's, xlr8 itself and WSL's
/// relay (killing it drops every forwarded port).
pub fn protected(pid: u32, name: &str) -> bool {
    matches!(pid, 0 | 1 | 4)
        || pid == std::process::id()
        || name.eq_ignore_ascii_case("wslrelay.exe")
}

/// Why a kill did nothing.
pub const PID_REUSED: &str = "That process is gone: its PID belongs to another one now";

/// Ends the process `pid`, only if it still is the one that started at
/// `started`. `force` (Unix) sends `SIGKILL` instead of `SIGTERM`; Windows
/// always terminates. Only that process, not its tree.
pub fn kill(pid: u32, started: u64, force: bool) -> Result<(), String> {
    if protected(pid, "") {
        return Err("xlr8 does not kill that process".to_owned());
    }
    platform::kill(pid, started, force)
}

#[cfg(unix)]
fn signal(pid: u32, force: bool) -> Result<(), String> {
    // A pid of 0 or below would signal a whole group.
    let Some(pid) = libc::pid_t::try_from(pid).ok().filter(|&p| p > 1) else {
        return Err("Invalid process".to_owned());
    };
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: a plain syscall on a positive pid.
    if unsafe { libc::kill(pid, signal) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// Every process of the machine. Windows does not say when each one started:
/// [`date`] asks it.
pub fn processes() -> Result<HashMap<u32, Process>, String> {
    platform::processes()
}

/// Reads when `pid` and those it descends from started, if it is not known.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn date(processes: &mut HashMap<u32, Process>, pid: u32) {
    #[cfg(windows)]
    platform::date(processes, pid);
}

/// Every listening port of the machine.
pub fn scan() -> Result<Snapshot, String> {
    platform::scan()
}

#[cfg(windows)]
mod platform {
    use std::collections::HashMap;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        TerminateProcess,
    };

    use super::{Listener, Process, Snapshot};

    pub fn scan() -> Result<Snapshot, String> {
        let mut listeners = Vec::new();
        for row in table::<MIB_TCPROW_OWNER_PID>(u32::from(AF_INET))? {
            listeners.push(Listener {
                port: port(row.dwLocalPort),
                address: IpAddr::V4(Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes())),
                pid: Some(row.dwOwningPid),
            });
        }
        for row in table::<MIB_TCP6ROW_OWNER_PID>(u32::from(AF_INET6))? {
            listeners.push(Listener {
                port: port(row.dwLocalPort),
                address: IpAddr::V6(Ipv6Addr::from(row.ucLocalAddr)),
                pid: Some(row.dwOwningPid),
            });
        }
        let mut processes = processes()?;
        // Start times only of the listeners and their ancestors.
        for listener in &listeners {
            date(&mut processes, listener.pid.unwrap_or(0));
        }
        Ok(Snapshot {
            listeners,
            processes,
        })
    }

    pub fn date(processes: &mut HashMap<u32, Process>, pid: u32) {
        let mut at = pid;
        for _ in 0..super::MAX_DEPTH {
            let Some(process) = processes.get_mut(&at) else {
                break;
            };
            if process.started.is_some() {
                break;
            }
            process.started = started(at);
            at = process.parent;
        }
    }

    /// The port is in network byte order in the low 16 bits.
    fn port(raw: u32) -> u16 {
        u16::from_be(raw as u16)
    }

    /// The rows of a TCP listener table: a `u32` count, then the rows.
    fn table<Row: Copy>(family: u32) -> Result<Vec<Row>, String> {
        let mut size = 0u32;
        let mut buffer: Vec<u32> = Vec::new();
        for _ in 0..4 {
            // SAFETY: `buffer` holds at least `size` bytes, aligned to 4, or
            // is null while the size is asked for.
            let status = unsafe {
                GetExtendedTcpTable(
                    if buffer.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        buffer.as_mut_ptr().cast()
                    },
                    &mut size,
                    0,
                    family,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            // ERROR_INSUFFICIENT_BUFFER: grow and ask again.
            if status == 0 && !buffer.is_empty() {
                let count = buffer.first().copied().unwrap_or(0) as usize;
                let bytes = buffer.len() * 4;
                let fits = bytes.saturating_sub(4) / std::mem::size_of::<Row>();
                // SAFETY: the rows start right after the count (both row
                // types are 4-byte aligned) and only those inside the buffer
                // are read.
                let rows = unsafe {
                    std::slice::from_raw_parts(
                        buffer.as_ptr().add(1).cast::<Row>(),
                        count.min(fits),
                    )
                };
                return Ok(rows.to_vec());
            }
            if status != 0 && status != 122 {
                return Err(format!("Cannot list the TCP ports (error {status})"));
            }
            buffer = vec![0; (size as usize).div_ceil(4).max(1)];
        }
        Err("Cannot list the TCP ports".to_owned())
    }

    pub fn processes() -> Result<HashMap<u32, Process>, String> {
        // SAFETY: the snapshot handle is checked and closed; `entry` has its
        // size set as the API asks.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err("Cannot list the processes".to_owned());
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut out = HashMap::new();
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                out.insert(
                    entry.th32ProcessID,
                    Process {
                        parent: entry.th32ParentProcessID,
                        name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                        started: None,
                    },
                );
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
            Ok(out)
        }
    }

    /// Creation time, as a `FILETIME` number.
    fn started(pid: u32) -> Option<u64> {
        // SAFETY: the handle is checked and closed.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let out = created(handle);
            CloseHandle(handle);
            out
        }
    }

    /// # Safety
    /// `handle` is an open process handle with query access.
    unsafe fn created(handle: isize) -> Option<u64> {
        // SAFETY: the four times are written into stack values.
        unsafe {
            let mut creation: FILETIME = std::mem::zeroed();
            let mut exit: FILETIME = std::mem::zeroed();
            let mut kernel: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            (ok != 0).then(|| {
                (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime)
            })
        }
    }

    pub fn kill(pid: u32, expected: u64, _force: bool) -> Result<(), String> {
        // SAFETY: the handle is checked and closed. The start time is read
        // through the same handle that terminates, so the PID cannot change
        // in between.
        unsafe {
            let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
            let handle = OpenProcess(access, 0, pid);
            if handle == 0 {
                return Err(match started(pid) {
                    Some(now) if now == expected => "Permission denied".to_owned(),
                    _ => super::PID_REUSED.to_owned(),
                });
            }
            let result = if created(handle) != Some(expected) {
                Err(super::PID_REUSED.to_owned())
            } else if TerminateProcess(handle, 1) == 0 {
                Err("Permission denied".to_owned())
            } else {
                Ok(())
            };
            CloseHandle(handle);
            result
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::collections::{HashMap, HashSet};
    use std::fs;

    use super::{Listener, Process, Snapshot, parse_proc_stat, parse_proc_tcp};

    pub fn kill(pid: u32, expected: u64, force: bool) -> Result<(), String> {
        let now = fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|t| parse_proc_stat(&t))
            .and_then(|p| p.started);
        if now != Some(expected) {
            return Err(super::PID_REUSED.to_owned());
        }
        super::signal(pid, force)
    }

    pub fn processes() -> Result<HashMap<u32, Process>, String> {
        let entries = fs::read_dir("/proc").map_err(|e| format!("Cannot list /proc: {e}"))?;
        let process = |entry: fs::DirEntry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
            Some((pid, parse_proc_stat(&stat)?))
        };
        Ok(entries.filter_map(Result::ok).filter_map(process).collect())
    }

    pub fn scan() -> Result<Snapshot, String> {
        let mut sockets = Vec::new();
        for (file, required) in [("/proc/net/tcp", true), ("/proc/net/tcp6", false)] {
            match fs::read_to_string(file) {
                Ok(text) => sockets.extend(parse_proc_tcp(&text)),
                Err(err) if required => return Err(format!("Cannot read {file}: {err}")),
                Err(_) => {}
            }
        }
        let wanted: HashSet<u64> = sockets.iter().map(|s| s.inode).collect();
        let mut owners: HashMap<u64, u32> = HashMap::new();
        let mut snapshot = Snapshot::default();
        let entries = fs::read_dir("/proc").map_err(|e| format!("Cannot list /proc: {e}"))?;
        for entry in entries.filter_map(Result::ok) {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            let dir = entry.path();
            if let Some(process) = fs::read_to_string(dir.join("stat"))
                .ok()
                .and_then(|t| parse_proc_stat(&t))
            {
                snapshot.processes.insert(pid, process);
            }
            // Another user's descriptors cannot be read: those ports stay
            // without a process.
            let Ok(descriptors) = fs::read_dir(dir.join("fd")) else {
                continue;
            };
            for fd in descriptors.filter_map(Result::ok) {
                let Ok(target) = fs::read_link(fd.path()) else {
                    continue;
                };
                let inode = target
                    .to_str()
                    .and_then(|t| t.strip_prefix("socket:["))
                    .and_then(|t| t.strip_suffix(']'))
                    .and_then(|t| t.parse::<u64>().ok());
                if let Some(inode) = inode
                    && wanted.contains(&inode)
                {
                    owners.entry(inode).or_insert(pid);
                }
            }
        }
        snapshot.listeners = sockets
            .into_iter()
            .map(|s| Listener {
                port: s.port,
                address: s.address,
                pid: owners.get(&s.inode).copied(),
            })
            .collect();
        Ok(snapshot)
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod platform {
    use std::collections::HashMap;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::{Process, Snapshot, parse_lsof, parse_ps};

    const TIMEOUT: Duration = Duration::from_secs(2);

    pub fn kill(pid: u32, expected: u64, force: bool) -> Result<(), String> {
        if processes()?.get(&pid).and_then(|p| p.started) != Some(expected) {
            return Err(super::PID_REUSED.to_owned());
        }
        super::signal(pid, force)
    }

    pub fn processes() -> Result<HashMap<u32, Process>, String> {
        let processes = run("/bin/ps", &["-A", "-o", "pid=,ppid=,lstart=,comm="])?;
        Ok(parse_ps(&processes))
    }

    pub fn scan() -> Result<Snapshot, String> {
        let listening = run(
            "/usr/sbin/lsof",
            &["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pn"],
        )?;
        Ok(Snapshot {
            listeners: parse_lsof(&listening),
            processes: processes()?,
        })
    }

    /// The output of `program`, killed after [`TIMEOUT`]. `lsof` exits with
    /// an error when nothing listens, so the status is not read.
    fn run(program: &str, args: &[&str]) -> Result<String, String> {
        let mut child = Command::new(program)
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("Cannot run {program}: {err}"))?;
        let Some(mut stdout) = child.stdout.take() else {
            return Err(format!("Cannot read {program}"));
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = String::new();
            let _ = stdout.read_to_string(&mut out);
            let _ = tx.send(out);
        });
        let out = rx.recv_timeout(TIMEOUT);
        if out.is_err() {
            let _ = child.kill();
        }
        let _ = child.wait();
        out.map_err(|_| format!("{program} took too long"))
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

    fn listener(port: u16, address: &str, pid: Option<u32>) -> Listener {
        Listener {
            port,
            address: address.parse().unwrap(),
            pid,
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            listeners: vec![
                listener(3000, "::", Some(30)),
                listener(3000, "0.0.0.0", Some(30)),
                listener(5432, "127.0.0.1", Some(90)),
                listener(8080, "0.0.0.0", None),
            ],
            processes: HashMap::from([
                (10, process(1, "pwsh", 100)),
                (20, process(10, "npm", 200)),
                (30, process(20, "node", 300)),
                (90, process(1, "postgres", 50)),
            ]),
        }
    }

    #[test]
    fn only_descendants_and_printed_ports_unless_all_is_asked() {
        let terminals = Terminals {
            shells: vec![(TabId(1), 10)],
            detected: vec![(TabId(2), 8080)],
        };
        let mine = rows(&snapshot(), &terminals, false);
        assert_eq!(mine.len(), 2);
        assert_eq!((mine[0].port, mine[0].tab), (3000, Some(TabId(1))));
        assert_eq!(mine[0].address.to_string(), "0.0.0.0");
        assert_eq!(mine[1].process, "Unknown process");
        assert_eq!(mine[1].tab, Some(TabId(2)));
        let all = rows(&snapshot(), &terminals, true);
        assert_eq!(
            all.iter().map(|r| r.port).collect::<Vec<_>>(),
            [3000, 5432, 8080]
        );
    }

    #[test]
    fn a_reused_parent_pid_does_not_claim_the_port() {
        let mut snapshot = snapshot();
        snapshot.processes.insert(20, process(10, "other", 999));
        let terminals = Terminals {
            shells: vec![(TabId(1), 10)],
            detected: Vec::new(),
        };
        assert!(rows(&snapshot, &terminals, false).is_empty());
    }

    #[test]
    fn proc_tables_give_the_listeners() {
        let text = "  sl  local_address rem_address   st tx rx tr tm retr uid timeout inode\n\
            0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000 1000 0 4242 1\n\
            1: 0100007F:9C40 0100007F:0BB8 01 00000000:00000000 00:00000000 00000000 1000 0 4243 1\n";
        let found = parse_proc_tcp(text);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].port, found[0].inode), (3000, 4242));
        assert_eq!(found[0].address.to_string(), "127.0.0.1");
        let v6 = "header\n0: 00000000000000000000000001000000:1F90 0:0 0A a b c 0 0 7 1\n";
        assert_eq!(parse_proc_tcp(v6)[0].address.to_string(), "::1");
    }

    #[test]
    fn proc_stat_keeps_names_with_spaces() {
        let text = "812 (my (odd) app) S 7 812 812 0 -1 4194304 1 0 0 0 1 2 0 0 20 0 1 0 555 1 2";
        let got = parse_proc_stat(text).unwrap();
        assert_eq!(got.name, "my (odd) app");
        assert_eq!((got.parent, got.started), (7, Some(555)));
    }

    #[test]
    fn lsof_and_ps_output() {
        let listeners =
            parse_lsof("p42\nf10\nn*:3000\nf11\nn[::1]:3000\np7\nf3\nn127.0.0.1:5432\n");
        let got: Vec<(u16, Option<u32>)> = listeners.iter().map(|l| (l.port, l.pid)).collect();
        assert_eq!(got, [(3000, Some(42)), (3000, Some(42)), (5432, Some(7))]);
        assert_eq!(listeners[1].address.to_string(), "::1");
        let ps = parse_ps(
            "   42     1 Mon Dec  7 09:05:01 2026 /Applications/My App.app/Contents/MacOS/node\n",
        );
        let got = &ps[&42];
        assert_eq!((got.parent, got.name.as_str()), (1, "node"));
        assert_eq!(got.started, Some(20_261_207_090_501));
    }

    #[test]
    fn protected_processes_and_reused_pids_are_left_alone() {
        assert!(protected(0, "x") && protected(4, "System") && protected(1, "init"));
        assert!(protected(std::process::id(), "xlr8"));
        assert!(protected(999, "WSLRelay.exe"));
        assert!(!protected(999, "node.exe"));
        let exe = std::env::current_exe().unwrap();
        // A child of ours, asked for with the wrong start time.
        let mut child = std::process::Command::new(exe)
            .args(["--exact", "no_such_test"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(kill(child.id(), 1, false).is_err());
        let _ = child.wait();
    }

    /// A listener of this process is found with its PID, on every system.
    #[test]
    fn a_live_listener_is_found() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let found = scan().unwrap();
        let pid = std::process::id();
        assert!(
            found
                .listeners
                .iter()
                .any(|l| l.port == port && l.pid == Some(pid)),
            "port {port} of {pid} not found"
        );
        assert!(found.processes.contains_key(&pid));
    }
}
