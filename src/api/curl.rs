//! cURL (SPEC 28): a command from a request, and a request from a pasted
//! command (bash quoting, or cmd's with `^`).

use std::collections::VecDeque;

use super::http::Payload;
use super::model::{Auth, Body, Endpoint, FormField, FormValue, KeyValue, Method};
use super::multipart::Part;
use super::request::Prepared;
use super::url::{decode, path_rows, query_from_url};

/// Single-quoted for a POSIX shell.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

pub fn export(prepared: &Prepared) -> String {
    let request = &prepared.request;
    let mut lines = vec![format!("curl {}", quote(&request.url))];
    let implied = matches!(
        (&request.payload, request.method),
        (Payload::None, Method::Get)
            | (
                Payload::Bytes(_) | Payload::Multipart(_) | Payload::File(_),
                Method::Post
            )
    );
    if request.method == Method::Head {
        lines.push("-I".to_owned());
    } else if !implied {
        lines.push(format!("-X {}", request.method.as_str()));
    }
    if request.follow_redirects {
        lines.push("-L".to_owned());
    }
    if request.insecure_tls {
        lines.push("-k".to_owned());
    }
    if let Some((user, password)) = &prepared.basic {
        lines.push(format!("-u {}", quote(&format!("{user}:{password}"))));
    }
    for (name, value) in &request.headers {
        lines.push(format!("-H {}", quote(&format!("{name}: {value}"))));
    }
    match &request.payload {
        Payload::None => {}
        Payload::Bytes(bytes) => lines.push(format!(
            "--data-raw {}",
            quote(&String::from_utf8_lossy(bytes))
        )),
        Payload::File(path) => lines.push(format!(
            "--data-binary {}",
            quote(&format!("@{}", path.display()))
        )),
        Payload::Multipart(parts) => {
            for part in parts {
                let (flag, field) = match part {
                    // `-F` would read a file.
                    Part::Text { name, value } if value.starts_with(['@', '<']) => {
                        ("--form-string", format!("{name}={value}"))
                    }
                    Part::Text { name, value } => ("-F", format!("{name}={value}")),
                    Part::File { name, path } => ("-F", format!("{name}=@{}", path.display())),
                };
                lines.push(format!("{flag} {}", quote(&field)));
            }
        }
    }
    lines.join(" \\\n  ")
}

/// Whether a pasted text is a cURL command.
pub fn is_curl(text: &str) -> bool {
    let text = text.trim_start();
    ["curl ", "curl.exe ", "curl\t", "curl\n", "curl\r"]
        .iter()
        .any(|p| text.starts_with(p))
}

/// Words of a POSIX shell command: quotes, `$'…'` and `\` continuations.
fn words_bash(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => out.extend(word.take()),
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    w.push(c);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(n @ ('"' | '\\' | '$' | '`')) => w.push(n),
                            Some('\n') => {}
                            Some(n) => w.extend(['\\', n]),
                            None => w.push('\\'),
                        },
                        c => w.push(c),
                    }
                }
            }
            '$' if chars.peek() == Some(&'\'') => {
                chars.next();
                let w = word.get_or_insert_with(String::new);
                while let Some(c) = chars.next() {
                    match c {
                        '\'' => break,
                        '\\' => match chars.next() {
                            Some('n') => w.push('\n'),
                            Some('r') => w.push('\r'),
                            Some('t') => w.push('\t'),
                            Some(u @ ('u' | 'x')) => {
                                let max = if u == 'u' { 4 } else { 2 };
                                let mut hex = String::new();
                                while hex.len() < max
                                    && chars.peek().is_some_and(char::is_ascii_hexdigit)
                                {
                                    hex.extend(chars.next());
                                }
                                w.extend(
                                    u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32),
                                );
                            }
                            Some(n) => w.push(n),
                            None => w.push('\\'),
                        },
                        c => w.push(c),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') => {}
                Some('\r') => {
                    chars.next_if_eq(&'\n');
                }
                Some(n) => word.get_or_insert_with(String::new).push(n),
                None => {}
            },
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(word);
    out
}

/// Words of a `cmd.exe` command: `^` escapes first, then the C runtime's
/// double quotes.
fn words_cmd(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '^' {
            plain.push(c);
            continue;
        }
        match chars.next() {
            // `^` + newline joins lines; with an empty line it is a newline.
            Some('\n') => {
                if chars.next_if_eq(&'\n').is_some() {
                    plain.push('\n');
                }
            }
            Some(n) => plain.push(n),
            None => {}
        }
    }
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut chars = plain.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let w = word.get_or_insert_with(String::new);
                if quoted && chars.next_if_eq(&'"').is_some() {
                    w.push('"');
                } else {
                    quoted = !quoted;
                }
            }
            '\\' => {
                let w = word.get_or_insert_with(String::new);
                let mut slashes = 1;
                while chars.next_if_eq(&'\\').is_some() {
                    slashes += 1;
                }
                if chars.peek() == Some(&'"') {
                    w.extend(std::iter::repeat_n('\\', slashes / 2));
                    if slashes % 2 == 1 {
                        chars.next();
                        w.push('"');
                    }
                } else {
                    w.extend(std::iter::repeat_n('\\', slashes));
                }
            }
            c if c.is_whitespace() && !quoted => out.extend(word.take()),
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(word);
    out
}

fn is_cmd(text: &str) -> bool {
    text.contains("^\"") || text.lines().any(|l| l.trim_end().ends_with(" ^"))
}

/// The one-letter options that take a value.
const WITH_VALUE: &str = "XHdFubAeomwxcTrEDUCKtyYzQP";
/// Long options that take a value and are left out: without this the value
/// would pass for the URL.
const IGNORED_WITH_VALUE: [&str; 27] = [
    "--output",
    "--max-time",
    "--connect-timeout",
    "--write-out",
    "--proxy",
    "--proxy-user",
    "--proxy-header",
    "--noproxy",
    "--cookie-jar",
    "--upload-file",
    "--range",
    "--cert",
    "--cert-type",
    "--key",
    "--cacert",
    "--capath",
    "--ciphers",
    "--dump-header",
    "--resolve",
    "--connect-to",
    "--interface",
    "--unix-socket",
    "--limit-rate",
    "--max-redirs",
    "--max-filesize",
    "--retry",
    "--retry-delay",
];

/// The first letter of `-abc` and what follows it.
fn short_flag(word: &str) -> Option<(&str, &str)> {
    let letters = word.strip_prefix('-')?;
    let first = letters.chars().next().filter(|&c| c != '-')?;
    let (flag, rest) = letters.split_at(first.len_utf8());
    (!rest.is_empty()).then_some((flag, rest))
}

/// An endpoint read from a command.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub endpoint: Endpoint,
    /// The secret of the endpoint's auth, for the keyring.
    pub secret: Option<String>,
    /// Options that were not understood.
    pub ignored: Vec<String>,
}

pub fn parse(text: &str) -> Result<Parsed, String> {
    let words = if is_cmd(text) {
        words_cmd(text)
    } else {
        words_bash(text)
    };
    let mut words = VecDeque::from(words);
    if !words
        .pop_front()
        .is_some_and(|w| w == "curl" || w == "curl.exe")
    {
        return Err("Not a curl command".to_owned());
    }
    let mut method = None;
    let mut url = None;
    let mut headers: Vec<KeyValue> = Vec::new();
    let mut data: Vec<String> = Vec::new();
    let mut urlencoded: Vec<KeyValue> = Vec::new();
    let mut form: Vec<FormField> = Vec::new();
    let mut binary = None;
    let mut user = None;
    let mut insecure = false;
    let mut follow = false;
    let mut ignored = Vec::new();
    while let Some(word) = words.pop_front() {
        // `--long=value` and `-XPOST`.
        let (flag, joined) = if word.starts_with("--") {
            match word.split_once('=') {
                Some((f, v)) => (f.to_owned(), Some(v.to_owned())),
                None => (word.clone(), None),
            }
        } else if let Some((flag, rest)) = short_flag(&word) {
            let joined = if WITH_VALUE.contains(flag) {
                Some(rest.to_owned())
            } else {
                // `-sSL` is `-s -S -L`.
                words.push_front(format!("-{rest}"));
                None
            };
            (format!("-{flag}"), joined)
        } else {
            (word.clone(), None)
        };
        let mut value = || {
            joined
                .clone()
                .or_else(|| words.pop_front())
                .unwrap_or_default()
        };
        match flag.as_str() {
            "-X" | "--request" => {
                let name = value();
                method = Method::parse(&name);
                if method.is_none() {
                    ignored.push(format!("-X {name}"));
                }
            }
            "-H" | "--header" => {
                let line = value();
                match line.split_once(':') {
                    Some((name, v)) => headers.push(KeyValue::new(name.trim(), v.trim())),
                    None => headers.push(KeyValue::new(line.trim_end_matches(';'), "")),
                }
            }
            "-d" | "--data" | "--data-ascii" | "--data-binary" => {
                let v = value();
                match v.strip_prefix('@') {
                    Some(path) => binary = Some(path.into()),
                    None => data.push(v),
                }
            }
            "--data-raw" => data.push(value()),
            "--json" => {
                data.push(value());
                for name in ["Content-Type", "Accept"] {
                    headers.push(KeyValue::new(name, "application/json"));
                }
            }
            "--data-urlencode" => {
                let v = value();
                let (key, value) = v.split_once('=').unwrap_or(("", &v));
                urlencoded.push(KeyValue::new(key, value));
            }
            "-F" | "--form" | "--form-string" => {
                let v = value();
                let (key, value) = v.split_once('=').unwrap_or((&v, ""));
                let file = value.strip_prefix('@').filter(|_| flag != "--form-string");
                let value = match file {
                    Some(path) => FormValue::File(path.split(';').next().unwrap_or(path).into()),
                    None => FormValue::Text(value.to_owned()),
                };
                form.push(FormField {
                    key: key.to_owned(),
                    value,
                    enabled: true,
                });
            }
            "-u" | "--user" => user = Some(value()),
            "-A" | "--user-agent" => headers.push(KeyValue::new("User-Agent", &value())),
            "-e" | "--referer" => headers.push(KeyValue::new("Referer", &value())),
            "-b" | "--cookie" => headers.push(KeyValue::new("Cookie", &value())),
            "-k" | "--insecure" => insecure = true,
            "-L" | "--location" => follow = true,
            "-I" | "--head" => method = Some(Method::Head),
            "--compressed" => {}
            "--url" => url = Some(value()),
            f if IGNORED_WITH_VALUE.contains(&f)
                || (f.len() == 2 && WITH_VALUE.contains(&f[1..])) =>
            {
                value();
                ignored.push(flag);
            }
            f if f.starts_with('-') && f.len() > 1 => ignored.push(flag),
            _ if url.is_none() => url = Some(word),
            _ => ignored.push(word),
        }
    }
    let url = url.ok_or("The command has no URL")?;

    let mut endpoint = Endpoint::new(&name_of(&url));
    let mut secret = None;
    let content_type = headers
        .iter()
        .find(|h| h.key.eq_ignore_ascii_case("content-type"))
        .map(|h| h.value.to_ascii_lowercase());
    endpoint.body = if !form.is_empty() {
        // The boundary of the copied header no longer applies.
        headers.retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
        Body::FormData { fields: form }
    } else if let Some(path) = binary {
        Body::Binary { path: Some(path) }
    } else if !data.is_empty() || !urlencoded.is_empty() {
        data_body(data, urlencoded, content_type.as_deref())
    } else {
        Body::None
    };
    endpoint.method = method.unwrap_or(if endpoint.body.is_none() {
        Method::Get
    } else {
        Method::Post
    });
    // Auth goes to the keyring, not to the file.
    if let Some(user) = user {
        let (name, password) = user.split_once(':').unwrap_or((&user, ""));
        endpoint.auth = Auth::Basic {
            username: name.to_owned(),
        };
        secret = Some(password.to_owned());
    } else if let Some(at) = headers
        .iter()
        .position(|h| h.key.eq_ignore_ascii_case("authorization") && h.value.starts_with("Bearer "))
    {
        endpoint.auth = Auth::Bearer;
        secret = Some(
            headers.remove(at).value["Bearer ".len()..]
                .trim()
                .to_owned(),
        );
    }
    endpoint.path_params = path_rows(&url, &[]);
    endpoint.query = query_from_url(&url, &[]);
    endpoint.url = url;
    endpoint.headers = headers;
    endpoint.options.insecure_tls = insecure;
    // cURL follows redirects only with `-L`.
    endpoint.options.follow_redirects = (!follow).then_some(false);
    Ok(Parsed {
        endpoint,
        secret,
        ignored,
    })
}

fn data_body(data: Vec<String>, mut fields: Vec<KeyValue>, content_type: Option<&str>) -> Body {
    let text = data.join("&");
    let is_json = content_type.is_some_and(|c| c.contains("json"))
        || (content_type.is_none()
            && matches!(text.trim_start().chars().next(), Some('{' | '['))
            && serde_json::from_str::<serde::de::IgnoredAny>(&text).is_ok());
    if is_json {
        return Body::Json { text };
    }
    let form = content_type.is_none_or(|c| c.contains("x-www-form-urlencoded"));
    let pairs: Vec<&str> = text.split('&').filter(|p| !p.is_empty()).collect();
    if form && pairs.iter().all(|p| p.contains('=')) {
        for (i, pair) in pairs.iter().enumerate() {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let plain = |s: &str| decode(&s.replace('+', " "));
            fields.insert(i, KeyValue::new(&plain(k), &plain(v)));
        }
        return Body::Urlencoded { fields };
    }
    Body::Text {
        text,
        content_type: content_type
            .unwrap_or("application/x-www-form-urlencoded")
            .to_owned(),
    }
}

/// A name from the URL's path.
fn name_of(url: &str) -> String {
    let rest = url.split(['?', '#']).next().unwrap_or(url);
    let rest = rest.split_once("://").map_or(rest, |(_, r)| r);
    match rest.split_once('/') {
        Some((_, path)) if !path.trim_matches('/').is_empty() => {
            format!("/{}", path.trim_matches('/'))
        }
        Some((host, _)) => host.to_owned(),
        None => rest.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME_BASH: &str = r#"curl 'https://api.example.com/users?page=2' \
  -H 'accept: application/json' \
  -H 'authorization: Bearer abc.def' \
  -H 'content-type: application/json' \
  -H 'sec-ch-ua: "Chromium";v="128"' \
  --data-raw $'{"name":"O\'Brien","bio":"a\nb"}' \
  --compressed"#;

    const CHROME_CMD: &str = "curl ^\"https://api.example.com/users?page=2^&x=1^\" ^\n  -H ^\"accept: application/json^\" ^\n  -H ^\"sec-ch-ua: ^\\^\"Chromium^\\^\";v=^\\^\"128^\\^\"^\" ^\n  --data-raw ^\"^{^\\^\"name^\\^\":^\\^\"a^\\^\"^}^\"";

    fn headers(p: &Parsed) -> Vec<(&str, &str)> {
        p.endpoint
            .headers
            .iter()
            .map(|h| (h.key.as_str(), h.value.as_str()))
            .collect()
    }

    #[test]
    fn chrome_bash() {
        let p = parse(CHROME_BASH).expect("parsed");
        assert_eq!(p.endpoint.method, Method::Post);
        assert_eq!(p.endpoint.url, "https://api.example.com/users?page=2");
        assert_eq!(p.endpoint.query, [KeyValue::new("page", "2")]);
        assert_eq!(p.secret.as_deref(), Some("abc.def"));
        assert_eq!(p.endpoint.auth, Auth::Bearer);
        assert_eq!(headers(&p)[2], ("sec-ch-ua", "\"Chromium\";v=\"128\""));
        assert_eq!(
            p.endpoint.body,
            Body::Json {
                text: "{\"name\":\"O'Brien\",\"bio\":\"a\nb\"}".to_owned()
            }
        );
        assert!(p.ignored.is_empty());
    }

    #[test]
    fn chrome_cmd() {
        let p = parse(CHROME_CMD).expect("parsed");
        assert_eq!(p.endpoint.url, "https://api.example.com/users?page=2&x=1");
        assert_eq!(
            headers(&p),
            [
                ("accept", "application/json"),
                ("sec-ch-ua", "\"Chromium\";v=\"128\"")
            ]
        );
        assert_eq!(
            p.endpoint.body,
            Body::Json {
                text: "{\"name\":\"a\"}".to_owned()
            }
        );
    }

    #[test]
    fn postman_and_docs_examples() {
        let p = parse(
            "curl --location --request PUT 'http://localhost/a' \\\n--form 'f=@\"/tmp/x\"' --form 'k=v'",
        )
        .expect("parsed");
        assert_eq!(p.endpoint.method, Method::Put);
        assert_eq!(p.endpoint.options.follow_redirects, None);
        assert!(matches!(&p.endpoint.body, Body::FormData { fields } if fields.len() == 2));
        let p = parse("curl -XPOST https://api.stripe.com/v1/charges -u sk_test: -d amount=2000 -d currency=usd -k -sS").expect("parsed");
        assert_eq!(
            p.endpoint.body,
            Body::Urlencoded {
                fields: vec![
                    KeyValue::new("amount", "2000"),
                    KeyValue::new("currency", "usd")
                ]
            }
        );
        assert_eq!(
            p.endpoint.auth,
            Auth::Basic {
                username: "sk_test".to_owned()
            }
        );
        assert!(p.endpoint.options.insecure_tls);
        assert_eq!(p.ignored, ["-s", "-S"]);
        assert!(parse("curl -H 'a: b'").is_err());
        assert!(parse("wget x").is_err());
        assert!(is_curl("  curl 'x'") && !is_curl("curling x"));
    }

    #[test]
    fn joined_flags_and_values_that_are_not_the_url() {
        let p = parse("curl -sSLk --retry 3 -o out.txt -é https://a.dev/x").expect("parsed");
        assert_eq!(p.endpoint.url, "https://a.dev/x");
        assert!(p.endpoint.options.insecure_tls);
        assert_eq!(p.endpoint.options.follow_redirects, None);
        let p = parse("curl --json '{\"a\":1}' https://a.dev").expect("parsed");
        assert_eq!(p.endpoint.method, Method::Post);
        assert!(matches!(p.endpoint.body, Body::Json { .. }));
        let p = parse("curl --form-string a=@b https://a.dev").expect("parsed");
        let Body::FormData { fields } = p.endpoint.body else {
            panic!("form");
        };
        assert_eq!(fields[0].value, FormValue::Text("@b".to_owned()));
    }

    #[test]
    fn export_round_trips() {
        let source = parse(CHROME_BASH).expect("parsed");
        let mut project = crate::api::model::ApiProject::new("x");
        let id = source.endpoint.id.clone();
        project
            .items
            .push(crate::api::model::Item::Endpoint(Box::new(source.endpoint)));
        let prepared = crate::api::request::prepare(
            &project,
            &Default::default(),
            None,
            &id,
            &crate::config::ApiConfig::default(),
            None,
            None,
        )
        .expect("prepared");
        let command = export(&prepared);
        assert!(
            command.contains("-H 'Authorization: Bearer {{token}}'"),
            "{command}"
        );
        let again = parse(&command).expect("again");
        assert_eq!(again.secret.as_deref(), Some("{{token}}"));
        assert_eq!(again.endpoint.url, "https://api.example.com/users?page=2");
    }
}
