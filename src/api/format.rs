//! Pretty-printing JSON (SPEC 28) by re-spacing its tokens: keys keep their
//! order and numbers their digits, and nothing is parsed into a tree.

use super::vars::tokens;

/// `text` indented with two spaces; `None` when it is not JSON.
pub fn json(text: &str) -> Option<String> {
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    Some(indent(text))
}

/// Like [`json`] for a request body, where `{{variables}}` may stand for
/// values.
pub fn json_with_variables(text: &str) -> Option<String> {
    let found: Vec<_> = tokens(text).into_iter().map(|t| t.range).collect();
    if found.is_empty() {
        return json(text);
    }
    // Each variable becomes a number that cannot be in the text, then goes
    // back.
    let mut marked = String::new();
    let mut originals = Vec::new();
    let mut at = 0;
    for range in found {
        marked.push_str(&text[at..range.start]);
        marked.push_str(&format!("909090{}090909", originals.len()));
        originals.push(&text[range.clone()]);
        at = range.end;
    }
    marked.push_str(&text[at..]);
    let mut out = json(&marked)?;
    for (i, original) in originals.iter().enumerate() {
        out = out.replacen(&format!("909090{i}090909"), original, 1);
    }
    Some(out)
}

/// Re-spaces valid JSON.
fn indent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() * 2);
    let mut depth = 0usize;
    let newline = |out: &mut Vec<u8>, depth: usize| {
        out.push(b'\n');
        out.extend(std::iter::repeat_n(b' ', depth * 2));
    };
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' => {
                let mut end = i + 1;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let end = end.min(bytes.len() - 1);
                out.extend_from_slice(&bytes[i..=end]);
                i = end;
            }
            b'{' | b'[' => {
                out.push(b);
                let next = bytes[i + 1..]
                    .iter()
                    .position(|c| !c.is_ascii_whitespace())
                    .map(|p| i + 1 + p);
                match next {
                    // Empty: `{}` and `[]` stay on one line.
                    Some(at) if bytes[at] == b'}' || bytes[at] == b']' => {
                        out.push(bytes[at]);
                        i = at;
                    }
                    _ => {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(b);
            }
            b',' => {
                out.push(b);
                newline(&mut out, depth);
            }
            b':' => out.extend_from_slice(b": "),
            b if b.is_ascii_whitespace() => {}
            b => out.push(b),
        }
        i += 1;
    }
    // Only ASCII was added between the text's own bytes.
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_and_digits() {
        let got = json(r#"{"z":1.50,"a":[],"b":{"s":"x, {y} \" ñ"},"c":[1,2]}"#).expect("json");
        assert_eq!(
            got,
            "{\n  \"z\": 1.50,\n  \"a\": [],\n  \"b\": {\n    \"s\": \"x, {y} \\\" ñ\"\n  },\n  \"c\": [\n    1,\n    2\n  ]\n}"
        );
        assert_eq!(json(&got), Some(got.clone()));
        assert_eq!(json("{nope"), None);
    }

    #[test]
    fn variables_survive() {
        assert_eq!(
            json_with_variables(r#"{"a":{{n}},"b":"{{s}}"}"#).as_deref(),
            Some("{\n  \"a\": {{n}},\n  \"b\": \"{{s}}\"\n}")
        );
    }
}
