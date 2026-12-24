//! The quick search's Files mode (SPEC 32): its own index of the project,
//! built by an `fs-worker` of its own that ends with the modal, and the
//! ranking of the paths.

use std::path::PathBuf;
use std::time::Instant;

use crate::files::ops::validate_relative_path;
use crate::files::worker::FsWorker;
use crate::ui::palette::FuzzyQuery;

/// Set in the generation of the quick search's walks: their `IndexProgress`
/// never mixes with the Files filter's.
pub const QUICK_INDEX: u64 = 1 << 63;

/// Rows the Files mode lists.
pub const MAX_RESULTS: usize = 100;

/// A match in the file's name beats any match only in its folders.
const NAME_BONUS: i32 = 10_000;

/// What the Create mode makes from the typed path: the path relative to the
/// root and whether it is a folder (`New Folder`, or a trailing separator).
pub fn new_entry(typed: &str, folder: bool) -> Result<(PathBuf, bool), String> {
    let typed = typed.trim();
    if typed.split(['/', '\\']).any(|part| part == "..") {
        return Err("The path cannot use \"..\": it stays inside the project".to_owned());
    }
    if typed.starts_with(['/', '\\']) || typed.chars().nth(1) == Some(':') {
        return Err("Type a path relative to the project, not an absolute one".to_owned());
    }
    let folder = folder || typed.ends_with(['/', '\\']);
    validate_relative_path(typed).map(|path| (path, folder))
}

/// The paths found so far and the ones matching the query. Dropping it stops
/// the walk and ends its thread.
#[derive(Debug, Default)]
pub struct FileIndex {
    pub generation: u64,
    /// Relative to the root, with `/` separators.
    pub paths: Vec<String>,
    pub done: bool,
    pub truncated: bool,
    /// Held only for its `Drop`, which stops the indexing.
    #[allow(dead_code)]
    pub worker: Option<FsWorker>,
    /// When the results were last rebuilt while indexing.
    pub shown_at: Option<Instant>,
    query: String,
    /// `(score, path)` of every match among the first `scanned` paths.
    hits: Vec<(i32, u32)>,
    scanned: usize,
}

fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

impl FileIndex {
    pub fn new(generation: u64, worker: Option<FsWorker>) -> Self {
        Self {
            generation,
            worker,
            ..Self::default()
        }
    }

    /// Scores what `query` has not seen yet. A query that only grew looks
    /// again at its previous matches, not at every path.
    fn update(&mut self, query: &str) {
        let q = FuzzyQuery::new(query);
        let mut buf = Vec::new();
        let paths = &self.paths;
        let mut score = |i: u32| {
            let path = paths.get(i as usize)?;
            let name = name_of(path);
            q.score(name, &mut buf)
                .map(|s| s + NAME_BONUS)
                .or_else(|| q.score(path, &mut buf))
                .map(|s| (s, i))
        };
        if query != self.query {
            if !self.query.is_empty() && query.starts_with(&self.query) {
                self.hits = self.hits.iter().filter_map(|&(_, i)| score(i)).collect();
            } else {
                self.hits.clear();
                self.scanned = 0;
            }
            query.clone_into(&mut self.query);
        }
        let end = paths.len() as u32;
        self.hits
            .extend((self.scanned as u32..end).filter_map(score));
        self.scanned = paths.len();
    }

    /// The best paths for `query`: higher score, then a recent file
    /// (`recent` is newest first), then the shorter path.
    pub fn matches(&mut self, query: &str, recent: &[String]) -> Vec<&str> {
        self.update(query);
        let paths = &self.paths;
        let path = |i: u32| paths.get(i as usize).map_or("", String::as_str);
        let rank = |i: u32| {
            recent
                .iter()
                .position(|r| r == path(i))
                .unwrap_or(usize::MAX)
        };
        let order = |a: &(i32, u32), b: &(i32, u32)| {
            b.0.cmp(&a.0)
                .then_with(|| rank(a.1).cmp(&rank(b.1)))
                .then_with(|| path(a.1).len().cmp(&path(b.1).len()))
                .then_with(|| path(a.1).cmp(path(b.1)))
        };
        if self.hits.len() > MAX_RESULTS {
            self.hits.select_nth_unstable_by(MAX_RESULTS, order);
        }
        let shown = self.hits.len().min(MAX_RESULTS);
        self.hits[..shown].sort_unstable_by(order);
        self.hits[..shown].iter().map(|&(_, i)| path(i)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(paths: &[&str]) -> FileIndex {
        FileIndex {
            paths: paths.iter().map(|p| (*p).to_owned()).collect(),
            ..FileIndex::default()
        }
    }

    #[test]
    fn a_name_beats_a_folder_and_recent_breaks_ties() {
        let mut i = index(&["main/other.rs", "src/main.rs", "a/b/lib.rs", "x/lib.rs"]);
        assert_eq!(i.matches("main", &[]), ["src/main.rs", "main/other.rs"]);
        assert_eq!(i.matches("lib", &[]), ["x/lib.rs", "a/b/lib.rs"]);
        let recent = ["a/b/lib.rs".to_owned()];
        assert_eq!(i.matches("lib", &recent), ["a/b/lib.rs", "x/lib.rs"]);
    }

    #[test]
    fn longer_queries_and_later_paths_are_both_seen() {
        let mut i = index(&["src/app.rs", "src/api.rs"]);
        assert_eq!(i.matches("ap", &[]).len(), 2);
        assert_eq!(i.matches("app", &[]), ["src/app.rs"]);
        i.paths.push("docs/app.md".to_owned());
        assert_eq!(i.matches("app", &[]), ["src/app.rs", "docs/app.md"]);
        assert_eq!(i.matches("api", &[]), ["src/api.rs"]);
    }

    #[test]
    fn new_paths_stay_inside_the_project() {
        let rel = |p: &str| PathBuf::from_iter(p.split('/'));
        assert_eq!(new_entry("a/b/c.txt", false), Ok((rel("a/b/c.txt"), false)));
        assert_eq!(new_entry(r"a\b.txt", false), Ok((rel("a/b.txt"), false)));
        assert_eq!(new_entry("src/ui/", false), Ok((rel("src/ui"), true)));
        assert_eq!(new_entry(r"src\", false), Ok((rel("src"), true)));
        assert_eq!(new_entry("src", true), Ok((rel("src"), true)));
        for bad in [
            "../x.txt",
            "a/../../x",
            r"..\x",
            "/etc/x",
            r"\x",
            r"C:\x",
            "  ",
        ] {
            assert!(new_entry(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_existing_file_is_reported_and_left_alone() {
        let file = std::env::temp_dir().join(format!("xlr8-quick-exists-{}", std::process::id()));
        std::fs::write(&file, "keep").unwrap();
        let err = crate::files::ops::create_file(&file).unwrap_err();
        assert!(err.starts_with(crate::files::ops::ALREADY_EXISTS), "{err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn only_the_best_are_listed() {
        let many: Vec<String> = (0..500).map(|n| format!("d/file{n}.rs")).collect();
        let mut i = FileIndex {
            paths: many,
            ..FileIndex::default()
        };
        assert_eq!(i.matches("file", &[]).len(), MAX_RESULTS);
    }
}
