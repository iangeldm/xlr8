//! Local text utilities (SPEC 35): one pure function each. Nothing leaves the
//! machine, and nothing is logged or saved.

mod codec;
mod hash;
mod json;
mod jwt;
mod regex_test;
mod time;
mod uuid;

use std::ops::Range;

/// Bytes of input a utility takes.
pub const MAX_INPUT: usize = 1024 * 1024;
/// Matches **Test Regex** shows.
pub const MAX_REGEX_MATCHES: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UtilityKind {
    Jwt,
    Base64Encode,
    Base64Decode,
    UrlEncode,
    UrlDecode,
    Timestamp,
    Uuid,
    Hash,
    FormatJson,
    TestRegex,
}

impl UtilityKind {
    pub const ALL: [UtilityKind; 10] = [
        Self::Jwt,
        Self::Base64Encode,
        Self::Base64Decode,
        Self::UrlEncode,
        Self::UrlDecode,
        Self::Timestamp,
        Self::Uuid,
        Self::Hash,
        Self::FormatJson,
        Self::TestRegex,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Jwt => "Decode JWT",
            Self::Base64Encode => "Base64 Encode",
            Self::Base64Decode => "Base64 Decode",
            Self::UrlEncode => "URL Encode",
            Self::UrlDecode => "URL Decode",
            Self::Timestamp => "Convert Timestamp",
            Self::Uuid => "Generate UUID",
            Self::Hash => "Hash Text",
            Self::FormatJson => "Format JSON",
            Self::TestRegex => "Test Regex",
        }
    }
}

/// A value of a result, with its own **Copy**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputRow {
    pub label: &'static str,
    pub value: String,
}

fn row(label: &'static str, value: impl Into<String>) -> OutputRow {
    OutputRow {
        label,
        value: value.into(),
    }
}

/// A result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    pub rows: Vec<OutputRow>,
    /// The matches of **Test Regex** in the input.
    pub highlights: Vec<Range<usize>>,
}

impl From<Vec<OutputRow>> for Output {
    fn from(rows: Vec<OutputRow>) -> Self {
        Self {
            rows,
            highlights: Vec::new(),
        }
    }
}

/// What a utility runs on.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub text: String,
    /// The expression of **Test Regex**.
    pub pattern: String,
    /// Its `i`, `m` and `s` options.
    pub ignore_case: bool,
    pub multi_line: bool,
    pub dot_all: bool,
}

/// Runs `kind`. `now` is in seconds since 1970 and `offset` gives the local
/// zone's offset at a time, for **Convert Timestamp**.
pub fn run(
    kind: UtilityKind,
    input: &Input,
    now: i64,
    offset: &dyn Fn(i64) -> i32,
) -> Result<Output, String> {
    let text = input.text.as_str();
    if text.len() > MAX_INPUT {
        return Err("The input is over 1 MB".to_owned());
    }
    match kind {
        UtilityKind::Jwt => jwt::decode(text, now, offset),
        UtilityKind::Base64Encode => Ok(codec::base64_encode(text)),
        UtilityKind::Base64Decode => codec::base64_decode(text),
        UtilityKind::UrlEncode => Ok(vec![row("Result", codec::url_encode(text))]),
        UtilityKind::UrlDecode => Ok(vec![row("Result", codec::url_decode(text)?)]),
        UtilityKind::Timestamp => time::convert(text, now, offset),
        UtilityKind::Uuid => Ok(vec![row("UUID", uuid::v4()?)]),
        UtilityKind::Hash => Ok(hash::all(text.as_bytes())),
        UtilityKind::FormatJson => json::format(text),
        UtilityKind::TestRegex => return regex_test::test(input),
    }
    .map(Output::from)
}
