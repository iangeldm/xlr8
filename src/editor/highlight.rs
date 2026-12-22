//! Non-blocking lexical syntax highlighting for the input editor (SPEC 08).
//!
//! - [`CommandIndex`] scans `PATH` (respecting `PATHEXT` on Windows) on a
//!   background thread (`path-index`) into an in-memory `HashSet<String>` for
//!   O(1) non-blocking lookups (`try_read`) on the UI thread.
//! - [`highlight_command`] tokenizes a command buffer into [`HighlightSpan`]s:
//!   first token per pipeline/command segment (`CommandValid` / `CommandInvalid`),
//!   flags (`-f`, `--flag`), single/double-quoted strings, and shell operators
//!   (`|`, `&&`, `||`, `;`, `>`, `<`).
//! - Explicit command paths (`./x`) are checked on the `suggest-worker`
//!   thread: [`PathChecks`] asks when something changed, the highlighter only
//!   reads the answers.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use crate::shell::profiles::ShellKind;
use crate::suggest::worker::{SuggestCache, SuggestWorker};

/// Where explicit command paths are checked and their answers read.
struct PathChecker {
    cache: SuggestCache,
    send: Box<dyn Fn(PathBuf) + Send + Sync>,
}

impl std::fmt::Debug for PathChecker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PathChecker")
    }
}

/// Lexical token category for input editor highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum TokenKind {
    CommandValid,
    CommandInvalid,
    Flag,
    StringLiteral,
    Operator,
    Plain,
}

/// Byte range inside the editor text tagged with a [`TokenKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub struct HighlightSpan {
    pub byte_start: usize,
    pub byte_end: usize,
    pub kind: TokenKind,
}

/// Async `PATH` executable index + per-shell builtins for O(1) lookup on the UI thread.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct CommandIndex {
    executables: Arc<RwLock<HashSet<String>>>,
    /// The same names sorted, for prefix search (SPEC 09 completion).
    sorted: Arc<RwLock<Vec<String>>>,
    ready: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    /// Shared by every clone; empty until the worker starts.
    paths: Arc<OnceLock<PathChecker>>,
}

#[allow(dead_code)]
impl CommandIndex {
    /// Spawns a background thread (`path-index`) to index executables in `PATH`.
    /// Until the first scan completes, lookups return `None` without blocking.
    pub fn spawn() -> Self {
        let index = Self::unready();
        index.start_indexing();
        index
    }

    /// Starts the `path-index` background thread once (no-op if already
    /// started). Allows deferring `PATH` scanning past the first frame.
    pub fn start_indexing(&self) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let exec_bg = Arc::clone(&self.executables);
        let sorted_bg = Arc::clone(&self.sorted);
        let ready_bg = Arc::clone(&self.ready);
        let _ = std::thread::Builder::new()
            .name("path-index".to_owned())
            .spawn(move || {
                let indexed = scan_path_env();
                let names = sorted_names(&indexed);
                if let Ok(mut guard) = exec_bg.write() {
                    *guard = indexed;
                }
                if let Ok(mut guard) = sorted_bg.write() {
                    *guard = names;
                }
                ready_bg.store(true, Ordering::Release);
            });
    }

    /// Creates a pre-populated index immediately ready (for tests).
    pub fn from_entries(entries: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let set: HashSet<String> = entries
            .into_iter()
            .map(|e| normalize_command_key(&e.into()))
            .collect();
        Self {
            sorted: Arc::new(RwLock::new(sorted_names(&set))),
            executables: Arc::new(RwLock::new(set)),
            ready: Arc::new(AtomicBool::new(true)),
            started: Arc::new(AtomicBool::new(true)),
            paths: Arc::default(),
        }
    }

    /// Creates an empty index that is not yet ready (for testing non-blocking
    /// fallback or deferring indexing past the first frame).
    pub fn unready() -> Self {
        Self {
            executables: Arc::new(RwLock::new(HashSet::new())),
            sorted: Arc::new(RwLock::new(Vec::new())),
            ready: Arc::new(AtomicBool::new(false)),
            started: Arc::new(AtomicBool::new(false)),
            paths: Arc::default(),
        }
    }

    /// Checks explicit command paths on `worker` from now on.
    pub fn connect_paths(&self, worker: &SuggestWorker) {
        self.connect_path_checker(Arc::clone(worker.cache()), worker.command_checker());
    }

    fn connect_path_checker(
        &self,
        cache: SuggestCache,
        send: impl Fn(PathBuf) + Send + Sync + 'static,
    ) {
        let _ = self.paths.set(PathChecker {
            cache,
            send: Box::new(send),
        });
    }

    /// The last answer about `path`; `None` before the first one or while
    /// the cache is being written. Never blocks.
    fn checked_path(&self, path: &Path) -> Option<bool> {
        let cache = self.paths.get()?.cache.try_read().ok()?;
        cache.commands.get(path).copied()
    }

    /// Indexed executables starting with `prefix` (case-insensitive on
    /// Windows, where names are stored lowercase), in order, at most
    /// `limit`. Empty while the index is not ready or the lock is busy:
    /// never blocks.
    pub fn names_with_prefix(&self, prefix: &str, limit: usize) -> Vec<String> {
        if !self.is_ready() {
            return Vec::new();
        }
        let Ok(names) = self.sorted.try_read() else {
            return Vec::new();
        };
        let key = normalize_command_key(prefix);
        let start = names.partition_point(|n| n.as_str() < key.as_str());
        names[start..]
            .iter()
            .take_while(|n| n.starts_with(&key))
            .take(limit)
            .cloned()
            .collect()
    }

    /// Whether the initial background `PATH` scan has completed.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// Checks whether `token` is a known command (builtin, explicit path, or
    /// indexed `PATH` executable).
    ///
    /// Returns `None` if the index is not ready yet, an explicit path was not
    /// checked yet, or the lock is contended, so the UI thread never blocks.
    pub fn lookup(&self, token: &str, shell: ShellKind, cwd: Option<&Path>) -> Option<bool> {
        if token.is_empty() {
            return None;
        }
        if let Some(path) = explicit_command_path(token, cwd) {
            return self.checked_path(&path);
        }
        if is_shell_builtin(token, shell) {
            return Some(true);
        }
        if !self.is_ready() {
            return None;
        }
        let guard = self.executables.try_read().ok()?;
        let key = normalize_command_key(token);
        Some(guard.contains(&key))
    }
}

/// Lexical class of a [`LexToken`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexKind {
    /// Plain word, up to whitespace, a quote or an operator.
    Word,
    /// `'...'` or `"..."` (to the end of the text when unclosed).
    Quoted,
    /// Shell operator; `starts_command` for `|`, `&&`, `||`, `;`, `&`…
    Operator { starts_command: bool },
    /// A line break: the next word is a command again.
    Newline,
}

/// Byte range of one lexical token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexToken {
    pub start: usize,
    pub end: usize,
    pub kind: LexKind,
}

/// Splits `text` into words, quoted strings, operators and newlines
/// (horizontal whitespace is skipped). Pure: shared by the highlighter and
/// the completion context (SPEC 09).
pub fn lex(text: &str) -> Vec<LexToken> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            tokens.push(LexToken {
                start: i,
                end: i + 1,
                kind: LexKind::Newline,
            });
            i += 1;
            continue;
        }
        if b == b' ' || b == b'\t' || b == b'\r' {
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            let start = i;
            let quote = b;
            i += 1;
            while i < len {
                if quote == b'"' && bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(LexToken {
                start,
                end: i.min(len),
                kind: LexKind::Quoted,
            });
            continue;
        }
        if let Some((op_len, starts_command)) = match_operator(bytes, i) {
            tokens.push(LexToken {
                start: i,
                end: i + op_len,
                kind: LexKind::Operator { starts_command },
            });
            i += op_len;
            continue;
        }
        let start = i;
        while i < len {
            let c = bytes[i];
            if c == b' '
                || c == b'\t'
                || c == b'\r'
                || c == b'\n'
                || c == b'\''
                || c == b'"'
                || matches!(c, b'|' | b'&' | b';' | b'>' | b'<')
            {
                break;
            }
            i += 1;
        }
        tokens.push(LexToken {
            start,
            end: i,
            kind: LexKind::Word,
        });
    }
    tokens
}

/// Byte ranges of the words in command position.
fn command_words(text: &str) -> impl Iterator<Item = LexToken> {
    let mut expect_command = true;
    lex(text).into_iter().filter(move |token| match token.kind {
        LexKind::Newline => {
            expect_command = true;
            false
        }
        LexKind::Quoted => {
            expect_command = false;
            false
        }
        LexKind::Operator { starts_command } => {
            expect_command |= starts_command;
            false
        }
        // `FOO=bar cmd` keeps command position for `cmd`.
        LexKind::Word => {
            let command = expect_command && !is_env_assignment(&text[token.start..token.end]);
            if command {
                expect_command = false;
            }
            command
        }
    })
}

/// What the editor's explicit command paths were last checked for.
#[derive(Debug, Clone, Default)]
pub struct PathChecks {
    text: String,
    cwd: Option<PathBuf>,
    /// Last finished command of the tab.
    finished: Option<u64>,
}

impl PathChecks {
    /// Asks the worker about the explicit paths in command position when the
    /// text, the folder or the last finished command changed; otherwise it
    /// only compares.
    pub fn update(
        &mut self,
        text: &str,
        cwd: Option<&Path>,
        finished: Option<u64>,
        shell: ShellKind,
        index: &CommandIndex,
    ) {
        let Some(checker) = index.paths.get() else {
            return;
        };
        if self.text == text && self.cwd.as_deref() == cwd && self.finished == finished {
            return;
        }
        text.clone_into(&mut self.text);
        self.cwd = cwd.map(Path::to_path_buf);
        self.finished = finished;
        let mut sent: Vec<PathBuf> = Vec::new();
        for token in command_words(text) {
            let word = &text[token.start..token.end];
            if is_shell_builtin(word, shell) {
                continue;
            }
            if let Some(path) = explicit_command_path(word, cwd)
                && !sent.contains(&path)
            {
                sent.push(path.clone());
                (checker.send)(path);
            }
        }
    }
}

/// Tokenizes `text` into sorted, non-overlapping [`HighlightSpan`]s.
/// Whitespace between tokens is omitted (rendered as plain text).
#[allow(dead_code)]
pub fn highlight_command(
    text: &str,
    index: &CommandIndex,
    shell: ShellKind,
    cwd: Option<&Path>,
) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut commands = command_words(text).peekable();
    for token in lex(text) {
        let kind = match token.kind {
            LexKind::Newline => continue,
            LexKind::Quoted => TokenKind::StringLiteral,
            LexKind::Operator { .. } => TokenKind::Operator,
            LexKind::Word => {
                let word = &text[token.start..token.end];
                if commands.next_if(|c| c.start == token.start).is_some() {
                    match index.lookup(word, shell, cwd) {
                        Some(true) => TokenKind::CommandValid,
                        Some(false) => TokenKind::CommandInvalid,
                        None => TokenKind::Plain,
                    }
                } else if is_env_assignment(word) {
                    TokenKind::Plain
                } else if word.starts_with('-') && word.len() > 1 {
                    TokenKind::Flag
                } else {
                    TokenKind::Plain
                }
            }
        };
        spans.push(HighlightSpan {
            byte_start: token.start,
            byte_end: token.end,
            kind,
        });
    }
    spans
}

/// Matches a shell operator at `bytes[i..]`.
/// Returns `(byte_len, starts_new_command_segment)`.
fn match_operator(bytes: &[u8], i: usize) -> Option<(usize, bool)> {
    let rest = &bytes[i..];
    if rest.starts_with(b"2>&1") {
        return Some((4, false));
    }
    if rest.starts_with(b"||") || rest.starts_with(b"&&") || rest.starts_with(b"|&") {
        return Some((2, true));
    }
    if rest.starts_with(b">>")
        || rest.starts_with(b"<<")
        || rest.starts_with(b"2>")
        || rest.starts_with(b"&>")
    {
        return Some((2, false));
    }
    match rest[0] {
        b'|' | b';' => Some((1, true)),
        b'>' | b'<' => Some((1, false)),
        b'&' => Some((1, true)),
        _ => None,
    }
}

/// True for POSIX-style `NAME=value` prefixes before a command.
pub fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_explicit_path(token: &str) -> bool {
    token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with('/')
        || token.starts_with(".\\")
        || token.starts_with("..\\")
        || token.starts_with('\\')
        || token.starts_with("~/")
        || (token.len() >= 3
            && token.as_bytes()[0].is_ascii_alphabetic()
            && token.as_bytes()[1] == b':'
            && matches!(token.as_bytes()[2], b'\\' | b'/'))
}

/// The file an explicit command path (`./x`, `~/x`, `C:\x`) names from `cwd`;
/// `None` for any other word. Reads no disk.
fn explicit_command_path(token: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if !is_explicit_path(token) {
        return None;
    }
    if let Some(rest) = token.strip_prefix("~/") {
        return dirs::home_dir().map(|home| home.join(rest));
    }
    let path = PathBuf::from(token);
    match cwd {
        Some(base) if !path.is_absolute() => Some(base.join(path)),
        _ => Some(path),
    }
}

/// Whether `path` can be run. Reads the disk: never on the UI thread.
pub(crate) fn can_run(path: &Path) -> bool {
    path.is_file() || has_pathext_match(path)
}

/// Windows: `path` plus one of the `PATHEXT` extensions is a file.
#[cfg(windows)]
fn has_pathext_match(path: &Path) -> bool {
    let pathext =
        std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.PS1".to_owned());
    pathext.split(';').filter(|e| !e.is_empty()).any(|ext| {
        let mut candidate = path.as_os_str().to_os_string();
        candidate.push(ext);
        Path::new(&candidate).is_file()
    })
}

#[cfg(not(windows))]
fn has_pathext_match(_path: &Path) -> bool {
    false
}

fn sorted_names(set: &HashSet<String>) -> Vec<String> {
    let mut names: Vec<String> = set.iter().cloned().collect();
    names.sort_unstable();
    names
}

fn normalize_command_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    }
}

fn scan_path_env() -> HashSet<String> {
    let mut set = HashSet::new();
    let Some(path_var) = std::env::var_os("PATH") else {
        return set;
    };

    #[cfg(windows)]
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.PS1".to_owned())
        .split(';')
        .filter(|e| !e.is_empty())
        .map(|e| e.to_ascii_lowercase())
        .collect();

    for dir in std::env::split_paths(&path_var) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            #[cfg(windows)]
            {
                let lower = name_str.to_ascii_lowercase();
                for ext in &exts {
                    if let Some(stem) = lower.strip_suffix(ext.as_str()) {
                        if !stem.is_empty() {
                            set.insert(stem.to_owned());
                        }
                        set.insert(lower.clone());
                        break;
                    }
                }
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = entry.metadata()
                    && meta.is_file()
                    && (meta.permissions().mode() & 0o111 != 0)
                {
                    set.insert(name_str.to_owned());
                }
            }
        }
    }

    set
}

/// Builtins of `shell` (lowercase for PowerShell), for completion.
pub fn shell_builtins(shell: ShellKind) -> Vec<&'static str> {
    match shell {
        ShellKind::Pwsh | ShellKind::PowerShell => PWSH_BUILTINS.to_vec(),
        ShellKind::Bash => BASH_BUILTINS.to_vec(),
        ShellKind::Zsh => BASH_BUILTINS
            .iter()
            .chain(ZSH_EXTRA_BUILTINS)
            .copied()
            .collect(),
        ShellKind::Fish => FISH_BUILTINS.to_vec(),
        ShellKind::Other => Vec::new(),
    }
}

fn is_shell_builtin(token: &str, shell: ShellKind) -> bool {
    match shell {
        ShellKind::Pwsh | ShellKind::PowerShell => {
            let lower = token.to_ascii_lowercase();
            PWSH_BUILTINS.contains(&lower.as_str())
        }
        ShellKind::Bash => BASH_BUILTINS.contains(&token),
        ShellKind::Zsh => BASH_BUILTINS.contains(&token) || ZSH_EXTRA_BUILTINS.contains(&token),
        ShellKind::Fish => FISH_BUILTINS.contains(&token),
        ShellKind::Other => false,
    }
}

const PWSH_BUILTINS: &[&str] = &[
    "alias",
    "cat",
    "cd",
    "chdir",
    "clear",
    "clear-host",
    "cls",
    "copy",
    "copy-item",
    "cp",
    "del",
    "dir",
    "echo",
    "else",
    "elseif",
    "erase",
    "exit",
    "for",
    "foreach",
    "foreach-object",
    "format-list",
    "format-table",
    "function",
    "gc",
    "gci",
    "get-childitem",
    "get-command",
    "get-content",
    "get-help",
    "get-history",
    "get-item",
    "get-location",
    "get-module",
    "get-process",
    "get-service",
    "get-variable",
    "gl",
    "gm",
    "gp",
    "gps",
    "group-object",
    "help",
    "if",
    "import-module",
    "invoke-command",
    "invoke-expression",
    "invoke-restmethod",
    "invoke-webrequest",
    "irm",
    "iwr",
    "kill",
    "ls",
    "man",
    "md",
    "measure-object",
    "mkdir",
    "move",
    "move-item",
    "mv",
    "new-item",
    "ni",
    "out-file",
    "out-null",
    "out-string",
    "popd",
    "ps",
    "pushd",
    "pwd",
    "rd",
    "ren",
    "rename-item",
    "return",
    "ri",
    "rm",
    "rmdir",
    "select",
    "select-object",
    "select-string",
    "set",
    "set-content",
    "set-location",
    "set-variable",
    "sl",
    "sleep",
    "sort",
    "sort-object",
    "start",
    "start-process",
    "start-sleep",
    "stop-process",
    "switch",
    "tee-object",
    "test-path",
    "throw",
    "try",
    "type",
    "where",
    "where-object",
    "while",
    "write-error",
    "write-host",
    "write-output",
    "write-warning",
];

const BASH_BUILTINS: &[&str] = &[
    ".",
    ":",
    "[",
    "[[",
    "alias",
    "bg",
    "bind",
    "break",
    "builtin",
    "caller",
    "case",
    "cd",
    "command",
    "compgen",
    "complete",
    "compopt",
    "continue",
    "declare",
    "dirs",
    "disown",
    "echo",
    "enable",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "fc",
    "fg",
    "for",
    "function",
    "getopts",
    "hash",
    "help",
    "history",
    "if",
    "in",
    "jobs",
    "kill",
    "let",
    "local",
    "logout",
    "mapfile",
    "popd",
    "printf",
    "pushd",
    "pwd",
    "read",
    "readarray",
    "readonly",
    "return",
    "select",
    "set",
    "shift",
    "shopt",
    "source",
    "suspend",
    "test",
    "then",
    "time",
    "times",
    "trap",
    "true",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unset",
    "until",
    "wait",
    "while",
];

const ZSH_EXTRA_BUILTINS: &[&str] = &[
    "autoload", "chdir", "emulate", "noglob", "rehash", "setopt", "unsetopt", "vared", "whence",
    "where", "which", "zmodload", "zstyle",
];

const FISH_BUILTINS: &[&str] = &[
    ".",
    "abbr",
    "alias",
    "and",
    "argparse",
    "begin",
    "bg",
    "bind",
    "block",
    "break",
    "breakpoint",
    "builtin",
    "case",
    "cd",
    "command",
    "commandline",
    "complete",
    "contains",
    "continue",
    "count",
    "dirh",
    "dirs",
    "disown",
    "echo",
    "else",
    "emit",
    "end",
    "eval",
    "exec",
    "exit",
    "false",
    "fg",
    "for",
    "function",
    "functions",
    "help",
    "history",
    "if",
    "jobs",
    "math",
    "nextd",
    "not",
    "or",
    "path",
    "popd",
    "prevd",
    "printf",
    "pushd",
    "pwd",
    "random",
    "read",
    "realpath",
    "return",
    "set",
    "set_color",
    "source",
    "status",
    "string",
    "switch",
    "test",
    "time",
    "true",
    "type",
    "ulimit",
    "umask",
    "wait",
    "while",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::temp_dir;
    use crate::suggest::worker::WorkerEvent;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    fn kinds<'a>(
        text: &'a str,
        index: &CommandIndex,
        shell: ShellKind,
    ) -> Vec<(&'a str, TokenKind)> {
        highlight_command(text, index, shell, None)
            .into_iter()
            .map(|s| (&text[s.byte_start..s.byte_end], s.kind))
            .collect()
    }

    #[test]
    fn highlights_commands_flags_strings_and_operators() {
        let idx = CommandIndex::from_entries(["git", "rg", "cargo"]);
        let text = r#"git commit -m "hello world" && rg --line-number 'foo' | nonexistent"#;
        let result = kinds(text, &idx, ShellKind::Bash);
        assert_eq!(
            result,
            vec![
                ("git", TokenKind::CommandValid),
                ("commit", TokenKind::Plain),
                ("-m", TokenKind::Flag),
                ("\"hello world\"", TokenKind::StringLiteral),
                ("&&", TokenKind::Operator),
                ("rg", TokenKind::CommandValid),
                ("--line-number", TokenKind::Flag),
                ("'foo'", TokenKind::StringLiteral),
                ("|", TokenKind::Operator),
                ("nonexistent", TokenKind::CommandInvalid),
            ]
        );
    }

    #[test]
    fn recognizes_shell_builtins_and_env_prefix() {
        let idx = CommandIndex::from_entries(["cargo"]);
        let bash_res = kinds(
            "RUST_LOG=debug cargo test --release; cd /tmp",
            &idx,
            ShellKind::Bash,
        );
        assert_eq!(
            bash_res,
            vec![
                ("RUST_LOG=debug", TokenKind::Plain),
                ("cargo", TokenKind::CommandValid),
                ("test", TokenKind::Plain),
                ("--release", TokenKind::Flag),
                (";", TokenKind::Operator),
                ("cd", TokenKind::CommandValid),
                ("/tmp", TokenKind::Plain),
            ]
        );

        let pwsh_res = kinds(
            "Write-Output 'hi' | Select-Object -First 1",
            &idx,
            ShellKind::Pwsh,
        );
        assert_eq!(
            pwsh_res,
            vec![
                ("Write-Output", TokenKind::CommandValid),
                ("'hi'", TokenKind::StringLiteral),
                ("|", TokenKind::Operator),
                ("Select-Object", TokenKind::CommandValid),
                ("-First", TokenKind::Flag),
                ("1", TokenKind::Plain),
            ]
        );

        let fish_res = kinds("string split / $PWD", &idx, ShellKind::Fish);
        assert_eq!(fish_res[0], ("string", TokenKind::CommandValid));

        let zsh_res = kinds("setopt prompt_subst", &idx, ShellKind::Zsh);
        assert_eq!(zsh_res[0], ("setopt", TokenKind::CommandValid));
    }

    #[test]
    fn unready_index_stays_plain_without_blocking() {
        let idx = CommandIndex::unready();
        assert!(!idx.is_ready());
        let res = kinds("git status", &idx, ShellKind::Bash);
        assert_eq!(
            res,
            vec![("git", TokenKind::Plain), ("status", TokenKind::Plain)]
        );
        // Builtins still resolve even before PATH scan finishes.
        let builtin = kinds("cd /tmp", &idx, ShellKind::Bash);
        assert_eq!(builtin[0], ("cd", TokenKind::CommandValid));
    }

    #[test]
    fn multiline_and_redirections() {
        let idx = CommandIndex::from_entries(["echo"]);
        let text = "echo hi > out.txt\nunknown_cmd -v";
        let res = kinds(text, &idx, ShellKind::Bash);
        assert_eq!(
            res,
            vec![
                ("echo", TokenKind::CommandValid),
                ("hi", TokenKind::Plain),
                (">", TokenKind::Operator),
                ("out.txt", TokenKind::Plain),
                ("unknown_cmd", TokenKind::CommandInvalid),
                ("-v", TokenKind::Flag),
            ]
        );
    }

    /// A worker connected to `index`, and its events.
    fn path_worker(index: &CommandIndex) -> (SuggestWorker, Receiver<WorkerEvent>) {
        let (tx, rx) = channel();
        let worker = SuggestWorker::spawn(move |event| {
            let _ = tx.send(event);
        });
        index.connect_paths(&worker);
        (worker, rx)
    }

    fn first_kind(text: &str, index: &CommandIndex, cwd: &Path) -> TokenKind {
        highlight_command(text, index, ShellKind::Bash, Some(cwd))[0].kind
    }

    /// Waits for the worker to report `path`; only keeps a broken test from
    /// hanging.
    fn checked(events: &Receiver<WorkerEvent>, path: &Path) {
        loop {
            match events.recv_timeout(Duration::from_secs(30)) {
                Ok(WorkerEvent::CommandChecked(p)) if p == path => return,
                Ok(_) => {}
                Err(err) => panic!("{} not checked: {err}", path.display()),
            }
        }
    }

    #[test]
    fn explicit_paths_are_plain_until_the_worker_answers() {
        let dir = temp_dir("hl-pending");
        std::fs::write(dir.join("run.sh"), "#!/bin/sh\n").expect("write script");
        let index = CommandIndex::from_entries(Vec::<String>::new());
        let (_worker, events) = path_worker(&index);
        let text = "./run.sh --flag && ./missing.sh";
        assert_eq!(first_kind(text, &index, &dir), TokenKind::Plain);

        let mut checks = PathChecks::default();
        checks.update(text, Some(&dir), None, ShellKind::Bash, &index);
        checked(&events, &dir.join("./run.sh"));
        checked(&events, &dir.join("./missing.sh"));
        let spans = highlight_command(text, &index, ShellKind::Bash, Some(&dir));
        let kinds: Vec<_> = spans.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                TokenKind::CommandValid,
                TokenKind::Flag,
                TokenKind::Operator,
                TokenKind::CommandInvalid
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_created_later_becomes_valid_after_a_command_or_an_edit() {
        let dir = temp_dir("hl-later");
        let index = CommandIndex::from_entries(Vec::<String>::new());
        let (_worker, events) = path_worker(&index);
        for (name, finished, text_after) in
            [("a.sh", Some(1), "./a.sh"), ("b.sh", None, "./b.sh -v")]
        {
            let text = format!("./{name}");
            let path = dir.join(&text);
            let mut checks = PathChecks::default();
            checks.update(&text, Some(&dir), None, ShellKind::Bash, &index);
            checked(&events, &path);
            assert_eq!(first_kind(&text, &index, &dir), TokenKind::CommandInvalid);

            std::fs::write(dir.join(name), "").expect("create");
            checks.update(text_after, Some(&dir), finished, ShellKind::Bash, &index);
            checked(&events, &path);
            assert_eq!(first_kind(&text, &index, &dir), TokenKind::CommandValid);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn drawing_an_unchanged_editor_checks_nothing() {
        let index = CommandIndex::from_entries(Vec::<String>::new());
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&sent);
        index.connect_path_checker(Arc::default(), move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let mut checks = PathChecks::default();
        let cwd = Path::new("/work");
        let text = "./a ../b | ./a; ls ./not-a-command";
        for _ in 0..100 {
            checks.update(text, Some(cwd), Some(3), ShellKind::Bash, &index);
        }
        // `./a` once, `../b` is an argument of it, not a command.
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        checks.update(
            text,
            Some(Path::new("/other")),
            Some(3),
            ShellKind::Bash,
            &index,
        );
        assert_eq!(sent.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn explicit_paths_resolve_against_home_and_cwd() {
        let cwd = Path::new("/work");
        assert_eq!(
            explicit_command_path("./x", Some(cwd)),
            Some(cwd.join("./x"))
        );
        assert_eq!(
            explicit_command_path("~/bin/x", Some(cwd)),
            dirs::home_dir().map(|home| home.join("bin/x"))
        );
        assert_eq!(explicit_command_path("git", Some(cwd)), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_pathext_extension_can_be_left_out() {
        let dir = temp_dir("hl-pathext");
        std::fs::write(dir.join("tool.cmd"), "").expect("write");
        assert!(can_run(&dir.join("tool")));
        assert!(!can_run(&dir.join("other")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_spawn_indexes_path_and_becomes_ready() {
        let idx = CommandIndex::spawn();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !idx.is_ready() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(idx.is_ready(), "background PATH index did not finish");
        // A guaranteed-missing command resolves to false in O(1).
        assert_eq!(
            idx.lookup("xlr8_definitely_not_a_command_9999", ShellKind::Bash, None),
            Some(false)
        );
    }

    #[test]
    fn names_with_prefix_uses_the_sorted_list() {
        let idx = CommandIndex::from_entries(["git", "gitk", "go", "cargo", "git-lfs"]);
        assert_eq!(idx.names_with_prefix("git", 10), ["git", "git-lfs", "gitk"]);
        assert_eq!(idx.names_with_prefix("git", 1), ["git"]);
        assert_eq!(idx.names_with_prefix("g", 10).len(), 4);
        assert!(idx.names_with_prefix("zz", 10).is_empty());
        assert!(
            CommandIndex::unready()
                .names_with_prefix("g", 10)
                .is_empty()
        );
        if cfg!(windows) {
            assert_eq!(idx.names_with_prefix("GO", 10), ["go"]);
        }
    }
}
