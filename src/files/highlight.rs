//! Syntax highlighting of the viewer (SPEC 13): `syntect` grammars from
//! `two-face`, parsed in the `highlight-worker` thread, range by range.
//!
//! - The `SyntaxSet` loads once, lazily, in the worker (never at startup).
//! - The syntax comes from the extension, then the file name (`Makefile`,
//!   `Dockerfile`…), then the first line (shebang); none is plain text.
//! - Every [`CHECKPOINT_EVERY`] lines the parser state (`ParseState` and
//!   the scope stack, which plays the part of syntect's `HighlightState`
//!   without a theme) is kept, so a range parses from the nearest
//!   checkpoint before it.
//! - A chunk of [`CHECKPOINT_EVERY`] lines that takes more than
//!   [`CHUNK_BUDGET`] turns highlighting off for that file.
//! - Scopes map to [`SyntaxColor`], resolved with the active theme on the
//!   UI thread: changing the theme does not highlight again.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use winit::event_loop::EventLoopProxy;

use super::document::DocId;
use crate::event::UserEvent;

/// Lines between two parser checkpoints.
pub const CHECKPOINT_EVERY: usize = 256;
/// Highlighted lines kept per document on the UI side.
pub const LINE_CACHE: usize = 20_000;
/// A checkpoint chunk slower than this turns highlighting off.
pub const CHUNK_BUDGET: Duration = Duration::from_millis(50);
/// Idle duration after all documents close before releasing `SyntaxSet`
/// (~40–60 MB heap) on `highlight-worker` (SPEC 25).
/// Idle time with zero open documents before `highlight-worker` releases its
/// `SyntaxSet` from heap (5 minutes avoids re-decompressing grammars between
/// tab close/reopen while still freeing memory when truly idle).
const SYNTAX_IDLE_RELEASE: Duration = Duration::from_secs(300);

/// The budget of a chunk in this build.
fn chunk_budget() -> Duration {
    if cfg!(debug_assertions) {
        CHUNK_BUDGET * 20
    } else {
        CHUNK_BUDGET
    }
}

/// What a highlighted stretch of a line looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxColor {
    Comment,
    String,
    Number,
    Keyword,
    Function,
    Type,
    Parameter,
    Tag,
    Property,
    Operator,
    Punctuation,
    Heading,
    /// Markdown (v1.10.0): emphasis and quotes, in the text's color or the
    /// closest syntax color.
    Strong,
    Emphasis,
    Strike,
    Quote,
    Code,
    Link,
    Plain,
}

/// A highlighted stretch of one line (bytes of that line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyledSpan {
    pub byte_start: u32,
    pub byte_end: u32,
    pub color: SyntaxColor,
    pub bold: bool,
}

/// What `highlight-worker` is asked to do.
#[derive(Debug, Clone)]
pub enum HighlightRequest {
    Open {
        doc: DocId,
        path: PathBuf,
        text: Arc<str>,
        line_starts: Arc<[u32]>,
    },
    /// Lines `first..=last` (answered as `Highlighted`).
    Range {
        doc: DocId,
        first: u32,
        last: u32,
    },
    /// Replaces a document's text after an edit starting at
    /// `edited_from_line`, keeping all checkpoints before that line, and
    /// optionally re-highlighting `visible` (`first..=last`) right away
    /// (SPEC 18).
    Update {
        doc: DocId,
        version: u64,
        text: Arc<str>,
        line_starts: Arc<[u32]>,
        edited_from_line: u32,
        visible: Option<(u32, u32)>,
    },
    Close {
        doc: DocId,
    },
    /// Highlights a fenced code block for the Markdown preview (SPEC 24).
    Snippet {
        key: u64,
        lang: String,
        text: Arc<str>,
    },
    /// Preloads `SyntaxSet` on the worker and signals `ready` (used by `--bench files`).
    Warm(Arc<std::sync::atomic::AtomicBool>),
}

/// Highlights a fenced code snippet off the UI thread using `set`.
fn highlight_snippet_with(set: &SyntaxSet, lang: &str, text: &str) -> Vec<Vec<StyledSpan>> {
    const MAX_SNIPPET_LINES: usize = 2_000;
    let token = lang.trim();
    if token.is_empty() {
        return Vec::new();
    }
    let first_line = text.lines().next().unwrap_or("");
    let fake_path = PathBuf::from(format!("snippet.{token}"));
    let syntax = set
        .find_syntax_by_token(token)
        .filter(|s| s.name != set.find_syntax_plain_text().name)
        .or_else(|| detect(set, &fake_path, first_line));
    let Some(syntax) = syntax else {
        return Vec::new();
    };
    let mut state = Checkpoint::new(syntax);
    text.lines()
        .take(MAX_SNIPPET_LINES)
        .map(|line| state.line(line, set))
        .collect()
}

#[cfg(test)]
pub fn highlight_snippet(lang: &str, text: &str) -> Vec<Vec<StyledSpan>> {
    highlight_snippet_with(syntax_set(), lang, text)
}

/// `two-face`'s grammars plus xlr8's own (`assets/syntaxes/`), linked and
/// `flate2`-compressed by `build.rs`.
fn load_syntaxes() -> SyntaxSet {
    let dump = include_bytes!(concat!(env!("OUT_DIR"), "/syntaxes.bin"));
    let decoder = std::io::BufReader::new(flate2::read::DeflateDecoder::new(&dump[..]));
    syntect::dumps::from_reader(decoder).unwrap_or_else(|err| {
        log::error!("highlight: bundled grammars: {err}");
        SyntaxSet::new()
    })
}

/// The grammars, loaded on first use (used by unit tests; the live worker
/// owns its own `SyntaxSet` so it can release it after 60 s idle).
#[cfg(test)]
pub fn syntax_set() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(load_syntaxes)
}

/// Web project files whose extension or name no grammar lists (SPEC 22):
/// the name of the grammar they use.
fn alias(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let by_name = match name.as_str() {
        ".babelrc" | ".prettierrc" | ".eslintrc" | ".swcrc" | "bun.lock" | "jsconfig.json" => {
            Some("JSON")
        }
        ".npmrc" | ".editorconfig" => Some("INI"),
        ".gitattributes" => Some("Git Attributes"),
        _ if name == ".env" || name.starts_with(".env.") => Some("DotENV"),
        _ if name.starts_with("dockerfile.") => Some("Dockerfile"),
        _ if name.starts_with("tsconfig.") && name.ends_with(".json") => Some("JSON"),
        _ => None,
    };
    by_name.or_else(|| match name.rsplit_once('.')?.1 {
        "mjs" | "cjs" => Some("JavaScript"),
        "mts" | "cts" => Some("TypeScript"),
        // The grammar of `.tsx`, which knows JSX; the JavaScript one does not.
        "jsx" => Some("TypeScriptReact"),
        "jsonc" | "json5" | "code-workspace" => Some("JSON"),
        "pcss" | "postcss" => Some("CSS"),
        "dockerfile" => Some("Dockerfile"),
        _ => None,
    })
}

/// The syntax of `path` (extension, file name, then `first_line`); `None`
/// for plain text.
pub fn detect<'a>(
    set: &'a SyntaxSet,
    path: &Path,
    first_line: &str,
) -> Option<&'a SyntaxReference> {
    if let Some(syntax) = alias(path).and_then(|name| set.find_syntax_by_name(name)) {
        return Some(syntax);
    }
    let by_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(|e| set.find_syntax_by_extension(e));
    let by_name = || {
        path.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| set.find_syntax_by_extension(n))
    };
    let by_line = || set.find_syntax_by_first_line(first_line);
    by_ext
        .or_else(by_name)
        .or_else(by_line)
        .filter(|s| s.name != set.find_syntax_plain_text().name)
}

/// Scope prefix → color, from the spec's table. At one scope level the
/// longest matching prefix wins (`keyword.operator` over `keyword`).
fn table() -> &'static [(Scope, SyntaxColor)] {
    static TABLE: OnceLock<Vec<(Scope, SyntaxColor)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        use SyntaxColor::*;
        [
            ("comment", Comment),
            ("string", String),
            ("constant.character", String),
            ("constant.numeric", Number),
            ("constant.language", Number),
            ("keyword", Keyword),
            ("storage", Keyword),
            ("entity.name.function", Function),
            ("support.function", Function),
            ("entity.name.type", Type),
            ("support.type", Type),
            ("entity.name.class", Type),
            ("variable.parameter", Parameter),
            ("entity.other.attribute-name", Parameter),
            ("entity.name.tag", Tag),
            ("variable.other.property", Property),
            ("support.type.property-name", Property),
            ("meta.object-literal.key", Property),
            ("keyword.operator", Operator),
            ("punctuation", Punctuation),
            ("markup.heading", Heading),
            ("markup.bold", Strong),
            ("markup.italic", Emphasis),
            ("markup.strikethrough", Strike),
            ("markup.quote", Quote),
            ("markup.raw", Code),
            // Inside a fence, what its language leaves out is plain.
            ("markup.raw.code-fence", Plain),
            ("markup.underline.link", Link),
            ("meta.link.inline.description", String),
            ("meta.link.reference.description", String),
            ("meta.image.inline.description", String),
            ("string.other.link.description", String),
            ("punctuation.definition.list_item", Operator),
            ("punctuation.definition.heading", Heading),
            ("punctuation.definition.bold", Strong),
            ("punctuation.definition.italic", Emphasis),
            ("punctuation.definition.raw", Code),
            ("punctuation.definition.thematic-break", Operator),
            ("meta.separator.thematic-break", Operator),
            ("punctuation.definition.strikethrough", Strike),
            ("punctuation.definition.blockquote", Operator),
            ("markup.list.numbered.bullet", Operator),
            ("constant.other.language-name", Type),
            ("punctuation.separator.table-cell", Operator),
            ("punctuation.section.table-header", Operator),
        ]
        .into_iter()
        .filter_map(|(s, c)| Scope::new(s).ok().map(|scope| (scope, c)))
        .collect()
    })
}

/// The color of the innermost scope of `stack` that the table knows.
pub fn color_of(stack: &[Scope]) -> SyntaxColor {
    for scope in stack.iter().rev() {
        let best = table()
            .iter()
            .filter(|(prefix, _)| prefix.is_prefix_of(*scope))
            .max_by_key(|(prefix, _)| prefix.len());
        if let Some((_, color)) = best {
            return *color;
        }
    }
    SyntaxColor::Plain
}

/// Parser state at the start of a line.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    parse: ParseState,
    stack: ScopeStack,
}

impl Checkpoint {
    pub fn new(syntax: &SyntaxReference) -> Self {
        Self {
            parse: ParseState::new(syntax),
            stack: ScopeStack::new(),
        }
    }

    /// Parses `line` (without its `\n`) and returns its spans (the plain
    /// stretches are left out; adjacent ones of one color merge).
    pub fn line(&mut self, line: &str, set: &SyntaxSet) -> Vec<StyledSpan> {
        let mut with_nl = String::with_capacity(line.len() + 1);
        with_nl.push_str(line);
        with_nl.push('\n');
        let ops = match self.parse.parse_line(&with_nl, set) {
            Ok(ops) => ops,
            Err(err) => {
                log::warn!("highlight: parse error: {err}");
                return Vec::new();
            }
        };
        let mut spans: Vec<StyledSpan> = Vec::new();
        let mut push = |start: usize, end: usize, stack: &ScopeStack| {
            let end = end.min(line.len());
            if start >= end {
                return;
            }
            let color = color_of(stack.as_slice());
            if color == SyntaxColor::Plain {
                return;
            }
            let (s, e) = (start as u32, end as u32);
            if let Some(last) = spans.last_mut()
                && last.byte_end == s
                && last.color == color
            {
                last.byte_end = e;
                return;
            }
            spans.push(StyledSpan {
                byte_start: s,
                byte_end: e,
                color,
                bold: matches!(color, SyntaxColor::Heading | SyntaxColor::Strong),
            });
        };
        let mut at = 0usize;
        for (pos, op) in ops {
            push(at, pos, &self.stack);
            at = pos;
            if let Err(err) = self.stack.apply(&op) {
                log::warn!("highlight: scope error: {err:?}");
            }
        }
        push(at, line.len(), &self.stack);
        spans
    }
}

/// A document in the worker: its text and checkpoints.
struct DocState {
    version: u64,
    text: Arc<str>,
    line_starts: Arc<[u32]>,
    syntax: Option<SyntaxReference>,
    /// `checkpoints[k]`: state at line `k * CHECKPOINT_EVERY`.
    checkpoints: Vec<Checkpoint>,
    disabled: bool,
    /// [`CHUNK_BUDGET`] (unoptimized builds parse ~20× slower: 20×).
    budget: Duration,
}

impl DocState {
    /// Replaces the text after an edit starting at `edited_from_line`,
    /// preserving every checkpoint at or before `edited_from_line`.
    fn update(
        &mut self,
        version: u64,
        text: Arc<str>,
        line_starts: Arc<[u32]>,
        edited_from_line: usize,
    ) {
        self.version = version;
        self.text = text;
        self.line_starts = line_starts;
        let keep = (edited_from_line / CHECKPOINT_EVERY) + 1;
        if self.checkpoints.len() > keep {
            self.checkpoints.truncate(keep);
        }
    }
    fn line(&self, i: usize) -> &str {
        let Some(&start) = self.line_starts.get(i) else {
            return "";
        };
        let end = self
            .line_starts
            .get(i + 1)
            .map_or(self.text.len(), |&n| (n as usize).saturating_sub(1));
        self.text
            .get(start as usize..end.max(start as usize))
            .unwrap_or("")
    }

    /// Spans of lines `first..=last`; `None` when highlighting is off
    /// (no syntax, or too slow).
    fn range(
        &mut self,
        first: usize,
        last: usize,
        set: &SyntaxSet,
    ) -> Option<Vec<(u32, Vec<StyledSpan>)>> {
        let syntax = self.syntax.as_ref()?;
        if self.disabled {
            return None;
        }
        let count = self.line_starts.len();
        let last = last.min(count.saturating_sub(1));
        if first > last {
            return Some(Vec::new());
        }
        if self.checkpoints.is_empty() {
            self.checkpoints.push(Checkpoint::new(syntax));
        }
        // Checkpoints up to the one before `first`.
        let wanted = first / CHECKPOINT_EVERY;
        while self.checkpoints.len() <= wanted {
            let k = self.checkpoints.len() - 1;
            let mut state = self.checkpoints[k].clone();
            let started = Instant::now();
            for i in k * CHECKPOINT_EVERY..(k + 1) * CHECKPOINT_EVERY {
                state.line(self.line(i), set);
            }
            if started.elapsed() > self.budget {
                return self.disable(started.elapsed());
            }
            self.checkpoints.push(state);
        }
        let start = wanted * CHECKPOINT_EVERY;
        let mut state = self.checkpoints[wanted].clone();
        let mut out = Vec::with_capacity(last + 1 - first);
        let mut chunk = Instant::now();
        for i in start..=last {
            let spans = state.line(self.line(i), set);
            if i >= first {
                out.push((i as u32, spans));
            }
            if (i + 1) % CHECKPOINT_EVERY == 0 {
                if chunk.elapsed() > self.budget {
                    return self.disable(chunk.elapsed());
                }
                chunk = Instant::now();
                let k = (i + 1) / CHECKPOINT_EVERY;
                if k == self.checkpoints.len() {
                    self.checkpoints.push(state.clone());
                }
            }
        }
        Some(out)
    }

    fn disable<T>(&mut self, took: Duration) -> Option<T> {
        log::warn!(
            "highlight: {CHECKPOINT_EVERY} lines took {} ms; highlighting off for this file",
            took.as_millis()
        );
        self.disabled = true;
        self.checkpoints.clear();
        None
    }
}

/// Handle of the `highlight-worker` thread.
pub struct HighlightWorker {
    tx: mpsc::Sender<HighlightRequest>,
}

impl HighlightWorker {
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        let (tx, rx) = mpsc::channel::<HighlightRequest>();
        let spawned = std::thread::Builder::new()
            .name("highlight-worker".into())
            .spawn(move || worker_loop(&rx, &|ev| proxy.send_event(ev).is_ok()));
        if let Err(err) = spawned {
            log::warn!("highlight-worker thread failed to start: {err}");
        }
        Self { tx }
    }

    pub fn request(&self, request: HighlightRequest) {
        let _ = self.tx.send(request);
    }
}

fn worker_loop(rx: &mpsc::Receiver<HighlightRequest>, send: &dyn Fn(UserEvent) -> bool) {
    let mut docs: HashMap<DocId, DocState> = HashMap::new();
    let mut queue: VecDeque<HighlightRequest> = VecDeque::new();
    let mut set: Option<SyntaxSet> = None;
    loop {
        if queue.is_empty() {
            if docs.is_empty() && set.is_some() {
                match rx.recv_timeout(SYNTAX_IDLE_RELEASE) {
                    Ok(r) => queue.push_back(r),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        log::debug!("highlight: releasing SyntaxSet after 60 s idle");
                        set = None;
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match rx.recv() {
                    Ok(r) => queue.push_back(r),
                    Err(_) => break,
                }
            }
        }
        while let Ok(r) = rx.try_recv() {
            queue.push_back(r);
        }
        let Some(request) = queue.pop_front() else {
            continue;
        };
        match request {
            HighlightRequest::Open {
                doc,
                path,
                text,
                line_starts,
            } => {
                let s = set.get_or_insert_with(load_syntaxes);
                let first = text.lines().next().unwrap_or("");
                let syntax = detect(s, &path, first).cloned();
                log::debug!(
                    "highlight: {} as {}",
                    path.display(),
                    syntax.as_ref().map_or("plain text", |s| s.name.as_str())
                );
                let plain = syntax.is_none();
                let mut state = DocState {
                    version: 0,
                    text,
                    line_starts,
                    syntax,
                    checkpoints: Vec::new(),
                    disabled: false,
                    budget: chunk_budget(),
                };
                let initial_event = if plain {
                    Some(UserEvent::Highlighted {
                        doc,
                        version: 0,
                        lines: Vec::new(),
                        plain: true,
                    })
                } else {
                    // Pre-highlight the first viewport (60 lines) immediately inside
                    // Open so newly opened and reopened tabs render with syntax
                    // colors on the very first frame without a white uncolored flash.
                    let line_count = state.line_starts.len();
                    let last = line_count.saturating_sub(1).min(59);
                    match state.range(0, last, s) {
                        Some(lines) => Some(UserEvent::Highlighted {
                            doc,
                            version: 0,
                            lines,
                            plain: false,
                        }),
                        None => Some(UserEvent::Highlighted {
                            doc,
                            version: 0,
                            lines: Vec::new(),
                            plain: true,
                        }),
                    }
                };
                docs.insert(doc, state);
                if let Some(event) = initial_event
                    && !send(event)
                {
                    break;
                }
            }
            HighlightRequest::Update {
                doc,
                version,
                text,
                line_starts,
                edited_from_line,
                visible,
            } => {
                let Some(state) = docs.get_mut(&doc) else {
                    continue;
                };
                // Always apply the text + partial checkpoint truncation so
                // coalesced edits never keep checkpoints invalidated by an
                // earlier edit.
                state.update(version, text, line_starts, edited_from_line as usize);
                // If a newer update for this document is already queued, skip
                // parsing the visible window for this stale version.
                if queue
                    .iter()
                    .any(|r| matches!(r, HighlightRequest::Update { doc: d, .. } if *d == doc))
                {
                    continue;
                }
                if let Some((first, last)) = visible {
                    let ver = state.version;
                    let s = set.get_or_insert_with(load_syntaxes);
                    let event = match state.range(first as usize, last as usize, s) {
                        Some(lines) => UserEvent::Highlighted {
                            doc,
                            version: ver,
                            lines,
                            plain: false,
                        },
                        None => UserEvent::Highlighted {
                            doc,
                            version: ver,
                            lines: Vec::new(),
                            plain: true,
                        },
                    };
                    if !send(event) {
                        break;
                    }
                }
            }
            HighlightRequest::Close { doc } => {
                docs.remove(&doc);
            }
            HighlightRequest::Warm(ready) => {
                let _ = set.get_or_insert_with(load_syntaxes);
                ready.store(true, std::sync::atomic::Ordering::Release);
            }
            HighlightRequest::Snippet { key, lang, text } => {
                let s = set.get_or_insert_with(load_syntaxes);
                let lines = highlight_snippet_with(s, &lang, &text);
                if !send(UserEvent::SnippetHighlighted { key, lines }) {
                    break;
                }
            }
            HighlightRequest::Range { doc, first, last } => {
                // A newer range or update of the same document replaces this one.
                if queue.iter().any(|r| {
                    matches!(
                        r,
                        HighlightRequest::Range { doc: d, .. }
                            | HighlightRequest::Update { doc: d, .. }
                            if *d == doc
                    )
                }) {
                    continue;
                }
                let Some(state) = docs.get_mut(&doc) else {
                    continue;
                };
                let ver = state.version;
                let s = set.get_or_insert_with(load_syntaxes);
                let event = match state.range(first as usize, last as usize, s) {
                    Some(lines) => UserEvent::Highlighted {
                        doc,
                        version: ver,
                        lines,
                        plain: false,
                    },
                    None => UserEvent::Highlighted {
                        doc,
                        version: ver,
                        lines: Vec::new(),
                        plain: true,
                    },
                };
                if !send(event) {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_state(path: &str, text: &str) -> DocState {
        let set = syntax_set();
        let starts = super::super::document::line_starts(text);
        let first = text.lines().next().unwrap_or("");
        DocState {
            version: 0,
            text: Arc::from(text),
            line_starts: Arc::from(starts),
            syntax: detect(set, Path::new(path), first).cloned(),
            checkpoints: Vec::new(),
            disabled: false,
            budget: Duration::MAX,
        }
    }

    /// The color of the first character of `word` on line `line` of `text`.
    fn color_at(path: &str, text: &str, line: usize, word: &str) -> SyntaxColor {
        let mut doc = doc_state(path, text);
        let lines = text.lines().count() as u32;
        let all = doc
            .range(0, lines as usize - 1, syntax_set())
            .expect("lines");
        let at = text.lines().nth(line).and_then(|l| l.find(word));
        let at = at.unwrap_or_else(|| panic!("{word:?} is not on line {line}")) as u32;
        all[line]
            .1
            .iter()
            .find(|s| (s.byte_start..s.byte_end).contains(&at))
            .map_or(SyntaxColor::Plain, |s| s.color)
    }

    #[test]
    fn astro_highlights_frontmatter_markup_expressions_script_and_style() {
        use SyntaxColor::*;
        let text = "---\nconst title: string = \"Hi\";\n---\n<h1 class=\"a\">{title.toUpperCase()}</h1>\n<style>\n  h1 { color: red; }\n</style>\n<script>\n  let n = 1;\n</script>\n<p>{ok ? \"y\" : 2}</p>\n";
        let at = |line, word| color_at("a.astro", text, line, word);
        assert_eq!(at(1, "const"), Keyword);
        assert_eq!(at(1, "Hi"), String);
        assert_eq!(at(3, "h1"), Tag);
        assert_eq!(at(3, "class"), Parameter);
        assert_eq!(at(3, "toUpperCase"), Function);
        assert_eq!(at(4, "style"), Tag);
        assert_ne!(at(5, "color"), Plain);
        assert_eq!(at(8, "let"), Keyword);
        assert_eq!(at(8, "1"), Number);
        assert_eq!(at(10, "y\""), String);
        assert_eq!(at(10, "2"), Number);
    }

    #[test]
    fn mdx_highlights_markdown_esm_and_jsx() {
        use SyntaxColor::*;
        let text = "# Title\nimport Chart from \"./c\";\n\n<Chart data={[1, 2]} />\nThe {year} report.\n```js\nconst a = 1;\n```\n";
        // `import` right under a heading starts its own block.
        let at = |line, word| color_at("a.mdx", text, line, word);
        assert_eq!(at(0, "Title"), Heading);
        assert_eq!(at(1, "import"), Keyword);
        assert_eq!(at(1, "./c"), String);
        assert_eq!(at(3, "Chart"), Tag);
        assert_eq!(at(3, "data"), Parameter);
        assert_eq!(at(3, "2"), Number);
        assert_eq!(at(6, "const"), Keyword);
    }

    #[test]
    fn prisma_highlights_models_types_and_attributes() {
        use SyntaxColor::*;
        let text = "// Users\nmodel User {\n  id Int @id @default(autoincrement())\n  name String? @map(\"n\")\n}\n";
        let at = |line, word| color_at("schema.prisma", text, line, word);
        assert_eq!(at(0, "//"), Comment);
        assert_eq!(at(1, "model"), Keyword);
        assert_eq!(at(1, "User"), Type);
        assert_eq!(at(2, "id"), Property);
        assert_eq!(at(2, "Int"), Type);
        assert_eq!(at(2, "@default"), Parameter);
        assert_eq!(at(2, "autoincrement"), Function);
        assert_eq!(at(3, "n\""), String);
    }

    /// `.jsx` had no grammar and opened as plain text (SPEC 41).
    #[test]
    fn jsx_highlights_like_tsx() {
        let text = "import React from \"react\";\nexport function App({ name }) {\n  // hi\n  const n = 42;\n  return <div className=\"a\">{name ? `x${n}` : null}</div>;\n}\n";
        let all = |path| doc_state(path, text).range(0, 5, syntax_set());
        assert!(all("a.jsx").is_some());
        assert_eq!(all("a.jsx"), all("a.tsx"));
        assert_eq!(all("A.JSX"), all("a.tsx"));
        assert_eq!(color_at("a.jsx", text, 4, "div"), SyntaxColor::Tag);
        assert_eq!(color_at("a.jsx", text, 0, "react\""), SyntaxColor::String);
        assert_eq!(color_at("a.jsx", text, 3, "const"), SyntaxColor::Keyword);
    }

    /// The first use must not be felt (SPEC 22: under 50 ms).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timed in release builds")]
    fn the_syntax_set_loads_in_under_50_ms() {
        let started = std::time::Instant::now();
        let set = load_syntaxes();
        let took = started.elapsed();
        println!("syntax set: {took:?}");
        assert!(set.find_syntax_by_extension("astro").is_some());
        assert!(took.as_millis() < 50, "{took:?}");
    }

    #[test]
    fn web_project_files_get_a_grammar() {
        let set = syntax_set();
        for (grammar, names) in [
            ("JavaScript", &["a.mjs", "a.cjs"][..]),
            ("TypeScript", &["a.mts", "a.cts", "store.svelte.ts"]),
            (
                "JSON",
                &[
                    "a.jsonc",
                    "a.json5",
                    "x.code-workspace",
                    ".babelrc",
                    ".prettierrc",
                    ".eslintrc",
                    ".swcrc",
                    "bun.lock",
                    "tsconfig.app.json",
                    "jsconfig.json",
                ],
            ),
            (
                "DotENV",
                &[".env", ".env.local", ".env.production", ".env.ci"],
            ),
            ("CSS", &["a.pcss", "a.postcss"]),
            ("INI", &[".npmrc", ".editorconfig"]),
            ("Git Attributes", &[".gitattributes"]),
            ("Dockerfile", &["Dockerfile.dev", "api.dockerfile"]),
            ("Astro", &["a.astro"]),
            ("MDX", &["a.mdx"]),
            ("Prisma", &["schema.prisma"]),
        ] {
            for name in names {
                let found = detect(set, Path::new(name), "").map(|s| s.name.as_str());
                assert_eq!(found, Some(grammar), "{name}");
            }
        }
    }

    #[test]
    fn detection_by_extension_name_and_shebang() {
        let set = syntax_set();
        let name = |p: &str, first: &str| detect(set, Path::new(p), first).map(|s| s.name.clone());
        assert_eq!(name("main.rs", "").as_deref(), Some("Rust"));
        assert_eq!(name("Makefile", "").as_deref(), Some("Makefile"));
        assert!(name("Dockerfile", "").is_some());
        assert_eq!(
            name("run", "#!/usr/bin/env python3").as_deref(),
            Some("Python")
        );
        assert_eq!(name("notes.unknownext", "hello"), None);
        assert_eq!(name("a.txt", "hello"), None);
    }

    #[test]
    fn checkpoints_give_the_same_spans_as_a_straight_run() {
        let mut text = String::new();
        for i in 0..1_000 {
            text.push_str(&format!(
                "/* block {i}\n   still comment */ fn f{i}(x: u32) -> &'static str {{ \"s{i}\" }} // c\n"
            ));
        }
        // Straight from the top.
        let mut straight = doc_state("big.rs", &text);
        let all = straight.range(0, 1_999, syntax_set()).expect("highlighted");
        // A fresh document asked for a late range first, then again.
        let mut late = doc_state("big.rs", &text);
        let part = late.range(1_500, 1_520, syntax_set()).expect("highlighted");
        assert_eq!(part, all[1_500..=1_520].to_vec());
        assert!(late.checkpoints.len() >= 1_500 / CHECKPOINT_EVERY);
        let again = late.range(700, 701, syntax_set()).expect("highlighted");
        assert_eq!(again, all[700..=701].to_vec());
        // The line inside a block comment is all comment.
        let (_, spans) = &all[1_001];
        assert_eq!(spans[0].color, SyntaxColor::Comment);
        assert_eq!(spans[0].byte_start, 0);
    }

    #[test]
    fn scopes_map_to_the_table() {
        let mut d = doc_state("a.rs", "fn main() { let n = 42; } // hi\n");
        let spans = &d.range(0, 0, syntax_set()).expect("highlighted")[0].1;
        let at = |text: &str| {
            let line = "fn main() { let n = 42; } // hi";
            let b = line.find(text).unwrap() as u32;
            spans
                .iter()
                .find(|s| s.byte_start <= b && b < s.byte_end)
                .map(|s| s.color)
        };
        assert_eq!(at("fn"), Some(SyntaxColor::Keyword));
        assert_eq!(at("main"), Some(SyntaxColor::Function));
        assert_eq!(at("42"), Some(SyntaxColor::Number));
        assert_eq!(at("hi"), Some(SyntaxColor::Comment));
        let root = |s| Scope::new(s).unwrap();
        assert_eq!(
            color_of(&[root("keyword.operator.rust")]),
            SyntaxColor::Operator
        );
        assert_eq!(color_of(&[root("entity.name.tag.html")]), SyntaxColor::Tag);
        assert_eq!(
            color_of(&[root("variable.other.property.js")]),
            SyntaxColor::Property
        );
        assert_eq!(
            color_of(&[root("support.type.property-name.json")]),
            SyntaxColor::Property
        );
        assert_eq!(
            color_of(&[root("meta.object-literal.key.ts")]),
            SyntaxColor::Property
        );
        assert_eq!(color_of(&[root("source.rust")]), SyntaxColor::Plain);
    }

    #[test]
    fn a_slow_chunk_turns_highlighting_off() {
        let text = "fn f() {}\n".repeat(CHECKPOINT_EVERY * 2);
        let mut d = doc_state("a.rs", &text);
        d.budget = Duration::ZERO;
        assert!(
            d.range(CHECKPOINT_EVERY + 1, CHECKPOINT_EVERY + 2, syntax_set())
                .is_none()
        );
        assert!(d.disabled);
        assert!(d.checkpoints.is_empty());
        assert!(d.range(0, 1, syntax_set()).is_none());
    }

    #[test]
    fn plain_text_has_no_highlighting() {
        let mut d = doc_state("a.unknownext", "just text\n");
        assert!(d.range(0, 0, syntax_set()).is_none());
    }

    #[test]
    fn incremental_update_preserves_prior_checkpoints_and_matches_fresh_parse() {
        let mut lines: Vec<String> = (0..900).map(|i| format!("let v{i}: u32 = {i};")).collect();
        let initial = lines.join("\n");
        let mut state = doc_state("edit.rs", &initial);
        let _ = state.range(0, 899, syntax_set()).expect("highlighted");
        assert!(state.checkpoints.len() >= 4);

        // Edit at line 600: open a block comment spanning to line 610.
        lines[600] = "/* start comment".to_owned();
        lines[610] = "end comment */ let z = 9;".to_owned();
        let edited = lines.join("\n");
        let edited_starts = super::super::document::line_starts(&edited);
        state.update(1, Arc::from(edited.as_str()), Arc::from(edited_starts), 600);
        // Checkpoints for lines 0, 256, 512 stay; checkpoint 768 is dropped.
        assert_eq!(state.checkpoints.len(), 600 / CHECKPOINT_EVERY + 1);
        assert_eq!(state.version, 1);

        let incremental = state.range(600, 620, syntax_set()).expect("highlighted");
        let mut fresh = doc_state("edit.rs", &edited);
        let reference = fresh.range(600, 620, syntax_set()).expect("highlighted");
        assert_eq!(incremental, reference);
        // Line 605 is now inside the block comment.
        assert_eq!(incremental[5].1[0].color, SyntaxColor::Comment);
    }

    #[test]
    fn markdown_formats_have_their_own_colors() {
        use SyntaxColor::*;
        let md =
            "# T\n**b** *i* `c` ~~s~~ [l](http://x)\n\n- item\n\n> q\n\n```rust\nlet x = y;\n```\n";
        let lines = highlight_snippet("md", md);
        let texts: Vec<&str> = md.lines().collect();
        let color = |line: usize, text: &str| {
            let at = texts[line].find(text).expect("text in the line") as u32;
            lines[line]
                .iter()
                .find(|s| s.byte_start <= at && at < s.byte_end)
                .map_or((Plain, false), |s| (s.color, s.bold))
        };
        assert_eq!(color(0, "#"), (Heading, true));
        assert_eq!(color(0, "T"), (Heading, true));
        assert_eq!(color(1, "**b**"), (Strong, true));
        assert_eq!(color(1, "i*"), (Emphasis, false));
        assert_eq!(color(1, "c`"), (Code, false));
        assert_eq!(color(1, "s~~"), (Strike, false));
        assert_eq!(color(1, "l]"), (String, false));
        assert_eq!(color(1, "http"), (Link, false));
        assert_eq!(color(3, "-"), (Operator, false));
        assert_eq!(color(3, "item"), (Plain, false));
        assert_eq!(color(5, "q"), (Quote, false));
        assert_eq!(color(7, "rust"), (Type, false));
        assert_eq!(color(8, "let"), (Keyword, false));
        assert_eq!(color(8, "y"), (Plain, false));
    }
}
