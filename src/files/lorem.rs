//! Placeholder text for `lorem` and `loremN` (SPEC 40).

/// Words of a plain `lorem`.
const DEFAULT_WORDS: usize = 30;
const MAX_WORDS: usize = 1_000;
/// Typed before it is offered.
const MIN_TYPED: usize = 3;

const WORDS: &str = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod \
tempor incididunt ut labore et dolore magna aliqua ut enim ad minim veniam quis nostrud \
exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat duis aute irure dolor in \
reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur excepteur sint \
occaecat cupidatat non proident sunt in culpa qui officia deserunt mollit anim id est laborum";

/// Words in each sentence, over and over.
const SENTENCES: [usize; 6] = [19, 17, 15, 18, 11, 13];

/// The shorthand `typed` stands for and its text: `lorem` while it is being
/// typed, `loremN` with 1 to 1,000 words.
pub fn expand(typed: &str) -> Option<(String, String)> {
    if typed.len() >= MIN_TYPED && "lorem".starts_with(typed) {
        return Some(("lorem".to_owned(), text(DEFAULT_WORDS)));
    }
    let digits = typed.strip_prefix("lorem")?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let count = digits.parse().ok().filter(|n| *n <= MAX_WORDS)?;
    Some((typed.to_owned(), text(count)))
}

/// `count` words, always the same, as sentences in one line.
fn text(count: usize) -> String {
    let mut out = String::with_capacity(count * 7);
    let mut lengths = SENTENCES.iter().cycle();
    let mut left = 0;
    for word in WORDS.split_whitespace().cycle().take(count) {
        if left == 0 {
            left = lengths.next().copied().unwrap_or(1);
            if !out.is_empty() {
                out.push_str(". ");
            }
            out.push_str(&word[..1].to_ascii_uppercase());
            out.push_str(&word[1..]);
        } else {
            out.push(' ');
            out.push_str(word);
        }
        left -= 1;
    }
    out.push('.');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_exactly_the_words_asked_for() {
        for (typed, count) in [
            ("lor", 30),
            ("lorem", 30),
            ("lorem1", 1),
            ("lorem10", 10),
            ("lorem50", 50),
            ("lorem1000", 1_000),
        ] {
            let (_, text) = expand(typed).expect(typed);
            assert_eq!(text.split_whitespace().count(), count, "{typed}");
            assert!(text.starts_with("Lorem") && text.ends_with('.') && !text.contains('\n'));
        }
        assert!(
            expand("lorem")
                .unwrap()
                .1
                .starts_with("Lorem ipsum dolor sit amet")
        );
    }

    #[test]
    fn other_numbers_and_words_offer_nothing() {
        for typed in ["lorem0", "lorem1001", "lorem05", "lorems", "lo", "Lor", "l"] {
            assert_eq!(expand(typed), None, "{typed}");
        }
    }
}
