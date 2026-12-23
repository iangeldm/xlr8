//! Minimal, zero-async-runtime multi-language LSP client (SPEC 26).
//!
//! All process spawning, JSON-RPC framing and I/O run strictly off the UI thread.
//! Nothing in this module starts until the user opens a file with a configured
//! and available language server.

pub mod actions;
pub mod astro;
pub mod completion;
pub mod diagnostics;
pub mod extensions;
pub mod manager;
pub mod nav;
pub mod protocol;
pub mod registry;
pub mod strip;
pub mod sync;
pub mod transport;
pub mod utf16;
