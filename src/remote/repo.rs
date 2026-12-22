//! The phone's Changes view (SPEC 33): status, diffs and the commit graph.
//! Runs on `remote-files`; every git command only reads.

use std::path::{Path, PathBuf};

use super::files;
use super::protocol::{ChangeItem, CommitItem, DIFF_BYTES, GRAPH_COMMITS, GraphItem, ServerMsg};
use crate::git::{ChangeKind, ChangesOutcome, StatusOutcome, query_changes, query_status};
use crate::scm::exec::GitCmd;
use crate::scm::graph::{EdgeKind, GraphScope, LaneState, RefBadge, commit_files, load_page};

/// Why there is no answer: the protocol's code and what to show.
pub type Refused = (&'static str, &'static str);

const NOT_REPO: Refused = ("not_repo", "This folder is not a git repository");
const FAILED: Refused = ("git_failed", "git could not answer");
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

/// The unified diff of one file: staged, unstaged, or in `commit`.
pub fn diff(
    folder: &Path,
    seq: u64,
    path: &str,
    staged: bool,
    commit: Option<&str>,
) -> Result<ServerMsg, Refused> {
    let root = toplevel(folder)?;
    let path = inside(path)?;
    let plain = ["--no-color", "--no-ext-diff", "--no-textconv", "-M"];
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
    // Untracked: git has no diff for it, so its content is what is new.
    if text.is_empty() && commit.is_none() && !staged {
        text = untracked(&root, path)?;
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

fn untracked(root: &Path, path: &str) -> Result<String, Refused> {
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
    for line in String::from_utf8_lossy(&data).lines() {
        text.push('+');
        text.push_str(line);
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
}
