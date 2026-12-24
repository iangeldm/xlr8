//! The phone's Changes view (SPEC 33): status, diffs and the commit graph.
//! Runs on `remote-files`; every git command only reads.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use super::files;
use super::protocol::{ChangeItem, CommitItem, DIFF_BYTES, GRAPH_COMMITS, GraphItem, ServerMsg};
use crate::git::{ChangeKind, ChangesOutcome, StatusOutcome, query_changes, query_status};
use crate::project::env;
use crate::scm::exec::GitCmd;
use crate::scm::graph::{EdgeKind, GraphScope, LaneState, RefBadge, commit_files, load_page};

/// Why there is no answer: the protocol's code and what to show.
pub type Refused = (&'static str, &'static str);

const NOT_REPO: Refused = ("not_repo", "This folder is not a git repository");
const FAILED: Refused = ("git_failed", "git could not answer");
const NOT_HIDDEN: Refused = (
    "not_hidden",
    "The values of this file could not be hidden, so it was not sent",
);
const NO_PATH: Refused = ("no_path", "That is not in this repository");

fn git(root: &Path) -> GitCmd {
    GitCmd::new(root)
        .args(["--literal-pathspecs", "-c", "core.quotepath=false"])
        .read_only()
}

fn toplevel(folder: &Path) -> Result<PathBuf, Refused> {
    let out = git(folder).args(["rev-parse", "--show-toplevel"]).run();
    let top = out.stdout_text().trim().to_owned();
    if !out.success() || top.is_empty() {
        return Err(NOT_REPO);
    }
    Ok(PathBuf::from(top))
}

/// A path inside the repository as git names it; it may no longer exist.
fn inside(path: &str) -> Result<&str, Refused> {
    let safe = !path.is_empty()
        && !path.starts_with('/')
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
        && !path.contains(['\\', ':', '\0']);
    safe.then_some(path).ok_or(NO_PATH)
}

fn is_hash(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn letter(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Untracked => "U",
        ChangeKind::Conflict => "C",
    }
}

pub fn changes(folder: &Path, seq: u64) -> Result<ServerMsg, Refused> {
    let changes = match query_changes(folder) {
        ChangesOutcome::Changes(changes) => changes,
        ChangesOutcome::NotRepo => return Err(NOT_REPO),
        ChangesOutcome::Failed => return Err(FAILED),
    };
    let files = changes
        .files
        .into_iter()
        .map(|f| ChangeItem {
            staged: f.staged.map(|k| letter(k).to_owned()),
            unstaged: f.unstaged.map(|k| letter(k).to_owned()),
            staged_stat: f.staged_stat,
            unstaged_stat: f.unstaged_stat,
            path: f.path,
        })
        .collect();
    Ok(ServerMsg::Changes {
        seq,
        branch: match query_status(folder) {
            StatusOutcome::Status { status, .. } => status.branch,
            StatusOutcome::NotRepo | StatusOutcome::Failed => String::new(),
        },
        files,
    })
}

/// The unified diff of one file: staged, unstaged, or in `commit`. The values
/// of a `.env` never leave the computer while `project.hide_env_values` is on.
pub fn diff(
    folder: &Path,
    seq: u64,
    path: &str,
    staged: bool,
    commit: Option<&str>,
) -> Result<ServerMsg, Refused> {
    diff_hiding(folder, seq, path, staged, commit, env::hides_values())
}

/// [`diff`], with the values of a `.env` hidden or not.
fn diff_hiding(
    folder: &Path,
    seq: u64,
    path: &str,
    staged: bool,
    commit: Option<&str>,
    hide: bool,
) -> Result<ServerMsg, Refused> {
    let root = toplevel(folder)?;
    let path = inside(path)?;
    let plain = [
        "--no-color",
        "--full-index",
        "--no-ext-diff",
        "--no-textconv",
        "-M",
    ];
    let out = match commit {
        Some(hash) if is_hash(hash) => git(&root)
            .args(["show", "--format=", "-m", "--first-parent"])
            .args(plain)
            .args([hash, "--", path])
            .run(),
        Some(_) => return Err(NO_PATH),
        None => {
            let mut cmd = git(&root).arg("diff").args(plain);
            if staged {
                cmd = cmd.arg("--cached");
            }
            cmd.args(["--", path]).run()
        }
    };
    if !out.success() {
        return Err(FAILED);
    }
    let mut text = out.stdout_text();
    let hide = hide && holds_values(&root, path, commit)?;
    if hide {
        let sides = |old: &str, new: &str| {
            // The new side of an unstaged change is the file, not a blob.
            let new = if commit.is_none() && !staged && !is_missing(new) {
                let file = files::resolve(&root, path)?;
                String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned()
            } else {
                blob(&root, new)?
            };
            Some((blob(&root, old)?, new))
        };
        text = hide_values(&text, &sides).ok_or(NOT_HIDDEN)?;
    }
    // Untracked: git has no diff for it, so its content is what is new.
    if text.is_empty() && commit.is_none() && !staged {
        text = untracked(&root, path, hide)?;
    }
    let truncated = text.len() > DIFF_BYTES;
    if truncated {
        let mut end = DIFF_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    Ok(ServerMsg::Diff {
        seq,
        path: path.to_owned(),
        text,
        truncated,
    })
}

/// Whether `path`, or the name it had before a rename, is a `.env` with real
/// values.
fn holds_values(root: &Path, path: &str, commit: Option<&str>) -> Result<bool, Refused> {
    if env::holds_values(Path::new(path)) {
        return Ok(true);
    }
    let names = ["-M", "--name-status", "-z"];
    // Without a commit: a rename shows in what is staged.
    let cmd = match commit {
        Some(hash) => git(root)
            .args(["show", "--format=", "-m", "--first-parent"])
            .args(names)
            .arg(hash),
        None => git(root).args(["diff", "--cached"]).args(names),
    };
    let out = cmd.arg("--").run();
    if !out.success() {
        return Err(FAILED);
    }
    let text = out.stdout_text();
    let mut fields = text.split('\0');
    while let Some(status) = fields.next().filter(|s| !s.is_empty()) {
        let Some(old) = fields.next() else {
            break;
        };
        if status.starts_with(['R', 'C'])
            && fields.next() == Some(path)
            && env::holds_values(Path::new(old))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a side of a diff does not exist: git names it with zeros.
fn is_missing(id: &str) -> bool {
    id.bytes().all(|b| b == b'0')
}

/// The text of a blob; empty for a side that does not exist.
fn blob(root: &Path, id: &str) -> Option<String> {
    if is_missing(id) {
        return Some(String::new());
    }
    let out = git(root).args(["cat-file", "blob", id]).run();
    out.success().then(|| out.stdout_text())
}

/// The whole text of both sides of a diff, from their ids.
type Sides<'a> = dyn Fn(&str, &str) -> Option<(String, String)> + 'a;

/// The diff `text` of a `.env` with every value hidden. It takes the
/// whole text of both sides: a hunk alone does not tell the
/// middle of a value over several lines. `None` when a line cannot be told
/// for sure, so it is never sent.
fn hide_values(text: &str, sides: &Sides<'_>) -> Option<String> {
    /// One side: its lines, as they are and hidden, and the next one.
    #[derive(Default)]
    struct Side {
        real: Vec<String>,
        hidden: Vec<String>,
        next: usize,
        left: usize,
    }
    impl Side {
        fn new(text: &str) -> Self {
            Self {
                real: text.lines().map(str::to_owned).collect(),
                hidden: env::hidden_lines(text.lines()),
                ..Self::default()
            }
        }

        /// `-12,3` or `-12`, without its sign.
        fn enter(&mut self, range: &str) -> Option<()> {
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            self.next = start.parse::<usize>().ok()?.saturating_sub(1);
            self.left = count.parse().ok()?;
            Some(())
        }

        /// The next line hidden, if it is the one the diff shows.
        fn take(&mut self, line: &str) -> Option<&str> {
            self.left = self.left.checked_sub(1)?;
            let at = self.next;
            self.next += 1;
            (self.real.get(at)?.trim_end_matches('\r') == line.trim_end_matches('\r'))
                .then(|| self.hidden[at].as_str())
        }
    }
    const HEADERS: [&str; 13] = [
        "diff --git ",
        "index ",
        "--- ",
        "+++ ",
        "old mode ",
        "new mode ",
        "new file mode ",
        "deleted file mode ",
        "similarity index ",
        "dissimilarity index ",
        "rename ",
        "copy ",
        "Binary files ",
    ];
    let mut out = String::with_capacity(text.len());
    let mut files: Option<(Side, Side)> = None;
    for line in text.split_terminator('\n') {
        if let Some((old, new)) = files.as_mut().filter(|(o, n)| o.left + n.left > 0) {
            // What git says about the line above.
            if line.starts_with('\\') {
                out.push_str(line);
            } else {
                let sign = line.chars().next().unwrap_or(' ');
                let body = line.get(sign.len_utf8()..).unwrap_or("");
                let hidden = match sign {
                    '-' => old.take(body)?,
                    '+' => new.take(body)?,
                    ' ' => {
                        old.take(body)?;
                        new.take(body)?
                    }
                    _ => return None,
                };
                out.push(sign);
                out.push_str(hidden);
            }
        } else if let Some(ranges) = line.strip_prefix("@@ -") {
            // After the second `@@` git repeats a line of the file.
            let (ranges, _) = ranges.split_once(" @@")?;
            let (from, to) = ranges.split_once(" +")?;
            let (old, new) = files.as_mut()?;
            old.enter(from)?;
            new.enter(to)?;
            out.push_str("@@ -");
            out.push_str(ranges);
            out.push_str(" @@");
        } else if line.starts_with('\\') || HEADERS.iter().any(|h| line.starts_with(h)) {
            if line.starts_with("diff --git ") {
                files = None;
            } else if let Some(ids) = line.strip_prefix("index ") {
                let (old, new) = ids.split(' ').next()?.split_once("..")?;
                let (old, new) = sides(old, new)?;
                files = Some((Side::new(&old), Side::new(&new)));
            }
            out.push_str(line);
        } else {
            return None;
        }
        out.push('\n');
    }
    Some(out)
}

fn untracked(root: &Path, path: &str, hide: bool) -> Result<String, Refused> {
    let tracked = git(root)
        .args(["ls-files", "--error-unmatch", "--", path])
        .run();
    let Some(file) = files::resolve(root, path).filter(|_| !tracked.success()) else {
        return Ok(String::new());
    };
    let (size, data) = files::chunk(&file, 0).map_err(|_| FAILED)?;
    if data.contains(&0) {
        return Ok(String::from("Binary file\n"));
    }
    let mut text = String::from("@@ new file @@\n");
    let content = String::from_utf8_lossy(&data);
    let lines: Vec<Cow<'_, str>> = if hide {
        env::hidden_lines(content.lines())
            .into_iter()
            .map(Cow::Owned)
            .collect()
    } else {
        content.lines().map(Cow::Borrowed).collect()
    };
    for line in lines {
        text.push('+');
        text.push_str(&line);
        text.push('\n');
    }
    if size > data.len() as u64 {
        // Longer than one piece: say so through the same cap as a diff.
        text.push_str("+…\n");
    }
    Ok(text)
}

/// The last commits of every branch, laid out on lanes.
pub fn log(folder: &Path, seq: u64) -> Result<ServerMsg, Refused> {
    let root = toplevel(folder)?;
    let page = load_page(
        &root,
        GraphScope::All,
        false,
        0,
        GRAPH_COMMITS,
        &mut LaneState::default(),
    )
    .map_err(|_| FAILED)?;
    let commits = page
        .rows
        .into_iter()
        .map(|row| GraphItem {
            hash: row.hash,
            subject: row.subject,
            author: row.author,
            time: row.time,
            refs: row
                .refs
                .into_iter()
                .map(|badge| match badge {
                    RefBadge::Head => "HEAD".to_owned(),
                    RefBadge::LocalBranch(name) | RefBadge::RemoteBranch(name) => name,
                    RefBadge::Tag(name) => format!("tag: {name}"),
                })
                .collect(),
            lane: row.lane,
            edges: row
                .edges
                .into_iter()
                .map(|e| {
                    let kind = match e.kind {
                        EdgeKind::Straight => 0,
                        EdgeKind::MergeIn => 1,
                        EdgeKind::BranchOut => 2,
                    };
                    [e.from_lane, e.to_lane, kind]
                })
                .collect(),
        })
        .collect();
    Ok(ServerMsg::Log { seq, commits })
}

/// A commit's message and files.
pub fn commit(folder: &Path, seq: u64, hash: &str) -> Result<ServerMsg, Refused> {
    let root = toplevel(folder)?;
    if !is_hash(hash) {
        return Err(NO_PATH);
    }
    let message = git(&root)
        .args(["show", "-s", "--format=%B", hash, "--"])
        .run();
    if !message.success() {
        return Err(FAILED);
    }
    let files = commit_files(&root, hash, true)
        .map_err(|_| FAILED)?
        .into_iter()
        .map(|f| CommitItem {
            path: f.path,
            stat: f.stat,
        })
        .collect();
    Ok(ServerMsg::Commit {
        seq,
        hash: hash.to_owned(),
        message: message.stdout_text().trim_end().to_owned(),
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scm::testutil::TempRepo;

    #[test]
    fn paths_and_hashes_from_the_phone_are_checked() {
        for bad in ["", "/a", "../a", "a/../b", "a\\b", "C:/a"] {
            assert!(inside(bad).is_err(), "{bad}");
        }
        assert!(inside("src/main.rs").is_ok());
        assert!(is_hash("0123abcd"));
        for bad in ["", "abc", "HEAD", "--all", "abcd;ls"] {
            assert!(!is_hash(bad), "{bad}");
        }
    }

    #[test]
    fn changes_diffs_and_the_graph_of_a_repository() {
        let Some(repo) = TempRepo::new("remote") else {
            return;
        };
        repo.write("a.txt", "one\n");
        repo.commit_all("first");
        repo.write("a.txt", "two\n");
        repo.write("new.txt", "fresh\n");

        let ServerMsg::Changes { files, .. } = changes(repo.path(), 1).unwrap() else {
            panic!("not changes");
        };
        assert_eq!(files.len(), 2);
        let text = |path: &str| match diff(repo.path(), 2, path, false, None).unwrap() {
            ServerMsg::Diff { text, .. } => text,
            other => panic!("{other:?}"),
        };
        assert!(text("a.txt").contains("-one\n+two"));
        assert!(text("new.txt").contains("+fresh"));

        let ServerMsg::Log { commits, .. } = log(repo.path(), 3).unwrap() else {
            panic!("not a log");
        };
        assert_eq!(commits[0].subject, "first");
        let ServerMsg::Commit { files, message, .. } =
            commit(repo.path(), 4, &commits[0].hash).unwrap()
        else {
            panic!("not a commit");
        };
        assert_eq!(
            (message.as_str(), files[0].path.as_str()),
            ("first", "a.txt")
        );
    }

    fn text_of(result: Result<ServerMsg, Refused>) -> String {
        match result.unwrap() {
            ServerMsg::Diff { text, .. } => text,
            other => panic!("{other:?}"),
        }
    }

    /// Lines that are not values, so they may be sent.
    const LONG: &str = "# app\nA=\nB=\nC=\nPRIVATE=\"-----BEGIN\nhunter1\nhunter2\nhunter3\nhunter4\nhunter5\nhunter6\nhunter7\nhunter8\nEND\"\nLAST=hunter9\n";

    #[test]
    fn no_value_of_a_dotenv_reaches_the_phone() {
        let Some(repo) = TempRepo::new("remote-env") else {
            return;
        };
        let asked = |path: &str, staged, commit: Option<&str>| {
            let text = text_of(diff_hiding(repo.path(), 1, path, staged, commit, true));
            assert!(!text.is_empty(), "{path}: nothing sent");
            assert!(!text.contains("hunter"), "{path}: {text}");
            text
        };
        repo.write(".env", LONG);
        // Untracked.
        assert!(asked(".env", false, None).contains("+LAST=\u{2022}"));
        repo.commit_all("first");
        let first = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        asked(".env", false, Some(&first));
        // One line in the middle of a value: the diff never shows its quotes.
        repo.write(".env", &LONG.replace("hunter5", "hunter55"));
        let text = asked(".env", false, None);
        assert!(
            text.contains("\n-\u{2022}") && text.contains("\n+\u{2022}"),
            "{text}"
        );
        // Git repeats the line above a hunk after its `@@`.
        repo.write(".env", &LONG.replace("hunter9", "hunter99"));
        asked(".env", false, None);
        repo.git(&["add", "-A"]);
        asked(".env", true, None);
        repo.commit_all("second");
        let second = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        asked(".env", false, Some(&second));
    }

    #[test]
    fn a_renamed_dotenv_is_still_one() {
        let Some(repo) = TempRepo::new("remote-env-renamed") else {
            return;
        };
        let asked = |path: &str, staged, commit: Option<&str>| {
            let text = text_of(diff_hiding(repo.path(), 1, path, staged, commit, true));
            assert!(!text.is_empty(), "{path}: nothing sent");
            assert!(!text.contains("hunter"), "{path}: {text}");
        };
        repo.write(".env", LONG);
        repo.commit_all("first");
        repo.git(&["mv", ".env", "settings.txt"]);
        asked("settings.txt", true, None);
        repo.write("settings.txt", &LONG.replace("hunter9", "hunter99"));
        asked("settings.txt", false, None);
        repo.commit_all("second");
        let second = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        asked("settings.txt", false, Some(&second));
        asked(".env", false, Some(&second));
    }

    #[test]
    fn a_dotenv_is_whole_when_its_values_do_not_hide() {
        let Some(repo) = TempRepo::new("remote-env-shown") else {
            return;
        };
        repo.write(".env", "A=hunter1\n");
        let text = || text_of(diff_hiding(repo.path(), 1, ".env", false, None, false));
        assert!(text().contains("+A=hunter1"));
        repo.commit_all("first");
        repo.write(".env", "A=hunter2\n");
        assert!(text().contains("-A=hunter1\n+A=hunter2"));
    }

    #[test]
    fn a_diff_that_does_not_match_its_file_is_refused() {
        let sides = |_: &str, _: &str| Some(("A=1\n".to_owned(), "A=2\n".to_owned()));
        let hide = |body: &str| {
            let head = "diff --git a/.env b/.env\nindex 12..34 100644\n--- a/.env\n+++ b/.env\n";
            hide_values(&format!("{head}{body}"), &sides)
        };
        assert!(hide("@@ -1 +1 @@\n-A=1\n+A=2\n").is_some());
        for bad in [
            "@@ -1 +1 @@\n-A=1\n+A=3\n",
            "@@ -2 +2 @@\n-A=1\n+A=2\n",
            "@@@ -1 -1 +1 @@@\n--A=1\n",
            "A=1\n",
        ] {
            assert_eq!(hide(bad), None, "{bad}");
        }
        assert_eq!(
            hide_values("diff --git a/.env b/.env\n@@ -1 +1 @@\n-A=1\n", &sides),
            None
        );
    }
}
