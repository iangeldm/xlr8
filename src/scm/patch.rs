//! Stage, unstage and discard one hunk (SPEC 17).
//!
//! The diff view's hunks come from `similar` (Patience, 3 lines of
//! context); git is asked for the same file with the same algorithm and
//! context (`git diff --diff-algorithm=patience -U3`), the hunk with the
//! same header is cut out with its file header, and `git apply` applies it
//! to the index (`--cached`), backwards to the index (`--cached --reverse`)
//! or backwards to the working tree (`--reverse`). When no hunk has that
//! header, or git refuses the patch, the answer is
//! [`ScmError::HunkMismatch`]: the view is out of date and refreshes.

use std::path::Path;

use super::exec::GitCmd;
use super::ops::{LOCAL_TIMEOUT, ScmError, path_bytes, run_cmd};

/// What to do with a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HunkAction {
    /// Unstaged view: into the index.
    Stage,
    /// Staged view: out of the index.
    Unstage,
    /// Unstaged view: reverted in the working tree.
    Discard,
}

/// A hunk's header numbers, as `git diff` prints them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HunkRange {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
}

impl HunkRange {
    /// The header git gives it once `before` are applied, which were hunks of
    /// the same diff: each one moves a side of those below it.
    pub fn after(self, before: impl Iterator<Item = (Self, HunkAction)>) -> Self {
        let mut now = self;
        for (hunk, action) in before {
            if (hunk.old_start, hunk.new_start) >= (self.old_start, self.new_start) {
                continue;
            }
            let more = i64::from(hunk.new_len) - i64::from(hunk.old_len);
            let moved = |line: u32, by: i64| {
                u32::try_from(i64::from(line).saturating_add(by)).unwrap_or(line)
            };
            match action {
                // The index gets its lines.
                HunkAction::Stage => now.old_start = moved(now.old_start, more),
                // The index or the file lose them.
                HunkAction::Unstage | HunkAction::Discard => {
                    now.new_start = moved(now.new_start, -more);
                }
            }
        }
        now
    }
}

/// One file's diff split into its header and hunks (each with its `@@`
/// line and body, `\` lines included).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePatch {
    pub header: String,
    pub hunks: Vec<(HunkRange, String)>,
}

/// `-12,3` → `(12, 3)`; `-12` → `(12, 1)`.
fn range_part(text: &str) -> Option<(u32, u32)> {
    let text = text.get(1..)?;
    match text.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// The numbers of a `@@ -a,b +c,d @@` line.
pub fn parse_hunk_header(line: &str) -> Option<HunkRange> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old, new) = ranges.split_once(' ')?;
    if !old.starts_with('-') || !new.starts_with('+') {
        return None;
    }
    let (old_start, old_len) = range_part(old)?;
    let (new_start, new_len) = range_part(new)?;
    Some(HunkRange {
        old_start,
        old_len,
        new_start,
        new_len,
    })
}

/// Splits the `git diff` output of one file. `None` without hunks (no
/// change, or a binary file).
pub fn parse_file_patch(diff: &str) -> Option<FilePatch> {
    let mut header = String::new();
    let mut hunks: Vec<(HunkRange, String)> = Vec::new();
    for line in diff.split_inclusive('\n') {
        if let Some(range) = line
            .starts_with("@@ ")
            .then(|| parse_hunk_header(line))
            .flatten()
        {
            hunks.push((range, line.to_owned()));
        } else if let Some((_, body)) = hunks.last_mut() {
            body.push_str(line);
        } else {
            header.push_str(line);
        }
    }
    (!hunks.is_empty() && header.starts_with("diff --git")).then_some(FilePatch { header, hunks })
}

/// The patch of the hunk with exactly `range`: the file header and that
/// hunk. `None` when no hunk has that header.
pub fn hunk_patch(patch: &FilePatch, range: HunkRange) -> Option<String> {
    let (_, body) = patch.hunks.iter().find(|(r, _)| *r == range)?;
    let mut text = patch.header.clone();
    text.push_str(body);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Some(text)
}

/// Applies `action` to the hunk `range` of `path` (repo-relative) in
/// `repo`.
pub fn apply_hunk(
    repo: &Path,
    path: &Path,
    range: HunkRange,
    action: HunkAction,
) -> Result<(), ScmError> {
    let rel = path_bytes(path);
    let mut diff = GitCmd::new(repo)
        .args([
            "--literal-pathspecs",
            "-c",
            "core.quotepath=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            // Whatever `diff.noprefix` says: `git apply` drops one.
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--inter-hunk-context=0",
            "--diff-algorithm=patience",
            "-U3",
        ])
        .read_only()
        .timeout(LOCAL_TIMEOUT);
    if action == HunkAction::Unstage {
        diff = diff.arg("--cached");
    }
    let out = diff.args(["--", &rel]).run();
    if !out.success() {
        return git_run_result(out);
    }
    if out.stdout.is_empty() && !is_tracked(repo, &rel) {
        return whole_file(repo, path, action);
    }
    // A character per byte: the file may not be UTF-8, and what goes into
    // the index has to be what it holds.
    let diff: String = out.stdout.iter().map(|&b| char::from(b)).collect();
    let patch = parse_file_patch(&diff).ok_or(ScmError::HunkMismatch)?;
    let text = hunk_patch(&patch, range).ok_or(ScmError::HunkMismatch)?;
    let flags: &[&str] = match action {
        HunkAction::Stage => &["--cached"],
        HunkAction::Unstage => &["--cached", "--reverse"],
        HunkAction::Discard => &["--reverse"],
    };
    let apply = GitCmd::new(repo)
        .arg("apply")
        .args(flags)
        .args(["--whitespace=nowarn", "-"])
        .stdin(text.chars().map(|c| c as u8).collect())
        .timeout(LOCAL_TIMEOUT);
    match run_cmd(&apply) {
        // git refused the patch: the file changed since the view's diff.
        Err(ScmError::Git { stderr, .. }) if !stderr.contains("index.lock") => {
            log::debug!("hunk patch refused: {stderr}");
            Err(ScmError::HunkMismatch)
        }
        other => other,
    }
}

fn is_tracked(repo: &Path, rel: &str) -> bool {
    GitCmd::new(repo)
        .args(["--literal-pathspecs", "ls-files", "--error-unmatch", "--"])
        .arg(rel)
        .read_only()
        .timeout(LOCAL_TIMEOUT)
        .run()
        .success()
}

/// An untracked file is one hunk: staging it adds the file, discarding it
/// deletes the file.
fn whole_file(repo: &Path, path: &Path, action: HunkAction) -> Result<(), ScmError> {
    let rel = path_bytes(path);
    match action {
        HunkAction::Stage => run_cmd(
            &GitCmd::new(repo)
                .args(["--literal-pathspecs", "add", "--"])
                .arg(&rel)
                .timeout(LOCAL_TIMEOUT),
        ),
        HunkAction::Discard => std::fs::remove_file(repo.join(path)).map_err(|err| ScmError::Git {
            code: -1,
            stderr: format!("cannot delete {rel}: {err}"),
        }),
        HunkAction::Unstage => Err(ScmError::HunkMismatch),
    }
}

fn git_run_result(out: super::exec::GitOutput) -> Result<(), ScmError> {
    super::ops::result_of(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scm::testutil::TempRepo;

    const DIFF: &str = concat!(
        "diff --git a/f.txt b/f.txt\n",
        "index 1111111..2222222 100644\n",
        "--- a/f.txt\n",
        "+++ b/f.txt\n",
        "@@ -1,4 +1,4 @@\n",
        "-one\n",
        "+ONE\n",
        " two\n",
        " three\n",
        " four\n",
        "@@ -10 +10,2 @@ fn x()\n",
        " ten\n",
        "+eleven\n",
        "\\ No newline at end of file\n",
    );

    #[test]
    fn headers_parse_with_and_without_lengths() {
        assert_eq!(
            parse_hunk_header("@@ -1,4 +1,4 @@"),
            Some(HunkRange {
                old_start: 1,
                old_len: 4,
                new_start: 1,
                new_len: 4
            })
        );
        assert_eq!(
            parse_hunk_header("@@ -10 +10,2 @@ fn x()"),
            Some(HunkRange {
                old_start: 10,
                old_len: 1,
                new_start: 10,
                new_len: 2
            })
        );
        assert_eq!(
            parse_hunk_header("@@ -0,0 +1 @@"),
            Some(HunkRange {
                old_start: 0,
                old_len: 0,
                new_start: 1,
                new_len: 1
            })
        );
        assert_eq!(parse_hunk_header("@@ nonsense @@"), None);
    }

    #[test]
    fn a_hunk_is_cut_out_with_the_file_header() {
        let patch = parse_file_patch(DIFF).expect("patch");
        assert_eq!(patch.hunks.len(), 2);
        let second = HunkRange {
            old_start: 10,
            old_len: 1,
            new_start: 10,
            new_len: 2,
        };
        let text = hunk_patch(&patch, second).expect("hunk");
        assert!(text.starts_with("diff --git a/f.txt b/f.txt\n"));
        assert!(text.contains("+++ b/f.txt\n@@ -10 +10,2 @@ fn x()\n ten\n+eleven\n"));
        assert!(text.ends_with("\\ No newline at end of file\n"));
        assert!(!text.contains("ONE"));
        let missing = HunkRange {
            old_start: 2,
            ..second
        };
        assert_eq!(hunk_patch(&patch, missing), None);
        assert_eq!(parse_file_patch(""), None);
        assert_eq!(parse_file_patch("Binary files a/x and b/x differ\n"), None);
    }

    /// 20 lines, then two changes far apart: two hunks.
    fn two_hunk_repo(name: &str) -> Option<TempRepo> {
        let repo = TempRepo::new(name)?;
        let base: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        repo.write("f.txt", &base);
        repo.commit_all("base");
        let changed = base
            .replace("line 2\n", "line 2 changed\n")
            .replace("line 18\n", "line 18 changed\n");
        repo.write("f.txt", &changed);
        Some(repo)
    }

    /// The view's hunks of `f.txt` in `mode` (the same as the diff view).
    fn view_hunks(repo: &TempRepo, mode: crate::files::diff::DiffMode) -> Vec<HunkRange> {
        let model = crate::files::diff::load(&crate::files::diff::DiffJob::of(
            repo.path(),
            "f.txt",
            None,
            mode,
        ))
        .diff
        .expect("diff");
        model
            .hunks
            .iter()
            .map(|h| HunkRange {
                old_start: h.old_start,
                old_len: h.old_len,
                new_start: h.new_start,
                new_len: h.new_len,
            })
            .collect()
    }

    #[test]
    fn staging_the_second_hunk_stages_only_it() {
        use crate::files::diff::DiffMode;
        let Some(repo) = two_hunk_repo("patch-stage") else {
            return;
        };
        let hunks = view_hunks(&repo, DiffMode::Unstaged);
        assert_eq!(hunks.len(), 2);
        apply_hunk(repo.path(), Path::new("f.txt"), hunks[1], HunkAction::Stage).expect("stage");
        let cached = repo.git(&["diff", "--cached"]);
        assert!(cached.contains("+line 18 changed"), "{cached}");
        assert!(!cached.contains("line 2 changed"), "{cached}");

        // And back out of the index from the Staged view.
        let staged = view_hunks(&repo, DiffMode::Staged);
        assert_eq!(staged.len(), 1);
        apply_hunk(
            repo.path(),
            Path::new("f.txt"),
            staged[0],
            HunkAction::Unstage,
        )
        .expect("unstage");
        assert!(repo.staged().is_empty());
    }

    #[test]
    fn a_hunk_keeps_the_bytes_of_a_file_that_is_not_utf8() {
        let Some(repo) = TempRepo::new("patch-latin1") else {
            return;
        };
        // The user's own diff settings do not get in the way.
        repo.git(&["config", "diff.noprefix", "true"]);
        let file = repo.path().join("f.txt");
        std::fs::write(&file, b"one\ntwo\n").expect("write");
        repo.commit_all("base");
        std::fs::write(&file, b"one\ncaf\xe9\ntwo\n").expect("write");
        let hunk = HunkRange {
            old_start: 1,
            old_len: 2,
            new_start: 1,
            new_len: 3,
        };
        apply_hunk(repo.path(), Path::new("f.txt"), hunk, HunkAction::Stage).expect("stage");
        // Nothing is left to stage: the index holds the same bytes.
        assert_eq!(repo.git(&["diff", "--name-only"]), "");
        assert_eq!(repo.staged(), ["f.txt"]);
    }

    #[test]
    fn discarding_a_hunk_reverts_only_it() {
        use crate::files::diff::DiffMode;
        let Some(repo) = two_hunk_repo("patch-discard") else {
            return;
        };
        let hunks = view_hunks(&repo, DiffMode::Unstaged);
        apply_hunk(
            repo.path(),
            Path::new("f.txt"),
            hunks[0],
            HunkAction::Discard,
        )
        .expect("discard");
        let text = std::fs::read_to_string(repo.path().join("f.txt")).expect("read");
        assert!(text.contains("line 2\n") && text.contains("line 18 changed\n"));
    }

    #[test]
    fn a_stale_hunk_is_a_mismatch() {
        let Some(repo) = two_hunk_repo("patch-stale") else {
            return;
        };
        let stale = HunkRange {
            old_start: 5,
            old_len: 7,
            new_start: 5,
            new_len: 7,
        };
        let err = apply_hunk(repo.path(), Path::new("f.txt"), stale, HunkAction::Stage)
            .expect_err("mismatch");
        assert_eq!(err, ScmError::HunkMismatch);
        assert!(repo.staged().is_empty());
    }

    #[test]
    fn an_untracked_file_is_one_hunk() {
        let Some(repo) = TempRepo::new("patch-untracked") else {
            return;
        };
        repo.write("new.txt", "a\nb\n");
        let whole = HunkRange {
            old_start: 0,
            old_len: 0,
            new_start: 1,
            new_len: 2,
        };
        apply_hunk(repo.path(), Path::new("new.txt"), whole, HunkAction::Stage).expect("stage");
        assert_eq!(repo.staged(), ["new.txt"]);
        repo.write("other.txt", "x\n");
        apply_hunk(
            repo.path(),
            Path::new("other.txt"),
            whole,
            HunkAction::Discard,
        )
        .expect("discard");
        assert!(!repo.path().join("other.txt").exists());
    }

    /// Applies the hunks of one diff in the order `order`, without looking at
    /// it again, and checks that nothing is left.
    fn in_a_row(action: HunkAction, order: [usize; 3]) {
        let Some(repo) = TempRepo::new("patch-row") else {
            return;
        };
        let line = |i: usize| format!("line {i}\n");
        let old: String = (1..=60).map(line).collect();
        let new = old
            .replace(&line(5), "one\ntwo\nthree\n")
            .replace(&(line(30) + &line(31)), "")
            .replace(&line(50), "other\n");
        repo.write("f.txt", &old);
        repo.commit_all("base");
        repo.write("f.txt", &new);
        let cached: &[&str] = match action {
            HunkAction::Unstage => {
                repo.git(&["add", "-A"]);
                &["--cached"]
            }
            _ => &[],
        };
        let diff = || {
            let mut args = vec!["diff", "-U3", "--diff-algorithm=patience"];
            args.extend(cached);
            repo.git(&args)
        };
        let patch = parse_file_patch(&diff()).expect("a patch");
        assert_eq!(patch.hunks.len(), 3);
        let mut done = Vec::new();
        for k in order {
            let range = patch.hunks[k].0;
            let now = range.after(done.iter().copied());
            apply_hunk(repo.path(), Path::new("f.txt"), now, action)
                .unwrap_or_else(|err| panic!("{action:?} {order:?} {k}: {err:?}"));
            done.push((range, action));
        }
        assert_eq!(diff(), "");
    }

    #[test]
    fn hunks_in_a_row_follow_their_lines() {
        for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
            in_a_row(HunkAction::Stage, order);
            in_a_row(HunkAction::Unstage, order);
            in_a_row(HunkAction::Discard, order);
        }
    }
}
