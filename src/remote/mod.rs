//! Remote (SPEC 29): view and control xlr8's terminals from a phone, over the
//! user's tailnet and only from devices approved on this PC.
//!
//! With Remote off nothing here exists: no thread, no socket, and each PTY
//! read costs one atomic load ([`tap::RemoteTap`]).

pub mod auth;
pub mod devices;
pub mod protocol;
pub mod server;
pub mod tap;
pub mod ws;

/// Where the web app is served; the only `Origin` a release build accepts.
pub const WEB_ORIGIN: &str = "https://xlr8-website.vercel.app";

/// The accepted `Origin` values.
pub fn origins() -> Vec<String> {
    let mut origins = vec![WEB_ORIGIN.to_owned()];
    if cfg!(debug_assertions) {
        origins.push("http://localhost:4321".to_owned());
    }
    origins
}
