//! Test Regex, with the syntax of the `regex` crate, the search's too.

use regex::RegexBuilder;

use super::{Input, MAX_REGEX_MATCHES, Output, row};

pub fn test(input: &Input) -> Result<Output, String> {
    let mut out = Output::default();
    if input.pattern.is_empty() {
        return Ok(out);
    }
    let regex = RegexBuilder::new(&input.pattern)
        .case_insensitive(input.ignore_case)
        .multi_line(input.multi_line)
        .dot_matches_new_line(input.dot_all)
        .build()
        .map_err(|err| {
            let text = err.to_string();
            let last = text.lines().last().unwrap_or_default();
            last.strip_prefix("error: ").unwrap_or(last).to_owned()
        })?;
    let names: Vec<Option<&str>> = regex.capture_names().collect();
    for (number, caps) in regex.captures_iter(&input.text).enumerate() {
        if number == MAX_REGEX_MATCHES {
            out.rows.push(row("Limit", "Only the first 1,000 matches"));
            break;
        }
        let Some(whole) = caps.get(0) else { continue };
        out.highlights.push(whole.range());
        out.rows
            .push(row("Match", format!("{}: {}", number + 1, whole.as_str())));
        for (i, name) in names.iter().enumerate().skip(1) {
            let value = caps.get(i).map_or("", |m| m.as_str());
            let name = name.map_or_else(|| i.to_string(), str::to_owned);
            out.rows.push(row("Group", format!("{name}: {value}")));
        }
    }
    if out.rows.is_empty() {
        out.rows.push(row("Result", "No match"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_groups_and_options() {
        let input = Input {
            text: "A=1\na=2".to_owned(),
            pattern: r"^a=(?P<n>\d)$".to_owned(),
            ignore_case: true,
            multi_line: true,
            dot_all: false,
        };
        let out = test(&input).expect("regex");
        assert_eq!(out.highlights, [0..3, 4..7]);
        assert_eq!(out.rows[1].value, "n: 1");
        let bad = Input {
            pattern: "(?=a)".to_owned(),
            ..Input::default()
        };
        assert!(test(&bad).is_err());
    }

    #[test]
    fn at_most_a_thousand() {
        let input = Input {
            text: "a".repeat(2000),
            pattern: "a".to_owned(),
            ..Input::default()
        };
        assert_eq!(test(&input).expect("regex").highlights.len(), 1000);
    }
}
