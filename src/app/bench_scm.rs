//! Drives `xlr8 --bench scm` (SPEC 43) through the handlers of the Source
//! Control panel.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::App;
use super::scm_ui::ScmMenuAction;
use crate::bench_scm::{Action, COMMIT_FILE, HUNKS_FILE, Run, ScmBench, ScmBenchReport};
use crate::files::diff::DiffMode;
use crate::scm::output;
use crate::scm::patch::HunkAction;
use crate::ui::scm::{ScmRowAction, ScmSectionAction, row_id};
use crate::ui::sidebar::ToolsTab;

/// The shell starts.
const START: Duration = Duration::from_secs(4);
/// Without git running or answering for this long, nothing is left: more
/// than its debounce and its slowest read together.
const QUIET: Duration = Duration::from_millis(600);
/// An action that never ends.
const LIMIT: Duration = Duration::from_secs(20);
/// Looks again whether it is quiet.
const LOOK: Duration = Duration::from_millis(50);
/// Names of actions, with commas: only their groups run.
const ACTIONS_VAR: &str = "XLR8_BENCH_ACTIONS";
/// The most times each one runs, to try the bench before a long run.
const REPEATS_VAR: &str = "XLR8_BENCH_REPEATS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitFirstFrame,
    Setup,
    Prepare,
    /// Waiting for the preparation to end.
    Prepared,
    Measuring,
    Done,
}

/// An answer of git that the panel took in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GitAnswer {
    Status,
    RepoInfo,
    Changes,
}

pub(super) struct ScmRun {
    data: ScmBench,
    phase: Phase,
    next: Option<Instant>,
    plan: Vec<Action>,
    at: usize,
    runs: Vec<(Action, Run)>,
    started: Instant,
    current: Run,
    /// The operation ended (`Some(false)`: git refused it).
    done: Option<bool>,
    /// The answer that settles the action is in, and not shown yet.
    answered: bool,
    /// The last time git answered or a process ended.
    active: Instant,
    seq: u64,
    first_seq: u64,
    /// Hunks of the open diff before the action.
    hunks: usize,
}

impl ScmRun {
    pub(super) fn new(data: ScmBench) -> Self {
        let now = Instant::now();
        let var = |name| std::env::var(name).unwrap_or_default();
        let most = var(REPEATS_VAR).parse().unwrap_or(usize::MAX);
        Self {
            data,
            phase: Phase::WaitFirstFrame,
            next: None,
            plan: Action::plan(&var(ACTIONS_VAR), most),
            at: 0,
            runs: Vec::new(),
            started: now,
            current: Run::default(),
            done: None,
            answered: false,
            active: now,
            seq: 0,
            first_seq: 0,
            hunks: 0,
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.next
    }

    pub(super) fn finished_report(&self) -> ScmBenchReport {
        crate::bench_scm::report(&self.runs)
    }

    fn quiet(&mut self, now: Instant) -> bool {
        let seq = output::last_seq();
        if seq != self.seq {
            self.seq = seq;
            self.active = now;
        }
        now.duration_since(self.active) >= QUIET
    }
}

impl App {
    fn scm_run(&mut self) -> Option<&mut ScmRun> {
        self.bench.as_mut().and_then(|r| r.scm.as_mut())
    }

    /// The benches that do not measure git never ask it by themselves.
    pub(super) fn bench_without_git(&self) -> bool {
        self.bench.as_ref().is_some_and(|r| r.scm.is_none())
    }

    /// An operation of the panel ended.
    pub(super) fn bench_scm_done(&mut self, ok: bool) {
        let Some(run) = self.scm_run() else {
            return;
        };
        run.done = Some(ok);
        run.active = Instant::now();
        // What the watcher tells, which no bench has.
        if run.plan.get(run.at) == Some(&Action::DiscardHunk) {
            let root = run.data.root.clone();
            self.reload_open_files(&[root]);
        }
    }

    pub(super) fn bench_scm_answer(&mut self, answer: GitAnswer) {
        let Some(run) = self.scm_run() else {
            return;
        };
        run.active = Instant::now();
        if run.phase != Phase::Measuring {
            return;
        }
        let Some(action) = run.plan.get(run.at) else {
            return;
        };
        run.answered |= match action {
            // The last of them: `settled_ms` moves on with each one.
            Action::Refresh => true,
            Action::GraphPage => false,
            _ if run.done != Some(true) => false,
            action if action.network() => answer == GitAnswer::RepoInfo,
            _ => answer == GitAnswer::Changes,
        };
    }

    /// After each `present`.
    pub(super) fn bench_scm_frame(&mut self) {
        let Some(run) = self.scm_run() else {
            return;
        };
        match run.phase {
            Phase::WaitFirstFrame => {
                run.phase = Phase::Setup;
                run.next = Some(Instant::now() + START);
            }
            Phase::Measuring => {
                let Some(action) = run.plan.get(run.at).copied() else {
                    return;
                };
                let ms = run.started.elapsed().as_secs_f64() * 1000.0;
                let (answered, hunks) = (run.answered, run.hunks);
                let shown = self.scm_shows(action, hunks);
                let settled = match action {
                    Action::Refresh => answered,
                    Action::GraphPage => shown,
                    // The diff too comes from git.
                    Action::StageHunk | Action::UnstageHunk | Action::DiscardHunk => {
                        answered && self.scm_diff_hunks().is_some_and(|now| now < hunks)
                    }
                    // What shows is that it runs.
                    _ => answered && (shown || action.network()),
                };
                let Some(run) = self.scm_run() else {
                    return;
                };
                if shown && action.shows() {
                    run.current.visible_ms.get_or_insert(ms);
                }
                if settled && action == Action::Refresh {
                    run.current.settled_ms = Some(ms);
                    run.answered = false;
                } else if settled {
                    run.current.settled_ms.get_or_insert(ms);
                }
            }
            _ => {}
        }
    }

    /// Whether the window tells that `action` happened.
    fn scm_shows(&self, action: Action, hunks: usize) -> bool {
        let Some(changes) = &self.changes else {
            return false;
        };
        let target = self.bench.as_ref().and_then(|r| r.scm.as_ref());
        let target = target.map(|r| r.data.target(action)).unwrap_or_default();
        let file = changes.files.iter().find(|f| f.path == target);
        let staged = || changes.files.iter().any(|f| f.staged.is_some());
        match action {
            Action::StageFile => file.is_some_and(|f| f.staged.is_some() && f.unstaged.is_none()),
            Action::UnstageFile => file.is_some_and(|f| f.staged.is_none()),
            Action::StageAll => changes.files.iter().all(|f| f.unstaged.is_none()),
            Action::UnstageAll => !staged(),
            Action::DiscardFile => file.is_none(),
            Action::StageHunk | Action::UnstageHunk | Action::DiscardHunk => {
                self.scm_diff_hunks().is_some_and(|now| now < hunks)
            }
            Action::Commit | Action::Amend => {
                let draft = self.sidebar.scm.drafts.get(&changes.repo_root);
                !staged() && draft.is_none_or(|d| d.text().is_empty())
            }
            Action::GraphPage => {
                let graph = &self.sidebar.scm.graph;
                graph.loading.is_none() && !graph.rows.is_empty()
            }
            Action::Refresh => false,
            Action::Push | Action::Pull | Action::Sync => !self.scm_pending.is_empty(),
        }
    }

    fn scm_close_diff(&mut self) {
        if self.active_tab().is_some_and(|t| t.view.diff().is_some()) {
            self.close_viewer_now();
        }
    }

    fn scm_diff_hunks(&self) -> Option<usize> {
        let diff = self.active_tab()?.view.diff()?;
        let model = diff.model.as_ref().filter(|m| m.mode == diff.mode)?;
        Some(model.hunks.len())
    }

    /// From `about_to_wait`.
    pub(super) fn bench_scm_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(run) = self.scm_run() else {
            return;
        };
        if run.next.is_none_or(|at| now < at) {
            return;
        }
        run.next = Some(now + LOOK);
        let action = run.plan.get(run.at).copied();
        let quiet = run.quiet(now);
        match run.phase {
            Phase::Setup => {
                run.phase = Phase::Prepare;
                run.active = now;
                let root = run.data.root.clone();
                if let Some(tab) = self.active_tab_mut() {
                    tab.cwd = Some(root.clone());
                    tab.project_root = Some(root);
                }
                self.open_tools(ToolsTab::Changes);
                self.scm_refresh();
            }
            Phase::Prepare if quiet => {
                let Some(action) = action else {
                    run.phase = Phase::Done;
                    run.next = None;
                    self.finish_bench(event_loop);
                    return;
                };
                run.phase = Phase::Prepared;
                run.active = now;
                self.scm_prepare(action);
                // It took its time.
                if let Some(run) = self.scm_run() {
                    run.active = Instant::now();
                }
            }
            Phase::Prepared if quiet => {
                run.phase = Phase::Measuring;
                run.current = Run::default();
                run.done = None;
                run.answered = false;
                run.first_seq = output::last_seq();
                if let Some(action) = action {
                    let hunks = self.scm_diff_hunks().unwrap_or(0);
                    if let Some(run) = self.scm_run() {
                        run.hunks = hunks;
                        run.started = Instant::now();
                        run.active = run.started;
                    }
                    self.scm_act(action);
                }
            }
            Phase::Measuring => {
                let refused = run.done == Some(false);
                let over = now.duration_since(run.started) > LIMIT;
                if (quiet && (refused || run.current.settled_ms.is_some())) || over {
                    self.scm_record();
                }
            }
            _ => {}
        }
    }

    fn scm_record(&mut self) {
        let Some(run) = self.scm_run() else {
            return;
        };
        let Some(action) = run.plan.get(run.at).copied() else {
            return;
        };
        let mut current = std::mem::take(&mut run.current);
        let entries = output::entries();
        let mine = entries.into_iter().filter(|e| e.seq > run.first_seq);
        current.commands = mine.map(|e| e.command).collect();
        if run.done == Some(false) {
            current.settled_ms = None;
        }
        if current.settled_ms.is_none() {
            log::error!("bench scm: {} did not end: {current:?}", action.name());
        }
        log::info!(
            "bench scm: {} visible={:.1?} settled={:.1?} processes={}",
            action.name(),
            current.visible_ms,
            current.settled_ms,
            current.commands.len(),
        );
        run.runs.push((action, current));
        run.at += 1;
        run.phase = Phase::Prepare;
        // The next one is a new window: nothing tells this one that the file
        // on disk changes.
        if action == Action::DiscardHunk {
            self.scm_close_diff();
        }
    }

    /// Leaves the repository as `action` needs it. Out of the measure, so it
    /// may block.
    fn scm_prepare(&mut self, action: Action) {
        let Some(run) = self.scm_run() else {
            return;
        };
        let data = &mut run.data;
        let root = data.root.clone();
        let ready = match action {
            Action::DiscardFile => data.change_file(0),
            Action::DiscardHunk => data.change_hunks(),
            Action::Commit | Action::Amend => data.stage_for_commit(),
            Action::Push => data.commit_here(),
            Action::Pull => data.commit_there(),
            Action::Sync => data.commit_here().and_then(|()| data.commit_there()),
            _ => Ok(()),
        };
        let changed = !matches!(
            action,
            Action::StageFile
                | Action::UnstageFile
                | Action::StageAll
                | Action::UnstageAll
                | Action::StageHunk
                | Action::UnstageHunk
                | Action::Refresh
                | Action::GraphPage
        );
        if let Err(err) = ready {
            log::error!("bench scm: cannot prepare {}: {err}", action.name());
        }
        let mode = match action {
            Action::StageHunk | Action::DiscardHunk => Some(DiffMode::Unstaged),
            Action::UnstageHunk => Some(DiffMode::Staged),
            _ => None,
        };
        if let Some(mode) = mode {
            self.open_diff(root, HUNKS_FILE.to_owned(), None, mode, None);
        } else {
            self.scm_close_diff();
        }
        if matches!(action, Action::Commit | Action::Amend)
            && let Some(draft) = self.scm_draft_mut()
        {
            draft.set_text("A commit of the bench");
        }
        if changed {
            self.scm_refresh();
        }
    }

    fn scm_act(&mut self, action: Action) {
        let target = self.scm_run().map(|r| r.data.target(action));
        let index = self.changes.as_ref().zip(target);
        let index = index.and_then(|(c, t)| c.files.iter().position(|f| f.path == t));
        let row = |staged| index.map(|i| row_id(i, staged));
        match action {
            Action::StageFile => {
                if let Some(row) = row(false) {
                    self.scm_row_action(row, ScmRowAction::Stage);
                }
            }
            Action::UnstageFile => {
                if let Some(row) = row(true) {
                    self.scm_row_action(row, ScmRowAction::Unstage);
                }
            }
            Action::DiscardFile => {
                if let Some(row) = row(false) {
                    self.scm_row_action(row, ScmRowAction::Discard);
                    // Measured from the click that confirms.
                    if let Some(run) = self.scm_run() {
                        run.started = Instant::now();
                    }
                    self.scm_confirm_button(0);
                }
            }
            Action::StageAll => self.scm_section_action(ScmSectionAction::Stage),
            Action::UnstageAll => self.scm_section_action(ScmSectionAction::Unstage),
            Action::StageHunk => self.scm_hunk_action(0, HunkAction::Stage),
            Action::UnstageHunk => self.scm_hunk_action(0, HunkAction::Unstage),
            Action::DiscardHunk => {
                // In a file open for editing the button edits the text; this
                // is what it sends in the others.
                let hunk = self.active_tab().and_then(|t| t.view.diff());
                let hunk = hunk.and_then(|d| {
                    let hunk = d.model.as_ref()?.hunks.first()?;
                    Some((d.repo_root.clone(), hunk.range()))
                });
                if let Some((root, hunk)) = hunk {
                    self.scm_submit_hunk(
                        root,
                        PathBuf::from(HUNKS_FILE),
                        hunk,
                        HunkAction::Discard,
                    );
                }
            }
            Action::Commit => self.scm_commit(false),
            Action::Amend => self.scm_commit(true),
            Action::Refresh => self.scm_refresh(),
            Action::GraphPage => self.scm_graph_reload(),
            Action::Push => self.scm_menu_action(ScmMenuAction::Push, None),
            Action::Pull => self.scm_menu_action(ScmMenuAction::Pull, None),
            Action::Sync => self.scm_menu_action(ScmMenuAction::Sync, None),
        }
    }
}

impl ScmBench {
    /// The file `action` is about.
    fn target(&self, action: Action) -> String {
        match action {
            Action::StageHunk | Action::UnstageHunk | Action::DiscardHunk => HUNKS_FILE.to_owned(),
            Action::Commit | Action::Amend => COMMIT_FILE.to_owned(),
            _ => crate::bench_scm::file_name(0),
        }
    }
}
