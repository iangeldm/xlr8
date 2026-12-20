//! The phone's Web view (SPEC 33): the ports xlr8's terminals listen on, and
//! publishing one to the tailnet with Tailscale Serve so the phone can open
//! it. Runs on `remote-files`; Tailscale calls block it, never the UI.

use super::devices::DeviceBook;
use super::protocol::{PortItem, ServerMsg};
use super::tailscale::{self, Cli, Installed};
use crate::event::TabId;
use crate::project::ports::{self, ListeningPort, Terminals};

/// What the phone asked about one port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    List,
    Share(u16),
    Unshare(u16),
    Kill(u16),
}

/// What the UI thread knows.
pub struct Context {
    pub terminals: Terminals,
    pub titles: Vec<(TabId, String)>,
    pub book: DeviceBook,
    /// «Share local servers» is on.
    pub sharing: bool,
    /// This PC's name in the tailnet.
    pub host: String,
    /// Remote's own ports: never listed, shared or killed.
    pub own: [u16; 2],
}

pub type Refused = (&'static str, String);

fn refuse(code: &'static str, message: &str) -> Refused {
    (code, message.to_owned())
}

/// Only what a terminal of xlr8 listens on.
fn listed(rows: Vec<ListeningPort>, own: [u16; 2]) -> Vec<ListeningPort> {
    rows.into_iter()
        .filter(|r| r.tab.is_some() && !own.contains(&r.port))
        .collect()
}

pub fn run(context: &Context, seq: u64, action: Action) -> Result<ServerMsg, Refused> {
    let scan = || -> Result<Vec<ListeningPort>, Refused> {
        let snapshot = ports::scan().map_err(|e| ("unreadable", e))?;
        Ok(listed(
            ports::rows(&snapshot, &context.terminals, false),
            context.own,
        ))
    };
    let mut rows = scan()?;
    let find = |port: u16| {
        rows.iter()
            .find(|r| r.port == port)
            .cloned()
            .ok_or_else(|| refuse("no_port", "Nothing of xlr8's listens on that port"))
    };
    match action {
        Action::List => {}
        Action::Share(port) => {
            if !context.sharing {
                return Err(refuse(
                    "sharing_off",
                    "Turn on Share local servers in xlr8: Settings › Remote",
                ));
            }
            let row = find(port)?;
            let cli = Installed::find().map_err(|e| ("tailscale", e.message()))?;
            share(&cli, &context.book, port, row.address.is_ipv6())
                .map_err(|e| ("tailscale", e.message()))?;
        }
        Action::Unshare(port) => {
            let cli = Installed::find().map_err(|e| ("tailscale", e.message()))?;
            unshare(&cli, &context.book, port).map_err(|e| ("tailscale", e.message()))?;
        }
        Action::Kill(port) => {
            let row = find(port)?;
            let (Some(pid), Some(started)) = (row.pid, row.started) else {
                return Err(refuse("unreadable", "Cannot read that process"));
            };
            ports::kill(pid, started, false).map_err(|e| ("kill_failed", e))?;
            // Let it go before looking again.
            std::thread::sleep(std::time::Duration::from_millis(500));
            rows = scan()?;
        }
    }
    let shared = context.book.read(|s| s.shares.clone());
    let title = |tab: Option<TabId>| {
        context
            .titles
            .iter()
            .find(|(id, _)| Some(*id) == tab)
            .map_or_else(String::new, |(_, title)| title.clone())
    };
    Ok(ServerMsg::Ports {
        seq,
        sharing: context.sharing,
        host: context.host.clone(),
        ports: rows
            .iter()
            .map(|r| PortItem {
                port: r.port,
                process: r.process.clone(),
                terminal: title(r.tab),
                shared: shared.contains(&r.port),
            })
            .collect(),
    })
}

/// Publishes `port` on the same HTTPS port, never over somebody's route.
fn share(cli: &dyn Cli, book: &DeviceBook, port: u16, ipv6: bool) -> Result<(), tailscale::Error> {
    tailscale::share(cli, port, ipv6)?;
    book.update(|s| {
        if !s.shares.contains(&port) {
            s.shares.push(port);
        }
    });
    Ok(())
}

fn unshare(cli: &dyn Cli, book: &DeviceBook, port: u16) -> Result<(), tailscale::Error> {
    if book.read(|s| s.shares.contains(&port)) {
        tailscale::unshare(cli, port)?;
        book.update(|s| s.shares.retain(|&p| p != port));
    }
    Ok(())
}

/// Removes every shared port: Remote or the setting turned off, or left
/// from a run that ended without doing it.
pub fn unshare_all(cli: &dyn Cli, book: &DeviceBook) {
    for port in book.read(|s| s.shares.clone()) {
        if let Err(err) = unshare(cli, book, port) {
            log::warn!("remote: {}", err.message());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::*;

    #[test]
    fn only_the_terminals_ports_and_never_remotes_own() {
        let row = |port: u16, tab: Option<u64>| ListeningPort {
            port,
            address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            pid: Some(1),
            started: Some(1),
            process: "node".into(),
            tab: tab.map(TabId),
        };
        let rows = vec![
            row(3000, Some(1)),
            row(5432, None),
            row(47710, Some(1)),
            row(8443, Some(1)),
        ];
        let kept: Vec<u16> = listed(rows, [47710, 8443]).iter().map(|r| r.port).collect();
        assert_eq!(kept, [3000]);
    }
}
