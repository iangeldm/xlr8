//! Remote (SPEC 29): view and control xlr8's terminals from a phone, over the
//! user's tailnet and only from devices approved on this PC.
//!
//! With Remote off nothing here exists: no thread, no socket, and each PTY
//! read costs one atomic load ([`tap::RemoteTap`]).

pub mod devices;
pub mod ws;
