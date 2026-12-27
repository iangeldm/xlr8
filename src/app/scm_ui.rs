//! The Source Control panel's input (SPEC 17): clicks with `Ctrl`/`Shift`
//! selection, section folding, Refresh, the row and section buttons, the
//! keyboard while the list has it (`Prompt::ScmList`), the operations sent
//! to `ScmWorker` (spinner, status line, error toasts) and the Git Output
//! window.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use winit::event::KeyEvent;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::diff_ui::HunkAt;
use super::files_ui::{FileMenu, FileMenuAction, MenuReturnFocus};
use super::viewer_ui::AfterSave;
use super::{App, Prompt};
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::config::SmartCommit;
use crate::event::TabId;
use crate::files::diff::DiffMode;
use crate::files::document;
use crate::git::{ChangeKind, RefreshScope};
use crate::input::Mods;
use crate::input::reach::Reach;
use crate::scm::Queue;
use crate::scm::autofetch::FetchConditions;
use crate::scm::ops::{CheckoutMode, ConflictSide, ScmError, ScmOp, ScmReply};
use crate::scm::optimistic::OptimisticOp;
use crate::scm::output;
use crate::scm::patch::{HunkAction, HunkRange};
use crate::ui::anim::AnimKey;
use crate::ui::confirm_dialog::{self, ConfirmDialog, DialogButton};
use crate::ui::context_menu::{ContextMenu, MenuItem};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::scm::StashAction;
use crate::ui::scm::branch_picker::{self, BranchPicker, PickOutcome, PickPurpose};
use crate::ui::scm::graph::GraphButton;
use crate::ui::scm::message::BoxKey;
use crate::ui::scm::{
    ClickMode, RowKey, ScmRow, ScmRowAction, ScmSection, ScmSectionAction, ScmTarget, file_keys,
    row_of_id, rows,
};
use crate::ui::toast::{ToastAction, ToastKind};
use crate::ui::viewer::{EditorWindow, FileView, TabView};
use crate::ui::widgets::ButtonKind;

/// Frame interval of the spinners while an operation runs.
pub(super) const SPINNER_FRAME: Duration = Duration::from_millis(80);

/// Name of the Git Output window (its header and tab title).
const GIT_OUTPUT_TITLE: &str = "Git Output";

/// Most rows of the graph read again at once.
const GRAPH_RELOAD_MAX: usize = 500;

/// An operation sent to `ScmWorker` that has not answered yet.
#[derive(Debug, Clone)]
pub(super) struct PendingScm {
    id: u64,
    repo: PathBuf,
    queue: Queue,
    /// «Staging…»: the status line while it runs.
    pub(super) label: &'static str,
    /// «Stage»: the error toast's verb.
    verb: &'static str,
    /// The button that spins meanwhile.
    pub(super) target: ScmTarget,
    follow: ScmFollow,
    /// A network operation: the status line offers Cancel, and a timeout
    /// or missing credentials offer «Run in Terminal» with this command.
    pub(super) network: Option<String>,
    /// The automatic fetch: a failure is only logged (no toast every few
    /// minutes).
    quiet: bool,
    /// The list already shows what it does: nothing tells that it runs.
    pub(super) optimistic: bool,
    /// The git command finished, waiting for the forced status refresh
    /// (`on_changes_updated`) so the button transitions directly to the
    /// fresh state without flickering back to stale counts.
    pub(super) awaiting_refresh: bool,
    /// What to read again when it ends.
    scope: RefreshScope,
    touched: super::Touched,
}

impl PendingScm {
    /// It does not run if `before`, which has just ended, failed.
    fn waited_for(&self, before: &Self) -> bool {
        let index = |p: &Self| p.queue == Queue::Index;
        index(self) && index(before) && self.repo == before.repo && !self.awaiting_refresh
    }
}

/// A network operation that needs a remote when the branch has no
/// upstream (chosen in the picker when the repo has several and no
/// `origin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoteNeed {
    Publish,
    Push { force_with_lease: bool },
    Pull { rebase: bool },
}

/// Source Control items of a row's context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScmMenuAction {
    Stage,
    Unstage,
    Discard,
    AddToGitignore,
    Commit,
    CommitAmend,
    UndoLastCommit,
    ShowGitOutput,
    BranchCreate,
    BranchCreateFrom,
    BranchRename,
    BranchDelete,
    BranchPublish,
    CommitPush,
    CommitSync,
    Pull,
    PullRebase,
    Push,
    PushForce,
    Fetch,
    FetchPrune,
    FetchAll,
    Sync,
    RemoteAdd,
    RemoteRemove,
    RemoteRename,
    MergeInto,
    RebaseOnto,
    TagCreate,
    TagDelete,
    TagPush,
    StashPush,
    StashPushUntracked,
    StashApplyLatest,
    StashPopLatest,
    AcceptOurs,
    AcceptTheirs,
    MarkResolved,
}

/// What runs after a successful commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CommitFollowUp {
    None,
    Push,
    Sync,
}

/// What a successful operation does besides refreshing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ScmFollow {
    None,
    /// A commit: what runs after it.
    Committed {
        then: CommitFollowUp,
        /// What the message box had, if it was emptied when the button was
        /// pressed; else it is when git answers.
        taken: Option<String>,
    },
    /// A checkout to this target: if it would overwrite local changes, the
    /// dialog offers Stash & Checkout and Migrate Changes.
    Checkout(String),
    /// Deleting this branch: if it is not merged, the dialog offers to
    /// force it.
    DeleteBranch(String),
}

/// An operation for the git worker, and how the panel tells about it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ScmRequest {
    repo: PathBuf,
    op: ScmOp,
    label: &'static str,
    verb: &'static str,
    target: ScmTarget,
    follow: ScmFollow,
}

/// What answering a Source Control question does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ScmConfirm {
    /// Discard these working tree changes (`DiscardAll` for all, a hunk).
    Discard { op: ScmOp, target: ScmTarget },
    /// «No staged changes. Stage all and commit?» (`smart_commit: "ask"`).
    SmartCommit {
        message: String,
        then: CommitFollowUp,
    },
    /// Discard a hunk of a file open for editing: an edit.
    DiscardHunk(super::diff_ui::HunkAt),
    /// Some files of the operation have unsaved changes.
    SaveFirst(ScmRequest),
    /// Undo a commit that is already on a remote branch.
    UndoPublished,
    /// The checkout to `target` would overwrite local changes.
    CheckoutClash { target: String },
    /// Branch `name` is not merged: delete it anyway (`-D`).
    ForceDelete { name: String },
    /// Push (Force with Lease), on `remote` without an upstream.
    ForcePush { remote: Option<String> },
    /// Remove remote `name`.
    RemoveRemote { name: String },
    /// Drop `stash@{index}`.
    DropStash { index: u32 },
    /// Delete local tag `name`.
    DeleteTag { name: String },
    /// Publish needs `gh`, which is not installed.
    GhMissing,
    /// `gh` is not signed in.
    GhSignedOut,
}

/// The discard dialog's title, message and warning for `files` changed
/// files of which `untracked` are untracked (`name`: the file when only
/// one), or for everything (`all`).
pub(super) fn discard_texts(
    all: bool,
    files: usize,
    untracked: usize,
    name: Option<&str>,
) -> (String, String, Option<String>) {
    let title = match (all, files, name) {
        (true, _, _) => "Discard all changes?".to_owned(),
        (false, 1, Some(name)) => format!("Discard changes in \u{201c}{name}\u{201d}?"),
        (false, n, _) => format!("Discard changes in {n} files?"),
    };
    let message = "This can't be undone.".to_owned();
    let warning = match (files, untracked) {
        (_, 0) => None,
        (1, 1) => Some("This file is untracked and will be deleted permanently.".to_owned()),
        (_, 1) => Some("1 untracked file will be deleted permanently.".to_owned()),
        (_, n) => Some(format!("{n} untracked files will be deleted permanently.")),
    };
    (title, message, warning)
}

impl App {
    /// The shown rows and their file keys, as the panel draws them.
    pub(super) fn scm_rows(&self) -> (Vec<ScmRow>, Vec<RowKey>) {
        let Some(changes) = &self.changes else {
            return (Vec::new(), Vec::new());
        };
        let rows = rows(
            &changes.files,
            &self.sidebar.changes_filter,
            &self.sidebar.scm.collapsed,
        );
        let keys = file_keys(&rows, &changes.files);
        (rows, keys)
    }

    /// The key of file row `id`.
    fn scm_key_of(&self, id: u32) -> Option<RowKey> {
        let (index, staged) = row_of_id(id);
        let path = self.changes.as_ref()?.files.get(index)?.path.clone();
        Some(RowKey { path, staged })
    }

    /// What an action on `key` applies to: the whole selection when `key`
    /// is selected, else just `key`.
    fn scm_targets(&self, key: &RowKey) -> Vec<RowKey> {
        let panel = &self.sidebar.scm;
        if panel.is_selected(key) {
            panel.selection.clone()
        } else {
            vec![key.clone()]
        }
    }

    /// The distinct paths of `keys`, in order.
    fn scm_paths(keys: &[RowKey]) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for key in keys {
            let path = PathBuf::from(&key.path);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths
    }

    /// Sends `op` on the panel's repo to `ScmWorker`; `target` spins and
    /// the status line says `label` until it answers.
    fn scm_submit(
        &mut self,
        op: ScmOp,
        label: &'static str,
        verb: &'static str,
        target: ScmTarget,
    ) {
        self.scm_submit_then(op, label, verb, target, ScmFollow::None);
    }

    /// [`Self::scm_submit`] with something to do when it succeeds.
    fn scm_submit_then(
        &mut self,
        op: ScmOp,
        label: &'static str,
        verb: &'static str,
        target: ScmTarget,
        follow: ScmFollow,
    ) {
        let Some(repo) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        self.scm_submit_in(repo, op, label, verb, target, follow);
    }

    /// [`Self::scm_submit_then`] on the repo at `repo` (a diff window's,
    /// which may not be the panel's).
    fn scm_submit_in(
        &mut self,
        repo: PathBuf,
        op: ScmOp,
        label: &'static str,
        verb: &'static str,
        target: ScmTarget,
        follow: ScmFollow,
    ) {
        let request = ScmRequest {
            repo,
            op,
            label,
            verb,
            target,
            follow,
        };
        if !self.scm_unsaved(&request).is_empty() {
            self.scm_ask_to_save(request);
            return;
        }
        self.scm_send(request);
    }

    /// The files with unsaved changes that staging or discarding whole files
    /// would pass over: git reads the disk (SPEC 40).
    fn scm_unsaved(&self, request: &ScmRequest) -> Vec<(TabId, usize, PathBuf)> {
        let paths = match &request.op {
            ScmOp::Stage(paths) | ScmOp::Discard(paths) => Some(paths),
            ScmOp::StageAll | ScmOp::DiscardAll => None,
            _ => return Vec::new(),
        };
        let mut unsaved = self.unsaved_views();
        unsaved.retain(|(_, _, path)| {
            let Ok(rel) = path.strip_prefix(&request.repo) else {
                return false;
            };
            // A path can be a folder of untracked files.
            paths.is_none_or(|paths| paths.iter().any(|p| rel.starts_with(p)))
        });
        unsaved
    }

    fn scm_ask_to_save(&mut self, request: ScmRequest) {
        let unsaved = self.scm_unsaved(&request);
        let what = match unsaved.as_slice() {
            [(_, _, path)] => {
                let name = path.file_name().unwrap_or_default();
                format!("\u{201c}{}\u{201d} has", name.to_string_lossy())
            }
            files => format!("{} files have", files.len()),
        };
        self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
            title: "Save the changes first?".to_owned(),
            message: Some(format!(
                "{what} unsaved changes, and git works on what is on disk."
            )),
            warning: None,
            buttons: vec![
                DialogButton::new("Save and Continue", ButtonKind::Primary),
                DialogButton::new("Cancel", ButtonKind::Secondary),
            ],
            cancel: 1,
            dont_ask: None,
            purpose: ScmConfirm::SaveFirst(request),
        }));
        self.schedule_redraw();
    }

    pub(super) fn scm_submit_hunk(
        &mut self,
        repo: PathBuf,
        path: PathBuf,
        hunk: HunkRange,
        action: HunkAction,
    ) -> u64 {
        let (label, verb) = match action {
            HunkAction::Stage => ("Staging hunk\u{2026}", "Stage Hunk"),
            HunkAction::Unstage => ("Unstaging hunk\u{2026}", "Unstage Hunk"),
            HunkAction::Discard => ("Discarding hunk\u{2026}", "Discard Hunk"),
        };
        self.scm_send(ScmRequest {
            repo,
            op: ScmOp::Hunk { path, hunk, action },
            label,
            verb,
            target: ScmTarget::Panel,
            follow: ScmFollow::None,
        })
    }

    /// Returns the id of the operation.
    pub(super) fn scm_send(&mut self, request: ScmRequest) -> u64 {
        let ScmRequest {
            repo,
            op,
            label,
            verb,
            target,
            follow,
        } = request;
        let network = network_command(&op);
        let scope = op.refresh_scope();
        let touched = super::Touched {
            files: op.touched(),
            keeps_index: op.keeps_index(),
            whole: op.moves_whole_files(),
        };
        let queue = op.queue();
        let commits = matches!(op, ScmOp::Commit { .. });
        let effect = OptimisticOp::of(&op).filter(|_| !commits || self.scm_commits_at_once());
        let id = self.scm_worker.submit(repo.clone(), op);
        let model = self.scm_model.as_mut().filter(|m| m.repo_root() == repo);
        let optimistic = match (model, effect) {
            (Some(model), Some(effect)) if self.changes.is_some() => {
                model.push(id, effect);
                self.show_changes();
                // The button tells about a commit: hooks may take long.
                !commits
            }
            _ => false,
        };
        self.scm_pending.push(PendingScm {
            id,
            repo,
            queue,
            optimistic,
            label,
            verb,
            target,
            follow,
            network,
            quiet: false,
            awaiting_refresh: false,
            scope,
            touched,
        });
        self.schedule_redraw();
        id
    }

    /// `--bench interact`: an operation that never ends, or no longer runs.
    pub(super) fn bench_scm_busy(&mut self, busy: bool) {
        const BENCH_ID: u64 = u64::MAX;
        self.scm_pending.retain(|p| p.id != BENCH_ID);
        if busy {
            self.scm_pending.push(PendingScm {
                id: BENCH_ID,
                repo: PathBuf::new(),
                queue: Queue::Network,
                optimistic: false,
                label: "Pushing\u{2026}",
                verb: "Push",
                target: ScmTarget::Sync,
                follow: ScmFollow::None,
                network: None,
                quiet: true,
                awaiting_refresh: false,
                scope: RefreshScope::Refs,
                touched: super::Touched::default(),
            });
        }
        self.schedule_redraw();
    }

    /// Something on its way still has to show in the panel.
    pub(super) fn scm_spins(&self) -> bool {
        self.scm_pending.iter().any(|p| !p.optimistic)
    }

    /// What to say of the operations that `failed` left without running.
    fn scm_not_run(&self, failed: &PendingScm) -> Option<String> {
        let behind = self.scm_pending.iter().filter(|p| p.waited_for(failed));
        match behind.count() {
            0 => None,
            1 => Some("1 action after it was not run.".to_owned()),
            n => Some(format!("{n} actions after it were not run.")),
        }
    }

    /// The message box of the panel's repo.
    pub(super) fn scm_draft_mut(&mut self) -> Option<&mut crate::ui::scm::message::MessageBox> {
        let root = self.changes.as_ref()?.repo_root.clone();
        Some(self.sidebar.scm.drafts.entry(root).or_default())
    }

    /// Commit (or Commit (Amend)) with the message box's text.
    /// An empty message is refused («Message required»), except for an
    /// amend, which keeps the last message. With nothing staged,
    /// `source_control.smart_commit` decides.
    pub(super) fn scm_commit(&mut self, amend: bool) {
        self.scm_commit_then(amend, CommitFollowUp::None);
    }

    /// [`Self::scm_commit`], then push or sync (Commit & Push / Sync).
    pub(super) fn scm_commit_then(&mut self, amend: bool, then: CommitFollowUp) {
        let Some(changes) = &self.changes else {
            return;
        };
        let repo = changes.repo_root.clone();
        let staged = changes.files.iter().any(|f| f.staged.is_some());
        let any = !changes.files.is_empty();
        if self
            .scm_pending
            .iter()
            .any(|p| p.target == ScmTarget::Commit)
        {
            return;
        }
        let Some(draft) = self.scm_draft_mut() else {
            return;
        };
        let message = draft.text().to_owned();
        if message.trim().is_empty() && !amend {
            draft.required = true;
            self.prompt = Prompt::ScmMessage;
            self.schedule_redraw();
            return;
        }
        if amend || staged {
            self.scm_send_commit(repo, message, amend, false, then);
            return;
        }
        if !any {
            self.push_toast(ToastKind::Info, "Nothing to commit".to_owned());
            return;
        }
        match self.settings.config.source_control.smart_commit {
            SmartCommit::Always => self.scm_send_commit(repo, message, false, true, then),
            SmartCommit::Never => self.push_toast(
                ToastKind::Warning,
                "No staged changes to commit. Stage them first.".to_owned(),
            ),
            SmartCommit::Ask => {
                self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                    title: "No staged changes. Stage all and commit?".to_owned(),
                    message: Some(
                        "Every change, untracked files included, goes into the commit.".to_owned(),
                    ),
                    warning: None,
                    buttons: vec![
                        DialogButton::new("Yes", ButtonKind::Primary),
                        DialogButton::new("Always", ButtonKind::Secondary),
                        DialogButton::new("Cancel", ButtonKind::Secondary),
                    ],
                    cancel: 2,
                    dont_ask: None,
                    purpose: ScmConfirm::SmartCommit { message, then },
                }));
                self.schedule_redraw();
            }
        }
    }

    fn scm_send_commit(
        &mut self,
        repo: PathBuf,
        message: String,
        amend: bool,
        stage_all: bool,
        then: CommitFollowUp,
    ) {
        let (label, verb) = if amend {
            ("Amending\u{2026}", "Commit (Amend)")
        } else {
            ("Committing\u{2026}", "Commit")
        };
        // Unless there are conflicts, whose end is git's to tell.
        let at_once = self.scm_commits_at_once();
        if at_once && let Some(draft) = self.sidebar.scm.drafts.get_mut(&repo) {
            draft.clear();
        }
        let taken = at_once.then(|| message.clone());
        self.scm_submit_in(
            repo,
            ScmOp::Commit {
                message,
                amend,
                stage_all,
            },
            label,
            verb,
            ScmTarget::Commit,
            ScmFollow::Committed { then, taken },
        );
    }

    /// Whether a commit shows before git answers.
    fn scm_commits_at_once(&self) -> bool {
        let conflict = Some(ChangeKind::Conflict);
        let files = self.changes.as_ref().map(|c| &c.files);
        files.is_some_and(|files| files.iter().all(|f| f.unstaged != conflict))
    }

    /// The commits that `failed` took with it, or itself, give their message
    /// back to the box; if there is another one there, the toast offers it.
    fn scm_message_back(&mut self, failed: &mut PendingScm) -> Option<ToastAction> {
        let behind = self.scm_pending.iter_mut();
        let behind = behind
            .filter(|p| p.waited_for(failed))
            .map(|p| &mut p.follow);
        let mut taken = Vec::new();
        for follow in behind.collect::<Vec<_>>() {
            if let ScmFollow::Committed { taken: message, .. } = follow {
                taken.extend(message.take());
            }
        }
        if let ScmFollow::Committed { taken: message, .. } = &mut failed.follow {
            taken.extend(message.take());
        }
        let message = taken.into_iter().rfind(|m| !m.is_empty())?;
        let draft = self.sidebar.scm.drafts.entry(failed.repo.clone());
        let draft = draft.or_default();
        if draft.text().is_empty() {
            draft.set_text(&message);
            return None;
        }
        Some(ToastAction::RestoreMessage {
            repo: failed.repo.clone(),
            message,
        })
    }

    /// What Commit & Push or Commit & Sync does once `repo` has the commit:
    /// an operation of its own, whose failure is not the commit's.
    fn scm_after_commit(&mut self, repo: &Path, then: CommitFollowUp) {
        let (op, label, verb) = match then {
            CommitFollowUp::None => return,
            CommitFollowUp::Push => {
                let push = ScmOp::Push {
                    force_with_lease: false,
                    remote: None,
                };
                (push, "Pushing\u{2026}", "Push")
            }
            CommitFollowUp::Sync => (ScmOp::Sync, "Syncing\u{2026}", "Sync"),
        };
        let repo = repo.to_path_buf();
        self.scm_submit_in(repo, op, label, verb, ScmTarget::Sync, ScmFollow::None);
    }

    /// Undo Last Commit (asks first when the commit is on a remote).
    fn scm_undo_last_commit(&mut self, confirmed: bool) {
        self.scm_submit(
            ScmOp::UndoLastCommit { confirmed },
            "Undoing last commit\u{2026}",
            "Undo Last Commit",
            ScmTarget::Commit,
        );
    }

    /// `▾` of the Commit button or `…` of the repo header: their menu
    /// below the button.
    pub(super) fn open_scm_menu(&mut self, from: crate::ui::state::WidgetId) {
        let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        let Some(button) = self.ui_state.rect_of(from) else {
            return;
        };
        let anchor = Rect::new(button.x, button.bottom(), button.w, 0.0);
        let scm = |label: &str, icon: Option<Icon>, action| {
            MenuItem::new(label.to_owned(), icon, FileMenuAction::Scm(action))
        };
        let mut items = vec![
            scm("Commit", Some(Icon::Check), ScmMenuAction::Commit),
            scm("Commit (Amend)", None, ScmMenuAction::CommitAmend),
            scm(
                "Commit & Push",
                Some(Icon::Upload),
                ScmMenuAction::CommitPush,
            ),
            scm(
                "Commit & Sync",
                Some(Icon::RotateCw),
                ScmMenuAction::CommitSync,
            ),
        ];
        if from == crate::ui::state::WidgetId::ScmMore {
            items.push(scm("Pull", Some(Icon::Download), ScmMenuAction::Pull).group());
            items.push(scm("Pull (Rebase)", None, ScmMenuAction::PullRebase));
            items.push(scm("Push", Some(Icon::Upload), ScmMenuAction::Push));
            items.push(scm(
                "Push (Force with Lease)",
                None,
                ScmMenuAction::PushForce,
            ));
            items.push(scm("Fetch", Some(Icon::RotateCw), ScmMenuAction::Fetch));
            items.push(scm("Fetch (Prune)", None, ScmMenuAction::FetchPrune));
            items.push(scm("Fetch All Remotes", None, ScmMenuAction::FetchAll));
            items.push(scm("Sync", Some(Icon::RotateCw), ScmMenuAction::Sync));
            items.push(
                scm(
                    "Stash\u{2026}",
                    Some(Icon::Download),
                    ScmMenuAction::StashPush,
                )
                .group(),
            );
            items.push(scm(
                "Stash (Include Untracked)\u{2026}",
                None,
                ScmMenuAction::StashPushUntracked,
            ));
            items.push(scm(
                "Apply Latest Stash",
                None,
                ScmMenuAction::StashApplyLatest,
            ));
            items.push(scm(
                "Pop Latest Stash",
                Some(Icon::ArrowDown),
                ScmMenuAction::StashPopLatest,
            ));
            items.push(
                scm(
                    "Tags: Create\u{2026}",
                    Some(Icon::History),
                    ScmMenuAction::TagCreate,
                )
                .group(),
            );
            items.push(scm("Tags: Delete\u{2026}", None, ScmMenuAction::TagDelete));
            items.push(scm(
                "Tags: Push Tags",
                Some(Icon::Upload),
                ScmMenuAction::TagPush,
            ));
            items.push(
                scm(
                    "Remote: Add\u{2026}",
                    Some(Icon::Globe),
                    ScmMenuAction::RemoteAdd,
                )
                .group(),
            );
            items.push(scm(
                "Remote: Remove\u{2026}",
                None,
                ScmMenuAction::RemoteRemove,
            ));
            items.push(scm(
                "Remote: Rename\u{2026}",
                None,
                ScmMenuAction::RemoteRename,
            ));
            items.push(
                scm(
                    "Branch: Create\u{2026}",
                    Some(Icon::GitBranch),
                    ScmMenuAction::BranchCreate,
                )
                .group(),
            );
            items.push(scm(
                "Branch: Create from\u{2026}",
                None,
                ScmMenuAction::BranchCreateFrom,
            ));
            items.push(scm(
                "Branch: Rename\u{2026}",
                Some(Icon::Pencil),
                ScmMenuAction::BranchRename,
            ));
            items.push(scm(
                "Branch: Delete\u{2026}",
                Some(Icon::Trash),
                ScmMenuAction::BranchDelete,
            ));
            items.push(scm(
                "Branch: Publish",
                Some(Icon::Upload),
                ScmMenuAction::BranchPublish,
            ));
            items.push(scm(
                "Branch: Merge into current\u{2026}",
                Some(Icon::GitCompare),
                ScmMenuAction::MergeInto,
            ));
            items.push(scm(
                "Branch: Rebase current onto\u{2026}",
                None,
                ScmMenuAction::RebaseOnto,
            ));
            items.push(
                scm(
                    "Undo Last Commit",
                    Some(Icon::RotateCcw),
                    ScmMenuAction::UndoLastCommit,
                )
                .group(),
            );
            items.push(
                scm(
                    "Show Git Output",
                    Some(Icon::SquareTerminal),
                    ScmMenuAction::ShowGitOutput,
                )
                .group(),
            );
        }
        let relative = root.display().to_string();
        for item in &mut items {
            if matches!(
                item.action,
                FileMenuAction::Scm(
                    ScmMenuAction::PushForce
                        | ScmMenuAction::TagDelete
                        | ScmMenuAction::RemoteRemove
                        | ScmMenuAction::BranchDelete
                        | ScmMenuAction::UndoLastCommit
                )
            ) {
                item.danger = true;
            }
        }
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: root,
            relative,
            is_dir: true,
            change: None,
            return_focus: MenuReturnFocus::None,
            line: None,
            editors: Vec::new(),
            tab: None,
            link: None,
        });
    }

    /// A press in the message box: supports Shift+click, double-click word,
    /// triple-click line, and drag selection.
    pub(super) fn scm_message_press(&mut self, pos: [f32; 2]) {
        let extend = Mods::from_winit(&self.modifiers).shift();
        let now = Instant::now();
        let clicks = if extend {
            1
        } else {
            match self.scm_message_last_click {
                Some((prev_at, prev_pos, count))
                    if now.saturating_duration_since(prev_at)
                        <= std::time::Duration::from_millis(400)
                        && (pos[0] - prev_pos[0]).hypot(pos[1] - prev_pos[1]) <= 6.0 =>
                {
                    if count >= 3 { 1 } else { count + 1 }
                }
                _ => 1,
            }
        };
        self.scm_message_last_click = Some((now, pos, clicks));
        self.prompt = Prompt::ScmMessage;
        if let Some(draft) = self.scm_draft_mut() {
            match clicks {
                2 => draft.select_word_at(pos[0], pos[1]),
                3 => draft.select_line_at_pos(pos[0], pos[1]),
                _ => draft.pointer(pos[0], pos[1], extend),
            }
        }
        self.scm_message_dragging = clicks == 1;
        self.schedule_redraw();
    }

    /// Dragging the pointer while selecting text in the commit message box.
    pub(super) fn scm_message_drag(&mut self, pos: [f32; 2]) {
        if let Some(draft) = self.scm_draft_mut() {
            draft.pointer_drag(pos[0], pos[1]);
        }
        self.schedule_redraw();
    }

    /// Right-click (or `ContextMenu` / `Shift+F10`) on the commit message box:
    /// preserves the current selection and returns focus to `Prompt::ScmMessage`.
    pub(super) fn open_scm_message_menu(&mut self, anchor: Rect) {
        let (has_sel, has_text, can_undo, can_redo) =
            self.scm_draft_mut()
                .map_or((false, false, false, false), |d| {
                    (
                        d.has_selection(),
                        !d.text().is_empty(),
                        d.can_undo(),
                        d.can_redo(),
                    )
                });
        let (cut_h, copy_h, paste_h, all_h, undo_h, redo_h) = if cfg!(target_os = "macos") {
            ("Cmd+X", "Cmd+C", "Cmd+V", "Cmd+A", "Cmd+Z", "Cmd+Shift+Z")
        } else {
            ("Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+A", "Ctrl+Z", "Ctrl+Y")
        };
        let items = vec![
            MenuItem::new("Cut", None, FileMenuAction::ScmMessageCut)
                .shortcut(cut_h)
                .enabled(has_sel),
            MenuItem::new("Copy", Some(Icon::Copy), FileMenuAction::ScmMessageCopy)
                .shortcut(copy_h)
                .enabled(has_sel),
            MenuItem::new("Paste", None, FileMenuAction::ScmMessagePaste).shortcut(paste_h),
            MenuItem::new("Select All", None, FileMenuAction::ScmMessageSelectAll)
                .shortcut(all_h)
                .enabled(has_text)
                .group(),
            MenuItem::new("Undo", None, FileMenuAction::ScmMessageUndo)
                .shortcut(undo_h)
                .enabled(can_undo)
                .group(),
            MenuItem::new("Redo", None, FileMenuAction::ScmMessageRedo)
                .shortcut(redo_h)
                .enabled(can_redo),
        ];
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: PathBuf::new(),
            relative: String::new(),
            is_dir: false,
            change: None,
            return_focus: MenuReturnFocus::ScmMessage,
            line: None,
            editors: Vec::new(),
            tab: None,
            link: None,
        });
    }

    /// Keys while the message box has the keyboard.
    pub(super) fn scm_message_key(&mut self, event: &KeyEvent) {
        if event.state != winit::event::ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let text = event.text.as_ref().map(|t| t.to_string());
        let Some(draft) = self.scm_draft_mut() else {
            self.prompt = Prompt::None;
            return;
        };
        let anchor = Rect::new(draft.text_rect.x, draft.text_rect.y, 0.0, 0.0);
        match draft.key(&event.logical_key, text.as_deref(), mods) {
            BoxKey::Redraw => {}
            BoxKey::Commit => self.scm_commit(false),
            BoxKey::Copy(text) => self.clipboard.store(ClipboardKind::Clipboard, text),
            BoxKey::Paste => self
                .clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::ScmMessage),
            BoxKey::ContextMenu => {
                self.open_scm_message_menu(anchor);
                return;
            }
            BoxKey::Leave => self.prompt = Prompt::None,
        }
        self.schedule_redraw();
    }

    /// Clipboard text for the message box.
    pub(super) fn scm_message_paste(&mut self, text: &str) {
        if let Some(draft) = self.scm_draft_mut() {
            draft.paste(text);
        }
        self.schedule_redraw();
    }

    /// Discards `keys` (their unstaged side; staged rows are left alone),
    /// or everything with `all`, after the confirmation when
    /// `source_control.confirm_discard` asks for it.
    fn scm_request_discard(&mut self, keys: &[RowKey], all: bool, target: ScmTarget) {
        let Some(changes) = &self.changes else {
            return;
        };
        let unstaged: Vec<&crate::git::FileChange> = changes
            .files
            .iter()
            .filter(|f| f.unstaged.is_some())
            .filter(|f| all || keys.iter().any(|k| !k.staged && k.path == f.path))
            .collect();
        if unstaged.is_empty() {
            return;
        }
        let untracked = unstaged
            .iter()
            .filter(|f| f.unstaged == Some(ChangeKind::Untracked))
            .count();
        let name = (unstaged.len() == 1).then(|| {
            let path = unstaged[0].path.as_str();
            path.rsplit_once('/').map_or(path, |(_, n)| n).to_owned()
        });
        let count = unstaged.len();
        let op = if all {
            ScmOp::DiscardAll
        } else {
            ScmOp::Discard(unstaged.iter().map(|f| PathBuf::from(&f.path)).collect())
        };
        if !self.settings.config.source_control.confirm_discard {
            self.scm_submit(op, "Discarding\u{2026}", "Discard", target);
            return;
        }
        let (title, message, warning) = discard_texts(all, count, untracked, name.as_deref());
        let label = if all { "Discard All" } else { "Discard" };
        self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
            title,
            message: Some(message),
            warning,
            buttons: vec![
                DialogButton::new(label, ButtonKind::Danger),
                DialogButton::new("Cancel", ButtonKind::Secondary),
            ],
            cancel: 1,
            dont_ask: Some(false),
            purpose: ScmConfirm::Discard { op, target },
        }));
        self.schedule_redraw();
    }

    /// A hunk button of the active diff view: stage, unstage or discard
    /// that hunk (discard asks first, like any discard).
    pub(super) fn scm_hunk_action(&mut self, hunk: u16, action: HunkAction) {
        let Some(view) = self.active_tab().and_then(|t| t.view.diff()) else {
            return;
        };
        let Some(h) = view
            .model
            .as_ref()
            .and_then(|m| m.hunks.get(usize::from(hunk)))
        else {
            return;
        };
        let range = h.range();
        // A file open for editing: git has not seen what was typed.
        let model = view
            .model
            .as_ref()
            .filter(|_| view.live && !view.is_stale());
        let edited = model
            .zip(self.tabs.active_id())
            .and_then(|(model, tab)| HunkAt::new(tab, model, h))
            .filter(|_| action != HunkAction::Unstage);
        if edited.is_some()
            && action == HunkAction::Discard
            && view.hidden_values
            && view.is_dirty()
        {
            let message = "Show the values first: the file has unsaved changes";
            self.push_toast(ToastKind::Info, message.to_owned());
            return;
        }
        if view.is_pressed(range) {
            return;
        }
        if edited.is_some() && action == HunkAction::Stage {
            self.press_hunk(range, action, true);
            return;
        }
        let path = PathBuf::from(&view.rel);
        if action == HunkAction::Discard && self.settings.config.source_control.confirm_discard {
            self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                title: "Discard this hunk?".to_owned(),
                message: Some(if edited.is_some() {
                    {
                        let undo = if cfg!(target_os = "macos") {
                            "Cmd+Z"
                        } else {
                            "Ctrl+Z"
                        };
                        format!("Its lines go back to the staged version. {undo} brings them back.")
                    }
                } else {
                    "Its lines go back to the staged version. This can't be undone.".to_owned()
                }),
                warning: None,
                buttons: vec![
                    DialogButton::new("Discard", ButtonKind::Danger),
                    DialogButton::new("Cancel", ButtonKind::Secondary),
                ],
                cancel: 1,
                dont_ask: Some(false),
                purpose: match edited {
                    Some(hunk) => ScmConfirm::DiscardHunk(hunk),
                    None => ScmConfirm::Discard {
                        op: ScmOp::Hunk {
                            path,
                            hunk: range,
                            action,
                        },
                        target: ScmTarget::Panel,
                    },
                },
            }));
            self.schedule_redraw();
            return;
        }
        match edited {
            Some(hunk) => self.discard_edited_hunk(hunk),
            None => self.press_hunk(range, action, false),
        }
    }

    /// The branch chip: the branch picker over the panel's repo.
    pub(super) fn open_branch_picker(&mut self) {
        let Some(info) = &self.repo_info else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.prompt = Prompt::BranchPicker(Box::new(BranchPicker::new(info, now)));
        self.schedule_redraw();
    }

    /// What the picker's accepted row asks for.
    fn branch_picker_outcome(&mut self, outcome: PickOutcome) {
        match outcome {
            PickOutcome::Stay => {}
            PickOutcome::Checkout(target) => {
                self.prompt = Prompt::None;
                self.scm_checkout(target, CheckoutMode::Plain);
            }
            PickOutcome::Rename { from, to } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::RenameBranch { from, to },
                    "Renaming branch\u{2026}",
                    "Rename Branch",
                    ScmTarget::Panel,
                );
            }
            PickOutcome::Stash {
                message,
                include_untracked,
            } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::StashPush {
                        message,
                        include_untracked,
                    },
                    "Stashing\u{2026}",
                    "Stash",
                    ScmTarget::Panel,
                );
            }
            PickOutcome::Clone(url) => {
                self.prompt = Prompt::None;
                self.pick_clone_folder(url);
            }
            PickOutcome::Publish {
                name,
                description,
                private,
            } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::Publish {
                        name,
                        description,
                        private,
                    },
                    "Publishing repository\u{2026}",
                    "Publish Repository",
                    ScmTarget::Sync,
                );
            }
            PickOutcome::CreateTag { name, message } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::CreateTag { name, message },
                    "Creating tag\u{2026}",
                    "Create Tag",
                    ScmTarget::Panel,
                );
            }
            PickOutcome::DeleteTag(name) => {
                self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                    title: format!("Delete tag \u{201c}{name}\u{201d}?"),
                    message: Some(
                        "Only the local tag is deleted; a pushed one stays on the remote."
                            .to_owned(),
                    ),
                    warning: None,
                    buttons: vec![
                        DialogButton::new("Delete Tag", ButtonKind::Danger),
                        DialogButton::new("Cancel", ButtonKind::Secondary),
                    ],
                    cancel: 1,
                    dont_ask: None,
                    purpose: ScmConfirm::DeleteTag { name },
                }));
            }
            PickOutcome::Merge(branch) => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::Merge { branch },
                    "Merging\u{2026}",
                    "Merge",
                    ScmTarget::Operation,
                );
            }
            PickOutcome::Rebase(onto) => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::Rebase { onto },
                    "Rebasing\u{2026}",
                    "Rebase",
                    ScmTarget::Operation,
                );
            }
            PickOutcome::Remote(name) => {
                self.prompt = Prompt::None;
                if let Some(need) = self.scm_remote_need.take() {
                    self.scm_run_remote(need, Some(name));
                }
            }
            PickOutcome::RemoveRemote(name) => {
                self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                    title: format!("Remove remote \u{201c}{name}\u{201d}?"),
                    message: Some(
                        "Its remote-tracking branches and settings go too. The remote \
                         repository itself is not touched."
                            .to_owned(),
                    ),
                    warning: None,
                    buttons: vec![
                        DialogButton::new("Remove", ButtonKind::Danger),
                        DialogButton::new("Cancel", ButtonKind::Secondary),
                    ],
                    cancel: 1,
                    dont_ask: None,
                    purpose: ScmConfirm::RemoveRemote { name },
                }));
            }
            PickOutcome::RenameRemote { from, to } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::RenameRemote { from, to },
                    "Renaming remote\u{2026}",
                    "Rename Remote",
                    ScmTarget::Panel,
                );
            }
            PickOutcome::AddRemote { name, url } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::AddRemote { name, url },
                    "Adding remote\u{2026}",
                    "Add Remote",
                    ScmTarget::Panel,
                );
            }
            PickOutcome::Delete(name) => {
                self.prompt = Prompt::None;
                self.scm_delete_branch(name, false);
            }
            PickOutcome::Create { name, from } => {
                self.prompt = Prompt::None;
                self.scm_submit(
                    ScmOp::CreateBranch {
                        name,
                        from,
                        checkout: true,
                    },
                    "Creating branch\u{2026}",
                    "Create Branch",
                    ScmTarget::Panel,
                );
            }
        }
        self.schedule_redraw();
    }

    fn scm_delete_branch(&mut self, name: String, force: bool) {
        self.scm_submit_then(
            ScmOp::DeleteBranch {
                name: name.clone(),
                force,
            },
            "Deleting branch\u{2026}",
            "Delete Branch",
            ScmTarget::Panel,
            ScmFollow::DeleteBranch(name),
        );
    }

    /// «Publish Branch»: `git push -u <remote> <branch>` of the current
    /// branch.
    pub(super) fn scm_publish_branch(&mut self) {
        if !self
            .repo_info
            .as_ref()
            .is_some_and(|i| matches!(i.head, crate::git::HeadState::Branch(_)))
        {
            self.push_toast(
                ToastKind::Warning,
                "Publish needs a branch with at least one commit".to_owned(),
            );
            return;
        }
        self.scm_remote_op(RemoteNeed::Publish);
    }

    /// The header's sync button: «Publish Branch» without an upstream,
    /// Sync with one.
    pub(super) fn scm_sync_click(&mut self) {
        let has_upstream = self
            .repo_info
            .as_ref()
            .is_some_and(|i| i.upstream.is_some());
        if has_upstream {
            self.scm_sync();
        } else {
            self.scm_publish_branch();
        }
    }

    /// Runs `need` with the branch's upstream; without one, on `origin` or
    /// the only remote, else the remote picker asks first.
    pub(super) fn scm_remote_op(&mut self, need: RemoteNeed) {
        let Some(info) = &self.repo_info else {
            return;
        };
        if info.upstream.is_some() && need != RemoteNeed::Publish {
            self.scm_run_remote(need, None);
            return;
        }
        let names: Vec<&str> = info.remotes.iter().map(|r| r.name.as_str()).collect();
        let remote = match names.as_slice() {
            [] => {
                self.push_toast(
                    ToastKind::Warning,
                    "This repository has no remote. Add one with \u{2026} \u{203a} Remote: Add."
                        .to_owned(),
                );
                return;
            }
            [only] => (*only).to_owned(),
            many if many.contains(&"origin") => "origin".to_owned(),
            _ => {
                let picker = BranchPicker::for_remotes(info, PickPurpose::ChooseRemote);
                self.scm_remote_need = Some(need);
                self.prompt = Prompt::BranchPicker(Box::new(picker));
                self.schedule_redraw();
                return;
            }
        };
        self.scm_run_remote(need, Some(remote));
    }

    /// Sends the network operation `need` (`remote` for a branch without
    /// upstream).
    fn scm_run_remote(&mut self, need: RemoteNeed, remote: Option<String>) {
        match need {
            RemoteNeed::Publish => {
                let Some(name) = self
                    .repo_info
                    .as_ref()
                    .and_then(|i| i.head.branch().map(str::to_owned))
                else {
                    return;
                };
                let Some(remote) = remote else {
                    return;
                };
                self.scm_submit(
                    ScmOp::PublishBranch { name, remote },
                    "Publishing\u{2026}",
                    "Publish Branch",
                    ScmTarget::Sync,
                );
            }
            RemoteNeed::Push { force_with_lease } => self.scm_submit(
                ScmOp::Push {
                    force_with_lease,
                    remote,
                },
                "Pushing\u{2026}",
                "Push",
                ScmTarget::Sync,
            ),
            RemoteNeed::Pull { rebase } => self.scm_submit(
                ScmOp::Pull { rebase, remote },
                "Pulling\u{2026}",
                "Pull",
                ScmTarget::Sync,
            ),
        }
    }

    /// Sync: pull, then push (Publish without an upstream).
    pub(super) fn scm_sync(&mut self) {
        let has_upstream = self
            .repo_info
            .as_ref()
            .is_some_and(|i| i.upstream.is_some());
        if !has_upstream {
            self.scm_publish_branch();
            return;
        }
        self.scm_submit(ScmOp::Sync, "Syncing\u{2026}", "Sync", ScmTarget::Sync);
    }

    /// Fetch, Fetch (Prune) or Fetch All Remotes.
    pub(super) fn scm_fetch(&mut self, prune: bool, all: bool) {
        self.scm_submit(
            ScmOp::Fetch {
                remote: None,
                prune,
                all,
            },
            "Fetching\u{2026}",
            "Fetch",
            ScmTarget::Sync,
        );
    }

    /// The automatic fetch's conditions now.
    fn auto_fetch_conditions(&self) -> FetchConditions {
        FetchConditions {
            minutes: self.settings.config.source_control.auto_fetch_minutes,
            focused: self.window_focused,
            has_remote: self
                .repo_info
                .as_ref()
                .is_some_and(|i| !i.remotes.is_empty()),
            busy: !self.scm_pending.is_empty(),
        }
    }

    /// Runs the automatic fetch when it is due; returns when to check
    /// again (`None`: off, out of focus or no remote).
    pub(super) fn auto_fetch_tick(&mut self, now: Instant) -> Option<Instant> {
        if self.bench.is_some() {
            return None;
        }
        let conditions = self.auto_fetch_conditions();
        if self.auto_fetch.due(now, conditions) {
            self.auto_fetch.started(now);
            self.scm_submit(
                ScmOp::Fetch {
                    remote: None,
                    prune: false,
                    all: false,
                },
                "Fetching\u{2026}",
                "Fetch",
                ScmTarget::Sync,
            );
            if let Some(p) = self.scm_pending.last_mut() {
                p.quiet = true;
            }
        }
        // Overdue (another operation is running): check again in a second,
        // never in a busy loop.
        self.auto_fetch
            .next_at(self.auto_fetch_conditions())
            .map(|at| at.max(now + Duration::from_secs(1)))
    }

    /// Push (Force with Lease) asks first.
    fn scm_confirm_force_push(&mut self) {
        self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
            title: "Force push?".to_owned(),
            message: Some(
                "The remote branch is replaced with yours, unless someone pushed to it since \
                 your last fetch (--force-with-lease)."
                    .to_owned(),
            ),
            warning: None,
            buttons: vec![
                DialogButton::new("Force Push", ButtonKind::Danger),
                DialogButton::new("Cancel", ButtonKind::Secondary),
            ],
            cancel: 1,
            dont_ask: None,
            purpose: ScmConfirm::ForcePush { remote: None },
        }));
        self.schedule_redraw();
    }

    /// The picker of «Remote: Add…», «Remove…» or «Rename…».
    fn open_remote_picker(&mut self, action: ScmMenuAction) {
        let Some(info) = &self.repo_info else {
            return;
        };
        let purpose = match action {
            ScmMenuAction::RemoteAdd => PickPurpose::AddRemote,
            ScmMenuAction::RemoteRemove => PickPurpose::RemoveRemote,
            _ => PickPurpose::RenameRemote,
        };
        if purpose != PickPurpose::AddRemote && info.remotes.is_empty() {
            self.push_toast(ToastKind::Info, "This repository has no remote".to_owned());
            return;
        }
        self.prompt = Prompt::BranchPicker(Box::new(BranchPicker::for_remotes(info, purpose)));
        self.schedule_redraw();
    }

    /// «Cancel» of the status line: stops the running network operation.
    pub(super) fn scm_cancel(&mut self) {
        if let Some(id) = self
            .scm_pending
            .iter()
            .find(|p| p.network.is_some())
            .map(|p| p.id)
        {
            self.scm_worker.cancel(id);
        }
    }

    /// «Run in Terminal»: a new terminal in `dir` (the active group) that
    /// runs `command`, for the user to sign in.
    pub(super) fn run_in_terminal(&mut self, dir: PathBuf, command: String) {
        let group = self.current_group();
        let index = self.group_end(group);
        self.next_spawn_command = Some(command);
        self.spawn_tab_at(
            self.default_profile(),
            Some(dir),
            super::tabs_ui::SpawnSlot {
                index,
                custom_title: None,
            },
        );
    }

    /// Accept one side of the conflicted file `key`, and the other
    /// selected conflicted files with it.
    fn scm_take_side(&mut self, key: &RowKey, side: ConflictSide, target: ScmTarget) {
        let paths = Self::scm_paths(&self.scm_conflicted(&self.scm_targets(key)));
        for path in paths {
            self.scm_submit(
                ScmOp::TakeSide { path, side },
                "Resolving\u{2026}",
                match side {
                    ConflictSide::Ours => "Accept Ours",
                    ConflictSide::Theirs => "Accept Theirs",
                },
                target.clone(),
            );
        }
    }

    fn scm_mark_resolved(&mut self, keys: &[RowKey], target: ScmTarget) {
        let paths = Self::scm_paths(&self.scm_conflicted(keys));
        if !paths.is_empty() {
            self.scm_submit(
                ScmOp::MarkResolved(paths),
                "Resolving\u{2026}",
                "Mark Resolved",
                target,
            );
        }
    }

    /// The keys among `keys` whose file is in conflict.
    fn scm_conflicted(&self, keys: &[RowKey]) -> Vec<RowKey> {
        let Some(changes) = &self.changes else {
            return Vec::new();
        };
        keys.iter()
            .filter(|k| {
                changes.files.iter().any(|f| {
                    f.path == k.path && f.unstaged == Some(crate::git::ChangeKind::Conflict)
                })
            })
            .cloned()
            .collect()
    }

    /// A click on a stash row: opens or closes its files (listed the
    /// first time).
    pub(super) fn scm_stash_click(&mut self, index: u32) {
        let panel = &mut self.sidebar.scm;
        if !panel.stash_expanded.remove(&index) {
            panel.stash_expanded.insert(index);
            if !panel.stash_files.contains_key(&index) {
                self.scm_submit(
                    ScmOp::StashFiles { index },
                    "Reading stash\u{2026}",
                    "Read Stash",
                    ScmTarget::Panel,
                );
            }
        }
        self.schedule_redraw();
    }

    /// Apply, Pop or Drop (asks first) of `stash@{index}`.
    pub(super) fn scm_stash_action(&mut self, index: u32, action: StashAction) {
        let target = ScmTarget::Stash(index, action);
        match action {
            StashAction::Apply => self.scm_submit(
                ScmOp::StashApply { index, pop: false },
                "Applying stash\u{2026}",
                "Apply Stash",
                target,
            ),
            StashAction::Pop => self.scm_submit(
                ScmOp::StashApply { index, pop: true },
                "Popping stash\u{2026}",
                "Pop Stash",
                target,
            ),
            StashAction::Drop => {
                self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                    title: format!("Drop stash@{{{index}}}?"),
                    message: Some("Its changes are lost. This can't be undone.".to_owned()),
                    warning: None,
                    buttons: vec![
                        DialogButton::new("Drop", ButtonKind::Danger),
                        DialogButton::new("Cancel", ButtonKind::Secondary),
                    ],
                    cancel: 1,
                    dont_ask: None,
                    purpose: ScmConfirm::DropStash { index },
                }));
                self.schedule_redraw();
            }
        }
    }

    /// A file of an expanded stash: its diff against the stash's base.
    pub(super) fn scm_stash_file_click(&mut self, stash: u32, file: u32) {
        let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        let Some(path) = self
            .sidebar
            .scm
            .stash_files
            .get(&stash)
            .and_then(|f| f.get(file as usize))
            .cloned()
        else {
            return;
        };
        self.open_diff(root, path, None, DiffMode::Stash { index: stash }, None);
    }

    /// Loads the graph from its first page, empty until then (another repo or
    /// a new scope).
    pub(super) fn scm_graph_reload(&mut self) {
        self.sidebar.scm.graph.reset();
        self.scm_graph_request();
    }

    /// Reads the loaded part of the graph again: its rows stay until the new
    /// ones arrive.
    pub(super) fn scm_graph_refresh(&mut self) {
        let graph = &mut self.sidebar.scm.graph;
        if graph.collapsed || graph.rows.is_empty() {
            return self.scm_graph_reload();
        }
        // The answer to an older request no longer counts.
        graph.loading = None;
        graph.reloading = true;
        self.scm_graph_request();
    }

    /// Asks for the next page of the graph.
    fn scm_graph_request(&mut self) {
        let Some(repo) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        let graph = &self.sidebar.scm.graph;
        if graph.loading.is_some() || graph.collapsed {
            return;
        }
        let page = self.settings.config.source_control.graph_page_size as usize;
        let (skip, count, lanes) = if graph.reloading {
            let count = graph.rows.len().min(GRAPH_RELOAD_MAX).max(page);
            (0, count, crate::scm::graph::LaneState::default())
        } else {
            (graph.rows.len(), page, graph.lanes.clone())
        };
        let op = ScmOp::GraphPage {
            scope: graph.scope,
            has_upstream: self
                .repo_info
                .as_ref()
                .is_some_and(|i| i.upstream.is_some()),
            skip,
            count,
            lanes,
        };
        let id = self.scm_worker.submit(repo, op);
        self.sidebar.scm.graph.loading = Some(id);
        self.schedule_redraw();
    }

    /// The next page when the scroll nears the end of the loaded rows.
    pub(super) fn scm_graph_more(&mut self) {
        if self.sidebar.scm.graph.wants_more() {
            self.scm_graph_request();
        }
    }

    /// A click on a commit of the Graph: its files open under it (listed
    /// the first time), or close.
    pub(super) fn scm_graph_row_click(&mut self, index: u32) {
        let graph = &mut self.sidebar.scm.graph;
        let Some(row) = graph.rows.get(index as usize) else {
            return;
        };
        let hash = row.hash.clone();
        let merge = row.parents.len() > 1;
        if graph.expanded.as_deref() == Some(hash.as_str()) {
            graph.expanded = None;
        } else {
            graph.expanded = Some(hash.clone());
            if !graph.files.contains_key(&hash) {
                self.scm_submit(
                    ScmOp::CommitFiles { hash, merge },
                    "",
                    "Read Commit",
                    ScmTarget::Panel,
                );
            }
        }
        self.schedule_redraw();
    }

    /// A file of the expanded commit: its diff against the first parent.
    pub(super) fn scm_graph_file_click(&mut self, commit: u32, file: u32) {
        let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        let graph = &self.sidebar.scm.graph;
        let Some(row) = graph.rows.get(commit as usize) else {
            return;
        };
        let Some(f) = graph
            .files
            .get(&row.hash)
            .and_then(|f| f.get(file as usize))
        else {
            return;
        };
        let Some(hash) = crate::files::diff::CommitId::new(&row.hash) else {
            return;
        };
        let (path, old_path) = (f.path.clone(), f.old_path.clone());
        self.open_diff(root, path, old_path, DiffMode::Commit { hash }, None);
    }

    /// A button of the Graph bar.
    pub(super) fn scm_graph_button(&mut self, button: GraphButton) {
        match button {
            GraphButton::Scope(scope) => {
                if self.sidebar.scm.graph.scope != scope {
                    self.sidebar.scm.graph.scope = scope;
                    self.scm_graph_reload();
                }
            }
            GraphButton::Fetch => self.scm_fetch(false, false),
            GraphButton::Pull => self.scm_remote_op(RemoteNeed::Pull { rebase: false }),
            GraphButton::Push => self.scm_remote_op(RemoteNeed::Push {
                force_with_lease: false,
            }),
            GraphButton::Refresh => self.scm_graph_refresh(),
            GraphButton::Fold => {
                let graph = &mut self.sidebar.scm.graph;
                graph.collapsed = !graph.collapsed;
                if !graph.collapsed && graph.rows.is_empty() {
                    self.scm_graph_reload();
                }
            }
        }
        self.schedule_redraw();
    }

    /// Dragging the Graph's top edge to `y` (physical pixels).
    pub(super) fn scm_graph_resize_to(&mut self, start_y: f32, start_h: f32, y: f32) {
        let zoom = self.settings.config.layout.tools_zoom;
        let scale = (self.effective_ui_scale() * zoom).max(0.1);
        let graph = &mut self.sidebar.scm.graph;
        graph.height = (start_h + (start_y - y) / scale).max(crate::ui::scm::graph::MIN_HEIGHT);
        self.schedule_redraw();
    }

    /// Whether the panel knows its repo; if not, it opens on Source Control
    /// (the repo loads) and a toast asks to run the command again.
    fn scm_repo_ready(&mut self) -> bool {
        if self.changes.is_some() && self.repo_info.is_some() {
            return true;
        }
        if !(self.tools_visible() && self.tools_tab == crate::ui::sidebar::ToolsTab::Changes) {
            self.open_tools(crate::ui::sidebar::ToolsTab::Changes);
        }
        let message = if self.changes_answered && self.changes.is_none() {
            "Not a git repository: initialize or clone one in Source Control"
        } else {
            "Source Control is reading the repository: run the command again"
        };
        self.push_toast(ToastKind::Info, message.to_owned());
        false
    }

    /// A Source Control action (shortcut or palette, SPEC 17).
    pub(super) fn git_action(&mut self, action: crate::bindings::Action) {
        use crate::bindings::Action;
        if action == Action::GitOutput {
            return self.open_git_output();
        }
        if !self.scm_repo_ready() {
            return;
        }
        match action {
            Action::GitCommit => self.scm_commit(false),
            Action::GitCheckout => self.open_branch_picker(),
            Action::GitSync => self.scm_sync(),
            Action::GitFetch => self.scm_fetch(false, false),
            Action::GitGenerateMessage => self.ai_generate(),
            _ => {}
        }
    }

    /// A palette-only Source Control command (SPEC 17).
    pub(super) fn git_command(&mut self, command: crate::ui::palette::GitCommand) {
        use crate::ui::palette::GitCommand;
        match command {
            GitCommand::InitRepository => return self.scm_init(),
            GitCommand::Clone => return self.scm_clone(),
            _ => {}
        }
        if !self.scm_repo_ready() {
            return;
        }
        match command {
            GitCommand::CommitAmend => self.scm_commit(true),
            GitCommand::UndoLastCommit => self.scm_undo_last_commit(false),
            GitCommand::CreateBranch => self.open_branch_picker_for(ScmMenuAction::BranchCreate),
            GitCommand::Pull => self.scm_remote_op(RemoteNeed::Pull { rebase: false }),
            GitCommand::Push => self.scm_remote_op(RemoteNeed::Push {
                force_with_lease: false,
            }),
            GitCommand::Stash => {
                self.prompt = Prompt::BranchPicker(Box::new(BranchPicker::stash_message(false)));
                self.schedule_redraw();
            }
            GitCommand::PopLatestStash => {
                let has = self
                    .repo_info
                    .as_ref()
                    .is_some_and(|i| !i.stashes.is_empty());
                if has {
                    self.scm_stash_action(0, StashAction::Pop);
                } else {
                    self.push_toast(ToastKind::Info, "No stash to pop".to_owned());
                }
            }
            GitCommand::PublishRepository => self.scm_publish_repo(),
            GitCommand::InitRepository | GitCommand::Clone => {}
        }
    }

    /// «Initialize Repository»: `git init` in the focused terminal's folder.
    pub(super) fn scm_init(&mut self) {
        let Some(dir) = self.active_tab().and_then(|t| t.cwd.clone()) else {
            self.push_toast(
                ToastKind::Warning,
                "No folder: the shell did not report its directory".to_owned(),
            );
            return;
        };
        self.scm_submit_in(
            dir.clone(),
            ScmOp::Init { dir },
            "Initializing\u{2026}",
            "Initialize Repository",
            ScmTarget::Panel,
            ScmFollow::None,
        );
    }

    /// «Clone Repository»: the URL first.
    pub(super) fn scm_clone(&mut self) {
        let picker = BranchPicker::for_repo(PickPurpose::Clone, "");
        self.prompt = Prompt::BranchPicker(Box::new(picker));
        self.schedule_redraw();
    }

    /// The native folder dialog for the clone of `url` (awaited off the UI
    /// thread). Without a dialog (Linux without the portal): the focused
    /// terminal's folder.
    fn pick_clone_folder(&mut self, url: String) {
        let proxy = self.proxy.clone();
        let fallback = self.active_tab().and_then(|t| t.cwd.clone());
        #[cfg(not(target_os = "linux"))]
        let future = {
            let _ = &fallback;
            let mut dialog = rfd::AsyncFileDialog::new().set_title("Clone into\u{2026}");
            if let Some(window) = self.window.as_deref() {
                dialog = dialog.set_parent(window);
            }
            dialog.pick_folder()
        };
        let spawned = std::thread::Builder::new()
            .name("clone-dialog".to_owned())
            .spawn(move || {
                #[cfg(not(target_os = "linux"))]
                let dir = pollster::block_on(future).map(|h| h.path().to_path_buf());
                #[cfg(target_os = "linux")]
                let dir = if crate::ui::settings::transfer::portal_available() {
                    let future = rfd::AsyncFileDialog::new()
                        .set_title("Clone into\u{2026}")
                        .pick_folder();
                    pollster::block_on(future).map(|h| h.path().to_path_buf())
                } else {
                    fallback
                };
                let _ = proxy.send_event(crate::event::UserEvent::ScmCloneFolder { url, dir });
            });
        if let Err(err) = spawned {
            log::warn!("clone: cannot start the folder dialog: {err}");
        }
    }

    /// The clone's folder was chosen: clone there.
    pub(super) fn scm_clone_into(&mut self, url: String, dir: Option<PathBuf>) {
        let Some(dest) = dir else {
            return;
        };
        self.scm_submit_in(
            dest.clone(),
            ScmOp::Clone { url, dest },
            "Cloning\u{2026}",
            "Clone",
            ScmTarget::Panel,
            ScmFollow::None,
        );
    }

    /// «Publish Repository»: name (the folder's by default), description,
    /// visibility.
    pub(super) fn scm_publish_repo(&mut self) {
        let name = self
            .changes
            .as_ref()
            .and_then(|c| c.repo_root.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let picker = BranchPicker::for_repo(PickPurpose::Publish, &name);
        self.prompt = Prompt::BranchPicker(Box::new(picker));
        self.schedule_redraw();
    }

    /// The stash list changed: listed files and opened entries start over
    /// (the indices moved).
    pub(super) fn scm_stashes_changed(&mut self) {
        self.sidebar.scm.stash_expanded.clear();
        self.sidebar.scm.stash_files.clear();
    }

    /// Continue or Abort of the merge/rebase banner.
    pub(super) fn scm_continue(&mut self, abort: bool) {
        if abort {
            self.scm_submit(
                ScmOp::Abort,
                "Aborting\u{2026}",
                "Abort",
                ScmTarget::Operation,
            );
        } else {
            self.scm_submit(
                ScmOp::Continue,
                "Continuing\u{2026}",
                "Continue",
                ScmTarget::Operation,
            );
        }
    }

    /// The branch picker for one of the `…` › Branch items.
    fn open_branch_picker_for(&mut self, action: ScmMenuAction) {
        let Some(info) = &self.repo_info else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let picker = match action {
            ScmMenuAction::BranchCreate => BranchPicker::create(info, now, false),
            ScmMenuAction::BranchCreateFrom => BranchPicker::create(info, now, true),
            ScmMenuAction::BranchRename => {
                BranchPicker::for_branches(info, now, PickPurpose::Rename)
            }
            ScmMenuAction::BranchDelete => {
                BranchPicker::for_branches(info, now, PickPurpose::Delete)
            }
            ScmMenuAction::MergeInto => BranchPicker::for_merge(info, now, PickPurpose::Merge),
            ScmMenuAction::RebaseOnto => BranchPicker::for_merge(info, now, PickPurpose::Rebase),
            _ => return,
        };
        self.prompt = Prompt::BranchPicker(Box::new(picker));
        self.schedule_redraw();
    }

    /// Checks out `target` in the panel's repo.
    fn scm_checkout(&mut self, target: String, mode: CheckoutMode) {
        self.scm_submit_then(
            ScmOp::Checkout {
                target: target.clone(),
                mode,
            },
            "Checking out\u{2026}",
            "Checkout",
            ScmTarget::Panel,
            ScmFollow::Checkout(target),
        );
    }

    /// Keys of the branch picker: typing filters, `↑`/`↓` move, `Enter`
    /// accepts, `Esc` goes back a step or closes.
    pub(super) fn branch_picker_key(&mut self, event: &KeyEvent) {
        if event.state != winit::event::ElementState::Pressed {
            return;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let Prompt::BranchPicker(picker) = &mut self.prompt else {
            return;
        };
        let outcome = match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                if !picker.back() {
                    self.prompt = Prompt::None;
                }
                None
            }
            Key::Named(NamedKey::ArrowUp) => {
                picker.move_by(-1);
                None
            }
            Key::Named(NamedKey::ArrowDown) => {
                picker.move_by(1);
                None
            }
            Key::Named(NamedKey::PageUp) => {
                picker.move_by(-(branch_picker::MAX_VISIBLE_ROWS as isize));
                None
            }
            Key::Named(NamedKey::PageDown) => {
                picker.move_by(branch_picker::MAX_VISIBLE_ROWS as isize);
                None
            }
            Key::Named(NamedKey::Enter) => Some(picker.accept()),
            Key::Named(NamedKey::Backspace) => {
                picker.backspace(Reach::of(mods));
                None
            }
            _ => {
                if let Some(text) = event
                    .text
                    .as_ref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                    && !mods.ctrl()
                    && !mods.super_key()
                {
                    picker.type_text(text);
                }
                None
            }
        };
        if let Some(outcome) = outcome {
            self.branch_picker_outcome(outcome);
        }
        self.schedule_redraw();
    }

    /// A left press while the picker is open: a row is accepted, outside
    /// the modal closes it.
    pub(super) fn branch_picker_press(&mut self, pos: [f32; 2]) {
        let hit = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| h.id);
        let Prompt::BranchPicker(picker) = &mut self.prompt else {
            return;
        };
        if let Some(crate::ui::state::WidgetId::BranchPickerItem(vis)) = hit {
            picker.selected = vis as usize;
            let outcome = picker.accept();
            self.branch_picker_outcome(outcome);
            return;
        }
        if !picker.modal_rect.contains(pos[0], pos[1]) {
            self.prompt = Prompt::None;
        }
        self.schedule_redraw();
    }

    /// Writes `value` at `path` of `config.json` (through `settings-worker`).
    pub(super) fn set_config_value(&mut self, path: &str, value: serde_json::Value) {
        let patch = crate::config::patch::ConfigPatch::Set {
            path: crate::config::patch::parse_path(path),
            value,
        };
        match &self.settings_worker {
            Some(worker) => worker.send(crate::ui::settings::worker::SettingsJob::Patch(patch)),
            None => log::warn!("no config directory; {path} not saved"),
        }
    }

    /// A button of the open Source Control question (`0` confirms).
    pub(super) fn scm_confirm_button(&mut self, button: u8) {
        if button == confirm_dialog::DONT_ASK {
            if let Prompt::ScmConfirm(dialog) = &mut self.prompt {
                dialog.toggle_dont_ask();
            }
            self.schedule_redraw();
            return;
        }
        if button == confirm_dialog::SURFACE {
            return;
        }
        let Prompt::ScmConfirm(dialog) = std::mem::replace(&mut self.prompt, Prompt::None) else {
            return;
        };
        // The list gets the keyboard back (not after a diff window's hunk).
        let from_diff = matches!(
            dialog.purpose,
            ScmConfirm::Discard {
                target: ScmTarget::Panel,
                ..
            } | ScmConfirm::DiscardHunk(_)
        );
        self.prompt = if from_diff {
            Prompt::None
        } else {
            Prompt::ScmList
        };
        self.schedule_redraw();
        // The gh questions: their second button is «Add Remote…».
        if button == 1
            && matches!(
                dialog.purpose,
                ScmConfirm::GhMissing | ScmConfirm::GhSignedOut
            )
        {
            self.prompt = Prompt::None;
            if let Some(info) = &self.repo_info {
                let picker = BranchPicker::for_remotes(info, PickPurpose::AddRemote);
                self.prompt = Prompt::BranchPicker(Box::new(picker));
            }
            return;
        }
        // «Migrate Changes» of the checkout question.
        if button == 1
            && let ScmConfirm::CheckoutClash { target } = &dialog.purpose
        {
            self.scm_checkout(target.clone(), CheckoutMode::Migrate);
            return;
        }
        // «Always» of the smart commit question: stage and commit from
        // now on without asking.
        if button == 1
            && let ScmConfirm::SmartCommit { message, then } = &dialog.purpose
        {
            self.set_config_value(
                "source_control.smart_commit",
                serde_json::Value::String("always".to_owned()),
            );
            self.settings.config.source_control.smart_commit = SmartCommit::Always;
            if let Some(repo) = self.changes.as_ref().map(|c| c.repo_root.clone()) {
                self.scm_send_commit(repo, message.clone(), false, true, *then);
            }
            return;
        }
        if button != 0 {
            return;
        }
        let dont_ask = dialog.dont_ask();
        if dont_ask {
            self.set_config_value(
                "source_control.confirm_discard",
                serde_json::Value::Bool(false),
            );
            self.settings.config.source_control.confirm_discard = false;
        }
        match dialog.purpose {
            ScmConfirm::DiscardHunk(hunk) => self.discard_edited_hunk(hunk),
            ScmConfirm::SaveFirst(request) => {
                let mut saving = false;
                for (pane, index, _) in self.scm_unsaved(&request) {
                    saving |= self.save_exactly(pane, index);
                }
                if saving {
                    self.editor_after_save = Some(AfterSave::Scm(request));
                } else {
                    self.scm_send(request);
                }
            }
            ScmConfirm::Discard {
                op: ScmOp::Hunk { hunk, action, .. },
                ..
            } => self.press_hunk(hunk, action, false),
            ScmConfirm::Discard { op, target } => {
                self.scm_submit(op, "Discarding\u{2026}", "Discard", target);
            }
            ScmConfirm::SmartCommit { message, then } => {
                if let Some(repo) = self.changes.as_ref().map(|c| c.repo_root.clone()) {
                    self.scm_send_commit(repo, message, false, true, then);
                }
            }
            ScmConfirm::ForcePush { remote } => self.scm_run_remote(
                RemoteNeed::Push {
                    force_with_lease: true,
                },
                remote,
            ),
            ScmConfirm::GhMissing => {
                let _ = open::that_detached("https://cli.github.com");
            }
            ScmConfirm::GhSignedOut => {
                if let Some(repo) = self.changes.as_ref().map(|c| c.repo_root.clone()) {
                    self.run_in_terminal(repo, "gh auth login".to_owned());
                }
            }
            ScmConfirm::DeleteTag { name } => self.scm_submit(
                ScmOp::DeleteTag { name },
                "Deleting tag\u{2026}",
                "Delete Tag",
                ScmTarget::Panel,
            ),
            ScmConfirm::DropStash { index } => self.scm_submit(
                ScmOp::StashDrop { index },
                "Dropping stash\u{2026}",
                "Drop Stash",
                ScmTarget::Stash(index, StashAction::Drop),
            ),
            ScmConfirm::RemoveRemote { name } => self.scm_submit(
                ScmOp::RemoveRemote { name },
                "Removing remote\u{2026}",
                "Remove Remote",
                ScmTarget::Panel,
            ),
            ScmConfirm::UndoPublished => self.scm_undo_last_commit(true),
            ScmConfirm::CheckoutClash { target } => {
                self.scm_checkout(target, CheckoutMode::StashFirst);
            }
            ScmConfirm::ForceDelete { name } => self.scm_delete_branch(name, true),
        }
    }

    /// Keys of the open question: `Enter` confirms, `Esc` cancels, `Space`
    /// toggles `Don't ask again`.
    pub(super) fn scm_confirm_key(&mut self, event: &KeyEvent) {
        if event.state != winit::event::ElementState::Pressed {
            return;
        }
        let Prompt::ScmConfirm(dialog) = &self.prompt else {
            return;
        };
        let cancel = dialog.cancel;
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.scm_confirm_button(0),
            Key::Named(NamedKey::Escape) => self.scm_confirm_button(cancel),
            Key::Named(NamedKey::Space) => self.scm_confirm_button(confirm_dialog::DONT_ASK),
            _ => {}
        }
    }

    fn scm_stage(&mut self, keys: &[RowKey], target: ScmTarget) {
        let paths = Self::scm_paths(keys);
        if !paths.is_empty() {
            self.scm_submit(ScmOp::Stage(paths), "Staging…", "Stage", target);
        }
    }

    fn scm_unstage(&mut self, keys: &[RowKey], target: ScmTarget) {
        let paths = Self::scm_paths(keys);
        if !paths.is_empty() {
            self.scm_submit(ScmOp::Unstage(paths), "Unstaging…", "Unstage", target);
        }
    }

    /// `UserEvent::ScmDone`: the spinner stops, a failure shows a toast
    /// with «Show Output», and what the operation changed is read again now,
    /// in every tab of its repository.
    pub(super) fn on_scm_done(&mut self, id: u64, repo: &Path, result: Result<ScmReply, ScmError>) {
        let mut pending = self
            .scm_pending
            .iter()
            .position(|p| p.id == id)
            .map(|i| self.scm_pending.remove(i));
        if pending.is_some() {
            self.bench_scm_done(result.is_ok());
        }
        if result.is_err() {
            // Only a failure of its queue leaves out what follows.
            if pending.as_ref().is_some_and(|p| p.queue == Queue::Index) {
                self.scm_worker.failure_seen(repo);
            }
            // Back to what git said, with what is still on its way.
            if self.scm_model.as_mut().is_some_and(|m| m.failed(id)) && self.changes.is_some() {
                self.show_changes();
            }
        }
        self.hunk_done(id, result.is_ok());
        if result == Err(ScmError::Skipped) {
            // The one that failed told about it, and asked for a read.
            self.schedule_redraw();
            return;
        }
        let failed = pending.as_mut().filter(|_| result.is_err());
        let (not_run, message_back) = failed
            .map(|p| (self.scm_not_run(p), self.scm_message_back(p)))
            .unwrap_or_default();
        let with_rest = |message: String| match &not_run {
            Some(rest) => format!("{message}. {rest}"),
            None => message,
        };
        let scope = pending.as_ref().map_or(RefreshScope::All, |p| p.scope);
        let touched = pending.as_ref().map(|p| p.touched.clone());
        let touched = touched.unwrap_or_default();
        if let (Err(err), true) = (&result, pending.as_ref().is_some_and(|p| p.quiet)) {
            log::info!("automatic fetch in {} failed: {err:?}", repo.display());
            self.refresh_after_action(repo, scope, touched);
            self.schedule_redraw();
            return;
        }
        match &result {
            Ok(ScmReply::Done) => {
                if let Some(ScmFollow::Committed { then, taken }) =
                    pending.as_ref().map(|p| &p.follow)
                {
                    if taken.is_none()
                        && let Some(draft) = self.sidebar.scm.drafts.get_mut(repo)
                    {
                        draft.clear();
                    }
                    self.scm_after_commit(repo, *then);
                }
                // The panel is hidden or about another repository: its next
                // answer will not bring the diffs of this one up to date.
                let answers = self.explorer_visible()
                    && self.changes.as_ref().is_some_and(|c| c.repo_root == repo);
                if !answers {
                    self.refresh_diffs();
                }
            }
            Ok(ScmReply::Undone { message }) => {
                let draft = self
                    .sidebar
                    .scm
                    .drafts
                    .entry(repo.to_path_buf())
                    .or_default();
                draft.set_text(message);
            }
            Ok(ScmReply::Graph { page, lanes }) => {
                let graph = &mut self.sidebar.scm.graph;
                if graph.loading == Some(id) {
                    graph.take_page(page.clone(), lanes.clone());
                }
                self.scm_graph_more();
                self.schedule_redraw();
                // A read: nothing to refresh.
                return;
            }
            Ok(ScmReply::CommitFiles { hash, files }) => {
                self.sidebar
                    .scm
                    .graph
                    .files
                    .insert(hash.clone(), files.clone());
                self.schedule_redraw();
                return;
            }
            Ok(ScmReply::Cloned { path }) => {
                // A terminal in the clone, in the active group.
                let group = self.current_group();
                let index = self.group_end(group);
                self.spawn_tab_at(
                    self.default_profile(),
                    Some(path.clone()),
                    super::tabs_ui::SpawnSlot {
                        index,
                        custom_title: None,
                    },
                );
            }
            Ok(ScmReply::StashFiles { index, files }) => {
                self.sidebar.scm.stash_files.insert(*index, files.clone());
            }
            Ok(ScmReply::ConfirmUndoPublished) => {
                self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                    title: "Undo a pushed commit?".to_owned(),
                    message: Some(
                        "The last commit is already on a remote branch. Undoing it here \
                         rewrites your branch; pushing again will need a force push."
                            .to_owned(),
                    ),
                    warning: None,
                    buttons: vec![
                        DialogButton::new("Undo Commit", ButtonKind::Danger),
                        DialogButton::new("Cancel", ButtonKind::Secondary),
                    ],
                    cancel: 1,
                    dont_ask: None,
                    purpose: ScmConfirm::UndoPublished,
                }));
            }
            Err(_) => {
                let graph = &mut self.sidebar.scm.graph;
                if graph.loading == Some(id) {
                    graph.loading = None;
                    graph.reloading = false;
                }
            }
        }
        // Their dialog says nothing of the rest.
        if let (Err(ScmError::WouldOverwrite | ScmError::NotFullyMerged), Some(rest)) =
            (&result, &not_run)
        {
            self.toasts.push_with_action(
                ToastKind::Warning,
                rest.clone(),
                message_back.clone(),
                Instant::now(),
            );
        }
        if let (Err(ScmError::WouldOverwrite), Some(ScmFollow::Checkout(target))) =
            (&result, pending.as_ref().map(|p| &p.follow))
        {
            self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                title: format!("Checkout to \u{201c}{target}\u{201d}?"),
                message: Some(
                    "Your local changes would be overwritten by the checkout. Stash them \
                     first, or take them to the other branch."
                        .to_owned(),
                ),
                warning: None,
                buttons: vec![
                    DialogButton::new("Stash & Checkout", ButtonKind::Primary),
                    DialogButton::new("Migrate Changes", ButtonKind::Secondary),
                    DialogButton::new("Cancel", ButtonKind::Secondary),
                ],
                cancel: 2,
                dont_ask: None,
                purpose: ScmConfirm::CheckoutClash {
                    target: target.clone(),
                },
            }));
            self.refresh_after_action(repo, scope, touched);
            self.schedule_redraw();
            return;
        }
        if let (Err(ScmError::NotFullyMerged), Some(ScmFollow::DeleteBranch(name))) =
            (&result, pending.as_ref().map(|p| &p.follow))
        {
            self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                title: format!("Delete \u{201c}{name}\u{201d} anyway?"),
                message: Some(
                    "The branch is not fully merged: its commits that are on no other \
                     branch will be lost."
                        .to_owned(),
                ),
                warning: None,
                buttons: vec![
                    DialogButton::new("Delete Branch", ButtonKind::Danger),
                    DialogButton::new("Cancel", ButtonKind::Secondary),
                ],
                cancel: 1,
                dont_ask: None,
                purpose: ScmConfirm::ForceDelete { name: name.clone() },
            }));
            self.schedule_redraw();
            return;
        }
        if let Err(err @ (ScmError::GhMissing | ScmError::GhSignedOut)) = &result {
            let missing = *err == ScmError::GhMissing;
            self.prompt = Prompt::ScmConfirm(Box::new(ConfirmDialog {
                title: if missing {
                    "Publishing needs the GitHub CLI".to_owned()
                } else {
                    "Sign in to GitHub first".to_owned()
                },
                message: Some(if missing {
                    "Publish Repository creates the GitHub repository with the GitHub CLI \
                     (gh). Install it from cli.github.com, sign in with \u{201c}gh auth \
                     login\u{201d} and publish again, or add a remote of any host by hand."
                        .to_owned()
                } else {
                    "The GitHub CLI (gh) is installed but not signed in. Sign in in a \
                     terminal, then publish again, or add a remote by hand."
                        .to_owned()
                }),
                warning: None,
                buttons: vec![
                    DialogButton::new(
                        if missing {
                            "Open cli.github.com"
                        } else {
                            "Sign in with gh"
                        },
                        ButtonKind::Primary,
                    ),
                    DialogButton::new("Add Remote\u{2026}", ButtonKind::Secondary),
                    DialogButton::new("Cancel", ButtonKind::Secondary),
                ],
                cancel: 2,
                dont_ask: None,
                purpose: if missing {
                    ScmConfirm::GhMissing
                } else {
                    ScmConfirm::GhSignedOut
                },
            }));
            self.schedule_redraw();
            return;
        }
        if let Err(ScmError::HunkMismatch) = &result {
            // The diff was out of date: compute it again.
            let message = with_rest(super::diff_ui::HUNK_CHANGED.to_owned());
            let now = Instant::now();
            self.toasts
                .push_with_action(ToastKind::Info, message, message_back, now);
            self.refresh_diffs();
            self.refresh_after_action(repo, scope, touched);
            self.schedule_redraw();
            return;
        }
        // Missing credentials or a network timeout: sign in in a terminal.
        let terminal = match (&result, pending.as_ref()) {
            (Err(ScmError::AuthRequired { command }), _) => Some(shell_line(command)),
            (Err(ScmError::Timeout), Some(p)) => p.network.clone(),
            _ => None,
        };
        if let Some(command) = terminal {
            let verb = pending.as_ref().map_or("Git operation", |p| p.verb);
            let reason = match &result {
                Err(ScmError::Timeout) => "it took too long and was stopped",
                _ => "git needs your credentials",
            };
            self.toasts.push_with_action(
                ToastKind::Error,
                with_rest(format!("{verb} failed: {reason}")),
                message_back.or_else(|| {
                    Some(ToastAction::RunInTerminal {
                        dir: repo.to_path_buf(),
                        command,
                    })
                }),
                Instant::now(),
            );
            self.refresh_after_action(repo, scope, touched);
            self.schedule_redraw();
            return;
        }
        if let Err(ScmError::Conflicts) = &result {
            // Not a failure: the flow goes on in Merge Changes.
            let verb = pending.as_ref().map_or("Git", |p| p.verb);
            self.toasts.push_with_action(
                ToastKind::Warning,
                with_rest(format!(
                    "{verb} stopped on conflicts: resolve them in Merge Changes"
                )),
                message_back,
                Instant::now(),
            );
            self.refresh_after_action(repo, scope, touched);
            self.schedule_redraw();
            return;
        }
        if let Err(err) = &result {
            log::debug!("scm operation {id} in {} failed: {err:?}", repo.display());
            let verb = pending.as_ref().map_or("Git operation", |p| p.verb);
            let message = with_rest(format!("{verb} failed: {err}"));
            self.toasts.push_with_action(
                ToastKind::Error,
                message,
                message_back.or(Some(ToastAction::ShowGitOutput)),
                Instant::now(),
            );
        }
        let keep_spinning = pending.as_ref().is_some_and(|p| !p.optimistic)
            && matches!(result, Ok(ScmReply::Done | ScmReply::Undone { .. }))
            && self.explorer_visible()
            && self.sidebar.files.tree.is_some();
        if keep_spinning && let Some(mut p) = pending {
            p.awaiting_refresh = true;
            p.network = None;
            self.scm_pending.push(p);
        }
        let generation = self.refresh_after_action(repo, scope, touched);
        if let Some(model) = self.scm_model.as_mut().filter(|_| result.is_ok()) {
            model.succeeded(id, generation);
        }
        self.schedule_redraw();
    }

    /// A click on a toast's link.
    pub(super) fn toast_action(&mut self, id: u64) {
        let Some(action) = self.toasts.action_of(id) else {
            return;
        };
        self.toasts.dismiss(id);
        match action {
            ToastAction::ShowGitOutput => self.open_git_output(),
            ToastAction::RunInTerminal { dir, command } => self.run_in_terminal(dir, command),
            ToastAction::RestoreMessage { repo, message } => {
                let draft = self.sidebar.scm.drafts.entry(repo).or_default();
                draft.set_text(&message);
            }
            ToastAction::OpenExtensions => self.ensure_extensions_view(),
            ToastAction::OpenGuide(url) => {
                if let Err(err) = open::that_detached(url) {
                    log::warn!("cannot open {url}: {err}");
                }
            }
        }
        self.schedule_redraw();
    }

    /// A click on file row `id`: selects it (`Ctrl`/`Cmd` toggles, `Shift`
    /// extends) and gives the list the keyboard. A plain click opens its
    /// diff, as in Changes.
    pub(super) fn scm_file_click(&mut self, id: u32) {
        let Some(key) = self.scm_key_of(id) else {
            return;
        };
        let (index, staged) = row_of_id(id);
        let mods = Mods::from_winit(&self.modifiers);
        let toggle = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.ctrl()
        };
        let mode = if mods.shift() {
            ClickMode::Range
        } else if toggle {
            ClickMode::Toggle
        } else {
            ClickMode::Single
        };
        let (_, order) = self.scm_rows();
        self.sidebar.scm.click(key, mode, &order);
        self.prompt = Prompt::ScmList;
        if mode == ClickMode::Single {
            // A conflicted file opens with its markers; the rest, the diff.
            let conflict = self.changes.as_ref().and_then(|c| {
                let f = c.files.get(index)?;
                (f.unstaged == Some(crate::git::ChangeKind::Conflict))
                    .then(|| c.repo_root.join(&f.path))
            });
            match conflict {
                Some(path) => self.open_file(path),
                None => self.open_change(index, staged),
            }
        }
        self.schedule_redraw();
    }

    /// A button of a hovered file row (it applies to the selection when the
    /// row is selected).
    pub(super) fn scm_row_action(&mut self, id: u32, action: ScmRowAction) {
        let Some(key) = self.scm_key_of(id) else {
            return;
        };
        match action {
            ScmRowAction::OpenFile => {
                if let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone()) {
                    self.open_file(root.join(&key.path));
                }
            }
            ScmRowAction::Stage => {
                let targets = self.scm_targets(&key);
                self.scm_stage(&targets, ScmTarget::Row(key, action));
            }
            ScmRowAction::Unstage => {
                let targets = self.scm_targets(&key);
                self.scm_unstage(&targets, ScmTarget::Row(key, action));
            }
            ScmRowAction::Discard => {
                let targets = self.scm_targets(&key);
                self.scm_request_discard(&targets, false, ScmTarget::Row(key, action));
            }
            ScmRowAction::AcceptOurs | ScmRowAction::AcceptTheirs => {
                let side = if action == ScmRowAction::AcceptOurs {
                    ConflictSide::Ours
                } else {
                    ConflictSide::Theirs
                };
                self.scm_take_side(&key, side, ScmTarget::Row(key.clone(), action));
            }
            ScmRowAction::MarkResolved => {
                let targets = self.scm_targets(&key);
                self.scm_mark_resolved(&targets, ScmTarget::Row(key, action));
            }
        }
    }

    /// A button of a hovered section header.
    pub(super) fn scm_section_action(&mut self, action: ScmSectionAction) {
        match action {
            ScmSectionAction::Stage => self.scm_submit(
                ScmOp::StageAll,
                "Staging…",
                "Stage All",
                ScmTarget::Section(ScmSection::Changes, action),
            ),
            ScmSectionAction::Unstage => self.scm_submit(
                ScmOp::UnstageAll,
                "Unstaging…",
                "Unstage All",
                ScmTarget::Section(ScmSection::Staged, action),
            ),
            ScmSectionAction::Discard => {
                let target = ScmTarget::Section(ScmSection::Changes, action);
                self.scm_request_discard(&[], true, target);
            }
        }
    }

    /// A click on a section header folds or unfolds it.
    pub(super) fn scm_toggle_section(&mut self, section: ScmSection) {
        self.sidebar.scm.toggle_section(section);
        let (_, order) = self.scm_rows();
        self.sidebar.scm.retain_existing(&order);
        self.schedule_redraw();
    }

    /// «Refresh» of the repo header: statuses and changes, forced.
    pub(super) fn scm_refresh(&mut self) {
        self.refresh_all_git_statuses();
    }

    /// `UserEvent::RepoInfoUpdated`: kept when it answers the explorer's
    /// current root (it comes just before that root's `ChangesUpdated`).
    pub(super) fn on_repo_info_updated(
        &mut self,
        generation: u64,
        root: &Path,
        info: Option<crate::git::RepoInfo>,
    ) {
        if generation <= self.changes_generation {
            return;
        }
        if self
            .sidebar
            .files
            .tree
            .as_ref()
            .is_none_or(|t| t.root != root)
        {
            return;
        }
        self.bench_scm_answer(super::bench_scm::GitAnswer::RepoInfo);
        let stashes = |i: &Option<crate::git::RepoInfo>| i.as_ref().map(|i| i.stashes.clone());
        if stashes(&self.repo_info) != stashes(&info) {
            self.scm_stashes_changed();
        }
        let same = match (&self.repo_info, &info) {
            (Some(before), Some(now)) => before.same_history(now),
            (_, now) => now.is_none(),
        };
        self.repo_info = info;
        // Branches, tags or HEAD moved (or the first answer).
        if !same {
            self.scm_graph_refresh();
        }
    }

    /// New changes arrived.
    pub(super) fn scm_changes_arrived(&mut self) {
        // The AI button needs to know whether a key exists.
        self.ai_ask_key_status();
    }

    /// The context menu of file row `id` below `anchor`.
    pub(super) fn open_scm_row_menu(&mut self, id: u32, anchor: Rect) {
        let Some(key) = self.scm_key_of(id) else {
            return;
        };
        let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        let (index, staged) = row_of_id(id);
        let conflicted = self
            .changes
            .as_ref()
            .and_then(|c| c.files.get(index))
            .is_some_and(|f| f.unstaged == Some(crate::git::ChangeKind::Conflict));
        if conflicted {
            return self.open_conflict_menu(id, anchor, root, key);
        }
        let mut side = vec![
            if staged {
                MenuItem::new(
                    "Unstage",
                    Some(Icon::Minus),
                    FileMenuAction::Scm(ScmMenuAction::Unstage),
                )
            } else {
                MenuItem::new(
                    "Stage",
                    Some(Icon::Plus),
                    FileMenuAction::Scm(ScmMenuAction::Stage),
                )
            }
            .group(),
        ];
        if !staged {
            side.push(
                MenuItem::new(
                    "Discard Changes",
                    Some(Icon::Undo),
                    FileMenuAction::Scm(ScmMenuAction::Discard),
                )
                .danger(),
            );
        }
        let editor = format!("Open in {}", self.editor_name());
        let mut items = vec![
            MenuItem::new(
                "Open Changes",
                Some(Icon::GitCompare),
                FileMenuAction::OpenDiff,
            ),
            MenuItem::new("Open File", Some(Icon::FileText), FileMenuAction::Open),
            MenuItem::new(
                editor,
                Some(Icon::ExternalLink),
                FileMenuAction::OpenInEditor,
            ),
        ];
        items.extend(side);
        items.extend([
            MenuItem::new("Copy path", Some(Icon::Copy), FileMenuAction::CopyPath).group(),
            MenuItem::new("Copy relative path", None, FileMenuAction::CopyRelativePath),
            MenuItem::new(
                "Reveal in file manager",
                Some(Icon::FolderOpen),
                FileMenuAction::Reveal,
            )
            .group(),
            MenuItem::new(
                "Add to .gitignore",
                None,
                FileMenuAction::Scm(ScmMenuAction::AddToGitignore),
            ),
        ]);
        let editors = self.open_with_items(false, &mut items);
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: root.join(&key.path),
            relative: key.path,
            is_dir: false,
            change: Some((index, staged)),
            return_focus: MenuReturnFocus::None,
            line: None,
            editors,
            tab: None,
            link: None,
        });
    }

    /// The context menu of a conflicted file row.
    fn open_conflict_menu(&mut self, id: u32, anchor: Rect, root: PathBuf, key: RowKey) {
        let (index, staged) = row_of_id(id);
        let editor = format!("Open in {}", self.editor_name());
        let scm = |label: &str, icon: Option<Icon>, action| {
            MenuItem::new(label.to_owned(), icon, FileMenuAction::Scm(action))
        };
        let mut items = vec![
            MenuItem::new("Open", Some(Icon::FileText), FileMenuAction::Open),
            MenuItem::new(
                editor,
                Some(Icon::ExternalLink),
                FileMenuAction::OpenInEditor,
            ),
            scm(
                "Accept Ours",
                Some(Icon::ArrowLeft),
                ScmMenuAction::AcceptOurs,
            )
            .group(),
            scm(
                "Accept Theirs",
                Some(Icon::ArrowRight),
                ScmMenuAction::AcceptTheirs,
            ),
            scm(
                "Mark Resolved",
                Some(Icon::Check),
                ScmMenuAction::MarkResolved,
            ),
            MenuItem::new("Copy path", Some(Icon::Copy), FileMenuAction::CopyPath).group(),
            MenuItem::new("Copy relative path", None, FileMenuAction::CopyRelativePath),
        ];
        let editors = self.open_with_items(false, &mut items);
        self.show_context_menu(FileMenu {
            menu: ContextMenu::new(items, anchor),
            path: root.join(&key.path),
            relative: key.path,
            is_dir: false,
            change: Some((index, staged)),
            return_focus: MenuReturnFocus::None,
            line: None,
            editors,
            tab: None,
            link: None,
        });
    }

    /// A Source Control item of a row's context menu: on the selection
    /// when the row is selected.
    pub(super) fn scm_menu_action(&mut self, action: ScmMenuAction, change: Option<(usize, bool)>) {
        // The Commit button's and the header's items: not about a row.
        match action {
            ScmMenuAction::Commit => return self.scm_commit(false),
            ScmMenuAction::CommitAmend => return self.scm_commit(true),
            ScmMenuAction::UndoLastCommit => return self.scm_undo_last_commit(false),
            ScmMenuAction::ShowGitOutput => return self.open_git_output(),
            ScmMenuAction::BranchPublish => return self.scm_publish_branch(),
            ScmMenuAction::CommitPush => return self.scm_commit_then(false, CommitFollowUp::Push),
            ScmMenuAction::CommitSync => return self.scm_commit_then(false, CommitFollowUp::Sync),
            ScmMenuAction::Pull => return self.scm_remote_op(RemoteNeed::Pull { rebase: false }),
            ScmMenuAction::PullRebase => {
                return self.scm_remote_op(RemoteNeed::Pull { rebase: true });
            }
            ScmMenuAction::Push => {
                return self.scm_remote_op(RemoteNeed::Push {
                    force_with_lease: false,
                });
            }
            ScmMenuAction::PushForce => return self.scm_confirm_force_push(),
            ScmMenuAction::Fetch => return self.scm_fetch(false, false),
            ScmMenuAction::FetchPrune => return self.scm_fetch(true, false),
            ScmMenuAction::FetchAll => return self.scm_fetch(false, true),
            ScmMenuAction::Sync => return self.scm_sync(),
            ScmMenuAction::RemoteAdd
            | ScmMenuAction::RemoteRemove
            | ScmMenuAction::RemoteRename => {
                return self.open_remote_picker(action);
            }
            ScmMenuAction::BranchCreate
            | ScmMenuAction::BranchCreateFrom
            | ScmMenuAction::BranchRename
            | ScmMenuAction::BranchDelete
            | ScmMenuAction::MergeInto
            | ScmMenuAction::RebaseOnto => return self.open_branch_picker_for(action),
            ScmMenuAction::TagCreate | ScmMenuAction::TagDelete => {
                let Some(info) = &self.repo_info else {
                    return;
                };
                let purpose = if action == ScmMenuAction::TagCreate {
                    PickPurpose::CreateTag
                } else {
                    if info.tags.is_empty() {
                        self.push_toast(ToastKind::Info, "This repository has no tags".to_owned());
                        return;
                    }
                    PickPurpose::DeleteTag
                };
                self.prompt = Prompt::BranchPicker(Box::new(BranchPicker::for_tags(info, purpose)));
                self.schedule_redraw();
                return;
            }
            ScmMenuAction::TagPush => {
                return self.scm_submit(
                    ScmOp::PushTags,
                    "Pushing tags\u{2026}",
                    "Push Tags",
                    ScmTarget::Sync,
                );
            }
            ScmMenuAction::StashPush | ScmMenuAction::StashPushUntracked => {
                let untracked = action == ScmMenuAction::StashPushUntracked;
                self.prompt =
                    Prompt::BranchPicker(Box::new(BranchPicker::stash_message(untracked)));
                self.schedule_redraw();
                return;
            }
            ScmMenuAction::StashApplyLatest => {
                return self.scm_stash_action(0, StashAction::Apply);
            }
            ScmMenuAction::StashPopLatest => return self.scm_stash_action(0, StashAction::Pop),
            _ => {}
        }
        let Some((index, staged)) = change else {
            return;
        };
        let Some(path) = self
            .changes
            .as_ref()
            .and_then(|c| c.files.get(index))
            .map(|f| f.path.clone())
        else {
            return;
        };
        let key = RowKey { path, staged };
        let targets = self.scm_targets(&key);
        match action {
            ScmMenuAction::Stage => {
                self.scm_stage(&targets, ScmTarget::Row(key, ScmRowAction::Stage));
            }
            ScmMenuAction::Unstage => {
                self.scm_unstage(&targets, ScmTarget::Row(key, ScmRowAction::Unstage));
            }
            ScmMenuAction::Discard => {
                let target = ScmTarget::Row(key, ScmRowAction::Discard);
                self.scm_request_discard(&targets, false, target);
            }
            ScmMenuAction::Commit
            | ScmMenuAction::CommitAmend
            | ScmMenuAction::UndoLastCommit
            | ScmMenuAction::ShowGitOutput
            | ScmMenuAction::BranchCreate
            | ScmMenuAction::BranchCreateFrom
            | ScmMenuAction::BranchRename
            | ScmMenuAction::BranchDelete
            | ScmMenuAction::BranchPublish
            | ScmMenuAction::CommitPush
            | ScmMenuAction::CommitSync
            | ScmMenuAction::Pull
            | ScmMenuAction::PullRebase
            | ScmMenuAction::Push
            | ScmMenuAction::PushForce
            | ScmMenuAction::Fetch
            | ScmMenuAction::FetchPrune
            | ScmMenuAction::FetchAll
            | ScmMenuAction::Sync
            | ScmMenuAction::RemoteAdd
            | ScmMenuAction::RemoteRemove
            | ScmMenuAction::RemoteRename
            | ScmMenuAction::MergeInto
            | ScmMenuAction::RebaseOnto
            | ScmMenuAction::StashPush
            | ScmMenuAction::StashPushUntracked
            | ScmMenuAction::StashApplyLatest
            | ScmMenuAction::StashPopLatest
            | ScmMenuAction::TagCreate
            | ScmMenuAction::TagDelete
            | ScmMenuAction::TagPush => {}
            ScmMenuAction::AcceptOurs | ScmMenuAction::AcceptTheirs => {
                let (side, row) = if action == ScmMenuAction::AcceptOurs {
                    (ConflictSide::Ours, ScmRowAction::AcceptOurs)
                } else {
                    (ConflictSide::Theirs, ScmRowAction::AcceptTheirs)
                };
                self.scm_take_side(&key, side, ScmTarget::Row(key.clone(), row));
            }
            ScmMenuAction::MarkResolved => {
                let target = ScmTarget::Row(key, ScmRowAction::MarkResolved);
                self.scm_mark_resolved(&targets, target);
            }
            ScmMenuAction::AddToGitignore => {
                let paths = Self::scm_paths(&targets);
                self.scm_submit(
                    ScmOp::Ignore(paths),
                    "Updating .gitignore…",
                    "Add to .gitignore",
                    ScmTarget::Panel,
                );
            }
        }
    }

    /// Keys while the list has the keyboard: `↑`/`↓` (with `Shift` to
    /// extend), `PageUp`/`PageDown`, `Home`/`End`, `Enter` opens the
    /// cursor's diff, `Space` stages or unstages it (the selection when it
    /// is selected), `Shift+F10`/menu key opens its menu, `Esc` gives the
    /// keyboard back. Other keys run their shortcut.
    pub(super) fn scm_list_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let mods = Mods::from_winit(&self.modifiers);
        let (rows, order) = self.scm_rows();
        let panel = &mut self.sidebar.scm;
        let page = if panel.row_h > 0.0 {
            ((panel.list_rect.h / panel.row_h).floor() as isize - 1).max(1)
        } else {
            10
        };
        let cursor_index = panel.cursor.clone().and_then(|cursor| {
            let index = self
                .changes
                .as_ref()?
                .files
                .iter()
                .position(|f| f.path == cursor.path)?;
            Some((cursor, index))
        });
        let delta = match &event.logical_key {
            Key::Named(NamedKey::ArrowUp) => Some(-1),
            Key::Named(NamedKey::ArrowDown) => Some(1),
            Key::Named(NamedKey::PageUp) => Some(-page),
            Key::Named(NamedKey::PageDown) => Some(page),
            Key::Named(NamedKey::Home) => Some(isize::MIN / 2),
            Key::Named(NamedKey::End) => Some(isize::MAX / 2),
            Key::Named(NamedKey::Enter) => {
                if let Some((cursor, index)) = cursor_index {
                    self.open_change(index, cursor.staged);
                }
                None
            }
            Key::Named(NamedKey::Space) => {
                if let Some((cursor, _)) = cursor_index {
                    let targets = self.scm_targets(&cursor);
                    if cursor.staged {
                        let target = ScmTarget::Row(cursor, ScmRowAction::Unstage);
                        self.scm_unstage(&targets, target);
                    } else {
                        let target = ScmTarget::Row(cursor, ScmRowAction::Stage);
                        self.scm_stage(&targets, target);
                    }
                }
                None
            }
            Key::Named(NamedKey::Delete) => {
                if let Some((cursor, _)) = cursor_index {
                    let targets = self.scm_targets(&cursor);
                    let target = ScmTarget::Row(cursor, ScmRowAction::Discard);
                    self.scm_request_discard(&targets, false, target);
                }
                None
            }
            Key::Named(NamedKey::ContextMenu) | Key::Named(NamedKey::F10)
                if mods.shift()
                    || matches!(event.logical_key, Key::Named(NamedKey::ContextMenu)) =>
            {
                if let Some((cursor, index)) = cursor_index {
                    let id = crate::ui::scm::row_id(index, cursor.staged);
                    if let Some(anchor) = self
                        .ui_state
                        .rect_of(crate::ui::state::WidgetId::ScmFile(id))
                    {
                        self.open_scm_row_menu(id, anchor);
                    }
                }
                return;
            }
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                None
            }
            _ => {
                let base = event.key_without_modifiers();
                if let Some(action) = self.settings.keymap.lookup(&base, mods) {
                    self.perform(action, event_loop);
                }
                return;
            }
        };
        if let Some(delta) = delta {
            let panel = &mut self.sidebar.scm;
            panel.move_cursor(delta, mods.shift(), &order);
            if let Some(changes) = &self.changes {
                panel.ensure_cursor_visible(&rows, &changes.files);
            }
        }
        self.schedule_redraw();
    }

    /// «Show Git Output»: the log in a read-only window of the mosaic,
    /// scrolled to its end.
    pub(super) fn open_git_output(&mut self) {
        // Already open: it gets the focus.
        if let Some(id) = self
            .tabs
            .tabs()
            .iter()
            .find(|t| t.view.file().is_some_and(|v| v.git_output.is_some()))
            .map(|t| t.id)
        {
            self.focus_pane(id);
            self.schedule_redraw();
            return;
        }
        self.spawn_viewer_tab();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = tab.id.0;
        let mut view = FileView::new(
            PathBuf::from(GIT_OUTPUT_TITLE),
            GIT_OUTPUT_TITLE.to_owned(),
            0,
        );
        view.read_only = true;
        view.git_output = Some(0);
        let old = std::mem::replace(
            &mut tab.view,
            TabView::File(Box::new(EditorWindow::single(view))),
        );
        self.forget_highlights(old);
        self.ui_state.anims.remove(AnimKey::ViewerScroll(id));
        self.viewer_dragging = false;
        self.sync_git_output();
        if let Some(view) = self.active_tab_mut().and_then(|t| t.view.file_mut()) {
            view.scroll_line = view.max_scroll_line();
        }
        self.sync_watch();
        self.schedule_redraw();
    }

    /// Rebuilds open Git Output windows when the log has new entries; one at
    /// the end stays at the end.
    pub(super) fn sync_git_output(&mut self) {
        let last = output::last_seq();
        let stale = self.tabs.tabs().iter().any(|t| {
            t.view
                .file()
                .is_some_and(|v| v.git_output.is_some_and(|s| s != last))
        });
        if !stale {
            return;
        }
        let text = output::render_text(&output::entries(), crate::localtime::cached_offset_secs());
        self.viewer_request += 1;
        let doc_id = self.viewer_request;
        let path = PathBuf::from(GIT_OUTPUT_TITLE);
        let doc = document::from_text(doc_id, &path, text);
        for tab in self.tabs.tabs_mut() {
            let Some(view) = tab.view.file_mut() else {
                continue;
            };
            if view.git_output.is_none_or(|s| s == last) {
                continue;
            }
            let at_end = view.scroll_line + 1.0 >= view.max_scroll_line();
            view.apply_loaded(Ok(doc.clone()));
            view.highlight.reset();
            view.highlight.plain = true;
            view.git_output = Some(last);
            if at_end {
                view.scroll_line = view.max_scroll_line();
            }
        }
        self.schedule_redraw();
    }
}

/// The terminal command line of a network operation (for «Run in
/// Terminal» after a timeout); `None` for local ones.
fn network_command(op: &ScmOp) -> Option<String> {
    let line = match op {
        ScmOp::Fetch { remote, prune, all } => {
            let mut line = "git fetch".to_owned();
            if *prune {
                line.push_str(" --prune");
            }
            if *all {
                line.push_str(" --all");
            } else if let Some(remote) = remote {
                line.push_str(&format!(" {remote}"));
            }
            line
        }
        ScmOp::Pull { rebase, .. } => {
            if *rebase {
                "git pull --rebase".to_owned()
            } else {
                "git pull".to_owned()
            }
        }
        ScmOp::Push {
            force_with_lease, ..
        } => {
            if *force_with_lease {
                "git push --force-with-lease".to_owned()
            } else {
                "git push".to_owned()
            }
        }
        ScmOp::Sync => "git pull && git push".to_owned(),
        ScmOp::PublishBranch { name, remote } => format!("git push -u {remote} {name}"),
        _ => return None,
    };
    Some(line)
}

/// `args` as a command line: those with spaces quoted, credentials in URLs
/// redacted (the user types them in the terminal).
fn shell_line(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            let a = crate::scm::output::redact(a).into_owned();
            if a.contains(char::is_whitespace) {
                format!("\"{a}\"")
            } else {
                a
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{discard_texts, network_command, shell_line};
    use crate::scm::ops::ScmOp;

    #[test]
    fn terminal_lines_of_network_operations() {
        let line = shell_line(&[
            "git".to_owned(),
            "push".to_owned(),
            "https://me:tok@host/r.git".to_owned(),
            "my branch".to_owned(),
        ]);
        assert_eq!(line, "git push https://***@host/r.git \"my branch\"");
        let fetch = ScmOp::Fetch {
            remote: Some("up".to_owned()),
            prune: true,
            all: false,
        };
        assert_eq!(
            network_command(&fetch).as_deref(),
            Some("git fetch --prune up")
        );
        assert_eq!(
            network_command(&ScmOp::Sync).as_deref(),
            Some("git pull && git push")
        );
        assert_eq!(network_command(&ScmOp::StageAll), None);
    }

    #[test]
    fn discard_dialog_texts() {
        let (title, message, warning) = discard_texts(false, 1, 0, Some("a.rs"));
        assert_eq!(title, "Discard changes in \u{201c}a.rs\u{201d}?");
        assert_eq!(message, "This can't be undone.");
        assert_eq!(warning, None);

        let (_, _, warning) = discard_texts(false, 1, 1, Some("new.txt"));
        assert_eq!(
            warning.as_deref(),
            Some("This file is untracked and will be deleted permanently.")
        );

        let (title, _, warning) = discard_texts(false, 3, 2, None);
        assert_eq!(title, "Discard changes in 3 files?");
        assert_eq!(
            warning.as_deref(),
            Some("2 untracked files will be deleted permanently.")
        );

        let (title, _, warning) = discard_texts(true, 5, 1, None);
        assert_eq!(title, "Discard all changes?");
        assert_eq!(
            warning.as_deref(),
            Some("1 untracked file will be deleted permanently.")
        );
    }
}
