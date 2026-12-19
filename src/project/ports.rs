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

/// The terminal whose shell `pid` descends from. A parent younger than its
/// child is a reused PID and ends the chain.
fn owner(pid: u32, snapshot: &Snapshot, terminals: &Terminals) -> Option<TabId> {
    let mut at = pid;
    for _ in 0..MAX_DEPTH {
        if let Some((tab, _)) = terminals.shells.iter().find(|(_, shell)| *shell == at) {
            return Some(*tab);
        }
        let process = snapshot.processes.get(&at)?;
        let parent = snapshot.processes.get(&process.parent);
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
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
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
            let mut at = listener.pid.unwrap_or(0);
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
        Ok(Snapshot {
            listeners,
            processes,
        })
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

    fn processes() -> Result<HashMap<u32, Process>, String> {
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
        // SAFETY: the handle is checked and closed; the four times are
        // written into stack values.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let mut creation: FILETIME = std::mem::zeroed();
            let mut exit: FILETIME = std::mem::zeroed();
            let mut kernel: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            CloseHandle(handle);
            (ok != 0).then(|| {
                (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime)
            })
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::Snapshot;

    pub fn scan() -> Result<Snapshot, String> {
        Err("Listing ports is not available yet".to_owned())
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
