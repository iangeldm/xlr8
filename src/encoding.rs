//! Hexadecimal and percent-encoding, shared by whoever reads URLs and
//! digests.

/// `bytes` in lower case hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// `text` with everything but the unreserved characters of RFC 3986 and what
/// `keep` accepts as `%XX`.
pub fn percent_encode(text: &str, keep: impl Fn(u8) -> bool) -> String {
    use std::fmt::Write as _;
    text.bytes()
        .fold(String::with_capacity(text.len()), |mut out, b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || keep(b) {
                out.push(char::from(b));
            } else {
                let _ = write!(out, "%{b:02X}");
            }
            out
        })
}

/// The bytes of `text` with its `%XX` resolved; `None` if a `%` is not
/// followed by two hexadecimal digits.
pub fn percent_decode(text: &str) -> Option<Vec<u8>> {
    decode(text, true)
}

/// Like [`percent_decode`], leaving a `%` that escapes nothing as it is.
pub fn percent_decode_lossy(text: &str) -> Vec<u8> {
    decode(text, false).unwrap_or_default()
}

fn decode(text: &str, strict: bool) -> Option<Vec<u8>> {
    let digit = |b: Option<u8>| char::from(b?).to_digit(16);
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        let mut ahead = bytes.clone();
        if b != b'%' {
            out.push(b);
        } else if let Some(high) = digit(ahead.next())
            && let Some(low) = digit(ahead.next())
        {
            out.push((high * 16 + low) as u8);
            bytes = ahead;
        } else if strict {
            return None;
        } else {
            out.push(b);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_go_both_ways() {
        assert_eq!(hex(&[0, 0xaf, 9]), "00af09");
        assert_eq!(percent_encode("a b/ñ", |b| b == b'/'), "a%20b/%C3%B1");
        assert_eq!(
            percent_decode("a%20b/%c3%B1").as_deref(),
            Some("a b/ñ".as_bytes())
        );
    }

    #[test]
    fn a_percent_that_escapes_nothing() {
        for text in ["100%", "%2", "%zz", "%+1"] {
            assert_eq!(percent_decode(text), None, "{text}");
            assert_eq!(percent_decode_lossy(text), text.as_bytes());
        }
        assert_eq!(percent_decode_lossy("5%%20"), b"5% ");
    }
}
