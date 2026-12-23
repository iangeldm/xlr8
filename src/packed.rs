//! Text that `build.rs` compressed into the executable: what is seldom read
//! and would take many times its size there.

use std::io::Read;

/// A text of `OUT_DIR`, by the name `build.rs` gives it.
macro_rules! packed {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".z"))
    };
}
pub(crate) use packed;

/// The text in `bytes`.
pub fn text(bytes: &[u8]) -> std::io::Result<String> {
    let mut out = String::new();
    flate2::read::DeflateDecoder::new(bytes).read_to_string(&mut out)?;
    Ok(out)
}
