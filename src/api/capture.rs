//! Captures (SPEC 28): `variable ← source`, where the source is a simple
//! JSON path (`$.data.token`, `$.items[0].id`, `$["a key"]`) or
//! `header:Name`. No filters and no wildcards.

use serde_json::Value;

use super::model::Capture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Key(String),
    Index(usize),
}

/// The steps of `$…`; `None` when it is not a path.
pub fn parse_path(path: &str) -> Option<Vec<Step>> {
    let mut rest = path.trim().strip_prefix('$')?;
    let mut steps = Vec::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('.') {
            let end = after.find(['.', '[']).unwrap_or(after.len());
            if end == 0 {
                return None;
            }
            steps.push(Step::Key(after[..end].to_owned()));
            rest = &after[end..];
        } else {
            let after = rest.strip_prefix('[')?;
            if let Some(quoted) = after.strip_prefix('"') {
                // The key is a JSON string: find its closing quote.
                let mut escaped = false;
                let close = quoted.bytes().position(|b| {
                    let end = b == b'"' && !escaped;
                    escaped = b == b'\\' && !escaped;
                    end
                })?;
                let key: String = serde_json::from_str(&after[..close + 2]).ok()?;
                steps.push(Step::Key(key));
                rest = after[close + 2..].strip_prefix(']')?;
            } else {
                let (index, tail) = after.split_once(']')?;
                steps.push(Step::Index(index.trim().parse().ok()?));
                rest = tail;
            }
        }
    }
    Some(steps)
}

/// The path of the scalar on `line` of pretty-printed JSON (one member per
/// line, as [`super::format::json`] writes it).
pub fn path_at_line(pretty: &str, line: usize) -> Option<Vec<Step>> {
    // The open containers: the step into each and, for arrays, the next index.
    let mut stack: Vec<(Option<Step>, Option<usize>)> = Vec::new();
    for (i, text) in pretty.lines().enumerate().take(line + 1) {
        let mut rest = text.trim().trim_end_matches(',');
        if rest.starts_with(['}', ']']) {
            stack.pop();
            continue;
        }
        let mut step = None;
        if let Some((Some(next), _)) = stack.last_mut().map(|(_, n)| (n.as_mut(), ())) {
            step = Some(Step::Index(*next));
            *next += 1;
        } else if rest.starts_with('"') {
            let mut keys = serde_json::Deserializer::from_str(rest).into_iter::<String>();
            if let Some(Ok(key)) = keys.next()
                && let Some(value) = rest[keys.byte_offset()..].strip_prefix(':')
            {
                step = Some(Step::Key(key));
                rest = value.trim_start();
            }
        }
        let opens = matches!(rest, "{" | "[");
        if i == line {
            if opens || rest == "{}" || rest == "[]" {
                return None;
            }
            return Some(
                stack
                    .into_iter()
                    .filter_map(|(s, _)| s)
                    .chain(step)
                    .collect(),
            );
        }
        if opens {
            stack.push((step, (rest == "[").then_some(0)));
        }
    }
    None
}

/// The path text of `steps`.
pub fn path_of(steps: &[Step]) -> String {
    let mut out = "$".to_owned();
    for step in steps {
        match step {
            Step::Index(i) => out.push_str(&format!("[{i}]")),
            Step::Key(k) if !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_') => {
                out.push('.');
                out.push_str(k);
            }
            Step::Key(k) => out.push_str(&format!("[{}]", Value::String(k.clone()))),
        }
    }
    out
}

pub fn lookup<'a>(value: &'a Value, steps: &[Step]) -> Option<&'a Value> {
    steps.iter().try_fold(value, |v, step| match step {
        Step::Key(k) => v.get(k.as_str()),
        Step::Index(i) => v.get(*i),
    })
}

/// A scalar as the text a variable holds.
pub fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        Value::Null => Some("null".to_owned()),
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// What a rule found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    pub variable: String,
    /// `Err`: why nothing was written.
    pub value: Result<String, String>,
}

/// Applies the rules in order to a response.
pub fn apply(rules: &[Capture], body: &[u8], headers: &[(String, String)]) -> Vec<Captured> {
    let mut json: Option<Option<Value>> = None;
    rules
        .iter()
        .filter(|r| !r.variable.trim().is_empty())
        .map(|rule| {
            let source = rule.source.trim();
            let value = if let Some(name) = source.strip_prefix("header:") {
                let name = name.trim();
                headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| format!("No header {name}"))
            } else {
                match parse_path(source) {
                    None => Err(format!("Not a JSON path or header: {source}")),
                    Some(steps) => json
                        .get_or_insert_with(|| serde_json::from_slice(body).ok())
                        .as_ref()
                        .ok_or_else(|| "The response is not JSON".to_owned())
                        .and_then(|v| {
                            lookup(v, &steps)
                                .and_then(scalar)
                                .ok_or_else(|| format!("No value at {source}"))
                        }),
                }
            };
            Captured {
                variable: rule.variable.trim().to_owned(),
                value,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_parse_and_print() {
        for path in [
            "$",
            "$.data.token",
            "$.items[0].id",
            r#"$["with space"][2]"#,
        ] {
            let steps = parse_path(path).expect(path);
            assert_eq!(path_of(&steps), path);
        }
        assert_eq!(
            parse_path(r#"$["a\"]b"]"#),
            Some(vec![Step::Key("a\"]b".to_owned())])
        );
        for bad in ["data", "$.", "$[x]", "$[\"a", "$..a", "$x"] {
            assert_eq!(parse_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn lines_of_a_formatted_body_have_paths() {
        let pretty = crate::api::format::json(
            r#"{"data":{"items":[{"id":1},{"id":"two","a b":true}],"n":[]},"z":null}"#,
        )
        .expect("json");
        let at = |needle: &str| {
            let line = pretty
                .lines()
                .position(|l| l.contains(needle))
                .expect(needle);
            path_at_line(&pretty, line).map(|p| path_of(&p))
        };
        assert_eq!(at("\"id\": 1").as_deref(), Some("$.data.items[0].id"));
        assert_eq!(at("two").as_deref(), Some("$.data.items[1].id"));
        assert_eq!(at("a b").as_deref(), Some("$.data.items[1][\"a b\"]"));
        assert_eq!(at("\"z\"").as_deref(), Some("$.z"));
        assert_eq!(at("\"n\""), None);
        assert_eq!(at("\"items\""), None);
    }

    #[test]
    fn rules_read_json_and_headers() {
        let rule = |variable: &str, source: &str| Capture {
            variable: variable.to_owned(),
            source: source.to_owned(),
        };
        let found = apply(
            &[
                rule("token", "$.data.token"),
                rule("n", "$.items[1]"),
                rule("loc", "header:location"),
                rule("missing", "$.nope"),
                rule("obj", "$.data"),
            ],
            br#"{"data":{"token":"abc"},"items":[1,2]}"#,
            &[("Location".to_owned(), "/x".to_owned())],
        );
        let values: Vec<_> = found.iter().map(|c| c.value.clone().ok()).collect();
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(values, [some("abc"), some("2"), some("/x"), None, None]);
    }
}
