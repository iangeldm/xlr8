//! «Generate commit message» (SPEC 17): what is sent and how the answer
//! streams back.
//!
//! - The staged diff (`git diff --cached`); with nothing staged, the
//!   unstaged diff and the names of the untracked files.
//! - Files that look like secrets (`.env*`, `*.env`, `.dev.vars*`, `*.pem`,
//!   `*.key`, `id_rsa*`, `id_ed25519*`, `*.p12`, `*.pfx`) are sent by name only.
//! - The diff is cut to `max_diff_kb`; when cut, the full list of files with
//!   their `+N −M` is added.
//! - The last `recent_commits` subjects go along as a style guide.
//! - The answer streams (server-sent events) into the message box.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use super::AiError;
use super::openrouter::{TIMEOUT, chat_request};
use super::secret::ApiKey;
use crate::scm::exec::GitCmd;
use crate::scm::ops::LOCAL_TIMEOUT;

/// The bundled system prompt (`source_control.ai.system_prompt: null`).
pub const DEFAULT_SYSTEM_PROMPT: &str = "You write git commit messages. Follow the Conventional Commits format \
(feat, fix, docs, refactor, perf, test, chore, build, ci, style), in English. First line: \
type(optional scope): summary, imperative mood, at most 72 characters, no trailing period. \
If the change needs it, add a blank line and a short body of bullet points saying what changed \
and why. Match the style of the recent commits shown. Answer with the commit message only: no \
quotes, no code fences, no explanations.";

/// A changed file of the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// `(+, −)`; `None` for a binary.
    pub stat: Option<(u32, u32)>,
    pub untracked: bool,
}

/// Everything the prompt is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptInput {
    /// The diff (staged, or unstaged when nothing is staged).
    pub diff: String,
    /// Whether the diff is the staged one.
    pub staged: bool,
    pub files: Vec<ChangedFile>,
    pub recent: Vec<String>,
    pub max_diff_kb: u32,
}

/// Whether `path`'s file name looks like a secret.
pub fn is_secret(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        // Git quotes the names it escapes.
        .trim_matches('"')
        .to_ascii_lowercase();
    name.starts_with(".env")
        || name.starts_with(".dev.vars")
        || crate::project::env::holds_values(std::path::Path::new(&name))
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

/// What stands for the content of a secret file.
const NOT_SENT: &str = "(secret-looking file: content not sent)\n";

/// The diff with each secret file's section replaced by a one-line note.
pub fn strip_secrets(diff: &str) -> String {
    let mut out = String::with_capacity(diff.len());
    let mut skipping = false;
    for line in diff.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            // `a/path b/path`: the new path.
            let rest = rest.trim_end();
            let path = rest
                .rsplit_once(" b/")
                .or_else(|| rest.rsplit_once(" \"b/"))
                .map_or(rest, |(_, b)| b);
            skipping = is_secret(path);
            if skipping {
                out.push_str(&format!("diff --git a/{path} b/{path}\n{NOT_SENT}"));
                continue;
            }
        } else if !skipping
            && let Some(old) = line
                .strip_prefix("rename from ")
                .or_else(|| line.strip_prefix("copy from "))
            && is_secret(old.trim_end())
        {
            // The lines it had are still secret under another name.
            skipping = true;
            out.push_str(line);
            out.push_str(NOT_SENT);
        }
        if !skipping {
            out.push_str(line);
        }
    }
    out
}

/// `diff` cut to `max_kb` KB on a line (or char) boundary; `true` when cut.
pub fn cut_diff(diff: &str, max_kb: u32) -> (String, bool) {
    let max = usize::try_from(max_kb).unwrap_or(usize::MAX) * 1024;
    if diff.len() <= max {
        return (diff.to_owned(), false);
    }
    let mut end = max;
    while !diff.is_char_boundary(end) {
        end -= 1;
    }
    let end = diff[..end].rfind('\n').map_or(end, |i| i + 1);
    (diff[..end].to_owned(), true)
}

/// The system and user messages.
pub fn build_messages(input: &PromptInput, system_prompt: Option<&str>) -> (String, String) {
    let system = system_prompt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SYSTEM_PROMPT)
        .to_owned();
    let mut user = String::new();
    if !input.recent.is_empty() {
        user.push_str("Recent commit subjects of this repository (style guide):\n");
        for subject in &input.recent {
            user.push_str("- ");
            user.push_str(subject);
            user.push('\n');
        }
        user.push('\n');
    }
    let untracked: Vec<&ChangedFile> = input.files.iter().filter(|f| f.untracked).collect();
    if !input.staged && !untracked.is_empty() {
        user.push_str("New untracked files (by name):\n");
        for f in &untracked {
            user.push_str("- ");
            user.push_str(&f.path);
            user.push('\n');
        }
        user.push('\n');
    }
    let (diff, cut) = cut_diff(&strip_secrets(&input.diff), input.max_diff_kb);
    user.push_str(if input.staged {
        "Staged changes:\n"
    } else {
        "Changes (nothing is staged):\n"
    });
    user.push_str("```diff\n");
    user.push_str(&diff);
    if !diff.ends_with('\n') {
        user.push('\n');
    }
    user.push_str("```\n");
    if cut {
        user.push_str(&format!(
            "\nThe diff was cut at {} KB. Every changed file:\n",
            input.max_diff_kb
        ));
        for f in &input.files {
            let stat = match f.stat {
                Some((a, d)) => format!("+{a} \u{2212}{d}"),
                None => "binary".to_owned(),
            };
            let note = if f.untracked { " (new)" } else { "" };
            user.push_str(&format!("- {} {stat}{note}\n", f.path));
        }
    }
    user.push_str("\nWrite the commit message.");
    (system, user)
}

/// The request body (streamed).
pub fn request_body(model: &str, system: &str, user: &str) -> serde_json::Value {
    json!({
        "model": model,
        "stream": true,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
    })
}

/// One server-sent event line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseLine {
    /// Text to append.
    Delta(String),
    Done,
    /// An error inside the stream (OpenRouter's message).
    Error(String),
    /// A comment, an empty line or a chunk without text.
    Skip,
}

/// Parses one line of the stream.
pub fn parse_sse_line(line: &str) -> SseLine {
    let line = line.trim_end_matches(['\r', '\n']);
    let Some(data) = line.strip_prefix("data:") else {
        return SseLine::Skip;
    };
    let data = data.trim_start();
    if data == "[DONE]" {
        return SseLine::Done;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(data) else {
        return SseLine::Skip;
    };
    if let Some(message) = value
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(serde_json::Value::as_str)
    {
        return SseLine::Error(message.to_owned());
    }
    match value
        .pointer("/choices/0/delta/content")
        .and_then(serde_json::Value::as_str)
    {
        Some(text) if !text.is_empty() => SseLine::Delta(text.to_owned()),
        _ => SseLine::Skip,
    }
}

/// A finished message: code fences and wrapping quotes some models add
/// are taken off.
pub fn tidy_message(text: &str) -> String {
    let mut t = text.trim();
    if let Some(rest) = t.strip_prefix("```") {
        let rest = rest.split_once('\n').map_or("", |(_, r)| r);
        t = rest.strip_suffix("```").unwrap_or(rest).trim();
    }
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t = &t[1..t.len() - 1];
    }
    t.trim().to_owned()
}

/// Reads the repo's changes for the prompt (off the UI thread).
pub fn collect_input(repo: &Path, recent: u32, max_diff_kb: u32) -> PromptInput {
    let git = |args: &[&str]| {
        let out = GitCmd::new(repo)
            .args(["-c", "core.quotepath=false"])
            .args(args)
            .read_only()
            .timeout(LOCAL_TIMEOUT)
            .run();
        out.success().then(|| out.stdout_text())
    };
    // The prefixes tell a file's name, whatever `diff.noprefix` says.
    let plain = [
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    let staged_diff = git(&[&plain[..], &["--cached"]].concat()).unwrap_or_default();
    let staged = !staged_diff.trim().is_empty();
    let diff = if staged {
        staged_diff
    } else {
        git(&plain).unwrap_or_default()
    };
    let numstat_args: &[&str] = if staged {
        &["diff", "--cached", "--numstat"]
    } else {
        &["diff", "--numstat"]
    };
    let mut files: Vec<ChangedFile> = git(numstat_args)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let (a, d, path) = (parts.next()?, parts.next()?, parts.next()?);
            Some(ChangedFile {
                path: path.to_owned(),
                stat: a.parse().ok().zip(d.parse().ok()),
                untracked: false,
            })
        })
        .collect();
    if !staged {
        for path in git(&["ls-files", "--others", "--exclude-standard"])
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
        {
            files.push(ChangedFile {
                path: path.to_owned(),
                stat: None,
                untracked: true,
            });
        }
    }
    let recent = if recent == 0 {
        Vec::new()
    } else {
        git(&["log", &format!("-n{recent}"), "--format=%s"])
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect()
    };
    PromptInput {
        diff,
        staged,
        files,
        recent,
        max_diff_kb,
    }
}

/// Streams the answer: `on_delta` for each piece of text. Stops (with
/// `Cancelled`) when `cancel` is set between lines.
pub fn stream(
    key: &ApiKey,
    body: &serde_json::Value,
    cancel: &Arc<AtomicBool>,
    mut on_delta: impl FnMut(String),
) -> Result<(), AiError> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(TIMEOUT)
        .timeout_read(TIMEOUT)
        .build();
    let response = chat_request(&agent, key)
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(super::http_error)?;
    let reader = BufReader::new(response.into_reader());
    for line in reader.lines() {
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled);
        }
        let line = line.map_err(|err| {
            if err.kind() == std::io::ErrorKind::TimedOut
                || err.kind() == std::io::ErrorKind::WouldBlock
            {
                AiError::Timeout
            } else {
                AiError::Network(err.to_string())
            }
        })?;
        match parse_sse_line(&line) {
            SseLine::Delta(text) => on_delta(text),
            SseLine::Done => return Ok(()),
            SseLine::Error(message) => {
                return Err(AiError::Http {
                    status: 200,
                    message,
                });
            }
            SseLine::Skip => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(diff: &str, max_kb: u32) -> PromptInput {
        PromptInput {
            diff: diff.to_owned(),
            staged: true,
            files: vec![
                ChangedFile {
                    path: "src/a.rs".to_owned(),
                    stat: Some((3, 1)),
                    untracked: false,
                },
                ChangedFile {
                    path: ".env".to_owned(),
                    stat: Some((1, 0)),
                    untracked: false,
                },
            ],
            recent: vec!["feat: one".to_owned(), "fix: two".to_owned()],
            max_diff_kb: max_kb,
        }
    }

    const DIFF: &str = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
        "diff --git a/.env b/.env\n",
        "--- a/.env\n",
        "+++ b/.env\n",
        "@@ -0,0 +1 @@\n",
        "+API_TOKEN=super-secret-value\n",
    );

    #[test]
    fn secret_files_are_sent_by_name_only() {
        for path in [
            ".env",
            ".env.local",
            "deploy/prod.env",
            "Staging.ENV",
            ".dev.vars",
            "worker/.dev.vars.production",
            "\"a\\303\\261o/prod.env\"",
            "certs/server.pem",
            "id_rsa",
            "id_ed25519.pub",
            "a.key",
            "x.p12",
            "y.PFX",
        ] {
            assert!(is_secret(path), "{path}");
        }
        for path in [
            "src/env.rs",
            "keys.rs",
            "README.md",
            "environment.ts",
            "prod.env.example",
        ] {
            assert!(!is_secret(path), "{path}");
        }
        let (system, user) = build_messages(&input(DIFF, 60), None);
        assert_eq!(system, DEFAULT_SYSTEM_PROMPT);
        assert!(!user.contains("super-secret-value"), "{user}");
        assert!(user.contains("diff --git a/.env b/.env\n(secret-looking file: content not sent)"));
        assert!(user.contains("+new"));
        let body = request_body("m/x", &system, &user);
        assert!(!body.to_string().contains("super-secret-value"));
        assert_eq!(body["stream"], true);
    }

    #[test]
    fn a_renamed_or_quoted_secret_file_is_not_sent() {
        let renamed = "diff --git a/.env b/config.txt\nsimilarity index 90%\n\
                       rename from .env\nrename to config.txt\n--- a/.env\n+++ b/config.txt\n\
                       @@ -1 +1 @@\n-TOKEN=old-secret\n+TOKEN=new-secret\n\
                       diff --git a/b.rs b/b.rs\n+kept\n";
        let sent = strip_secrets(renamed);
        assert!(!sent.contains("-secret"), "{sent}");
        assert!(sent.contains("rename from .env") && sent.contains("+kept"));
        let quoted = "diff --git \"a/a\\tb.key\" \"b/a\\tb.key\"\n+private\n";
        assert!(!strip_secrets(quoted).contains("private"));
    }

    #[test]
    fn a_large_diff_is_cut_with_the_full_file_list() {
        let big: String = std::iter::once("diff --git a/src/a.rs b/src/a.rs\n".to_owned())
            .chain((0..4000).map(|i| format!("+line number {i:05} with some padding text\n")))
            .collect();
        assert!(big.len() > 150 * 1024, "{}", big.len());
        let (_, user) = build_messages(&input(&big, 60), None);
        let diff_part = user
            .split("```diff\n")
            .nth(1)
            .expect("diff")
            .split("```")
            .next()
            .expect("end");
        assert!(diff_part.len() <= 60 * 1024);
        assert!(user.contains("The diff was cut at 60 KB. Every changed file:"));
        assert!(user.contains("- src/a.rs +3 \u{2212}1"));
        assert!(user.contains("- .env +1 \u{2212}0"));
        let (_, small) = build_messages(&input(DIFF, 60), None);
        assert!(!small.contains("was cut"));
    }

    #[test]
    fn recent_commits_system_prompt_and_untracked_names() {
        let mut i = input(DIFF, 60);
        i.staged = false;
        i.files.push(ChangedFile {
            path: "new.txt".to_owned(),
            stat: None,
            untracked: true,
        });
        let (system, user) = build_messages(&i, Some("  Be brief.  "));
        assert_eq!(system, "Be brief.");
        assert!(user.starts_with(
            "Recent commit subjects of this repository (style guide):\n- feat: one\n- fix: two\n"
        ));
        assert!(user.contains("New untracked files (by name):\n- new.txt\n"));
        assert!(user.contains("Changes (nothing is staged):"));
        let (system, _) = build_messages(&i, Some("   "));
        assert_eq!(system, DEFAULT_SYSTEM_PROMPT, "a blank prompt is no prompt");
    }

    #[test]
    fn sse_lines() {
        assert_eq!(
            parse_sse_line(r#"data: {"choices":[{"delta":{"content":"feat: "}}]}"#),
            SseLine::Delta("feat: ".to_owned())
        );
        assert_eq!(parse_sse_line("data: [DONE]"), SseLine::Done);
        assert_eq!(parse_sse_line(": OPENROUTER PROCESSING"), SseLine::Skip);
        assert_eq!(parse_sse_line(""), SseLine::Skip);
        assert_eq!(
            parse_sse_line(r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#),
            SseLine::Skip
        );
        assert_eq!(
            parse_sse_line(r#"data: {"error":{"message":"Rate limit exceeded","code":429}}"#),
            SseLine::Error("Rate limit exceeded".to_owned())
        );
    }

    #[test]
    fn messages_are_tidied() {
        assert_eq!(tidy_message("```\nfeat: x\n```"), "feat: x");
        assert_eq!(
            tidy_message("```text\nfix: y\n\n- body\n```\n"),
            "fix: y\n\n- body"
        );
        assert_eq!(tidy_message("\"docs: z\""), "docs: z");
        assert_eq!(tidy_message("  chore: w  "), "chore: w");
    }

    #[test]
    fn cut_respects_lines_and_chars() {
        let (cut, was_cut) = cut_diff("ab\ncd\n", 1);
        assert_eq!((cut.as_str(), was_cut), ("ab\ncd\n", false));
        let text = "é".repeat(1000);
        let (cut, was_cut) = cut_diff(&text, 1);
        assert!(was_cut && cut.len() <= 1024 && cut.chars().all(|c| c == 'é'));
    }
}
