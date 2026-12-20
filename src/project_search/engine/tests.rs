use std::path::PathBuf;

use super::*;

/// A folder of its own, removed when dropped.
struct Project(PathBuf);

impl Project {
    fn new(tag: &str, files: &[(&str, &[u8])]) -> Self {
        let root = std::env::temp_dir().join(format!("xlr8-search-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, bytes) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folders");
            std::fs::write(path, bytes).expect("file");
        }
        // A repository, so `.gitignore` counts.
        std::fs::create_dir_all(root.join(".git")).expect(".git");
        Self(root)
    }

    fn search(&self, query: &SearchQuery) -> (Vec<FileMatches>, Summary) {
        self.search_with(query, &HashMap::new(), &AtomicBool::new(false))
    }

    fn search_with(
        &self,
        query: &SearchQuery,
        overrides: &HashMap<String, Arc<[u8]>>,
        cancel: &AtomicBool,
    ) -> (Vec<FileMatches>, Summary) {
        let pattern = compile(query).expect("pattern");
        let files = Mutex::new(Vec::new());
        let opts = WalkOpts {
            show_hidden: false,
            respect_gitignore: true,
        };
        let summary = run(&pattern, &self.0, opts, overrides, cancel, &|batch| {
            files.lock().expect("lock").extend(batch);
        });
        let mut files = files.into_inner().expect("lock");
        files.sort_by(|a, b| a.path.cmp(&b.path));
        (files, summary)
    }

    fn paths(&self, query: &SearchQuery) -> Vec<String> {
        self.search(query).0.into_iter().map(|f| f.path).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.to_owned(),
        ..SearchQuery::default()
    }
}

fn matched(query: &SearchQuery, content: &str) -> Vec<(u32, String)> {
    let pattern = compile(query).expect("pattern");
    search_bytes(&pattern, content.as_bytes(), &AtomicBool::new(false))
        .into_iter()
        .map(|m| {
            (
                m.line,
                content[m.range.start as usize..m.range.end as usize].to_owned(),
            )
        })
        .collect()
}

#[test]
fn case_word_and_regex_alone_and_together() {
    let content = "Foo foo foobar\nf.o fxo\n";
    assert_eq!(matched(&text("foo"), content).len(), 3);
    let mut q = text("foo");
    q.match_case = true;
    assert_eq!(matched(&q, content).len(), 2);
    q.whole_word = true;
    assert_eq!(matched(&q, content), [(1, "foo".to_owned())]);
    let mut q = text("f.o");
    assert_eq!(matched(&q, content), [(2, "f.o".to_owned())]);
    q.regex = true;
    assert_eq!(matched(&q, content).len(), 5);
    q.whole_word = true;
    q.match_case = true;
    assert_eq!(matched(&q, content).len(), 3);
    // Not word characters at the ends.
    let mut q = text("$a");
    q.whole_word = true;
    assert_eq!(matched(&q, "x = $a;").len(), 1);
}

#[test]
fn a_match_never_crosses_a_line() {
    let mut q = text(r"a\s+b");
    q.regex = true;
    assert_eq!(
        matched(&q, "a\nb\na  b\r\na b\rc"),
        [(3, "a  b".to_owned()), (4, "a b".to_owned())]
    );
    let mut q = text("end$");
    q.regex = true;
    assert_eq!(matched(&q, "end\r\nend \r\nthe end").len(), 2);
}

#[test]
fn ignored_files_stay_out_even_when_included() {
    let p = Project::new(
        "ignore",
        &[
            (".gitignore", b"secret.txt\n"),
            ("secret.txt", b"needle"),
            ("src/a.rs", b"needle"),
            ("src/ui/b.rs", b"needle"),
            ("docs/c.md", b"needle"),
        ],
    );
    assert_eq!(
        p.paths(&text("needle")),
        ["docs/c.md", "src/a.rs", "src/ui/b.rs"]
    );
    let mut q = text("needle");
    q.include = "secret.txt".to_owned();
    assert_eq!(p.paths(&q), Vec::<String>::new());
    q.include = "*.rs".to_owned();
    assert_eq!(p.paths(&q), ["src/a.rs", "src/ui/b.rs"]);
    q.include = "src/ui/, *.md".to_owned();
    assert_eq!(p.paths(&q), ["docs/c.md", "src/ui/b.rs"]);
    q.include.clear();
    q.exclude = "ui/, *.md".to_owned();
    assert_eq!(p.paths(&q), ["src/a.rs"]);
}

#[test]
fn binary_and_large_files_are_skipped() {
    let large = vec![b'n'; usize::try_from(LARGE_BYTES).expect("size") + 1];
    let p = Project::new(
        "skip",
        &[("bin", b"n\0"), ("large.txt", &large), ("ok.txt", b"n")],
    );
    let (files, summary) = p.search(&text("n"));
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "ok.txt");
    assert_eq!(summary.skipped_large, 1);
    assert!(!summary.limited);
}

#[test]
fn the_search_ends_at_the_cap() {
    let many = "n\n".repeat(MAX_MATCHES + 10);
    let p = Project::new("cap", &[("a.txt", many.as_bytes())]);
    let (files, summary) = p.search(&text("n"));
    assert!(summary.limited);
    assert_eq!(files[0].matches.len(), MAX_MATCHES);
}

#[test]
fn a_cancelled_search_finds_nothing() {
    let p = Project::new("cancel", &[("a.txt", b"n")]);
    let (files, _) = p.search_with(&text("n"), &HashMap::new(), &AtomicBool::new(true));
    assert!(files.is_empty());
}

#[test]
fn unsaved_text_wins_over_the_disk() {
    let p = Project::new("unsaved", &[("a.txt", b"old")]);
    let overrides = HashMap::from([(path_key("a.txt"), Arc::<[u8]>::from(&b"typed"[..]))]);
    let cancel = AtomicBool::new(false);
    let (files, _) = p.search_with(&text("typed"), &overrides, &cancel);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].hash, content_hash(b"typed"));
    assert!(
        p.search_with(&text("old"), &overrides, &cancel)
            .0
            .is_empty()
    );
}

#[test]
fn ranges_count_the_bom_and_groups_are_kept() {
    let mut q = text(r"(\d+)-(\d+)");
    q.regex = true;
    let pattern = compile(&q).expect("pattern");
    let found = search_bytes(&pattern, b"\xEF\xBB\xBF12-34", &AtomicBool::new(false));
    assert_eq!(found[0].range, 3..8);
    assert_eq!(found[0].groups.len(), 2);
    assert_eq!(&*found[0].groups[1], "34");
}

#[test]
fn long_lines_are_cut_around_the_match() {
    let line = format!("{}needle{}", "á".repeat(500), "b".repeat(500));
    let pattern = compile(&text("needle")).expect("pattern");
    let found = search_bytes(&pattern, line.as_bytes(), &AtomicBool::new(false));
    let m = &found[0];
    assert_eq!(m.text.chars().count(), MAX_LINE_CHARS);
    assert_eq!(
        &m.text[usize::from(m.highlight.start)..usize::from(m.highlight.end)],
        "needle"
    );
    assert!(m.text.starts_with('á') && m.text.ends_with('b'));
}

#[test]
fn bad_fields_are_named() {
    let mut q = text("(");
    q.regex = true;
    assert!(matches!(compile(&q), Err(QueryError::Pattern(_))));
    let mut q = text("a");
    q.include = "[z-a]".to_owned();
    assert!(matches!(compile(&q), Err(QueryError::Include(_))));
    q.include.clear();
    q.exclude = "[z-a]".to_owned();
    assert!(matches!(compile(&q), Err(QueryError::Exclude(_))));
}
