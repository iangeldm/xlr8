//! The new text of a match (SPEC 35): literal, or with the groups of the
//! expression.

/// How a match becomes its new text.
#[derive(Debug, Clone, Default)]
pub struct Template {
    pub text: String,
    /// With **Use Regex**, `$1` and `${name}` are the groups.
    pub regex: bool,
    /// The names of the expression's groups, from 0.
    pub names: Vec<Option<String>>,
}

impl Template {
    /// The text that replaces `matched`, whose groups from 1 are `groups`.
    /// The syntax of the `regex` crate: `$$` is a `$`, and a group that does
    /// not exist is empty.
    pub fn expand(&self, matched: &str, groups: &[Box<str>]) -> String {
        if !self.regex {
            return self.text.clone();
        }
        let group = |name: &str| -> &str {
            let index = name
                .parse::<usize>()
                .ok()
                .or_else(|| self.names.iter().position(|n| n.as_deref() == Some(name)));
            match index {
                Some(0) => matched,
                Some(i) => groups.get(i - 1).map_or("", |g| g),
                None => "",
            }
        };
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let mut out = String::new();
        let mut rest = self.text.as_str();
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            if let Some(after) = rest.strip_prefix('$') {
                out.push('$');
                rest = after;
            } else if let Some(braced) = rest.strip_prefix('{')
                && let Some(end) = braced.find('}')
                && end > 0
                && braced[..end].chars().all(is_name)
            {
                out.push_str(group(&braced[..end]));
                rest = &braced[end + 1..];
            } else {
                let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
                if end == 0 {
                    out.push('$');
                } else {
                    out.push_str(group(&rest[..end]));
                    rest = &rest[end..];
                }
            }
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(text: &str, regex: bool) -> Template {
        Template {
            text: text.to_owned(),
            regex,
            names: vec![None, Some("k".to_owned()), None],
        }
    }

    #[test]
    fn literal_text_keeps_its_dollars() {
        assert_eq!(template("$1 ${k} $$", false).expand("m", &[]), "$1 ${k} $$");
    }

    #[test]
    fn groups_by_number_and_name_like_the_regex_crate() {
        let groups: Vec<Box<str>> = vec!["key".into(), "value".into()];
        let t = |text| template(text, true).expand("key=value", &groups);
        assert_eq!(t("$2=${k} $$ $0"), "value=key $ key=value");
        assert_eq!(t("$9|$|${nope}|$1x"), "|$||");
        assert_eq!(t("${a b}"), "${a b}");
        assert_eq!(t("${1}x $k"), "keyx key");
        assert_eq!(t("end$"), "end$");
    }
}
