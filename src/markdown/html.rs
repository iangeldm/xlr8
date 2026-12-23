//! The HTML inside a Markdown document, cut in tags and text (SPEC 40).
//! What each tag means is up to the parser.

use std::borrow::Cow;

/// An opening tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OpenTag<'a> {
    /// In lower case.
    pub name: String,
    pub raw: &'a str,
    attrs: Vec<(String, Cow<'a, str>)>,
}

impl OpenTag<'_> {
    /// One that is not written.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            raw: "",
            attrs: Vec::new(),
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.trim())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token<'a> {
    Text(&'a str),
    Open(OpenTag<'a>),
    /// Its name in lower case, and the tag.
    Close(String, &'a str),
}

/// The tokens of `html`, each with the byte it starts at. Comments,
/// declarations and processing instructions are left out.
pub(super) fn tokens(html: &str) -> Vec<(usize, Token<'_>)> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut text = 0;
    let push_text = |out: &mut Vec<_>, from: usize, to: usize| {
        if from < to {
            out.push((from, Token::Text(&html[from..to])));
        }
    };
    while let Some(found) = html[at..].find('<') {
        let start = at + found;
        let rest = &html[start..];
        let next = rest.as_bytes().get(1).copied().unwrap_or(b' ');
        let (end, token) = if rest.starts_with("<!--") {
            (rest.find("-->").map_or(rest.len(), |i| i + 3), None)
        } else if next == b'!' || next == b'?' {
            (rest.find('>').map_or(rest.len(), |i| i + 1), None)
        } else if next == b'/' && rest.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
            let end = rest.find('>').map_or(rest.len(), |i| i + 1);
            (end, Some(Token::Close(name_of(&rest[2..]), &rest[..end])))
        } else if next.is_ascii_alphabetic() {
            let end = tag_end(rest);
            (end, Some(Token::Open(open_tag(&rest[..end]))))
        } else {
            at = start + 1;
            continue;
        };
        push_text(&mut out, text, start);
        at = start + end;
        text = at;
        if let Some(token) = token {
            // Up to its closing tag nothing is one.
            if let Token::Open(tag) = &token
                && ["script", "style", "textarea", "title", "iframe", "xmp"]
                    .contains(&tag.name.as_str())
            {
                let close = format!("</{}", tag.name);
                at += find_ignoring_case(&html[at..], &close).unwrap_or(html.len() - at);
            }
            out.push((start, token));
        }
    }
    push_text(&mut out, text, html.len());
    out
}

fn find_ignoring_case(text: &str, what: &str) -> Option<usize> {
    text.as_bytes()
        .windows(what.len())
        .position(|w| w.eq_ignore_ascii_case(what.as_bytes()))
}

fn name_of(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The byte after the `>` that ends the tag, one inside quotes or inside
/// the braces of a JSX value aside.
fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    let mut braces = 0;
    let mut before = 0;
    for (i, b) in tag.bytes().enumerate() {
        match (quote, b) {
            (None, b'>') if braces == 0 => return i + 1,
            (None, b'{') if braces > 0 || before == b'=' => braces += 1,
            (None, b'}') if braces > 0 => braces -= 1,
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), _) if q == b => quote = None,
            _ => {}
        }
        before = b;
    }
    tag.len()
}

fn open_tag(raw: &str) -> OpenTag<'_> {
    let inner = raw.trim_start_matches('<').trim_end_matches('>');
    let name = name_of(inner);
    let mut rest = inner[name.len()..].trim_start();
    let mut attrs = Vec::new();
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '=' | '/'))
            .unwrap_or(rest.len());
        let attr = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
            (value, rest) = match quote {
                Some(q) => after[1..].split_once(q).unwrap_or((&after[1..], "")),
                None => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
            };
        } else if end == 0 {
            // A lone `/`.
            rest = &rest[1..];
        }
        if !attr.is_empty() {
            attrs.push((attr, decode(value)));
        }
        rest = rest.trim_start();
    }
    OpenTag { name, raw, attrs }
}

/// `text` with its character references (`&amp;`, `&#8594;`) resolved.
pub(super) fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(34).position(|b| b == b';');
        match end.and_then(|end| Some((end, entity(&rest[..=end])?))) {
            Some((end, decoded)) => {
                out.push_str(&decoded);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// `reference` is `&…;`. The Markdown parser has the list of names.
fn entity(reference: &str) -> Option<String> {
    let name = &reference[1..reference.len() - 1];
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#') {
        return None;
    }
    let mut out = String::new();
    for event in pulldown_cmark::Parser::new(reference) {
        if let pulldown_cmark::Event::Text(text) = event {
            out.push_str(&text);
        }
    }
    (out != reference && !out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_text_and_comments() {
        let html =
            "a <B>b</b > <!-- <i>no</i> --> 1 < 2 <br/><img alt=\"x > y\" src='p.png' w=3 hidden>";
        let got = tokens(html);
        let names: Vec<String> = got
            .iter()
            .map(|(_, t)| match t {
                Token::Text(t) => format!("{t:?}"),
                Token::Open(t) => t.name.clone(),
                Token::Close(n, _) => format!("/{n}"),
            })
            .collect();
        assert_eq!(
            names,
            [
                "\"a \"",
                "b",
                "\"b\"",
                "/b",
                "\" \"",
                "\" 1 < 2 \"",
                "br",
                "img"
            ]
        );
        let Token::Open(img) = &got[7].1 else {
            panic!();
        };
        assert_eq!(img.attr("alt"), Some("x > y"));
        assert_eq!(img.attr("src"), Some("p.png"));
        assert_eq!(img.attr("w"), Some("3"));
        assert_eq!(img.attr("hidden"), Some(""));
        assert_eq!(img.attr("none"), None);
        // Cut short, it is still not a panic.
        for end in 0..html.len() {
            tokens(&html[..end]);
        }
    }

    #[test]
    fn character_references() {
        assert_eq!(decode("a &amp; b &lt;&#65;&rarr;"), "a & b <A→");
        assert_eq!(decode("AT&T &nothing; &"), "AT&T &nothing; &");
    }
}
