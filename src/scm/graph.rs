//! The commit graph of the Source Control panel (SPEC 17): `git log` read
//! page by page, each commit placed on a lane, with the edges its row
//! draws and its ref badges.
//!
//! Lanes are computed here (on `scm-worker`), incrementally: the open lanes
//! after a page travel with the request of the next one, so a page costs
//! the same however deep it is. The UI thread only paints visible rows.
//!
//! A row's edges describe the lines inside that row's height:
//! [`EdgeKind::Straight`] passes through it, [`EdgeKind::MergeIn`] comes
//! from the top of a lane into the commit's dot, [`EdgeKind::BranchOut`]
//! leaves the dot for the bottom of a parent's lane.

use std::path::Path;

use super::exec::GitCmd;
use super::ops::{LOCAL_TIMEOUT, ScmError};

/// Which commits the graph shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GraphScope {
    /// The current branch and its upstream.
    #[default]
    Current,
    /// Every ref (`--all`).
    All,
}

/// A ref pointing at a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefBadge {
    /// `HEAD` (detached, or with the branch next to it).
    Head,
    LocalBranch(String),
    RemoteBranch(String),
    Tag(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    Straight,
    MergeIn,
    BranchOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphEdge {
    pub from_lane: u16,
    pub to_lane: u16,
    pub kind: EdgeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRow {
    pub hash: String,
    pub parents: Vec<String>,
    pub subject: String,
    /// The message after the subject (the tooltip shows it).
    pub body: String,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub refs: Vec<RefBadge>,
    /// The lane of the commit's dot.
    pub lane: u16,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphPage {
    pub rows: Vec<GraphRow>,
    pub has_more: bool,
}

/// The lanes still open after the rows laid out so far: each holds the
/// hash it waits for. Sent back with the next page's request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaneState {
    lanes: Vec<Option<String>>,
}

/// The `git log` arguments of a page: `skip` commits already shown,
/// `count` to read.
pub fn log_args(scope: GraphScope, has_upstream: bool, skip: usize, count: usize) -> Vec<String> {
    let mut args: Vec<String> = [
        "log",
        "--topo-order",
        "-z",
        "--decorate=full",
        "--no-show-signature",
        "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%D%x00%s%x00%b",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    args.push(format!("--skip={skip}"));
    args.push(format!("-n{count}"));
    match scope {
        GraphScope::All => args.push("--all".to_owned()),
        GraphScope::Current => {
            args.push("HEAD".to_owned());
            if has_upstream {
                args.push("@{upstream}".to_owned());
            }
        }
    }
    args.push("--".to_owned());
    args
}

/// The badges of a `%D` decoration (with `--decorate=full`).
pub fn parse_refs(decoration: &str) -> Vec<RefBadge> {
    let mut badges = Vec::new();
    for part in decoration
        .split(", ")
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let (head, name) = match part.strip_prefix("HEAD -> ") {
            Some(rest) => (true, rest),
            None => (false, part),
        };
        if head || name == "HEAD" {
            badges.push(RefBadge::Head);
            if name == "HEAD" {
                continue;
            }
        }
        if let Some(tag) = name.strip_prefix("tag: ") {
            badges.push(RefBadge::Tag(
                tag.strip_prefix("refs/tags/").unwrap_or(tag).to_owned(),
            ));
        } else if let Some(local) = name.strip_prefix("refs/heads/") {
            badges.push(RefBadge::LocalBranch(local.to_owned()));
        } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
            // `origin/HEAD` only repeats the remote's default branch.
            if !remote.ends_with("/HEAD") {
                badges.push(RefBadge::RemoteBranch(remote.to_owned()));
            }
        }
    }
    badges
}

/// The commits of a `git log -z` output with [`log_args`]' format (lanes
/// not assigned yet).
pub fn parse_log(out: &[u8]) -> Vec<GraphRow> {
    let fields: Vec<String> = out
        .split(|&b| b == 0)
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect();
    let mut rows = Vec::new();
    // Eight fields per commit; `-z` ends each commit with one more NUL.
    let mut i = 0;
    while i + 8 <= fields.len() {
        let f = &fields[i..i + 8];
        // Between commits, `-z` leaves the separator at the start of the
        // next hash field.
        let hash = f[0].trim_start_matches(['\n', '\0']).trim().to_owned();
        if hash.is_empty() {
            i += 1;
            continue;
        }
        rows.push(GraphRow {
            hash,
            parents: f[1].split_whitespace().map(str::to_owned).collect(),
            author: f[2].clone(),
            email: f[3].clone(),
            time: f[4].trim().parse().unwrap_or(0),
            refs: parse_refs(&f[5]),
            subject: f[6].clone(),
            body: f[7].trim_end().to_owned(),
            lane: 0,
            edges: Vec::new(),
        });
        i += 8;
        // Skip the commit separator (an empty field) when present.
        if fields.get(i).is_some_and(String::is_empty) {
            i += 1;
        }
    }
    rows
}

impl LaneState {
    /// A free lane (the first closed one, else a new one).
    fn allocate(&mut self) -> usize {
        match self.lanes.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.lanes.push(None);
                self.lanes.len() - 1
            }
        }
    }

    fn trim(&mut self) {
        while self.lanes.last().is_some_and(Option::is_none) {
            self.lanes.pop();
        }
    }

    /// Lanes open now.
    #[cfg(test)]
    pub fn open(&self) -> usize {
        self.lanes.iter().filter(|l| l.is_some()).count()
    }
}

fn lane16(i: usize) -> u16 {
    u16::try_from(i).unwrap_or(u16::MAX)
}

/// Places each of `rows` (in `--topo-order`) on a lane and fills its edges,
/// going on from `state` (the previous pages').
pub fn assign_lanes(rows: &mut [GraphRow], state: &mut LaneState) {
    for row in rows {
        let mut edges = Vec::new();
        let waiting: Vec<usize> = state
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.as_deref() == Some(row.hash.as_str()))
            .map(|(i, _)| i)
            .collect();
        let lane = match waiting.first() {
            Some(&i) => i,
            // A branch tip nothing below waits for: a lane of its own.
            None => state.allocate(),
        };
        // Children's lines coming down into this commit.
        for &i in &waiting {
            edges.push(GraphEdge {
                from_lane: lane16(i),
                to_lane: lane16(lane),
                kind: EdgeKind::MergeIn,
            });
            state.lanes[i] = None;
        }
        // Other lanes pass through.
        for (i, l) in state.lanes.iter().enumerate() {
            if l.is_some() && i != lane {
                edges.push(GraphEdge {
                    from_lane: lane16(i),
                    to_lane: lane16(i),
                    kind: EdgeKind::Straight,
                });
            }
        }
        // Lines down to the parents: the first keeps the lane, the others
        // join the lane already waiting for them or open one.
        if let Some(first) = row.parents.first() {
            state.lanes[lane] = Some(first.clone());
            edges.push(GraphEdge {
                from_lane: lane16(lane),
                to_lane: lane16(lane),
                kind: EdgeKind::BranchOut,
            });
            for parent in &row.parents[1..] {
                let target = match state
                    .lanes
                    .iter()
                    .position(|l| l.as_deref() == Some(parent.as_str()))
                {
                    Some(j) => j,
                    None => {
                        let j = state.allocate();
                        state.lanes[j] = Some(parent.clone());
                        j
                    }
                };
                edges.push(GraphEdge {
                    from_lane: lane16(lane),
                    to_lane: lane16(target),
                    kind: EdgeKind::BranchOut,
                });
            }
        }
        state.trim();
        row.lane = lane16(lane);
        row.edges = edges;
    }
}

/// A file a commit changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    pub path: String,
    /// The old path of a rename.
    pub old_path: Option<String>,
    /// `(+, −)` lines; `None` for a binary file.
    pub stat: Option<(u32, u32)>,
}

/// Parses `git show --numstat -z --format=`: `A<TAB>D<TAB>path NUL`, or for
/// a rename `A<TAB>D<TAB> NUL old NUL new NUL`; `-` counts for binaries.
pub fn parse_commit_numstat(out: &[u8]) -> Vec<CommitFile> {
    let mut parts = out
        .split(|&b| b == 0)
        .map(|p| String::from_utf8_lossy(p).into_owned());
    let mut files = Vec::new();
    while let Some(entry) = parts.next() {
        let entry = entry.trim_start_matches('\n');
        if entry.is_empty() {
            continue;
        }
        let mut fields = entry.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        let stat = match (a.parse::<u32>(), d.parse::<u32>()) {
            (Ok(a), Ok(d)) => Some((a, d)),
            _ => None,
        };
        let (path, old_path) = if path.is_empty() {
            let old = parts.next().unwrap_or_default();
            let new = parts.next().unwrap_or_default();
            (new, Some(old))
        } else {
            (path.to_owned(), None)
        };
        files.push(CommitFile {
            path,
            old_path,
            stat,
        });
    }
    files
}

/// The files `hash` changed against its first parent (`-m --first-parent`
/// for a merge; a root commit against the empty tree).
pub fn commit_files(repo: &Path, hash: &str, merge: bool) -> Result<Vec<CommitFile>, ScmError> {
    let mut cmd = GitCmd::new(repo).args([
        "-c",
        "core.quotepath=false",
        "show",
        "--numstat",
        "-z",
        "-M",
        "--no-show-signature",
        "--format=",
    ]);
    if merge {
        cmd = cmd.args(["-m", "--first-parent"]);
    }
    let out = cmd.arg(hash).read_only().timeout(LOCAL_TIMEOUT).run();
    if !out.success() {
        return super::ops::result_of(out).map(|()| Vec::new());
    }
    Ok(parse_commit_numstat(&out.stdout))
}

/// Reads and lays out one page: `count` commits after `skip`, going on
/// from `state` (updated for the next page).
pub fn load_page(
    repo: &Path,
    scope: GraphScope,
    has_upstream: bool,
    skip: usize,
    count: usize,
    state: &mut LaneState,
) -> Result<GraphPage, ScmError> {
    // One git process (the upstream comes from RepoInfo): one more commit
    // than asked tells whether another page exists.
    let out = GitCmd::new(repo)
        .args(log_args(scope, has_upstream, skip, count + 1))
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run();
    if !out.success() {
        // A branch without commits: an empty graph.
        let head = GitCmd::new(repo)
            .args(["rev-parse", "--verify", "-q", "HEAD"])
            .read_only()
            .timeout(LOCAL_TIMEOUT)
            .run()
            .success();
        if !head {
            return Ok(GraphPage {
                rows: Vec::new(),
                has_more: false,
            });
        }
        return super::ops::result_of(out).map(|()| GraphPage {
            rows: Vec::new(),
            has_more: false,
        });
    }
    let mut rows = parse_log(&out.stdout);
    let has_more = rows.len() > count;
    rows.truncate(count);
    assign_lanes(&mut rows, state);
    Ok(GraphPage { rows, has_more })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scm::testutil::TempRepo;

    /// Rows with these hashes and parents (`"a:b c"`: `a` with parents `b`
    /// and `c`), laid out from scratch.
    fn laid(spec: &[&str]) -> Vec<GraphRow> {
        let mut rows: Vec<GraphRow> = spec
            .iter()
            .map(|s| {
                let (hash, parents) = s.split_once(':').unwrap_or((s, ""));
                GraphRow {
                    hash: hash.to_owned(),
                    parents: parents.split_whitespace().map(str::to_owned).collect(),
                    subject: String::new(),
                    body: String::new(),
                    author: String::new(),
                    email: String::new(),
                    time: 0,
                    refs: Vec::new(),
                    lane: 0,
                    edges: Vec::new(),
                }
            })
            .collect();
        assign_lanes(&mut rows, &mut LaneState::default());
        rows
    }

    fn edge(from: u16, to: u16, kind: EdgeKind) -> GraphEdge {
        GraphEdge {
            from_lane: from,
            to_lane: to,
            kind,
        }
    }

    use EdgeKind::*;

    #[test]
    fn linear_history_stays_on_one_lane() {
        let rows = laid(&["c:b", "b:a", "a:"]);
        assert!(rows.iter().all(|r| r.lane == 0));
        assert_eq!(rows[0].edges, [edge(0, 0, BranchOut)]);
        assert_eq!(rows[1].edges, [edge(0, 0, MergeIn), edge(0, 0, BranchOut)]);
        assert_eq!(
            rows[2].edges,
            [edge(0, 0, MergeIn)],
            "the root ends its lane"
        );
    }

    #[test]
    fn branch_and_merge_use_two_lanes_joining_at_the_merge() {
        // m merges f (feature) into b (main); both come from a.
        let rows = laid(&["m:b f", "f:a", "b:a", "a:"]);
        let lanes: Vec<u16> = rows.iter().map(|r| r.lane).collect();
        assert_eq!(lanes, [0, 1, 0, 0]);
        // The merge commit leaves for both lanes.
        assert_eq!(
            rows[0].edges,
            [edge(0, 0, BranchOut), edge(0, 1, BranchOut)]
        );
        // f passes lane 0 by and heads for a.
        assert!(rows[1].edges.contains(&edge(0, 0, Straight)));
        // At a, both lanes come in: the two carriles join.
        assert_eq!(rows[3].edges, [edge(0, 0, MergeIn), edge(1, 0, MergeIn)]);
    }

    #[test]
    fn octopus_merge_opens_a_lane_per_parent() {
        let rows = laid(&["o:a b c", "c:r", "b:r", "a:r", "r:"]);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(
            rows[0].edges,
            [
                edge(0, 0, BranchOut),
                edge(0, 1, BranchOut),
                edge(0, 2, BranchOut)
            ]
        );
        let lanes: Vec<u16> = rows.iter().map(|r| r.lane).collect();
        assert_eq!(lanes, [0, 2, 1, 0, 0]);
        let ins = rows[4].edges.iter().filter(|e| e.kind == MergeIn).count();
        assert_eq!(ins, 3);
    }

    #[test]
    fn several_roots_each_end_their_lane() {
        // Two unrelated histories joined by a merge.
        let rows = laid(&["m:x y", "x:", "y:"]);
        assert_eq!(rows[1].lane, 0);
        assert_eq!(rows[2].lane, 1);
        assert_eq!(rows[1].edges, [edge(0, 0, MergeIn), edge(1, 1, Straight)]);
        assert_eq!(rows[2].edges, [edge(1, 1, MergeIn)]);
        // A tip nothing waits for opens a free lane.
        let rows = laid(&["p:", "q:"]);
        assert_eq!((rows[0].lane, rows[1].lane), (0, 0));
    }

    #[test]
    fn pages_lay_out_like_the_whole() {
        let spec = ["m:b f", "f:e", "e:a", "b:a", "a:z", "z:"];
        let whole = laid(&spec);
        let mut state = LaneState::default();
        let mut rows: Vec<GraphRow> = laid(&spec)
            .into_iter()
            .map(|mut r| {
                r.lane = 0;
                r.edges.clear();
                r
            })
            .collect();
        let (first, second) = rows.split_at_mut(3);
        assign_lanes(first, &mut state);
        assert_eq!(state.open(), 2, "two lanes open between the pages");
        assign_lanes(second, &mut state);
        assert_eq!(rows, whole);
        assert_eq!(state.open(), 0);
    }

    #[test]
    fn refs_parse_into_badges() {
        assert_eq!(
            parse_refs(
                "HEAD -> refs/heads/main, refs/remotes/origin/main, refs/remotes/origin/HEAD, tag: refs/tags/v1.0"
            ),
            [
                RefBadge::Head,
                RefBadge::LocalBranch("main".to_owned()),
                RefBadge::RemoteBranch("origin/main".to_owned()),
                RefBadge::Tag("v1.0".to_owned()),
            ]
        );
        assert_eq!(parse_refs("HEAD"), [RefBadge::Head]);
        assert_eq!(
            parse_refs("refs/heads/feature/x"),
            [RefBadge::LocalBranch("feature/x".to_owned())]
        );
        assert!(parse_refs("").is_empty());
    }

    #[test]
    fn commit_numstat_parses_counts_binaries_and_renames() {
        let out = b"3\t1\tsrc/a.rs\x00-\t-\tlogo.png\x001\t0\t\x00old.txt\x00new.txt\x00";
        let files = parse_commit_numstat(out);
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].stat, Some((3, 1)));
        assert_eq!(files[1].stat, None);
        assert_eq!(
            (files[2].path.as_str(), files[2].old_path.as_deref()),
            ("new.txt", Some("old.txt"))
        );
    }

    #[test]
    fn commit_files_of_normal_root_and_merge_commits() {
        use crate::files::diff::{CommitId, DiffJob, DiffMode, load};
        let Some(repo) = TempRepo::new("graph-commit-files") else {
            return;
        };
        repo.write("a.txt", "1\n2\n3\n");
        repo.commit_all("root");
        let root = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        repo.write("a.txt", "1\nTWO\n3\n");
        repo.write("b.txt", "b\n");
        repo.commit_all("change");
        let change = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();

        // +N −M equal to git show --numstat.
        let files = commit_files(repo.path(), &change, false).expect("files");
        let expected = repo.git(&["show", "--numstat", "--format=", &change]);
        for f in &files {
            let (a, d) = f.stat.expect("text");
            assert!(
                expected.contains(&format!("{a}\t{d}\t{}", f.path)),
                "{expected}"
            );
        }
        assert_eq!(files.len(), 2);

        // The root commit: against the empty tree.
        let files = commit_files(repo.path(), &root, false).expect("root files");
        assert_eq!(files[0].stat, Some((3, 0)));
        let id = CommitId::new(&root).expect("id");
        let diff = load(&DiffJob::of(
            repo.path(),
            "a.txt",
            None,
            DiffMode::Commit { hash: id },
        ))
        .diff
        .expect("diff");
        assert_eq!(&*diff.old_text, "");
        assert_eq!(&*diff.new_text, "1\n2\n3\n");

        // Against the first parent.
        let id = CommitId::new(&change).expect("id");
        let diff = load(&DiffJob::of(
            repo.path(),
            "a.txt",
            None,
            DiffMode::Commit { hash: id },
        ))
        .diff
        .expect("diff");
        assert_eq!(&*diff.old_text, "1\n2\n3\n");
        assert_eq!(&*diff.new_text, "1\nTWO\n3\n");

        // A merge lists what it brought into the first parent.
        repo.git(&["switch", "-q", "-c", "side", &root]);
        repo.write("s.txt", "side\n");
        repo.commit_all("side");
        repo.git(&["switch", "-q", "main"]);
        repo.git(&["merge", "-q", "--no-edit", "side"]);
        let merge = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let files = commit_files(repo.path(), &merge, true).expect("merge files");
        let names: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["s.txt"]);
    }

    #[test]
    fn commit_ids_round_trip() {
        use crate::files::diff::CommitId;
        let id = CommitId::new("0123456789abcdef0123456789abcdef01234567").expect("sha1");
        assert_eq!(id.short(), "0123456");
        let json = serde_json::to_string(&id).expect("ser");
        assert_eq!(serde_json::from_str::<CommitId>(&json).expect("de"), id);
        assert!(CommitId::new("not hex").is_none());
        assert!(CommitId::new("abc").is_none());
    }

    #[test]
    fn log_args_by_scope() {
        let current = log_args(GraphScope::Current, true, 200, 201);
        assert!(
            current.contains(&"HEAD".to_owned()) && current.contains(&"@{upstream}".to_owned())
        );
        assert!(
            current.contains(&"--skip=200".to_owned()) && current.contains(&"-n201".to_owned())
        );
        let all = log_args(GraphScope::All, false, 0, 10);
        assert!(all.contains(&"--all".to_owned()) && !all.contains(&"HEAD".to_owned()));
    }

    /// SPEC 17: the first page of a 10 000 commit repo in under 300 ms
    /// (`cargo test --release -- --ignored graph_first_page`).
    #[test]
    #[ignore = "builds a 10 000 commit repo"]
    fn graph_first_page_of_10k_commits() {
        let Some(repo) = TempRepo::new("graph-10k") else {
            return;
        };
        // fast-import: 10 000 commits, a branch merged every 100.
        let mut script = String::new();
        for i in 1..=10_000u32 {
            script.push_str(&format!(
                "commit refs/heads/main\nmark :{i}\ncommitter t <t@e.c> {} +0000\ndata 6\nc{i:04}\n",
                1_600_000_000 + i
            ));
            if i > 1 {
                script.push_str(&format!("from :{}\n", i - 1));
            }
            script.push_str(&format!("M 644 inline f{}\ndata 2\n{}\n\n", i % 50, i % 10));
        }
        let file = repo.path().join("import.txt");
        std::fs::write(&file, script).expect("script");
        let out = std::process::Command::new("git")
            .args(["fast-import", "--quiet"])
            .current_dir(repo.path())
            .stdin(std::fs::File::open(&file).expect("open"))
            .output()
            .expect("fast-import");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::remove_file(&file).expect("remove");
        repo.git(&["reset", "-q", "--hard", "main"]);
        let started = std::time::Instant::now();
        let page = load_page(
            repo.path(),
            GraphScope::Current,
            false,
            0,
            200,
            &mut LaneState::default(),
        )
        .expect("page");
        let took = started.elapsed();
        eprintln!("first page of 10 000 commits: {took:?}");
        assert_eq!(page.rows.len(), 200);
        assert!(page.has_more);
        assert!(took < std::time::Duration::from_millis(300), "{took:?}");
    }

    #[test]
    fn pages_of_a_real_repo() {
        let Some(repo) = TempRepo::new("graph-pages") else {
            return;
        };
        // Empty: no commits yet.
        let page = load_page(
            repo.path(),
            GraphScope::Current,
            false,
            0,
            10,
            &mut LaneState::default(),
        )
        .expect("empty");
        assert!(page.rows.is_empty() && !page.has_more);

        repo.write("a.txt", "0\n");
        repo.commit_all("c0");
        repo.git(&["switch", "-q", "-c", "side"]);
        repo.write("s.txt", "s\n");
        repo.commit_all("side work");
        repo.git(&["switch", "-q", "main"]);
        for i in 1..=4 {
            repo.write("a.txt", &format!("{i}\n"));
            repo.commit_all(&format!("c{i}"));
        }
        repo.git(&["tag", "v1"]);
        repo.git(&["merge", "-q", "--no-edit", "side"]);

        let mut state = LaneState::default();
        let first =
            load_page(repo.path(), GraphScope::Current, false, 0, 3, &mut state).expect("page 1");
        assert_eq!(first.rows.len(), 3);
        assert!(first.has_more);
        assert_eq!(first.rows[0].parents.len(), 2, "the merge first");
        assert!(first.rows[0].refs.contains(&RefBadge::Head));
        assert!(
            first.rows[0]
                .refs
                .contains(&RefBadge::LocalBranch("main".to_owned()))
        );
        let second =
            load_page(repo.path(), GraphScope::Current, false, 3, 10, &mut state).expect("page 2");
        assert!(!second.has_more);
        assert_eq!(first.rows.len() + second.rows.len(), 7);
        let tagged = first
            .rows
            .iter()
            .chain(&second.rows)
            .find(|r| r.subject == "c4");
        assert!(tagged.is_some_and(|r| r.refs.contains(&RefBadge::Tag("v1".to_owned()))));
        let side = first
            .rows
            .iter()
            .chain(&second.rows)
            .find(|r| r.subject == "side work");
        assert!(
            side.is_some_and(|r| r.lane == 1),
            "the side branch on its own lane"
        );
        assert_eq!(state.open(), 0, "the root closes the last lane");
        assert_eq!(
            first.rows[0].email, "test@example.com",
            "author and email are read"
        );
    }
}
