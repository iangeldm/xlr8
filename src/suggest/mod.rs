//! Suggestions for the input editor (SPEC 09): ghost text from the history
//! and, from the following steps, the `Tab` completion popup.
//!
//! [`SuggestionEngine`] owns the UI thread's [`History`] and answers from
//! memory only: it never reads the disk nor runs processes. Directory
//! listings and project files come from the `suggest-worker` thread
//! ([`worker`]), branches from the git worker, both through caches.

pub mod context;
pub mod providers;
pub mod worker;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use self::worker::{SuggestCache, SuggestWorker};
use crate::editor::highlight::CommandIndex;
use crate::editor::{CompletionItem, CompletionProvider, EditorSnapshot, closing_quote_ahead};
use crate::history::{History, unix_secs};

/// Completion provider backed by the persistent history, the `PATH` index
/// and the background caches.
pub struct SuggestionEngine {
    history: History,
    index: CommandIndex,
    /// `None` in tests and in `--bench`.
    worker: Option<SuggestWorker>,
    /// Git root of each `cwd` seen (`None`: not in a repo).
    project_roots: HashMap<PathBuf, Option<PathBuf>>,
    /// Branches per repo root.
    git_refs: HashMap<PathBuf, Vec<String>>,
}

impl SuggestionEngine {
    /// History only (tests).
    #[cfg(test)]
    pub fn new(history: History) -> Self {
        Self::with_sources(history, CommandIndex::unready(), None)
    }

    pub fn with_sources(
        history: History,
        index: CommandIndex,
        worker: Option<SuggestWorker>,
    ) -> Self {
        Self {
            history,
            index,
            worker,
            project_roots: HashMap::new(),
            git_refs: HashMap::new(),
        }
    }

    /// Attaches the background `suggest-worker` once started after the first
    /// frame (SPEC 20).
    pub fn set_worker(&mut self, worker: SuggestWorker) {
        self.worker = Some(worker);
    }

    /// Shared listings and project files (read with `try_read`).
    pub fn cache(&self) -> Option<&SuggestCache> {
        self.worker.as_ref().map(SuggestWorker::cache)
    }

    /// The tab moved to `cwd` (`OSC 7`): resolve its project root and warm
    /// up its listing and project files in the background.
    pub fn preload(&self, cwd: &Path) {
        if let Some(worker) = &self.worker {
            worker.preload(cwd.to_path_buf());
        }
    }

    /// Asks the worker for a listing missing from the cache.
    pub fn request_dir(&self, dir: &Path) {
        if let Some(worker) = &self.worker {
            worker.list_dir(dir.to_path_buf());
        }
    }

    /// Asks the worker for project files missing from the cache.
    pub fn request_project_files(&self, cwd: &Path) {
        if let Some(worker) = &self.worker {
            worker.project_files(cwd.to_path_buf());
        }
    }

    pub fn set_project_root(&mut self, cwd: PathBuf, root: Option<PathBuf>) {
        self.project_roots.insert(cwd, root);
    }

    /// Known git root of `cwd`: `None` when not resolved yet.
    pub fn project_root_of(&self, cwd: &Path) -> Option<Option<&Path>> {
        self.project_roots.get(cwd).map(Option::as_deref)
    }

    pub fn set_git_refs(&mut self, root: PathBuf, refs: Vec<String>) {
        self.git_refs.insert(root, refs);
    }

    /// Cached branches of the repo at `root` (empty until listed).
    pub fn git_refs(&self, root: &Path) -> &[String] {
        self.git_refs.get(root).map_or(&[], Vec::as_slice)
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    /// Ghost text for `text` with the cursor at `cursor`: the rest of the best
    /// history entry that starts with `text` (case-sensitive, project bonus),
    /// never the entry equal to `text` and never a multiline one. Only for
    /// non-empty, single-line text with the cursor at the end and no
    /// selection. The closing quote of a string may follow the cursor: the
    /// suggestion is for the text before it and replaces it (SPEC 39).
    pub fn ghost_for(
        &self,
        text: &str,
        cursor: usize,
        has_selection: bool,
        project: Option<&Path>,
        now: u64,
    ) -> Option<String> {
        if text.is_empty() || text.contains('\n') || has_selection {
            return None;
        }
        if cursor != text.len() {
            closing_quote_ahead(text, cursor)?;
        }
        let (typed, closing) = text.split_at(cursor);
        let entry = self.history.best_prefix(typed, project, now)?;
        let rest = &entry.command[typed.len()..];
        // The command is already whole.
        (closing.is_empty() || rest != closing).then(|| rest.to_owned())
    }

    /// Like [`CompletionProvider::completions`], also reporting whether any
    /// missing directory listing or project file was requested from
    /// `suggest-worker` (so `App` can remember a `PendingTab` and resolve it
    /// automatically when `SuggestCacheUpdated` arrives).
    pub fn completions_status(&self, snapshot: &EditorSnapshot) -> (Vec<CompletionItem>, bool) {
        let guard = self.cache().and_then(|c| c.try_read().ok());
        let home = dirs_home();
        let src = providers::Sources {
            history: &self.history,
            index: &self.index,
            cache: guard.as_deref(),
            git_refs: snapshot
                .project
                .as_deref()
                .map_or(&[], |root| self.git_refs(root)),
            shell: snapshot.shell,
            cwd: snapshot.cwd.as_deref(),
            project: snapshot.project.as_deref(),
            home: home.as_deref(),
            now: unix_secs(SystemTime::now()),
            windows: cfg!(windows),
        };
        let (items, missing) = providers::complete(&snapshot.text, snapshot.cursor_byte, &src);
        drop(guard);
        let requested_missing =
            self.worker.is_some() && (!missing.dirs.is_empty() || missing.project_files.is_some());
        for dir in &missing.dirs {
            self.request_dir(dir);
        }
        if let Some(cwd) = &missing.project_files {
            self.request_project_files(cwd);
        }
        (items, requested_missing)
    }

    /// Warms up the directory targeted by `snapshot` in the background when it
    /// is not yet cached (called on `/` or `\` or after `cd ` so `Tab` hits
    /// warm memory).
    pub fn prefetch_path(&self, snapshot: &EditorSnapshot) {
        let Some(worker) = &self.worker else {
            return;
        };
        let home = dirs_home();
        let Some(dir) = providers::target_dir_for_prefetch(
            &snapshot.text,
            snapshot.cursor_byte,
            snapshot.cwd.as_deref(),
            home.as_deref(),
            cfg!(windows),
        ) else {
            return;
        };
        let cached = worker
            .cache()
            .try_read()
            .is_ok_and(|c| c.dirs.contains_key(&dir));
        if !cached {
            worker.list_dir(dir);
        }
    }
}

impl CompletionProvider for SuggestionEngine {
    fn ghost_text(&self, snapshot: &EditorSnapshot) -> Option<String> {
        self.ghost_for(
            &snapshot.text,
            snapshot.cursor_byte,
            snapshot.has_selection,
            snapshot.project.as_deref(),
            unix_secs(SystemTime::now()),
        )
    }

    /// `Tab` candidates for the snapshot, from memory only. Listings or
    /// project files missing from the cache are requested from the worker;
    /// `UserEvent::SuggestCacheUpdated` tells when to ask again.
    fn completions(&self, snapshot: &EditorSnapshot) -> Vec<CompletionItem> {
        self.completions_status(snapshot).0
    }
}

/// Home directory from the environment (no system call that touches the
/// disk).
fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Part of `ghost` accepted by `Ctrl+→` (`Option+→` on macOS): leading
/// whitespace plus the next word.
pub fn ghost_next_word(ghost: &str) -> &str {
    let start = ghost.len() - ghost.trim_start().len();
    let end = ghost[start..]
        .find(char::is_whitespace)
        .map_or(ghost.len(), |i| start + i);
    &ghost[..end]
}

/// `↑`/`↓` list, oldest first (newest last, as the editor walks it): the
/// tab's session commands (failed ones included, to fix a typo) and then the
/// persistent history by most recent use, without duplicates (the newest
/// occurrence wins).
///
/// `session` is oldest..newest; `persistent` is newest first.
pub fn navigation_history<'a>(
    session: &'a [String],
    persistent: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut newest_first: Vec<&str> = Vec::new();
    let all = session.iter().rev().map(String::as_str).chain(persistent);
    for cmd in all {
        if !cmd.trim().is_empty() && seen.insert(cmd) {
            newest_first.push(cmd);
        }
    }
    newest_first.into_iter().rev().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistoryEntry;
    use crate::shell::profiles::ShellKind;
    use std::path::PathBuf;

    const NOW: u64 = 1_764_547_200;

    fn engine(entries: &[(&str, u32)]) -> SuggestionEngine {
        let mut h = History::new(1000);
        h.merge(
            entries
                .iter()
                .map(|(c, n)| HistoryEntry {
                    command: (*c).to_owned(),
                    count: *n,
                    last_used: NOW,
                    projects: Vec::new(),
                })
                .collect(),
            NOW,
        );
        SuggestionEngine::new(h)
    }

    #[test]
    fn ghost_is_the_rest_of_the_best_entry() {
        let e = engine(&[("git status --short", 5), ("git stash", 2), ("ls", 9)]);
        let g = |t: &str| e.ghost_for(t, t.len(), false, None, NOW);
        assert_eq!(g("git st").as_deref(), Some("atus --short"));
        assert_eq!(g("git stas").as_deref(), Some("h"));
        // Exact match only: no ghost for the full command, nor other cases.
        assert_eq!(g("ls"), None);
        assert_eq!(g("LS"), None);
        assert_eq!(g(""), None);
    }

    #[test]
    fn ghost_conditions() {
        let e = engine(&[("cargo test", 1), ("cargo run\n--release", 50)]);
        // Cursor not at the end, selection, multiline text.
        assert_eq!(e.ghost_for("cargo", 2, false, None, NOW), None);
        assert_eq!(e.ghost_for("cargo", 5, true, None, NOW), None);
        assert_eq!(e.ghost_for("cargo\nx", 7, false, None, NOW), None);
        // A multiline entry never becomes ghost text, even if it ranks first.
        assert_eq!(
            e.ghost_for("cargo", 5, false, None, NOW).as_deref(),
            Some(" test")
        );
    }

    #[test]
    fn provider_uses_the_snapshot() {
        let e = engine(&[("npm run dev", 1)]);
        let snap = EditorSnapshot {
            text: "npm r".into(),
            cursor_byte: 5,
            cwd: None,
            shell: ShellKind::Bash,
            project: Some(PathBuf::from("/repo")),
            has_selection: false,
        };
        assert_eq!(e.ghost_text(&snap).as_deref(), Some("un dev"));
        assert!(e.completions(&snap).is_empty());
    }

    #[test]
    fn accepting_by_word_then_whole() {
        use crate::editor::InputEditor;
        let e = engine(&[("git status --short", 1)]);
        let mut ed = InputEditor::new();
        ed.insert_str("git st");
        let ghost =
            |ed: &InputEditor| e.ghost_for(ed.text(), ed.cursor(), ed.has_selection(), None, NOW);
        // Ctrl+→: one word.
        let g = ghost(&ed).expect("ghost");
        ed.insert_str(ghost_next_word(&g));
        assert_eq!(ed.text(), "git status");
        // →: the rest.
        let g = ghost(&ed).expect("ghost");
        assert_eq!(g, " --short");
        ed.insert_str(&g);
        assert_eq!(ed.text(), "git status --short");
        assert_eq!(ghost(&ed), None);
        // Each acceptance is one undo step.
        assert!(ed.undo());
        assert_eq!(ed.text(), "git status");
    }

    #[test]
    fn next_word_of_the_ghost() {
        assert_eq!(ghost_next_word("atus --short"), "atus");
        assert_eq!(ghost_next_word(" --short x"), " --short");
        assert_eq!(ghost_next_word("end"), "end");
        assert_eq!(ghost_next_word("   "), "   ");
        assert_eq!(ghost_next_word(""), "");
    }

    #[test]
    fn navigation_is_session_then_persistent() {
        let session = vec!["cargo tset".to_owned(), "ls".to_owned()];
        let persistent = ["git push", "ls", "cargo test", "  "];
        let list = navigation_history(&session, persistent);
        // Walked from the end: ls, cargo tset, git push, cargo test.
        assert_eq!(list, ["cargo test", "git push", "cargo tset", "ls"]);
        assert!(navigation_history(&[], []).is_empty());
    }

    #[test]
    fn ghost_inside_a_string_replaces_its_closing_quote() {
        use crate::editor::{InputEditor, QuoteOptions};
        let e = engine(&[("git commit -m \"fix\"", 1)]);
        let quotes = QuoteOptions {
            enabled: true,
            shell: ShellKind::Bash,
        };
        let mut ed = InputEditor::new();
        ed.insert_str("git commit -m ");
        ed.type_text("\"", quotes);
        assert_eq!(ed.text(), "git commit -m \"\"");
        let ghost =
            |ed: &InputEditor| e.ghost_for(ed.text(), ed.cursor(), ed.has_selection(), None, NOW);
        let g = ghost(&ed).expect("ghost");
        assert_eq!(g, "fix\"");
        ed.accept_ghost(&g, &g);
        assert_eq!(ed.text(), "git commit -m \"fix\"");
        assert_eq!(ed.cursor(), ed.text().len());
        assert_eq!(ghost(&ed), None);
        // Already whole, with the cursor before the quote.
        ed.move_left(false);
        assert_eq!(ghost(&ed), None);
        // Text after the string: no suggestion.
        assert_eq!(
            e.ghost_for("git commit -m \"\" x", 15, false, None, NOW),
            None
        );
    }
}
