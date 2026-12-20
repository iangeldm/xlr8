//! Remote (SPEC 29): view and control xlr8's terminals from a phone, over the
//! user's tailnet and only from devices approved on this PC.
//!
//! With Remote off nothing here exists: no thread, no socket, and each PTY
//! read costs one atomic load ([`tap::RemoteTap`]).

pub mod auth;
pub mod blocks;
pub mod devices;
pub mod files;
pub mod jobs;
pub mod project;
pub mod protocol;
pub mod repo;
pub mod server;
pub mod snapshot;
pub mod tailscale;
pub mod tap;
pub mod web;
pub mod ws;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use crate::config::RemoteConfig;
use devices::DeviceBook;
use tailscale::{Cli, Installed};

/// Where the web app is served; the only `Origin` a release build accepts.
pub const WEB_ORIGIN: &str = "https://xlr8-terminal-website.vercel.app";

/// The accepted `Origin` values.
pub fn origins() -> Vec<String> {
    let mut origins = vec![WEB_ORIGIN.to_owned()];
    if cfg!(debug_assertions) {
        origins.push("http://localhost:4321".to_owned());
    }
    origins
}

/// What the QR code holds. The fragment never reaches the web server.
pub fn pairing_url(host: &str, code: &str) -> String {
    format!("{WEB_ORIGIN}/remote#pair={host}/{code}")
}

/// The code as shown: two groups of five.
pub fn spaced_code(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

pub fn devices_file(data_dir: &Path) -> PathBuf {
    data_dir.join("remote").join("devices.json")
}

/// What `remote-ts` found: the device list and this PC's `name:port`.
pub struct Ready {
    pub book: DeviceBook,
    pub host: String,
}

/// Reads the devices and makes the Serve route, on the `remote-ts` thread.
pub fn prepare(
    data_dir: PathBuf,
    config: RemoteConfig,
    done: impl FnOnce(Result<Ready, String>) + Send + 'static,
) -> std::io::Result<()> {
    thread::Builder::new()
        .name("remote-ts".into())
        .spawn(move || {
            let result = DeviceBook::load(&devices_file(&data_dir)).and_then(|book| {
                let cli = Installed::find().map_err(|e| e.message())?;
                // Shared ports left by the last run.
                web::unshare_all(&cli, &book);
                let host = enable(&cli, &book, config).map_err(|e| e.message())?;
                Ok(Ready { book, host })
            });
            done(result);
        })
        .map(|_| ())
}

fn enable(
    cli: &dyn Cli,
    book: &DeviceBook,
    config: RemoteConfig,
) -> Result<String, tailscale::Error> {
    // The port changed since last time: the old route is ours to remove.
    if let Some(old) = book.read(|s| s.route).filter(|&p| p != config.https_port) {
        tailscale::disable(cli, old, config.local_port)?;
    }
    let host = tailscale::enable(cli, config.https_port, config.local_port)?;
    book.update(|s| s.route = Some(config.https_port));
    Ok(host)
}

/// Removes the route xlr8 created, on its own thread (turning Remote off).
pub fn remove_route(book: DeviceBook, local_port: u16) {
    let spawned = thread::Builder::new()
        .name("remote-ts".into())
        .spawn(move || {
            if let Ok(cli) = Installed::find() {
                web::unshare_all(&cli, &book);
            }
            let Some(port) = book.read(|s| s.route) else {
                return;
            };
            match Installed::find().and_then(|cli| tailscale::disable(&cli, port, local_port)) {
                Ok(()) => book.update(|s| s.route = None),
                Err(err) => log::warn!("remote: {}", err.message()),
            }
        });
    if let Err(err) = spawned {
        log::warn!("remote: cannot remove the route: {err}");
    }
}

/// Turning «Share local servers» off, on its own thread.
pub fn remove_shares(book: DeviceBook) {
    let spawned = thread::Builder::new()
        .name("remote-ts".into())
        .spawn(move || match Installed::find() {
            Ok(cli) => web::unshare_all(&cli, &book),
            Err(err) => log::warn!("remote: {}", err.message()),
        });
    if let Err(err) = spawned {
        log::warn!("remote: cannot remove the shared ports: {err}");
    }
}

/// An [`server::EventSink`] from a closure.
pub fn sink(send: impl Fn(server::ServerEvent) + Send + Sync + 'static) -> server::EventSink {
    Arc::new(send)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pairing_link_keeps_the_code_in_the_fragment() {
        assert_eq!(
            pairing_url("pc.tail.ts.net:8443", "ABCDE12345"),
            "https://xlr8-terminal-website.vercel.app/remote#pair=pc.tail.ts.net:8443/ABCDE12345"
        );
        assert_eq!(spaced_code("ABCDE12345"), "ABCDE-12345");
    }
}
