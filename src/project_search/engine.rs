//! The project search itself (SPEC 35): the pattern, the filters, the walk
//! and the matches of each file. No UI, and no thread of its own: [`run`]
//! blocks its caller while up to [`MAX_THREADS`] walker threads work.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ignore::WalkState;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use regex::bytes::{Regex, RegexBuilder};

use crate::files::document::{BINARY_SNIFF, LARGE_BYTES};
use crate::files::worker::{WalkOpts, walker};

/// Matches after which a search ends.
pub const MAX_MATCHES: usize = 10_000;
/// Characters of a line kept around its match.
pub const MAX_LINE_CHARS: usize = 200;
/// Time between two batches of results.
pub const BATCH_EVERY: Duration = Duration::from_millis(50);
/// Walker threads, never more than half the cores.
pub const MAX_THREADS: usize = 4;

/// What the user asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub include: String,
    pub exclude: String,
}

/// The matches of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMatches {
    /// Relative to the root, `/` separators.
    pub path: String,
    /// Of the content that was searched.
    pub hash: u64,
    pub matches: Vec<LineMatch>,
    pub folded: bool,
}

/// One match of one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMatch {
    /// From 1.
    pub line: u32,
    /// Bytes from the start of its line.
    pub col: u32,
    /// Bytes in the file.
    pub range: Range<u32>,
    /// At most [`MAX_LINE_CHARS`] characters of the line, around the match.
    pub text: Box<str>,
    /// The match in `text`.
    pub highlight: Range<u16>,
    /// Groups 1 and on; empty when the expression has none.
    pub groups: Box<[Box<str>]>,
}

/// A field that cannot be searched with, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    Pattern(String),
    Include(String),
    Exclude(String),
}

/// A query ready to run.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub regex: Regex,
    include: String,
    exclude: String,
    /// Whether a whole file may be tested before its lines (`\A` and `\z`
    /// mean something else there).
    prefilter: bool,
}

/// The regular expression of `query`, also used to replace.
pub fn build_regex(query: &SearchQuery) -> Result<Regex, String> {
    let mut pattern = if query.regex {
        query.text.clone()
    } else {
        regex::escape(&query.text)
    };
    if query.whole_word {
        pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!query.match_case)
        .multi_line(true)
        .crlf(true)
        .build()
        .map_err(|err| short_error(&err))
}

/// The last line of a `regex` error, which says what is wrong.
fn short_error(err: &regex::Error) -> String {
    let text = err.to_string();
    let last = text.lines().last().unwrap_or_default();
    last.strip_prefix("error: ").unwrap_or(last).to_owned()
}

/// Checks every field of `query`. Cheap: nothing is read.
pub fn compile(query: &SearchQuery) -> Result<Pattern, QueryError> {
    let regex = build_regex(query).map_err(QueryError::Pattern)?;
    globs(Path::new("."), &query.include).map_err(QueryError::Include)?;
    globs(Path::new("."), &query.exclude).map_err(QueryError::Exclude)?;
    Ok(Pattern {
        regex,
        include: query.include.clone(),
        exclude: query.exclude.clone(),
        prefilter: !(query.regex && (query.text.contains(r"\A") || query.text.contains(r"\z"))),
    })
}

/// The `.gitignore` globs of a comma separated field (`None`: empty field).
fn globs(root: &Path, field: &str) -> Result<Option<Gitignore>, String> {
    let mut builder = GitignoreBuilder::new(root);
    let mut any = false;
    for glob in field.split(',').map(str::trim).filter(|g| !g.is_empty()) {
        builder
            .add_line(None, glob)
            .map_err(|err| err.to_string())?;
        any = true;
    }
    if !any {
        return Ok(None);
    }
    builder.build().map(Some).map_err(|err| err.to_string())
}

/// What a finished search left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Files over [`LARGE_BYTES`].
    pub skipped_large: usize,
    /// It ended at [`MAX_MATCHES`].
    pub limited: bool,
}

/// The key of a relative path: what tells two spellings of a file apart.
pub fn path_key(rel: &str) -> String {
    if cfg!(windows) {
        rel.to_lowercase()
    } else {
        rel.to_owned()
    }
}

/// The path of `path` under `root` with `/` separators.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    Some(parts.join("/"))
}

pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

struct Batch {
    files: Vec<FileMatches>,
    sent: Option<Instant>,
}

/// Walks `root` as the Files tree does and hands the matches to `on_batch`,
/// at most one batch every [`BATCH_EVERY`]. `overrides` holds, by
/// [`path_key`], the text of the files with unsaved changes.
pub fn run(
    pattern: &Pattern,
    root: &Path,
    opts: WalkOpts,
    overrides: &HashMap<String, Arc<[u8]>>,
    cancel: &AtomicBool,
    on_batch: &(dyn Fn(Vec<FileMatches>) + Sync),
) -> Summary {
    let include = globs(root, &pattern.include).ok().flatten();
    let exclude = globs(root, &pattern.exclude).ok().flatten();
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    let mut builder = walker(root, opts, None);
    builder.threads((cores / 2).clamp(1, MAX_THREADS));
    // Replaces the walker's own filter, so `.git` is checked again here.
    builder.filter_entry(move |entry| {
        if entry.file_name() == ".git" {
            return false;
        }
        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
        entry.depth() == 0
            || !exclude
                .as_ref()
                .is_some_and(|g| g.matched(entry.path(), is_dir).is_ignore())
    });
    let found = AtomicUsize::new(0);
    let large = AtomicUsize::new(0);
    let limited = AtomicBool::new(false);
    let batch = Mutex::new(Batch {
        files: Vec::new(),
        sent: None,
    });
    let flush = |file: Option<FileMatches>| {
        let mut batch = batch.lock().unwrap_or_else(PoisonError::into_inner);
        batch.files.extend(file);
        if !batch.files.is_empty() && batch.sent.is_none_or(|at| at.elapsed() >= BATCH_EVERY) {
            batch.sent = Some(Instant::now());
            on_batch(std::mem::take(&mut batch.files));
        }
    };
    builder.build_parallel().run(|| {
        Box::new(|entry| {
            if cancel.load(Ordering::Relaxed) || limited.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                return WalkState::Continue;
            }
            let Some(rel) = relative(root, entry.path()) else {
                return WalkState::Continue;
            };
            // Outside the walk: `ignore`'s own include overrides would bring
            // back ignored files.
            if include
                .as_ref()
                .is_some_and(|g| !g.matched_path_or_any_parents(&rel, false).is_ignore())
            {
                return WalkState::Continue;
            }
            let disk;
            let bytes: &[u8] = match overrides.get(&path_key(&rel)) {
                Some(text) => text,
                None => {
                    if entry.metadata().is_ok_and(|m| m.len() > LARGE_BYTES) {
                        large.fetch_add(1, Ordering::Relaxed);
                        return WalkState::Continue;
                    }
                    let Ok(read) = std::fs::read(entry.path()) else {
                        return WalkState::Continue;
                    };
                    disk = read;
                    &disk
                }
            };
            let mut matches = search_bytes(pattern, bytes, cancel);
            if !matches.is_empty() {
                let before = found.fetch_add(matches.len(), Ordering::Relaxed);
                let room = MAX_MATCHES.saturating_sub(before);
                if matches.len() >= room {
                    limited.store(true, Ordering::Relaxed);
                    matches.truncate(room);
                }
            }
            let file = (!matches.is_empty()).then(|| FileMatches {
                path: rel,
                hash: content_hash(bytes),
                matches,
                folded: false,
            });
            flush(file);
            WalkState::Continue
        })
    });
    let rest = std::mem::take(&mut batch.lock().unwrap_or_else(PoisonError::into_inner).files);
    if !rest.is_empty() && !cancel.load(Ordering::Relaxed) {
        on_batch(rest);
    }
    Summary {
        skipped_large: large.into_inner(),
        limited: limited.into_inner(),
    }
}

/// The matches of a file's content, line by line, so none crosses a line
/// break. A binary file (a NUL in its head) has none.
pub fn search_bytes(pattern: &Pattern, bytes: &[u8], cancel: &AtomicBool) -> Vec<LineMatch> {
    let mut out = Vec::new();
    if memchr::memchr(0, &bytes[..bytes.len().min(BINARY_SNIFF)]).is_some() {
        return out;
    }
    let bom = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let content = &bytes[bom..];
    if pattern.prefilter && !pattern.regex.is_match(content) {
        return out;
    }
    let groups = pattern.regex.captures_len() > 1;
    for (number, (start, line)) in lines(content).enumerate() {
        if number % 1024 == 1023 && cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut add = |found: Range<usize>, groups: Box<[Box<str>]>| {
            // An empty match (`^`, `a*`) has nothing to show or replace.
            if found.is_empty() || out.len() >= MAX_MATCHES {
                return;
            }
            let (text, highlight) = excerpt(line, found.clone());
            let offset = bom + start;
            out.push(LineMatch {
                line: u32::try_from(number + 1).unwrap_or(u32::MAX),
                col: u32::try_from(found.start).unwrap_or(u32::MAX),
                range: u32::try_from(offset + found.start).unwrap_or(u32::MAX)
                    ..u32::try_from(offset + found.end).unwrap_or(u32::MAX),
                text,
                highlight,
                groups,
            });
        };
        if groups {
            for caps in pattern.regex.captures_iter(line) {
                let Some(whole) = caps.get(0) else { continue };
                let groups = (1..caps.len())
                    .map(|i| {
                        let bytes = caps.get(i).map_or(&[][..], |m| m.as_bytes());
                        String::from_utf8_lossy(bytes).into()
                    })
                    .collect();
                add(whole.range(), groups);
            }
        } else {
            for found in pattern.regex.find_iter(line) {
                add(found.range(), Box::default());
            }
        }
        if out.len() >= MAX_MATCHES {
            break;
        }
    }
    out
}

/// `(offset, line)` of each line, ending at `\n`, `\r\n` or a lone `\r` as
/// the editor splits them.
pub fn lines(content: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= content.len() {
            return None;
        }
        let at = start;
        let rest = &content[at..];
        let end = memchr::memchr2(b'\n', b'\r', rest).unwrap_or(rest.len());
        let crlf = rest.get(end) == Some(&b'\r') && rest.get(end + 1) == Some(&b'\n');
        start = at + end + if crlf { 2 } else { 1 };
        Some((at, &rest[..end]))
    })
}

/// The part of `line` shown for the match at `found`, and the match in it.
pub fn excerpt(line: &[u8], found: Range<usize>) -> (Box<str>, Range<u16>) {
    let matched = String::from_utf8_lossy(&line[found.clone()]);
    let kept = matched.chars().take(MAX_LINE_CHARS).count();
    let room = MAX_LINE_CHARS - kept;
    // Only the bytes that can be shown are decoded: a line may be megabytes.
    let head = &line[found.start.saturating_sub(MAX_LINE_CHARS * 4)..found.start];
    let tail = &line[found.end..line.len().min(found.end + MAX_LINE_CHARS * 4)];
    let head = String::from_utf8_lossy(head);
    let tail = String::from_utf8_lossy(tail);
    let head_len = head.chars().count();
    let tail_len = tail.chars().count();
    // Half before the match, more when the line ends soon after it.
    let before = head_len.min((room / 2).max(room.saturating_sub(tail_len)));
    let mut text: String = head.chars().skip(head_len - before).collect();
    let start = text.len();
    text.extend(matched.chars().take(kept));
    let end = text.len();
    text.extend(tail.chars().take(room - before));
    let offset = |at: usize| u16::try_from(at).unwrap_or(u16::MAX);
    (text.into(), offset(start)..offset(end))
}

#[cfg(test)]
mod tests;
