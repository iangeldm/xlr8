//! `xlr8 --bench scm` (SPEC 43): how long each Source Control action takes
//! to show, how long git takes to confirm it, and the processes it runs. The
//! driver is `app::bench_scm`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

pub const FILES: usize = 2_000;
pub const CHANGED: usize = 200;
const COMMITS: usize = 500;
const FILES_PER_FOLDER: usize = 50;
/// Hunks of [`HUNKS_FILE`], and the lines between two of them.
const HUNKS: usize = 45;
const HUNK_GAP: usize = 20;

/// Changed in the working tree, like the first [`CHANGED`] files.
pub const HUNKS_FILE: &str = "hunks.rs";
/// What each commit of the bench changes.
pub const COMMIT_FILE: &str = "commit.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    StageFile,
    UnstageFile,
    StageAll,
    UnstageAll,
    StageHunk,
    UnstageHunk,
    DiscardHunk,
    DiscardFile,
    Commit,
    Amend,
    Refresh,
    GraphPage,
    Push,
    Pull,
    Sync,
}

/// Enough for a 95th percentile.
const LOCAL: usize = 20;
/// Published without a limit.
const NETWORK: usize = 5;

/// Actions that undo or need the one before go in the same group.
const GROUPS: [(&[Action], usize); 8] = [
    (&[Action::StageFile, Action::UnstageFile], LOCAL),
    (&[Action::StageAll, Action::UnstageAll], LOCAL),
    (&[Action::StageHunk, Action::UnstageHunk], LOCAL),
    (&[Action::DiscardHunk], LOCAL),
    (&[Action::DiscardFile], LOCAL),
    (&[Action::Commit, Action::Amend], LOCAL),
    (&[Action::Refresh, Action::GraphPage], LOCAL),
    (&[Action::Push, Action::Pull, Action::Sync], NETWORK),
];

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::StageFile => "stage_file",
            Self::UnstageFile => "unstage_file",
            Self::StageAll => "stage_200",
            Self::UnstageAll => "unstage_200",
            Self::StageHunk => "stage_hunk",
            Self::UnstageHunk => "unstage_hunk",
            Self::DiscardHunk => "discard_hunk",
            Self::DiscardFile => "discard_file",
            Self::Commit => "commit",
            Self::Amend => "amend",
            Self::Refresh => "refresh",
            Self::GraphPage => "graph_page",
            Self::Push => "push",
            Self::Pull => "pull",
            Self::Sync => "sync",
        }
    }

    pub fn network(self) -> bool {
        matches!(self, Self::Push | Self::Pull | Self::Sync)
    }

    /// Whether the user sees something change before git answers. The
    /// others only read.
    pub fn shows(self) -> bool {
        !matches!(self, Self::Refresh | Self::GraphPage)
    }

    /// Every run of the bench, in order. `wanted` names groups by any of
    /// their actions; empty is all. `most`: no more repeats than those.
    pub fn plan(wanted: &str, most: usize) -> Vec<Self> {
        let mut plan = Vec::new();
        for (actions, repeats) in GROUPS {
            let named = |a: &Self| wanted.split(',').any(|name| name == a.name());
            if wanted.is_empty() || actions.iter().any(named) {
                for _ in 0..repeats.min(most) {
                    plan.extend_from_slice(actions);
                }
            }
        }
        plan
    }
}

/// One run of an action.
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub visible_ms: Option<f64>,
    pub settled_ms: Option<f64>,
    /// What Git Output recorded.
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ActionReport {
    /// From the action to the `present()` that shows it. Missing in the
    /// actions that only read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible_p50_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible_p95_ms: Option<f64>,
    /// To the `present()` with what git answered.
    pub settled_p50_ms: f64,
    pub settled_p95_ms: f64,
    /// The most that one run needed.
    pub git_processes: usize,
    pub runs: usize,
    /// Runs that git refused or that never ended.
    pub failed: usize,
    /// Those of the last run, to see what they are.
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ScmBenchReport {
    pub files: usize,
    pub changed: usize,
    pub commits: usize,
    pub actions: BTreeMap<&'static str, ActionReport>,
}

/// The smallest value with `pct` % of them at or below it.
fn percentile(values: &mut [f64], pct: usize) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let rank = (values.len() * pct).div_ceil(100).max(1);
    values.get(rank - 1).copied()
}

pub fn report(runs: &[(Action, Run)]) -> ScmBenchReport {
    let mut actions = BTreeMap::new();
    for (action, _) in runs {
        let mine = || runs.iter().filter(|(a, _)| a == action).map(|(_, r)| r);
        let mut visible: Vec<f64> = mine().filter_map(|r| r.visible_ms).collect();
        let mut settled: Vec<f64> = mine().filter_map(|r| r.settled_ms).collect();
        actions
            .entry(action.name())
            .or_insert_with(|| ActionReport {
                visible_p50_ms: percentile(&mut visible, 50),
                visible_p95_ms: percentile(&mut visible, 95),
                settled_p50_ms: percentile(&mut settled, 50).unwrap_or_default(),
                settled_p95_ms: percentile(&mut settled, 95).unwrap_or_default(),
                git_processes: mine().map(|r| r.commands.len()).max().unwrap_or(0),
                runs: mine().count(),
                failed: mine().filter(|r| r.settled_ms.is_none()).count(),
                commands: mine()
                    .next_back()
                    .map(|r| r.commands.clone())
                    .unwrap_or_default(),
            });
    }
    ScmBenchReport {
        files: FILES,
        changed: CHANGED,
        commits: COMMITS,
        actions,
    }
}

/// The generated repository and its remote, removed on drop.
#[derive(Debug)]
pub struct ScmBench {
    base: PathBuf,
    pub data_dir: PathBuf,
    pub root: PathBuf,
    /// Another clone, that pushes what Pull brings.
    other: PathBuf,
    edits: usize,
}

impl Drop for ScmBench {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.base) {
            log::warn!("bench: cannot remove {}: {err}", self.base.display());
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> io::Result<()> {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("git {args:?} failed: {status}")))
    }
}

/// An identity of its own, and nothing of the user's that changes the times.
fn configure(dir: &Path) -> io::Result<()> {
    for (key, value) in [
        ("user.name", "xlr8 bench"),
        ("user.email", "bench@xlr8.invalid"),
        ("commit.gpgsign", "false"),
        ("tag.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.fsmonitor", "false"),
        ("core.hooksPath", ".git/no-hooks"),
        ("gc.auto", "0"),
        ("maintenance.auto", "false"),
        ("pull.rebase", "false"),
    ] {
        git(dir, &["config", key, value])?;
    }
    Ok(())
}

/// Path of file `i`, relative to the root.
pub fn file_name(i: usize) -> String {
    format!("src/d{:02}/f{i:04}.rs", i / FILES_PER_FOLDER)
}

fn file_text(i: usize) -> String {
    (0..30).fold(String::new(), |mut text, line| {
        let _ = writeln!(text, "pub const F{i}_{line}: usize = {line};");
        text
    })
}

fn hunks_text(changed: bool) -> String {
    (0..HUNKS * HUNK_GAP).fold(String::new(), |mut text, line| {
        let edited = changed && line % HUNK_GAP == HUNK_GAP / 2;
        let value = if edited { line + 100_000 } else { line };
        let _ = writeln!(text, "pub const H{line}: usize = {value};");
        text
    })
}

/// The history as `git fast-import` reads it: much faster than a process
/// per commit.
fn history(files: usize, commits: usize) -> String {
    let mut out = String::new();
    let file = |out: &mut String, name: &str, text: &str| {
        let _ = write!(out, "M 100644 inline {name}\ndata {}\n{text}\n", text.len());
    };
    for commit in 0..commits {
        let message = format!("Commit number {commit}");
        let time = 1_700_000_000 + commit * 60;
        let _ = write!(
            out,
            "commit refs/heads/main\ncommitter xlr8 bench <bench@xlr8.invalid> {time} +0000\n\
             data {}\n{message}\n",
            message.len()
        );
        if commit == 0 {
            for i in 0..files {
                file(&mut out, &file_name(i), &file_text(i));
            }
            file(&mut out, HUNKS_FILE, &hunks_text(false));
        }
        file(&mut out, COMMIT_FILE, &format!("{commit}\n"));
    }
    out
}

pub fn prepare() -> io::Result<ScmBench> {
    prepare_sized(FILES, CHANGED, COMMITS)
}

fn prepare_sized(files: usize, changed: usize, commits: usize) -> io::Result<ScmBench> {
    let base = std::env::temp_dir().join(format!("xlr8-bench-scm-{}", std::process::id()));
    if base.exists() {
        std::fs::remove_dir_all(&base)?;
    }
    let data = ScmBench {
        data_dir: base.join("data"),
        root: base.join("project"),
        other: base.join("other"),
        base,
        edits: 0,
    };
    std::fs::create_dir_all(&data.data_dir)?;
    std::fs::create_dir_all(&data.root)?;
    let root = &data.root;
    git(root, &["init", "-q", "-b", "main", "--template="])?;
    configure(root)?;
    let mut import = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = import.stdin.take() {
        stdin.write_all(history(files, commits).as_bytes())?;
    }
    if !import.wait()?.success() {
        return Err(io::Error::other("git fast-import failed"));
    }
    git(root, &["reset", "-q", "--hard"])?;
    git(
        &data.base,
        &["clone", "-q", "--bare", "project", "remote.git"],
    )?;
    git(root, &["remote", "add", "origin", "../remote.git"])?;
    git(root, &["fetch", "-q"])?;
    git(root, &["branch", "-q", "--set-upstream-to=origin/main"])?;
    git(&data.base, &["clone", "-q", "remote.git", "other"])?;
    configure(&data.other)?;
    for i in 0..changed - 1 {
        data.change_file(i)?;
    }
    data.change_hunks()?;
    Ok(data)
}

impl ScmBench {
    /// Leaves file `i` changed, after a discard.
    pub fn change_file(&self, i: usize) -> io::Result<()> {
        let text = file_text(i) + "// Edited\n";
        std::fs::write(self.root.join(file_name(i)), text)
    }

    pub fn change_hunks(&self) -> io::Result<()> {
        std::fs::write(self.root.join(HUNKS_FILE), hunks_text(true))
    }

    /// Something staged for the next commit.
    pub fn stage_for_commit(&mut self) -> io::Result<()> {
        self.edits += 1;
        std::fs::write(
            self.root.join(COMMIT_FILE),
            format!("edit {}\n", self.edits),
        )?;
        git(&self.root, &["add", COMMIT_FILE])
    }

    /// A commit that is only here, to push.
    pub fn commit_here(&self) -> io::Result<()> {
        git(
            &self.root,
            &["commit", "-q", "--allow-empty", "-m", "Local commit"],
        )
    }

    /// A commit that is only in the remote, to pull.
    pub fn commit_there(&self) -> io::Result<()> {
        git(&self.other, &["pull", "-q"])?;
        git(
            &self.other,
            &["commit", "-q", "--allow-empty", "-m", "Remote commit"],
        )?;
        git(&self.other, &["push", "-q"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_repeats_each_group_and_can_be_cut() {
        let plan = Action::plan("", usize::MAX);
        for (actions, repeats) in GROUPS {
            for action in actions {
                assert_eq!(plan.iter().filter(|a| *a == action).count(), repeats);
            }
        }
        // Unstaging needs the file staged before.
        let one = Action::plan("unstage_file", 3);
        assert_eq!(one[..2], [Action::StageFile, Action::UnstageFile]);
        assert_eq!(one.len(), 2 * 3);
    }

    #[test]
    fn a_report_has_the_percentiles_and_counts_the_failures() {
        let run = |ms: f64, commands: usize| Run {
            visible_ms: Some(ms / 2.0),
            settled_ms: Some(ms),
            commands: vec!["git status".to_owned(); commands],
        };
        let mut runs: Vec<_> = (1..=20)
            .map(|i| (Action::StageFile, run(f64::from(i), 3)))
            .collect();
        runs[4].1 = run(5.0, 6);
        runs.push((Action::Refresh, Run::default()));
        let report = report(&runs);
        let stage = &report.actions["stage_file"];
        assert_eq!((stage.settled_p50_ms, stage.settled_p95_ms), (10.0, 19.0));
        assert_eq!(stage.visible_p95_ms, Some(9.5));
        assert_eq!((stage.git_processes, stage.runs, stage.failed), (6, 20, 0));
        assert_eq!(stage.commands.len(), 3);
        assert_eq!(report.actions["refresh"].failed, 1);
    }

    #[test]
    fn the_repository_has_the_files_changes_and_commits_asked_for() {
        if git(&std::env::temp_dir(), &["--version"]).is_err() {
            return;
        }
        let data = prepare_sized(60, 10, 5).expect("repository");
        let out = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&data.root)
                .output()
                .expect("git");
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        assert_eq!(out(&["status", "--porcelain"]).lines().count(), 10);
        assert_eq!(out(&["rev-list", "--count", "HEAD"]).trim(), "5");
        assert_eq!(out(&["ls-files"]).lines().count(), 60 + 2);
        let hunks = out(&["diff", "--", HUNKS_FILE]);
        let count = hunks.lines().filter(|l| l.starts_with("@@")).count();
        assert_eq!(count, HUNKS);
        data.commit_there().expect("remote commit");
        let base = data.base.clone();
        drop(data);
        assert!(!base.exists());
    }
}
