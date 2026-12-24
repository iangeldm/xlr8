//! `.env` files (SPEC 32): which there are, their keys compared with the
//! template, and their values, read only when one is asked for. Read only;
//! runs on `project-io`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Files larger than this are not read.
const MAX_FILE: u64 = 1024 * 1024;
const TEMPLATES: [&str; 3] = [".env.example", ".env.sample", ".env.template"];

/// A value of a `.env`: it never shows in `Debug`, so it never reaches the
/// log.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("••••")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub key: String,
    pub value: Secret,
    /// The value refers to another one (`${OTHER}`), which is not expanded.
    pub reference: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EnvKeyState {
    /// In the template, not in the file. Listed first.
    Missing,
    Empty,
    NotExpanded,
    NotInExample,
    Set,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvEntry {
    pub key: String,
    pub state: EnvKeyState,
}

/// What the section shows: keys and states, never values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvView {
    /// Every `.env` of the folder and the root, the nearest first.
    pub files: Vec<PathBuf>,
    pub file: Option<PathBuf>,
    pub template: Option<String>,
    pub entries: Vec<EnvEntry>,
    pub error: Option<String>,
}

/// `project.hide_env_values`: a `.env` opens with its values hidden.
static HIDE_VALUES: AtomicBool = AtomicBool::new(true);

pub fn set_hide_values(on: bool) {
    HIDE_VALUES.store(on, Ordering::Relaxed);
}

/// Whether the values of a `.env` are hidden until asked for.
pub fn hides_values() -> bool {
    HIDE_VALUES.load(Ordering::Relaxed)
}

/// Whether `path` opens with its values hidden.
pub fn opens_hidden(path: &Path) -> bool {
    hides_values() && holds_values(path)
}

/// Whether `path` is a file of environment variables with real values: not
/// an example or a template.
pub fn holds_values(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    let env = name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || matches!(name.as_str(), ".envrc" | ".dev.vars");
    let sample = |part: &str| {
        matches!(
            part,
            "example" | "examples" | "sample" | "template" | "dist" | "schema"
        )
    };
    env && !name.split(['.', '-', '_']).any(sample)
}

/// What stands for a hidden value: always as long, whatever the value.
const DOTS: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// The lines of a `.env` with every value hidden. The names and the comments
/// stay; a commented-out variable and a value over several lines hide too.
pub fn hidden_lines<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    // The quote that a value over several lines is waiting for.
    let mut open: Option<char> = None;
    lines
        .map(|line| {
            if let Some(quote) = open {
                if closes(line, quote) {
                    open = None;
                }
                return DOTS.to_owned();
            }
            let start = line.trim_start();
            if start.is_empty() {
                return line.to_owned();
            }
            let comment = start.starts_with('#');
            let Some((name, value)) = line.split_once('=') else {
                return if comment { line } else { DOTS }.to_owned();
            };
            let value = value.trim_start();
            if value.is_empty() {
                return line.to_owned();
            }
            if !comment
                && let Some(quote) = value
                    .chars()
                    .next()
                    .filter(|c| matches!(c, '"' | '\'' | '`'))
                && !closes(&value[1..], quote)
            {
                open = Some(quote);
            }
            format!("{name}={DOTS}")
        })
        .collect()
}

/// Whether `text` holds `quote` without a backslash before it.
fn closes(text: &str, quote: char) -> bool {
    let mut escaped = false;
    text.chars().any(|c| {
        let end = c == quote && !escaped;
        escaped = c == '\\' && !escaped;
        end
    })
}

/// `.env` and `.env.*` of the folder, then of the root, without templates.
pub fn files(cwd: &Path, root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let folders = if cwd == root {
        vec![cwd]
    } else {
        vec![cwd, root]
    };
    for folder in folders {
        let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                (name == ".env" || name.starts_with(".env.")) && !TEMPLATES.contains(&name.as_ref())
            })
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        // `.env` before `.env.local` and the rest.
        found.sort();
        out.append(&mut found);
    }
    out
}

/// The chosen file while it exists, else the nearest `.env`, else the first.
pub fn pick(files: &[PathBuf], chosen: Option<&Path>) -> Option<PathBuf> {
    chosen
        .and_then(|c| files.iter().find(|f| f.as_path() == c))
        .or_else(|| {
            files
                .iter()
                .find(|f| f.file_name().is_some_and(|n| n == ".env"))
        })
        .or_else(|| files.first())
        .cloned()
}

pub fn read(path: &Path) -> Result<Vec<Pair>, String> {
    let name = || path.file_name().unwrap_or_default().to_string_lossy();
    let file = std::fs::File::open(path).map_err(|e| format!("Cannot read {}: {e}", name()))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read {}: {e}", name()))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(format!("{} is larger than 1 MB", name()));
    }
    Ok(parse(&String::from_utf8_lossy(&bytes)))
}

/// `KEY=value`, `export KEY=value`, comments, single and double quotes; a
/// double-quoted value may span lines. A later key wins.
pub fn parse(text: &str) -> Vec<Pair> {
    let mut out: Vec<Pair> = Vec::new();
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    while let Some(line) = lines.next() {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, rest)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty()
            || key.starts_with('#')
            || !key
                .chars()
                .all(|c| c.is_alphanumeric() || "_.-".contains(c))
        {
            continue;
        }
        let rest = rest.trim_start();
        let (value, literal) = if let Some(quoted) = rest.strip_prefix('\'') {
            (
                quoted.split('\'').next().unwrap_or_default().to_owned(),
                true,
            )
        } else if let Some(quoted) = rest.strip_prefix('"') {
            (double_quoted(quoted, &mut lines), false)
        } else {
            // A `#` after a space starts a comment.
            let end = rest
                .find(" #")
                .or_else(|| rest.find("\t#"))
                .unwrap_or(rest.len());
            let value = if rest.starts_with('#') {
                ""
            } else {
                rest[..end].trim_end()
            };
            (value.to_owned(), false)
        };
        let reference = !literal && value.contains("${");
        out.retain(|p| p.key != key);
        out.push(Pair {
            key: key.to_owned(),
            value: Secret(value),
            reference,
        });
    }
    out
}

/// The rest of a double-quoted value, over more lines when it does not close.
fn double_quoted<'a>(first: &'a str, lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    let mut line = first;
    loop {
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return out,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(c @ ('"' | '\\')) => out.push(c),
                    Some(c) => {
                        out.push('\\');
                        out.push(c);
                    }
                    None => out.push('\\'),
                },
                c => out.push(c),
            }
        }
        let Some(next) = lines.next() else {
            return out;
        };
        out.push('\n');
        line = next;
    }
}

/// Writes `key=value` in the file `path`: in place of the key's line, or as a
/// new one at the end. The rest of the file stays byte for byte.
pub fn set(path: &Path, key: &str, value: &Secret, quote: bool) -> Result<(), String> {
    let name = || path.file_name().unwrap_or_default().to_string_lossy();
    let failed = |e: std::io::Error| format!("Cannot write {}: {e}", name());
    // A link keeps pointing at the file it shares.
    let path = &std::fs::canonicalize(path).map_err(failed)?;
    let meta = std::fs::metadata(path).map_err(failed)?;
    if meta.len() > MAX_FILE {
        return Err(format!("{} is larger than 1 MB", name()));
    }
    let text = std::fs::read_to_string(path).map_err(failed)?;
    let text = with_value(&text, key, &value.0, quote)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = std::fs::write(&tmp, text)
        .and_then(|()| std::fs::set_permissions(&tmp, meta.permissions()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.map_err(failed)
}

/// `text` with `key` set to `value`. Only a key whose value is one line is
/// replaced; the last one of a repeated key is the one that counts.
fn with_value(text: &str, key: &str, value: &str, quote: bool) -> Result<String, String> {
    let written = format!("{key}={}", encode(value, quote)?);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut found = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let start = body.trim_start_matches('\u{feff}').trim_start();
        let start = start.strip_prefix("export ").unwrap_or(start);
        if start.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            let name = body.len() - start.len();
            found = Some((at + name, at + body.len()));
        }
        at += line.len();
    }
    if let Some((from, to)) = found {
        let old = parse(&text[from..to]);
        if old.first().is_some_and(|p| !p.value.0.is_empty()) {
            return Err(format!("{key} already has a value"));
        }
        return Ok(format!("{}{written}{}", &text[..from], &text[to..]));
    }
    let gap = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        eol
    };
    Ok(format!("{text}{gap}{written}{eol}"))
}

/// `value` as a `.env` writes it.
fn encode(value: &str, quote: bool) -> Result<String, String> {
    let plain = |c: char| !c.is_whitespace() && !"\"'#$\\`".contains(c);
    if !quote {
        return if value.chars().all(plain) {
            Ok(value.to_owned())
        } else {
            Err("This value needs quotes".to_owned())
        };
    }
    // Single quotes keep `$` and `\` as they are.
    let literal = value.contains(['$', '\\', '"', '`']);
    if literal && !value.contains(['\'', '\n', '\r']) {
        return Ok(format!("'{value}'"));
    }
    if value.contains("${") {
        return Err("This value mixes quotes and ${}: edit the file".to_owned());
    }
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("\r\n", "\\n")
        .replace('\n', "\\n");
    Ok(format!("\"{escaped}\""))
}

/// What was pasted for `key`: a whole `KEY=value` line gives its value.
pub fn pasted(key: &str, text: &str) -> Secret {
    let line = text.trim();
    let line = line.strip_prefix("export ").unwrap_or(line);
    let whole = line
        .split_once('=')
        .is_some_and(|(name, _)| name.trim() == key);
    match parse(line).pop().filter(|_| whole) {
        Some(pair) => pair.value,
        None => Secret(text.trim().to_owned()),
    }
}

/// The keys of `file` against those of the template, the missing first.
pub fn compare(file: &[Pair], template: Option<&[Pair]>) -> Vec<EnvEntry> {
    let expected = |key: &str| template.is_none_or(|t| t.iter().any(|p| p.key == key));
    let mut out: Vec<EnvEntry> = file
        .iter()
        .map(|p| {
            let state = if p.value.0.is_empty() {
                EnvKeyState::Empty
            } else if p.reference {
                EnvKeyState::NotExpanded
            } else if !expected(&p.key) {
                EnvKeyState::NotInExample
            } else {
                EnvKeyState::Set
            };
            EnvEntry {
                key: p.key.clone(),
                state,
            }
        })
        .collect();
    for p in template.into_iter().flatten() {
        if !file.iter().any(|f| f.key == p.key) {
            out.push(EnvEntry {
                key: p.key.clone(),
                state: EnvKeyState::Missing,
            });
        }
    }
    out.sort_by_key(|e| e.state != EnvKeyState::Missing);
    out
}

/// The `.env` picked for `root` in `quick-open.json`.
pub fn chosen(recents: Option<&Path>, root: &Path) -> Option<PathBuf> {
    let file = super::recent::load(recents?).file;
    let relative = file.project(root)?.env_file.clone()?;
    Some(root.join(relative))
}

/// Where the `.env` of a request is looked for. It is read on the thread
/// that sends.
#[derive(Debug, Clone)]
pub struct EnvSource {
    pub cwd: PathBuf,
    pub root: PathBuf,
    /// `quick-open.json`, for the chosen file.
    pub recents: Option<PathBuf>,
}

impl EnvSource {
    /// The pairs of the chosen file; none when there is no file.
    pub fn pairs(&self) -> Vec<Pair> {
        let chosen = chosen(self.recents.as_deref(), &self.root);
        pick(&files(&self.cwd, &self.root), chosen.as_deref())
            .and_then(|file| read(&file).ok())
            .unwrap_or_default()
    }
}

/// The values of `keys` in the chosen file; one that is not there is an
/// unresolved variable.
pub fn values(
    cwd: &Path,
    root: &Path,
    recents: Option<&Path>,
    keys: &[String],
) -> Result<Vec<(String, Secret)>, String> {
    let chosen = chosen(recents, root);
    let file =
        pick(&files(cwd, root), chosen.as_deref()).ok_or("There is no .env file in this folder")?;
    let pairs = read(&file)?;
    keys.iter()
        .map(|key| {
            let pair = pairs.iter().find(|p| p.key == *key).ok_or_else(|| {
                format!("Unresolved variable {{{{env.{key}}}}}: it is not in the .env")
            })?;
            Ok((key.clone(), pair.value.clone()))
        })
        .collect()
}

/// Everything the section needs; `chosen` is the file picked before.
pub fn view(cwd: &Path, root: &Path, chosen: Option<&Path>) -> EnvView {
    let files = files(cwd, root);
    let Some(file) = pick(&files, chosen) else {
        return EnvView::default();
    };
    let template = file.parent().and_then(|folder| {
        TEMPLATES
            .iter()
            .map(|name| folder.join(name))
            .find(|p| p.is_file())
    });
    let expected = template.as_deref().and_then(|t| read(t).ok());
    let (entries, error) = match read(&file) {
        Ok(pairs) => (compare(&pairs, expected.as_deref()), None),
        Err(error) => (Vec::new(), Some(error)),
    };
    EnvView {
        files,
        file: Some(file),
        template: template.and_then(|t| Some(t.file_name()?.to_string_lossy().into_owned())),
        entries,
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value<'a>(pairs: &'a [Pair], key: &str) -> &'a str {
        &pairs.iter().find(|p| p.key == key).unwrap().value.0
    }

    #[test]
    fn the_format() {
        let pairs = parse(concat!(
            "\u{feff}# comment\n",
            "A=1\n",
            "export B = two words # note\n",
            "C='${A} # kept'\n",
            "D=\"line one\nline \\\"two\\\"\\n\"\n",
            "E=${A}/x\n",
            "F=\n",
            "G=a#b\n",
            "not a line\n",
            "A=3\n",
        ));
        assert_eq!(value(&pairs, "A"), "3");
        assert_eq!(value(&pairs, "B"), "two words");
        assert_eq!(value(&pairs, "C"), "${A} # kept");
        assert_eq!(value(&pairs, "D"), "line one\nline \"two\"\n");
        assert_eq!(value(&pairs, "F"), "");
        assert_eq!(value(&pairs, "G"), "a#b");
        let references: Vec<&str> = pairs
            .iter()
            .filter(|p| p.reference)
            .map(|p| p.key.as_str())
            .collect();
        assert_eq!(references, ["E"]);
    }

    #[test]
    fn a_value_is_written_and_read_back() {
        let text = "# top\r\nA=1\r\nexport B=\r\nC='x'";
        let out = with_value(text, "B", "two words", true).unwrap();
        assert_eq!(out, "# top\r\nA=1\r\nexport B=\"two words\"\r\nC='x'");
        let out = with_value(text, "NEW", "abc", false).unwrap();
        assert!(out.starts_with(text) && out.ends_with("C='x'\r\nNEW=abc\r\n"));
        assert!(
            with_value(text, "A", "2", true).is_err(),
            "never overwritten"
        );
        for hard in [
            "a$b",
            "p\\q",
            "say \"hi\"",
            "it's",
            "two\nlines",
            "#x",
            "${A}",
        ] {
            let out = with_value("", "K", hard, true).unwrap();
            let pairs = parse(&out);
            assert_eq!(value(&pairs, "K"), hard, "{out}");
            assert!(!pairs[0].reference, "{out}");
            assert!(with_value("", "K", hard, false).is_err(), "{hard}");
        }
    }

    #[test]
    fn only_files_with_real_values_hide() {
        for name in [
            ".env",
            ".env.local",
            ".env.production",
            "prod.env",
            ".envrc",
            ".ENV",
        ] {
            assert!(holds_values(Path::new(name)), "{name}");
        }
        for name in [
            ".env.example",
            ".env.template",
            ".env.local.example",
            "env.ts",
            "environment",
            ".environment",
        ] {
            assert!(!holds_values(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn hiding_leaves_no_trace_of_a_value() {
        let text = concat!(
            "# My app\n",
            "\n",
            "A=hunter2\n",
            "export B = \"hunter2 x\" # note\n",
            "#OLD=hunter2\n",
            "EMPTY=\n",
            "KEY=\"-----BEGIN\n",
            "hunter2\n",
            "END\"\n",
            "C='it'\n",
            "hunter2 alone\n",
            "LAST=1",
        );
        let out = hidden_lines(text.lines());
        assert_eq!(out.len(), text.lines().count());
        assert!(!out.join("\n").contains("hunter2"), "{out:?}");
        assert_eq!(out[0], "# My app");
        assert_eq!(out[2], format!("A={DOTS}"));
        assert_eq!(out[5], "EMPTY=");
        assert_eq!(out[8], DOTS);
        assert_eq!(out[9], format!("C={DOTS}"));
        assert_eq!(out[11], format!("LAST={DOTS}"));
    }

    #[test]
    fn a_pasted_line_gives_its_value() {
        assert_eq!(pasted("K", " abc ").0, "abc");
        assert_eq!(pasted("K", "K=\"a b\"").0, "a b");
        assert_eq!(pasted("K", "export K=abc").0, "abc");
        assert_eq!(pasted("K", "postgres://x?a=b").0, "postgres://x?a=b");
    }

    #[test]
    fn compared_with_the_template() {
        use EnvKeyState::{Empty, Missing, NotExpanded, NotInExample, Set};
        let file = parse("A=1\nB=\nC=${A}\nD=4\n");
        let template = parse("A=\nB=\nC=\nZ=\n");
        let got: Vec<(String, EnvKeyState)> = compare(&file, Some(&template))
            .into_iter()
            .map(|e| (e.key, e.state))
            .collect();
        let want = [
            ("Z", Missing),
            ("A", Set),
            ("B", Empty),
            ("C", NotExpanded),
            ("D", NotInExample),
        ];
        assert_eq!(got, want.map(|(k, s)| (k.to_owned(), s)));
        assert!(compare(&file, None).iter().all(|e| e.state != NotInExample));
    }

    #[test]
    fn files_of_the_folder_first_and_never_the_templates() {
        let dir = std::env::temp_dir().join(format!("xlr8-env-{}", std::process::id()));
        let web = dir.join("web");
        std::fs::create_dir_all(&web).unwrap();
        for f in [
            ".env",
            ".env.local",
            ".env.example",
            "web/.env.test",
            "web/.env",
        ] {
            std::fs::write(dir.join(f), "K=1").unwrap();
        }
        let found = files(&web, &dir);
        let names: Vec<PathBuf> = ["web/.env", "web/.env.test", ".env", ".env.local"]
            .iter()
            .map(|f| dir.join(f))
            .collect();
        assert_eq!(found, names);
        assert_eq!(pick(&found, None), Some(web.join(".env")));
        let chosen = dir.join(".env.local");
        assert_eq!(pick(&found, Some(&chosen)), Some(chosen.clone()));
        let seen = view(&dir, &dir, None);
        assert_eq!(seen.template.as_deref(), Some(".env.example"));
        assert!(!format!("{:?}", parse("K=hunter2")).contains("hunter2"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
