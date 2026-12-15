//! UTF-16 ↔ UTF-8 column conversion with O(1) ASCII fast path and `file://` URI
//! helpers for LSP (SPEC 26).

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// Converts a UTF-8 byte offset within `line` into an LSP UTF-16 code-unit
/// column. Uses an O(1) fast path when `line.is_ascii()`.
#[inline]
pub fn byte_col_to_utf16(line: &str, byte_col: usize) -> u32 {
    let clamped = byte_col.min(line.len());
    if line.is_ascii() {
        return clamped as u32;
    }
    // Snap down to a valid char boundary so we never panic on malformed offsets.
    let mut end = clamped;
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    let mut units = 0u32;
    for ch in line[..end].chars() {
        units = units.saturating_add(ch.len_utf16() as u32);
    }
    units
}

/// Converts an LSP UTF-16 code-unit column into a valid UTF-8 byte offset
/// within `line`. Uses an O(1) fast path when `line.is_ascii()` and always
/// returns a valid `char_boundary` (clamping out-of-range values safely).
#[inline]
pub fn utf16_to_byte_col(line: &str, utf16_col: u32) -> usize {
    if line.is_ascii() {
        return (utf16_col as usize).min(line.len());
    }
    let mut units = 0u32;
    for (byte_idx, ch) in line.char_indices() {
        if units >= utf16_col {
            return byte_idx;
        }
        units = units.saturating_add(ch.len_utf16() as u32);
    }
    line.len()
}

/// Converts a filesystem path into a canonical `file://` URI expected by LSP
/// servers (normalizing Windows backslashes and percent-encoding reserved bytes).
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = raw.replace('\\', "/");
    // Strip Windows extended-length prefix (`//?/C:/...` -> `C:/...`).
    let stripped = normalized
        .strip_prefix("//?/")
        .unwrap_or(normalized.as_str());

    let mut out = String::with_capacity(stripped.len() + 16);
    out.push_str("file://");
    if !stripped.starts_with('/') {
        out.push('/');
    }
    for (i, b) in stripped.bytes().enumerate() {
        // Keep drive colon unencoded on Windows (`C:`) and `/` separators.
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~')
            || (b == b':' && i == 1 && stripped.as_bytes()[0].is_ascii_alphabetic());
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            let hi = b >> 4;
            let lo = b & 0x0F;
            out.push(hex_upper(hi));
            out.push(hex_upper(lo));
        }
    }
    out
}

/// Converts a `file://` URI returned by an LSP server back into a local [`PathBuf`].
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    // On Windows, `file:///C:/foo` or `file:///c%3A/foo` has a leading `/` before `C:`.
    let cleaned = if cfg!(windows) {
        let s = decoded.strip_prefix('/').unwrap_or(&decoded);
        if s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
            let mut out = String::with_capacity(s.len());
            out.push((s.as_bytes()[0] as char).to_ascii_uppercase());
            out.push_str(&s[1..].replace('/', "\\"));
            out
        } else {
            decoded.replace('/', "\\")
        }
    } else {
        decoded
    };
    Some(PathBuf::from(cleaned))
}

/// Cross-platform path equality (case-insensitive & slash-normalized on Windows,
/// exact on Unix) so LSP `file://` URIs always match open editor tabs.
pub fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        if a == b {
            return true;
        }
        let norm = |p: &Path| {
            let s = p.to_string_lossy().replace('/', "\\");
            s.strip_prefix(r"\\?\").unwrap_or(&s).to_ascii_lowercase()
        };
        norm(a) == norm(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// Cross-platform `starts_with` check for matching open files to an LSP root.
pub fn path_starts_with_root(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        if path.starts_with(root) {
            return true;
        }
        let norm = |p: &Path| {
            let s = p.to_string_lossy().replace('/', "\\");
            s.strip_prefix(r"\\?\").unwrap_or(&s).to_ascii_lowercase()
        };
        let p = norm(path);
        let r = norm(root);
        p == r || p.starts_with(&format!("{r}\\"))
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_fast_path_and_clamping() {
        let line = "const user = getUser();";
        assert_eq!(byte_col_to_utf16(line, 6), 6);
        assert_eq!(utf16_to_byte_col(line, 6), 6);
        assert_eq!(byte_col_to_utf16(line, 999), line.len() as u32);
        assert_eq!(utf16_to_byte_col(line, 999), line.len());
    }

    #[test]
    fn emoji_surrogate_pairs_and_cjk_roundtrip() {
        // '🚀' is 4 UTF-8 bytes and 2 UTF-16 code units; '中' is 3 UTF-8 bytes and 1 UTF-16 unit.
        let line = "a🚀中b";
        assert_eq!(byte_col_to_utf16(line, 0), 0);
        assert_eq!(byte_col_to_utf16(line, 1), 1); // after 'a'
        assert_eq!(byte_col_to_utf16(line, 5), 3); // after '🚀' (1 + 2)
        assert_eq!(byte_col_to_utf16(line, 8), 4); // after '中' (3 + 1)
        assert_eq!(byte_col_to_utf16(line, 9), 5); // after 'b'

        assert_eq!(utf16_to_byte_col(line, 0), 0);
        assert_eq!(utf16_to_byte_col(line, 1), 1);
        // Middle of surrogate pair snaps cleanly to a valid char boundary.
        let mid = utf16_to_byte_col(line, 2);
        assert!(line.is_char_boundary(mid));
        assert_eq!(utf16_to_byte_col(line, 3), 5);
        assert_eq!(utf16_to_byte_col(line, 4), 8);
        assert_eq!(utf16_to_byte_col(line, 5), 9);

        // Unaligned byte offset never panics.
        assert_eq!(byte_col_to_utf16(line, 3), 1);
    }

    #[test]
    fn file_uri_roundtrip_handles_spaces_and_windows_paths() {
        let uri = path_to_file_uri(Path::new("/tmp/my project/index.ts"));
        assert_eq!(uri, "file:///tmp/my%20project/index.ts");
        let parsed = file_uri_to_path(&uri).expect("uri to path");
        assert!(parsed.to_string_lossy().contains("my project"));

        let win_uri = path_to_file_uri(Path::new(r"C:\Users\dev\app\src\index.astro"));
        assert_eq!(win_uri, "file:///C:/Users/dev/app/src/index.astro");
        if cfg!(windows) {
            assert_eq!(
                file_uri_to_path("file:///c%3A/Users/dev/app/src/index.astro"),
                Some(PathBuf::from(r"C:\Users\dev\app\src\index.astro"))
            );
            assert!(paths_equal(
                Path::new(r"C:\Users\dev\app\src\index.ts"),
                Path::new(r"c:\users\dev\app\src\index.ts"),
            ));
        }
    }
}
