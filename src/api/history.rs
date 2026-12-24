//! Response history (SPEC 28): the last responses of each endpoint as gzip
//! JSON in the data dir, without sensitive headers or secret values. Read
//! only when its list opens; blocking, runs off the UI thread.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use super::model::HistoryEntry;
use super::store::write_atomic;

/// Bytes of a body kept in the history.
pub const MAX_BODY: usize = 1 << 20;

/// Never stored.
const SENSITIVE: [&str; 4] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
];

pub fn path(dir: &Path, endpoint: &str) -> PathBuf {
    dir.join(format!("{endpoint}.json.gz"))
}

/// Newest first; empty when there is none or it cannot be read.
pub fn load(dir: &Path, endpoint: &str) -> Vec<HistoryEntry> {
    let file = path(dir, endpoint);
    let Ok(bytes) = fs::read(&file) else {
        return Vec::new();
    };
    let mut text = String::new();
    let parsed = GzDecoder::new(bytes.as_slice())
        .read_to_string(&mut text)
        .map_err(|err| err.to_string())
        .and_then(|_| serde_json::from_str(&text).map_err(|err| err.to_string()));
    parsed.unwrap_or_else(|err| {
        log::warn!("api: cannot read {}: {err}", file.display());
        Vec::new()
    })
}

/// Adds `entry`, keeping `keep` of them; `keep == 0` turns the history off.
pub fn push(dir: &Path, endpoint: &str, entry: HistoryEntry, keep: u32) -> io::Result<()> {
    if keep == 0 {
        return Ok(());
    }
    let mut entries = load(dir, endpoint);
    entries.insert(0, entry);
    entries.truncate(keep as usize);
    let text = serde_json::to_vec(&entries).map_err(io::Error::other)?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&text)?;
    write_atomic(&path(dir, endpoint), &encoder.finish()?)
}

/// `text` with each secret value written back as `{{name}}`.
pub fn redact(text: &str, secrets: &[(String, String)]) -> String {
    let mut out = text.to_owned();
    // The longest first: one may be the start of another.
    let mut secrets: Vec<_> = secrets.iter().collect();
    secrets.sort_by_key(|(_, value)| std::cmp::Reverse(value.len()));
    for (name, value) in secrets {
        if value.is_empty() {
            continue;
        }
        let shown = format!("{{{{{name}}}}}");
        // An echo in JSON writes quotes and backslashes escaped.
        let escaped = serde_json::to_string(value).unwrap_or_default();
        let escaped = escaped
            .get(1..escaped.len().saturating_sub(1))
            .unwrap_or("");
        for form in [value.as_str(), escaped, &super::url::encode(value)] {
            if !form.is_empty() && out.contains(form) {
                out = out.replace(form, &shown);
            }
        }
    }
    out
}

/// The headers an entry keeps.
pub fn headers(all: &[(String, String)], secrets: &[(String, String)]) -> Vec<(String, String)> {
    all.iter()
        .filter(|(n, _)| !SENSITIVE.iter().any(|s| n.eq_ignore_ascii_case(s)))
        .map(|(n, v)| (n.clone(), redact(v, secrets)))
        .collect()
}

/// The body an entry keeps and whether it was cut: binary bodies store "".
pub fn body(bytes: &[u8], secrets: &[(String, String)]) -> (String, bool) {
    let cut = bytes.len() > MAX_BODY;
    let mut head = &bytes[..bytes.len().min(MAX_BODY)];
    if cut {
        // Not in the middle of a character.
        while let Err(err) = std::str::from_utf8(head) {
            if err.error_len().is_some() {
                break;
            }
            head = &head[..err.valid_up_to()];
        }
    }
    match std::str::from_utf8(head) {
        Ok(text) if !text.contains('\0') => {
            let mut text = redact(text, secrets);
            // A secret cut in half by the limit.
            if cut {
                for (_, value) in secrets {
                    let mut end = value.len().saturating_sub(1);
                    while end > 3 {
                        if value.is_char_boundary(end) && text.ends_with(&value[..end]) {
                            text.truncate(text.len() - end);
                            break;
                        }
                        end -= 1;
                    }
                }
            }
            (text, cut)
        }
        _ => (String::new(), cut),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::Method;
    use crate::api::store::TempDir;

    fn entry(n: u16) -> HistoryEntry {
        HistoryEntry {
            at_unix_ms: i64::from(n),
            method: Method::Get,
            url: "http://x".to_owned(),
            status: n,
            elapsed_ms: 1,
            size_bytes: 2,
            headers: Vec::new(),
            body: "ok".to_owned(),
            body_truncated: false,
            insecure_tls: false,
        }
    }

    #[test]
    fn keeps_the_newest_twenty() {
        let dir = TempDir::new("history");
        for n in 0..25 {
            push(&dir.0, "e_1", entry(n), 20).expect("push");
        }
        let entries = load(&dir.0, "e_1");
        assert_eq!(entries.len(), 20);
        assert_eq!((entries[0].status, entries[19].status), (24, 5));
        push(&dir.0, "e_2", entry(1), 0).expect("off");
        assert!(!path(&dir.0, "e_2").exists());
    }

    #[test]
    fn escaped_secrets_are_removed_too() {
        let secrets = vec![("p".to_owned(), "a\"b\\c".to_owned())];
        let echo = serde_json::json!({ "got": "a\"b\\c" }).to_string();
        assert_eq!(redact(&echo, &secrets), r#"{"got":"{{p}}"}"#);
    }

    #[test]
    fn a_secret_inside_another_and_in_a_url() {
        let secrets = vec![
            ("short".to_owned(), "abc".to_owned()),
            ("long".to_owned(), "abc/def+1".to_owned()),
        ];
        assert_eq!(redact("abc/def+1 abc", &secrets), "{{long}} {{short}}");
        assert_eq!(redact("?k=abc%2Fdef%2B1", &secrets), "?k={{long}}");
    }

    #[test]
    fn bodies_are_cut_and_secrets_removed() {
        let secrets = vec![("token".to_owned(), "s3cr3t-value".to_owned())];
        let (text, cut) = body(&vec![b'a'; MAX_BODY + 10], &secrets);
        assert!(cut && text.len() == MAX_BODY);
        assert_eq!(
            body(b"got s3cr3t-value here", &secrets).0,
            "got {{token}} here"
        );
        let mut long = vec![b'.'; MAX_BODY - 8];
        long.extend_from_slice(b"s3cr3t-value");
        assert!(!body(&long, &secrets).0.contains("s3cr3t"));
        assert_eq!(body(&[0, 159, 146, 150], &[]).0, "");
        let kept = headers(
            &[
                ("Authorization".to_owned(), "x".to_owned()),
                ("set-cookie".to_owned(), "x".to_owned()),
                ("Cookie".to_owned(), "x".to_owned()),
                ("X-Echo".to_owned(), "s3cr3t-value".to_owned()),
            ],
            &secrets,
        );
        assert_eq!(kept, [("X-Echo".to_owned(), "{{token}}".to_owned())]);
    }
}
