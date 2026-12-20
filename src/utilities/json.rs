//! Format JSON: only the spaces change, so keys keep their order and large
//! numbers every digit.

use serde::de::IgnoredAny;

use super::{OutputRow, row};

pub fn format(text: &str) -> Result<Vec<OutputRow>, String> {
    check(text)?;
    Ok(vec![
        row("Formatted", spaced(text, true)),
        row("Minified", spaced(text, false)),
    ])
}

/// Whether `text` is JSON; the error says line and column.
pub fn check(text: &str) -> Result<(), String> {
    serde_json::from_str::<IgnoredAny>(text)
        .map(|_| ())
        .map_err(|err| err.to_string())
}

/// `text`, valid JSON, with two-space indentation or none.
pub fn spaced(text: &str, indent: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        if indent {
            out.push('\n');
            out.extend(std::iter::repeat_n("  ", depth));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push('"');
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                    chars.next();
                }
                // `{}` and `[]` stay together.
                match chars.peek() {
                    Some('}' | ']') => out.extend(chars.next()),
                    _ => {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => {
                out.push(c);
                if indent {
                    out.push(' ');
                }
            }
            c if c.is_ascii_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_spaces_change() {
        let text = r#"{"b":12345678901234567890123, "a":[1.50,{},[ ]],"s":"x , \" {"}"#;
        let rows = format(text).expect("json");
        assert_eq!(
            rows[0].value,
            "{\n  \"b\": 12345678901234567890123,\n  \"a\": [\n    1.50,\n    {},\n    []\n  ],\n  \"s\": \"x , \\\" {\"\n}"
        );
        assert_eq!(
            rows[1].value,
            r#"{"b":12345678901234567890123,"a":[1.50,{},[]],"s":"x , \" {"}"#
        );
    }

    #[test]
    fn an_error_says_where() {
        let err = format("{\n  \"a\": }").expect_err("invalid");
        assert!(err.contains("line 2 column"), "{err}");
    }
}
