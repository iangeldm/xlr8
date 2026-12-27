//! A quick hash for the caches a frame reads once per letter (SPEC 43).
//!
//! The default one of the standard library resists keys chosen to collide,
//! and costs more than the rest of drawing a glyph. These tables only have
//! what is on the screen, so they do not need it.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// Odd, with its bits spread (the golden ratio).
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

#[derive(Debug, Default, Clone, Copy)]
pub struct FastHasher(u64);

impl FastHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(MIX);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }
        if !rest.is_empty() {
            let mut buf = [0; 8];
            buf[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(buf));
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.add(u64::from(v));
    }

    fn write_u16(&mut self, v: u16) {
        self.add(u64::from(v));
    }

    fn write_u32(&mut self, v: u32) {
        self.add(u64::from(v));
    }

    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }

    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }

    /// The table takes its place from the low bits and its tag from the high
    /// ones: the product only mixes well the high ones.
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::hash::{BuildHasher, Hash};

    use super::*;

    fn hash(key: impl Hash) -> u64 {
        BuildHasherDefault::<FastHasher>::default().hash_one(key)
    }

    #[test]
    fn close_keys_go_to_different_places() {
        // What the caches have: letters, glyph numbers and short texts.
        let letters: HashSet<u64> = (32..1032u32)
            .filter_map(char::from_u32)
            .map(|c| hash(c.to_string().as_str()))
            .collect();
        assert_eq!(letters.len(), 1000);
        let glyphs: HashSet<u64> = (0..1000u16).map(|g| hash((7u32, g, false))).collect();
        assert_eq!(glyphs.len(), 1000);
        // Also in the bits a table of 1024 places uses.
        let places: HashSet<u64> = glyphs.iter().map(|h| h & 1023).collect();
        assert!(places.len() > 550, "{}", places.len());
        assert_ne!(hash("line 10"), hash("line 01"));
    }
}
