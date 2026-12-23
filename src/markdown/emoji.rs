//! Emoji by name (`:rocket:`), as GitHub writes them (SPEC 40).

use std::sync::OnceLock;

use super::{ImageRef, ImageSrc, Inline, Length};

/// One `name emoji` per line, from `https://api.github.com/emojis`.
fn names() -> &'static str {
    static NAMES: OnceLock<String> = OnceLock::new();
    NAMES.get_or_init(|| {
        crate::packed::text(crate::packed::packed!("emoji.txt")).unwrap_or_else(|err| {
            log::error!("markdown: the names of the emoji: {err}");
            String::new()
        })
    })
}

/// The names GitHub draws with a picture of its own.
const PICTURES: [&str; 23] = [
    "accessibility",
    "atom",
    "basecamp",
    "basecampy",
    "bowtie",
    "copilot",
    "dependabot",
    "electron",
    "feelsgood",
    "finnadie",
    "fishsticks",
    "goberserk",
    "godmode",
    "hurtrealbad",
    "neckbeard",
    "octocat",
    "rage1",
    "rage2",
    "rage3",
    "rage4",
    "shipit",
    "suspect",
    "trollface",
];

fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_+-".contains(&b))
}

/// The emoji called `name`.
fn find(name: &str) -> Option<&'static str> {
    let mut rest = names();
    while let Some(at) = rest.find(name) {
        let starts = at == 0 || rest.as_bytes()[at - 1] == b'\n';
        let after = &rest[at + name.len()..];
        if starts && let Some(emoji) = after.strip_prefix(' ') {
            return emoji.lines().next();
        }
        rest = after;
    }
    None
}

/// `text` with the emoji its names stand for.
pub(super) fn replace(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(':') {
        plain.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let name = after.split(':').next().unwrap_or_default();
        if name.len() < after.len() && is_name(name) {
            let next = &after[name.len() + 1..];
            if let Some(emoji) = find(name) {
                plain.push_str(emoji);
                rest = next;
                continue;
            }
            if PICTURES.contains(&name) {
                if !plain.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut plain)));
                }
                out.push(Inline::Image(ImageRef {
                    height: Some(Length::Px(20.0)),
                    ..ImageRef::new(
                        ImageSrc::Remote(format!(
                            "https://github.githubassets.com/images/icons/emoji/{name}.png"
                        )),
                        format!(":{name}:"),
                    )
                }));
                rest = next;
                continue;
            }
        }
        plain.push(':');
        rest = after;
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        out.push(Inline::Text(plain));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_emoji_and_the_rest_stays() {
        let text = |s: &str| match replace(s).as_slice() {
            [Inline::Text(t)] => t.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(text(":rocket: Go"), "🚀 Go");
        assert_eq!(text(":+1::tada:"), "👍🎉");
        assert_eq!(text("at 10:30:45, a::b, :nothing_like_it:"), {
            "at 10:30:45, a::b, :nothing_like_it:"
        });
        assert!(matches!(
            replace("Hi :octocat:").as_slice(),
            [Inline::Text(_), Inline::Image(_)]
        ));
    }
}
