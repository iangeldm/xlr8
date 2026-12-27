//! The changes the window shows before git confirms them (SPEC 43): the last
//! answer of git with the operations on their way applied on top.
//!
//! Applying one is pure, and doing it on a list that already has it changes
//! nothing: a read may have seen the operation or not. The answer of git
//! always wins once it was asked for after the operation ended.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use super::ops::{ScmOp, path_bytes};
use crate::git::{ChangeKind, FileChange, RepoChanges};

/// An operation whose effect on the list is known beforehand. Paths are
/// relative to the repository, with `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptimisticOp {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard(Vec<String>),
    DiscardAll,
    Commit { stage_all: bool },
}

impl OptimisticOp {
    pub fn of(op: &ScmOp) -> Option<Self> {
        let texts = |paths: &[PathBuf]| paths.iter().map(|p| path_bytes(p)).collect();
        Some(match op {
            ScmOp::Stage(paths) => Self::Stage(texts(paths)),
            ScmOp::Unstage(paths) => Self::Unstage(texts(paths)),
            ScmOp::StageAll => Self::StageAll,
            ScmOp::UnstageAll => Self::UnstageAll,
            ScmOp::Discard(paths) => Self::Discard(texts(paths)),
            ScmOp::DiscardAll => Self::DiscardAll,
            ScmOp::Commit { stage_all, .. } => Self::Commit {
                stage_all: *stage_all,
            },
            _ => return None,
        })
    }

    /// Leaves `files` as `git status` would list them after it.
    pub fn apply(&self, files: &mut Vec<FileChange>) {
        match self {
            Self::Stage(paths) => stage(files, |path| within(paths, path)),
            Self::StageAll => stage(files, |_| true),
            Self::Unstage(paths) => unstage(files, |path| within(paths, path)),
            Self::UnstageAll => unstage(files, |_| true),
            Self::Discard(paths) => discard(files, |path| paths.iter().any(|p| p == path)),
            Self::DiscardAll => discard(files, |_| true),
            Self::Commit { stage_all } => {
                if *stage_all {
                    stage(files, |_| true);
                }
                commit(files);
            }
        }
        files.sort_by(as_git_lists);
    }
}

/// `path` is one of `paths` or is in one of them.
fn within(paths: &[String], path: &str) -> bool {
    paths.iter().any(|p| {
        let rest = path.strip_prefix(p.trim_end_matches('/'));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Tracked files first, each group by the bytes of its paths.
fn as_git_lists(a: &FileChange, b: &FileChange) -> Ordering {
    let group = |f: &FileChange| match f.unstaged {
        Some(ChangeKind::Untracked) => 2,
        Some(ChangeKind::Conflict) => 1,
        _ => 0,
    };
    group(a).cmp(&group(b)).then_with(|| a.path.cmp(&b.path))
}

type Stat = Option<(u32, u32)>;

/// The lines of a file that has both changes in one: added up until git
/// counts them. `None`: one of them is binary.
fn sum(a: Stat, b: Stat) -> Stat {
    let ((a, d), (more_a, more_d)) = (a?, b?);
    Some((a.saturating_add(more_a), d.saturating_add(more_d)))
}

/// Both changes of `file` in one side.
fn joined(file: &FileChange) -> Stat {
    match (file.staged, file.unstaged) {
        (Some(_), Some(_)) => sum(file.staged_stat, file.unstaged_stat),
        (Some(_), None) => file.staged_stat,
        _ => file.unstaged_stat,
    }
}

fn row(path: String, staged: Option<ChangeKind>, unstaged: Option<ChangeKind>) -> FileChange {
    FileChange {
        path,
        old_path: None,
        staged,
        unstaged,
        staged_stat: staged.and(Some((0, 0))),
        unstaged_stat: unstaged.and(Some((0, 0))),
    }
}

fn stage(files: &mut Vec<FileChange>, wanted: impl Fn(&str) -> bool) {
    use ChangeKind::{Added, Conflict, Deleted, Modified, Renamed, Untracked};
    let mut next: Vec<FileChange> = Vec::with_capacity(files.len());
    for mut file in files.drain(..) {
        let work = match file.unstaged {
            Some(work) if work != Conflict && wanted(&file.path) => work,
            _ => {
                next.push(file);
                continue;
            }
        };
        let kind = match (file.staged, work) {
            // Neither `HEAD` nor the index have it now.
            (Some(Added), Deleted) => continue,
            (Some(Renamed), Deleted) => {
                let old = file.old_path.take();
                next.extend(old.map(|old| row(old, Some(Deleted), None)));
                continue;
            }
            (_, Deleted) => Deleted,
            (Some(staged), _) => staged,
            (None, Untracked | Added) => Added,
            (None, work) => work,
        };
        file.staged_stat = joined(&file);
        file.staged = Some(kind);
        (file.unstaged, file.unstaged_stat) = (None, None);
        // A nested repository is listed as a folder.
        file.path.truncate(file.path.trim_end_matches('/').len());
        next.push(file);
    }
    *files = next;
    // Taken out of the index and put back: it is the change between both.
    join(files, |deleted, again| {
        (deleted.staged == Some(Deleted) && again.staged == Some(Added)).then(|| FileChange {
            staged: Some(Modified),
            staged_stat: sum(deleted.staged_stat, again.staged_stat),
            ..again.clone()
        })
    });
}

fn unstage(files: &mut Vec<FileChange>, wanted: impl Fn(&str) -> bool) {
    use ChangeKind::{Added, Deleted, Modified, Renamed, Untracked};
    let mut next: Vec<FileChange> = Vec::with_capacity(files.len());
    for mut file in files.drain(..) {
        let staged = match file.staged {
            Some(staged) if wanted(&file.path) => staged,
            _ => {
                next.push(file);
                continue;
            }
        };
        let old = file.old_path.take();
        if staged == Renamed
            && let Some(old) = old
        {
            // Only the new name was asked for: the old one stays deleted.
            let (index, work) = if wanted(&old) {
                (None, Some(Deleted))
            } else {
                (Some(Deleted), None)
            };
            next.push(row(old, index, work));
        }
        let kind = match (staged, file.unstaged) {
            (Added | Renamed, Some(Deleted)) => continue,
            (Added | Renamed, _) => Untracked,
            (Deleted, _) | (_, Some(Deleted)) => Deleted,
            _ => Modified,
        };
        file.unstaged_stat = joined(&file);
        file.unstaged = Some(kind);
        (file.staged, file.staged_stat) = (None, None);
        next.push(file);
    }
    *files = next;
    // Back in the index, with the file still there.
    join(files, |deleted, there| {
        let back = deleted.staged.is_none() && deleted.unstaged == Some(Deleted);
        (back && there.unstaged == Some(Untracked)).then(|| FileChange {
            unstaged: Some(Modified),
            unstaged_stat: sum(deleted.unstaged_stat, there.unstaged_stat),
            ..there.clone()
        })
    });
}

/// Puts `one(a, b)` in the place of the two rows of a same path, in either
/// order, that `one` takes.
fn join(files: &mut Vec<FileChange>, one: impl Fn(&FileChange, &FileChange) -> Option<FileChange>) {
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.dedup_by(|b, a| {
        let joined = (a.path == b.path).then(|| one(a, b).or_else(|| one(b, a)));
        match joined.flatten() {
            Some(joined) => {
                *a = joined;
                true
            }
            None => false,
        }
    });
}

fn discard(files: &mut Vec<FileChange>, wanted: impl Fn(&str) -> bool) {
    files.retain_mut(|file| match file.unstaged {
        None | Some(ChangeKind::Conflict) => true,
        Some(_) if !wanted(file.path.trim_end_matches('/')) => true,
        // A nested repository is not deleted.
        Some(ChangeKind::Untracked) => file.path.ends_with('/'),
        Some(_) => {
            (file.unstaged, file.unstaged_stat) = (None, None);
            file.staged.is_some()
        }
    });
}

fn commit(files: &mut Vec<FileChange>) {
    files.retain_mut(|file| {
        if file.staged.is_some() {
            (file.staged, file.staged_stat, file.old_path) = (None, None, None);
        }
        file.unstaged.is_some()
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingOp {
    id: u64,
    op: OptimisticOp,
    /// The generation of the read that followed its success.
    settles_at: Option<u64>,
}

/// The changes of a repository with what git has not confirmed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Optimistic {
    /// The last answer of git.
    confirmed: RepoChanges,
    /// Oldest first.
    pending: Vec<PendingOp>,
}

impl Optimistic {
    pub fn new(confirmed: RepoChanges) -> Self {
        Self {
            confirmed,
            pending: Vec::new(),
        }
    }

    pub fn repo_root(&self) -> &Path {
        &self.confirmed.repo_root
    }

    /// What to show.
    pub fn shown(&self) -> RepoChanges {
        let mut shown = self.confirmed.clone();
        for pending in &self.pending {
            pending.op.apply(&mut shown.files);
        }
        shown
    }

    /// Operation `id` was sent.
    pub fn push(&mut self, id: u64, op: OptimisticOp) {
        self.pending.push(PendingOp {
            id,
            op,
            settles_at: None,
        });
    }

    /// Operation `id` ended well, and the read `generation` was asked for
    /// after it.
    pub fn succeeded(&mut self, id: u64, generation: u64) {
        if let Some(pending) = self.pending.iter_mut().find(|p| p.id == id) {
            pending.settles_at = Some(generation);
        }
    }

    /// Operation `id` failed or did not run. Whether it was here.
    pub fn failed(&mut self, id: u64) -> bool {
        let before = self.pending.len();
        self.pending.retain(|p| p.id != id);
        self.pending.len() != before
    }

    #[cfg(test)]
    pub fn is_settled(&self) -> bool {
        self.pending.is_empty()
    }

    /// The answer of git to the read `generation`. One asked for before an
    /// operation ended does not settle it.
    pub fn confirm(&mut self, confirmed: RepoChanges, generation: u64) {
        self.confirmed = confirmed;
        let settled = |p: &PendingOp| p.settles_at.is_some_and(|at| at <= generation);
        self.pending.retain(|p| !settled(p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::parse_status_z;
    use crate::scm::ops;
    use crate::scm::testutil::TempRepo;

    fn status(repo: &TempRepo, renames: bool) -> Vec<FileChange> {
        let renames = if renames { "--renames" } else { "--no-renames" };
        let args = [
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            renames,
        ];
        parse_status_z(repo.git(&args).as_bytes())
    }

    type Row = (String, Option<ChangeKind>, Option<ChangeKind>);

    /// The rows without line counts, and with each rename as the two changes
    /// it is made of.
    fn plain(files: &[FileChange]) -> Vec<Row> {
        let mut files = files.to_vec();
        for i in 0..files.len() {
            if files[i].staged == Some(ChangeKind::Renamed) {
                files[i].staged = Some(ChangeKind::Added);
                let old = files[i].old_path.take().expect("its old path");
                files.push(row(old, Some(ChangeKind::Deleted), None));
            }
        }
        files.sort_by(as_git_lists);
        files
            .into_iter()
            .map(|f| (f.path, f.staged, f.unstaged))
            .collect()
    }

    fn text(name: &str) -> String {
        (0..20).map(|i| format!("{name} {i}\n")).collect()
    }

    /// A file in every state that git tells apart.
    fn every_state(name: &str) -> Option<TempRepo> {
        let repo = TempRepo::new(name)?;
        let tracked = [
            "clean", "m", "sm", "smm", "smd", "d", "sd", "sd-back", "r-old", "rm-old", "rd-old",
        ];
        for name in tracked {
            repo.write(&format!("{name}.txt"), &text(name));
        }
        repo.commit_all("base");
        let change = |name: &str, more: &str| {
            repo.write(&format!("{name}.txt"), &(text(name) + more));
        };
        for name in ["sm", "smm", "smd"] {
            change(name, "staged\n");
        }
        for name in ["a", "am", "ad"] {
            change(name, "");
        }
        repo.remove("sd.txt");
        for name in ["r", "rm", "rd"] {
            repo.git(&["mv", &format!("{name}-old.txt"), &format!("{name}-new.txt")]);
        }
        repo.git(&["add", "-A"]);
        repo.git(&["rm", "-q", "--cached", "sd-back.txt"]);
        for name in ["m", "smm", "am", "sd-back"] {
            change(name, "staged\nand more\n");
        }
        repo.write("rm-new.txt", &(text("rm-old") + "more\n"));
        for name in ["smd", "ad", "d", "rd-new"] {
            repo.remove(&format!("{name}.txt"));
        }
        change("dir/new", "");
        change("zz", "");
        Some(repo)
    }

    /// Runs `op` for real and on `shown`, and compares them.
    fn compare(repo: &TempRepo, shown: &mut Vec<FileChange>, op: &ScmOp) {
        let optimistic = OptimisticOp::of(op).expect("optimistic");
        optimistic.apply(shown);
        let once = shown.clone();
        optimistic.apply(shown);
        assert_eq!(*shown, once, "{op:?} twice");
        ops::run(repo.path(), op).unwrap_or_else(|err| panic!("{op:?}: {err:?}"));
        assert_eq!(plain(shown), plain(&status(repo, false)), "{op:?}");
        // On the answer that already has it.
        let mut answer = status(repo, true);
        let rows = plain(&answer);
        optimistic.apply(&mut answer);
        assert_eq!(plain(&answer), rows, "{op:?} on its own result");
    }

    fn some_paths(files: &[FileChange], every: usize, from: usize) -> Vec<PathBuf> {
        let paths = files.iter().skip(from).step_by(every);
        paths.map(|f| PathBuf::from(&f.path)).collect()
    }

    fn commit_op(stage_all: bool) -> ScmOp {
        ScmOp::Commit {
            message: "done".to_owned(),
            amend: false,
            stage_all,
        }
    }

    #[test]
    fn each_operation_leaves_what_git_leaves() {
        let Some(repo) = every_state("optimistic-each") else {
            return;
        };
        let start = status(&repo, true);
        assert_eq!(start.len(), 16, "{start:#?}");
        let untracked = |f: &FileChange| f.unstaged == Some(ChangeKind::Untracked);
        assert_eq!(start.iter().filter(|f| untracked(f)).count(), 3);
        let ops = [
            ScmOp::Stage(some_paths(&start, 1, 0)),
            ScmOp::Stage(some_paths(&start, 2, 0)),
            ScmOp::Stage(some_paths(&start, 2, 1)),
            ScmOp::Stage(vec![PathBuf::from("dir")]),
            ScmOp::StageAll,
            ScmOp::Unstage(some_paths(&start, 2, 0)),
            ScmOp::Unstage(some_paths(&start, 2, 1)),
            ScmOp::UnstageAll,
            ScmOp::Discard(some_paths(&start, 2, 0)),
            ScmOp::Discard(some_paths(&start, 2, 1)),
            ScmOp::DiscardAll,
            commit_op(false),
            commit_op(true),
        ];
        for op in ops {
            // Only a staged path can be unstaged.
            let op = match op {
                ScmOp::Unstage(paths) => {
                    let staged = |p: &PathBuf| {
                        let of = |f: &&FileChange| Path::new(&f.path) == p && f.staged.is_some();
                        start.iter().any(|f| of(&f))
                    };
                    ScmOp::Unstage(paths.into_iter().filter(staged).collect())
                }
                // A deletion that is staged is no longer a path to add.
                ScmOp::Stage(paths) => {
                    let changed = |p: &PathBuf| {
                        let of = |f: &&FileChange| Path::new(&f.path) == p && f.unstaged.is_some();
                        p == Path::new("dir") || start.iter().any(|f| of(&f))
                    };
                    ScmOp::Stage(paths.into_iter().filter(changed).collect())
                }
                op => op,
            };
            compare(&repo.copy(), &mut start.clone(), &op);
        }
    }

    #[test]
    fn operations_in_a_row_leave_what_git_leaves() {
        let Some(repo) = every_state("optimistic-row") else {
            return;
        };
        let mut shown = status(&repo, true);
        let file = |name: &str| vec![PathBuf::from(name)];
        for op in [
            ScmOp::Unstage(file("r-new.txt")),
            ScmOp::Stage(file("r-new.txt")),
            ScmOp::Unstage(file("sm.txt")),
            ScmOp::Stage(file("m.txt")),
            ScmOp::Discard(file("smm.txt")),
            ScmOp::Stage(file("sd-back.txt")),
            ScmOp::UnstageAll,
            ScmOp::Stage(vec![PathBuf::from("a.txt"), PathBuf::from("dir")]),
            commit_op(false),
            ScmOp::StageAll,
            ScmOp::Unstage(file("am.txt")),
            commit_op(true),
        ] {
            compare(&repo, &mut shown, &op);
        }
        assert!(shown.is_empty(), "{shown:?}");
    }

    #[test]
    fn conflicts_and_nested_repositories_stay() {
        let Some(repo) = TempRepo::new("optimistic-conflict") else {
            return;
        };
        for name in ["a", "c", "z"] {
            repo.write(&format!("{name}.txt"), "base\n");
        }
        repo.commit_all("base");
        repo.git(&["switch", "-q", "-c", "other"]);
        repo.write("c.txt", "theirs\n");
        repo.commit_all("theirs");
        repo.git(&["switch", "-q", "main"]);
        repo.write("c.txt", "ours\n");
        repo.commit_all("ours");
        let merge = ScmOp::Merge {
            branch: "other".to_owned(),
        };
        assert!(ops::run(repo.path(), &merge).is_err());
        repo.write("a.txt", "changed\n");
        repo.write("z.txt", "changed\n");
        repo.git(&["init", "-q", "inner"]);
        let mut shown = status(&repo, true);
        assert_eq!(shown.len(), 4, "{shown:?}");
        compare(
            &repo,
            &mut shown,
            &ScmOp::Stage(vec![PathBuf::from("a.txt")]),
        );
        compare(
            &repo,
            &mut shown,
            &ScmOp::Unstage(vec![PathBuf::from("a.txt")]),
        );
        compare(&repo, &mut shown, &ScmOp::DiscardAll);
        assert_eq!(shown.len(), 2, "{shown:?}");
    }

    fn changes(files: &[(&str, Option<ChangeKind>, Option<ChangeKind>)]) -> RepoChanges {
        let files = files.iter().map(|(path, staged, unstaged)| FileChange {
            staged_stat: staged.and(Some((2, 1))),
            unstaged_stat: unstaged.and(Some((3, 0))),
            ..row((*path).to_owned(), *staged, *unstaged)
        });
        RepoChanges {
            repo_root: PathBuf::from("/repo"),
            files: files.collect(),
        }
    }

    const MODIFIED: Option<ChangeKind> = Some(ChangeKind::Modified);

    #[test]
    fn lines_that_join_are_added_up() {
        let mut files = changes(&[("a", MODIFIED, MODIFIED)]).files;
        OptimisticOp::StageAll.apply(&mut files);
        assert_eq!(files[0].staged_stat, Some((5, 1)));
        assert_eq!(files[0].unstaged_stat, None);
        OptimisticOp::UnstageAll.apply(&mut files);
        assert_eq!(
            (files[0].staged_stat, files[0].unstaged_stat),
            (None, Some((5, 1)))
        );
        // Binary.
        files[0].unstaged_stat = None;
        OptimisticOp::StageAll.apply(&mut files);
        assert_eq!((files[0].staged, files[0].staged_stat), (MODIFIED, None));
    }

    #[test]
    fn git_has_the_last_word_once_asked_after_the_operation() {
        let before = changes(&[("a", None, MODIFIED), ("b", None, MODIFIED)]);
        let a_staged = changes(&[("a", MODIFIED, None), ("b", None, MODIFIED)]);
        let mut model = Optimistic::new(before.clone());
        assert_eq!(model.shown(), before);
        model.push(1, OptimisticOp::Stage(vec!["a".to_owned()]));
        model.push(2, OptimisticOp::Stage(vec!["b".to_owned()]));
        let both = |model: &Optimistic| model.shown().files.iter().all(|f| f.staged.is_some());
        assert!(both(&model));
        // Asked for before the first one ended: it saw nothing, or half.
        model.confirm(before.clone(), 5);
        assert!(both(&model));
        model.succeeded(1, 7);
        model.confirm(before, 6);
        assert!(both(&model));
        model.confirm(a_staged.clone(), 7);
        assert_eq!(model.pending.len(), 1);
        assert!(both(&model));
        // The second one fails: back to what git said.
        assert!(model.failed(2) && !model.failed(2));
        assert_eq!(model.shown(), a_staged);
    }
}
