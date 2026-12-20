//! Persistent sessions (SPEC 14): `session.json` with the window, layout,
//! tabs and blocks, one `.ansi` file per tab with its output, the instance
//! lock, the `session-store` thread that snapshots and writes them, and the
//! restore at startup.

pub mod lock;

pub mod model;
pub mod mosaic;
pub mod prelude;
#[allow(dead_code)]
pub mod snapshot;
pub mod store;
pub mod window;
