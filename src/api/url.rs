//! The URL field and its two tables (SPEC 28): query params (both ways) and
//! `:name` path params. The URL may hold `{{variables}}`, so it is split as
//! text, never parsed.

use super::model::KeyValue;

/// `(before "?", query, "#…")`.
fn split(url: &str) -> (&str, Option<&str>, &str) {
    let (rest, fragment) = url.split_at(url.find('#').unwrap_or(url.len()));
    match rest.split_once('?') {
        Some((base, query)) => (base, Some(query), fragment),
        None => (rest, None, fragment),
    }
}

/// The query of `url` as rows, keeping the disabled rows of `old` in place.
pub fn query_from_url(url: &str, old: &[KeyValue]) -> Vec<KeyValue> {
    let mut out: Vec<KeyValue> = split(url)
        .1
        .into_iter()
        .flat_map(|q| q.split('&'))
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            KeyValue::new(key, value)
        })
        .collect();
    for (index, row) in old.iter().enumerate() {
        if !row.enabled {
            out.insert(index.min(out.len()), row.clone());
        }
    }
    out
}

/// `url` with its query rewritten from the enabled rows.
pub fn url_with_query(url: &str, rows: &[KeyValue]) -> String {
    let (base, _, fragment) = split(url);
    let query: Vec<String> = rows
        .iter()
        .filter(|r| r.enabled && !(r.key.is_empty() && r.value.is_empty()))
        .map(|r| {
            if r.value.is_empty() {
                r.key.clone()
            } else {
                format!("{}={}", r.key, r.value)
            }
        })
        .collect();
    let mut out = base.to_owned();
    if !query.is_empty() {
        out.push('?');
        out.push_str(&query.join("&"));
    }
    out.push_str(fragment);
    out
}

/// Where the path starts: after the scheme and authority.
fn path_start(base: &str) -> usize {
    let after = base.find("://").map_or(0, |i| i + 3);
    base[after..].find('/').map_or(base.len(), |i| after + i)
}

/// A `:name` path segment.
fn param_name(segment: &str) -> Option<&str> {
    let name = segment.strip_prefix(':')?;
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-'))
    .then_some(name)
}

/// The path param names of `url`, in order, without repeats.
pub fn path_names(url: &str) -> Vec<&str> {
    let base = split(url).0;
    let mut out = Vec::new();
    for name in base[path_start(base)..].split('/').filter_map(param_name) {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The path table for `url`: one row per `:name`, keeping known values.
pub fn path_rows(url: &str, old: &[KeyValue]) -> Vec<KeyValue> {
    let names = path_names(url);
    names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            old.iter()
                .find(|r| r.key == *name)
                // A row renamed while typing keeps its value.
                .or_else(|| old.get(index).filter(|r| !names.contains(&r.key.as_str())))
                .map_or_else(
                    || KeyValue::new(name, ""),
                    |r| KeyValue::new(name, &r.value),
                )
        })
        .collect()
}

/// `url` with each `:name` that has a value replaced by it (URL encoded).
/// `value` resolves the row's variables.
pub fn fill_path(url: &str, rows: &[KeyValue], value: impl Fn(&str) -> String) -> String {
    let (base, query, fragment) = split(url);
    let start = path_start(base);
    let path: Vec<String> = base[start..]
        .split('/')
        .map(|segment| {
            param_name(segment)
                .and_then(|name| rows.iter().find(|r| r.key == name))
                .filter(|r| !r.value.is_empty())
                .map_or_else(|| segment.to_owned(), |r| encode(&value(&r.value)))
        })
        .collect();
    let mut out = format!("{}{}", &base[..start], path.join("/"));
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    out.push_str(fragment);
    out
}

/// Percent-encoding of one component.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decoding; `+` stays.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_both_ways() {
        let url = "{{base}}/a?x=1&flag&y={{v}}#top";
        let mut rows = query_from_url(url, &[]);
        assert_eq!(rows.len(), 3);
        assert_eq!(url_with_query(url, &rows), url);
        rows[1].enabled = false;
        let without = url_with_query(url, &rows);
        assert_eq!(without, "{{base}}/a?x=1&y={{v}}#top");
        let again = query_from_url(&without, &rows);
        assert_eq!(again, rows, "the disabled row stays");
        assert_eq!(url_with_query("a?x=1", &[]), "a");
    }

    #[test]
    fn path_params() {
        let url = "http://localhost:3000/users/:id/posts/:post?k=:no";
        assert_eq!(path_names(url), ["id", "post"]);
        assert_eq!(path_names("{{base}}/users/:id"), ["id"]);
        let rows = path_rows(url, &[KeyValue::new("id", "7")]);
        assert_eq!(rows[0].value, "7");
        assert_eq!(
            fill_path(url, &rows, str::to_owned),
            "http://localhost:3000/users/7/posts/:post?k=:no"
        );
        let renamed = path_rows("http://h/users/:uid", &[KeyValue::new("id", "7")]);
        assert_eq!(renamed, [KeyValue::new("uid", "7")]);
        assert_eq!(encode("a b/ñ"), "a%20b%2F%C3%B1");
        assert_eq!(decode("a%20b%2F%C3%B1"), "a b/ñ");
    }
}
