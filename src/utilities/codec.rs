//! Base64 and URL encoding.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};

use super::{OutputRow, row};

/// Bytes of a result that is not text shown in hexadecimal.
const HEX_BYTES: usize = 256;

pub fn base64_encode(text: &str) -> Vec<OutputRow> {
    vec![
        row("Standard", STANDARD.encode(text)),
        row("URL-safe", URL_SAFE_NO_PAD.encode(text)),
    ]
}

/// Either alphabet, with or without padding; line breaks are ignored.
pub fn base64_decode(text: &str) -> Result<Vec<OutputRow>, String> {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    let bytes = STANDARD_NO_PAD
        .decode(clean.trim_end_matches('='))
        .map_err(|_| "Not Base64".to_owned())?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => vec![row("Result", text)],
        Err(err) => {
            let bytes = err.into_bytes();
            let hex: Vec<String> = bytes
                .iter()
                .take(HEX_BYTES)
                .map(|b| format!("{b:02x}"))
                .collect();
            vec![
                row("Hex", hex.join(" ")),
                row("Size", format!("{} bytes", bytes.len())),
            ]
        }
    })
}

/// A URL component: everything but the unreserved characters of RFC 3986.
pub fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `%XX` to bytes; a `+` stays a `+`, as in a path component.
pub fn url_decode(text: &str) -> Result<String, String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
        match (digit(bytes.next()), digit(bytes.next())) {
            (Some(high), Some(low)) => out.push((high * 16 + low) as u8),
            _ => return Err("A % is not followed by two hex digits".to_owned()),
        }
    }
    String::from_utf8(out).map_err(|_| "The result is not text".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_both_alphabets_with_and_without_padding() {
        let rows = base64_encode("a>?");
        assert_eq!(rows[0].value, "YT4/");
        assert_eq!(rows[1].value, "YT4_");
        for input in ["aG9sYQ==", "aG9sYQ", "aG9s\nYQ=="] {
            assert_eq!(base64_decode(input).expect("text")[0].value, "hola");
        }
        assert_eq!(base64_decode("YT4_").expect("text")[0].value, "a>?");
        assert!(base64_decode("*").is_err());
    }

    #[test]
    fn a_result_that_is_not_text_shows_as_hex() {
        let rows = base64_decode("/wAB").expect("bytes");
        assert_eq!(rows[0].value, "ff 00 01");
        assert_eq!(rows[1].value, "3 bytes");
    }

    #[test]
    fn url_components() {
        assert_eq!(url_encode("a b&c=ñ~"), "a%20b%26c%3D%C3%B1~");
        assert_eq!(url_decode("a%20b+%C3%B1").expect("text"), "a b+ñ");
        assert!(url_decode("%2").is_err());
        assert!(url_decode("%ff").is_err());
    }
}
