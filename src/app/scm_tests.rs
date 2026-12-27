//! The Source Control panel of a real [`App`] on a real repository.

use std::path::PathBuf;

use serde_json::json;

use super::App;
use super::scm_ui::CommitFollowUp;
use super::test_app::TestApp;
use crate::files::diff::DiffMode;
use crate::git::FileChange;
use crate::scm::testutil::TempRepo;
use crate::ui::scm::{RowKey, ScmRowAction, row_id};
use crate::ui::sidebar::ToolsTab;
use crate::ui::toast::ToastAction;

/// An app with its panel on `repo`, read and with its graph.
fn panel_on(repo: &TempRepo) -> Option<TestApp> {
    let test = TestApp::start(&[], json!({}))?;
    let root = repo.path().to_path_buf();
    test.run(move |app, _| {
        // Only what each test does reads the repository.
        app.files_watch_failed = true;
        let tab = app.active_tab_mut().expect("a tab");
        tab.cwd = Some(root.clone());
        tab.project_root = Some(root);
        app.open_tools(ToolsTab::Changes);
    });
    test.until("the repository", |app| {
        app.changes.is_some() && !app.sidebar.scm.graph.rows.is_empty()
    });
    Some(test)
}

fn file<'a>(app: &'a App, path: &str) -> Option<&'a FileChange> {
    app.changes.as_ref()?.files.iter().find(|f| f.path == path)
}

/// Presses `action` on the row of `path`.
fn press(app: &mut App, path: &str, staged: bool, action: ScmRowAction) {
    let files = &app.changes.as_ref().expect("changes").files;
    let index = files.iter().position(|f| f.path == path);
    app.scm_row_action(row_id(index.expect("its row"), staged), action);
}

/// Opens the diff of `path` and returns the request that filled it.
fn open_diff(test: &TestApp, root: PathBuf, path: &'static str) -> u64 {
    test.run(move |app, _| {
        app.open_diff(root, path.to_owned(), None, DiffMode::Unstaged, None);
    });
    test.until("the diff", move |app| request_of(app, path).is_some());
    test.run(move |app, _| request_of(app, path).expect("filled"))
}

/// The last request of the diff of `path`, once it has something to show.
fn request_of(app: &App, path: &str) -> Option<u64> {
    let diffs = app.tabs.tabs().iter().filter_map(|t| t.view.diff());
    let view = diffs.into_iter().find(|d| d.rel == path)?;
    view.model.as_ref().map(|_| view.request)
}

#[test]
fn a_stage_leaves_the_graph_and_the_other_diffs_alone() {
    let Some(repo) = TempRepo::new("app-stage") else {
        return;
    };
    repo.write("a.txt", "1\n");
    repo.write("b.txt", "1\n");
    repo.commit_all("first");
    repo.write("a.txt", "2\n");
    repo.write("b.txt", "2\n");
    let Some(test) = panel_on(&repo) else {
        return;
    };
    let root = test.run(|app, _| app.changes.as_ref().expect("changes").repo_root.clone());
    let a = open_diff(&test, root.clone(), "a.txt");
    let b = open_diff(&test, root, "b.txt");
    let loaded = test.run(|app, _| {
        // Shown if the graph were read again.
        app.sidebar.scm.graph.rows[0].subject = "kept".to_owned();
        press(app, "a.txt", false, ScmRowAction::Stage);
        app.changes_generation
    });
    test.until("the stage", move |app| {
        app.changes_generation > loaded
            && file(app, "a.txt").is_some_and(|f| f.staged.is_some())
            && app.scm_pending.is_empty()
    });
    test.run(move |app, _| {
        assert_eq!(app.sidebar.scm.graph.loading, None);
        assert_eq!(app.sidebar.scm.graph.rows[0].subject, "kept");
        assert_ne!(request_of(app, "a.txt"), Some(a), "its diff is another");
        assert_eq!(request_of(app, "b.txt"), Some(b));
        // Something from outside may have changed any file.
        app.request_changes();
    });
    test.until("the other diff", move |app| {
        request_of(app, "b.txt").is_some_and(|now| now != b)
    });
}

#[test]
fn an_amend_reads_the_graph_again_without_emptying_it() {
    let Some(repo) = TempRepo::new("app-amend") else {
        return;
    };
    repo.write("a.txt", "1\n");
    repo.commit_all("first");
    repo.write("a.txt", "2\n");
    repo.commit_all("second");
    repo.write("a.txt", "3\n");
    repo.git(&["add", "-A"]);
    let Some(test) = panel_on(&repo) else {
        return;
    };
    let (old, first) = test.run(|app, _| {
        let graph = &mut app.sidebar.scm.graph;
        let hashes = (graph.rows[0].hash.clone(), graph.rows[1].hash.clone());
        // Open, with its files listed.
        graph.expanded = Some(hashes.1.clone());
        graph.files.insert(hashes.1.clone(), Vec::new());
        graph.files.insert(hashes.0.clone(), Vec::new());
        app.scm_draft_mut().expect("draft").set_text("amended");
        app.scm_commit(true);
        hashes
    });
    let before = old.clone();
    test.until("the amend", move |app| {
        let rows = &app.sidebar.scm.graph.rows;
        assert!(!rows.is_empty(), "never empty meanwhile");
        rows[0].hash != before
    });
    test.run(move |app, _| {
        let graph = &app.sidebar.scm.graph;
        assert_eq!(graph.rows.len(), 2);
        assert_eq!(graph.rows[0].subject, "amended");
        assert_eq!(graph.expanded.as_deref(), Some(first.as_str()));
        assert!(graph.files.contains_key(&first) && !graph.files.contains_key(&old));
        assert_eq!((graph.loading, graph.reloading), (None, false));
    });
}

#[test]
fn a_failed_push_leaves_its_commit_done() {
    let Some(repo) = TempRepo::new("app-commit-push") else {
        return;
    };
    repo.write("a.txt", "1\n");
    repo.commit_all("first");
    // Nothing is there to push to.
    let gone = repo.path().join("gone.git");
    repo.git(&["remote", "add", "origin", &gone.to_string_lossy()]);
    repo.write("a.txt", "2\n");
    repo.git(&["add", "-A"]);
    let Some(test) = panel_on(&repo) else {
        return;
    };
    test.run(|app, _| {
        app.scm_draft_mut().expect("draft").set_text("second");
        app.scm_commit_then(false, CommitFollowUp::Push);
    });
    test.until("the push", |app| !app.toasts.toasts().is_empty());
    test.run(|app, _| {
        let toasts = app.toasts.toasts().iter().map(|t| &t.message);
        let toasts: Vec<_> = toasts.cloned().collect();
        assert_eq!(toasts.len(), 1, "{toasts:?}");
        assert!(toasts[0].starts_with("Push failed: "), "{toasts:?}");
        assert_eq!(app.scm_draft_mut().expect("draft").text(), "");
    });
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "second\n");
}

/// Two files with changes, `a.txt` and `b.txt`, and a panel on them.
fn two_changes(name: &str) -> Option<(TempRepo, TestApp)> {
    let repo = TempRepo::new(name)?;
    for file in ["a.txt", "b.txt"] {
        repo.write(file, "1\n");
    }
    repo.commit_all("first");
    for file in ["a.txt", "b.txt"] {
        repo.write(file, "2\n");
    }
    let test = panel_on(&repo)?;
    Some((repo, test))
}

/// `(staged, unstaged)` of a file, `None` if it is not listed.
fn sides(app: &App, path: &str) -> Option<(bool, bool)> {
    file(app, path).map(|f| (f.staged.is_some(), f.unstaged.is_some()))
}

fn settled(app: &App) -> bool {
    let model = app.scm_model.as_ref().expect("model");
    app.scm_pending.is_empty() && model.is_settled()
}

const STAGED: Option<(bool, bool)> = Some((true, false));
const UNSTAGED: Option<(bool, bool)> = Some((false, true));

#[test]
fn the_list_changes_before_git_answers() {
    let Some((repo, test)) = two_changes("app-at-once") else {
        return;
    };
    test.run(|app, _| {
        app.settings.config.source_control.confirm_discard = false;
        app.sidebar.scm.selection = vec![key("a.txt", false)];
        press(app, "a.txt", false, ScmRowAction::Stage);
        assert_eq!(
            (sides(app, "a.txt"), sides(app, "b.txt")),
            (STAGED, UNSTAGED)
        );
        assert_eq!(app.sidebar.scm.selection, [key("a.txt", true)]);
        assert!(!app.scm_spins());
        // Several in a row, without waiting.
        press(app, "b.txt", false, ScmRowAction::Stage);
        press(app, "a.txt", true, ScmRowAction::Unstage);
        assert_eq!(
            (sides(app, "a.txt"), sides(app, "b.txt")),
            (UNSTAGED, STAGED)
        );
        press(app, "a.txt", false, ScmRowAction::Discard);
        assert_eq!((sides(app, "a.txt"), sides(app, "b.txt")), (None, STAGED));
    });
    test.until("git", |app| settled(app));
    test.run(|app, _| {
        assert_eq!((sides(app, "a.txt"), sides(app, "b.txt")), (None, STAGED));
        assert!(app.toasts.toasts().is_empty());
    });
    assert_eq!(repo.git(&["status", "--porcelain"]), "M  b.txt\n");
}

fn key(path: &str, staged: bool) -> RowKey {
    RowKey {
        path: path.to_owned(),
        staged,
    }
}

#[test]
fn a_failure_brings_the_list_back_with_one_toast() {
    let Some((repo, test)) = two_changes("app-failure") else {
        return;
    };
    // git gives up on its index while another one seems to use it.
    let lock = repo.path().join(".git/index.lock");
    std::fs::write(&lock, "").expect("lock");
    test.run(|app, _| {
        app.settings.config.source_control.confirm_discard = false;
        press(app, "a.txt", false, ScmRowAction::Stage);
        press(app, "b.txt", false, ScmRowAction::Stage);
        press(app, "b.txt", true, ScmRowAction::Unstage);
        press(app, "b.txt", false, ScmRowAction::Discard);
        assert_eq!((sides(app, "a.txt"), sides(app, "b.txt")), (STAGED, None));
    });
    test.until("the failure", |app| app.scm_pending.is_empty());
    test.run(|app, _| {
        assert_eq!(
            (sides(app, "a.txt"), sides(app, "b.txt")),
            (UNSTAGED, UNSTAGED)
        );
        let [toast] = app.toasts.toasts() else {
            panic!("one toast: {:?}", app.toasts.toasts());
        };
        assert!(toast.message.starts_with("Stage failed: "), "{toast:?}");
        assert!(
            toast
                .message
                .ends_with(". 3 actions after it were not run."),
            "{toast:?}"
        );
        assert_eq!(toast.action, Some(ToastAction::ShowGitOutput));
    });
    std::fs::remove_file(lock).expect("unlock");
    assert_eq!(repo.git(&["status", "--porcelain"]), " M a.txt\n M b.txt\n");

    // Each of the others on its own, too.
    repo.git(&["add", "a.txt"]);
    test.run(|app, _| app.request_changes());
    test.until("the read", |app| sides(app, "a.txt") == STAGED);
    let actions = [
        ("a.txt", true, ScmRowAction::Unstage, "Unstage failed: "),
        ("b.txt", false, ScmRowAction::Discard, "Discard failed: "),
    ];
    for (path, staged, action, verb) in actions {
        let lock = repo.path().join(".git/index.lock");
        std::fs::write(&lock, "").expect("lock");
        test.run(move |app, _| {
            app.toasts = Default::default();
            let before = sides(app, path);
            press(app, path, staged, action);
            assert_ne!(sides(app, path), before);
        });
        test.until("the failure", |app| app.scm_pending.is_empty());
        test.run(move |app, _| {
            assert_eq!(
                (sides(app, "a.txt"), sides(app, "b.txt")),
                (STAGED, UNSTAGED)
            );
            let toasts = app.toasts.toasts();
            assert!(
                toasts.len() == 1 && toasts[0].message.starts_with(verb),
                "{toasts:?}"
            );
        });
        std::fs::remove_file(lock).expect("unlock");
    }
}

#[test]
fn a_read_from_before_does_not_bring_a_row_back() {
    let Some((_repo, test)) = two_changes("app-old-read") else {
        return;
    };
    test.run(|app, _| {
        let old = app.scm_model.as_ref().expect("model").shown();
        let root = app.sidebar.files.tree.as_ref().expect("tree").root.clone();
        // It is on its way when the button is pressed.
        app.request_changes();
        let generation = app.outside_read.get();
        press(app, "a.txt", false, ScmRowAction::Stage);
        app.on_changes_updated(generation, root, Some(old));
        assert_eq!(app.changes_generation, generation);
        assert_eq!(sides(app, "a.txt"), STAGED);
    });
    test.until("git", |app| settled(app));
    test.run(|app, _| assert_eq!(sides(app, "a.txt"), STAGED));
}

/// Something staged, a message and a hook that rejects the commit.
fn rejected_commit(name: &str) -> Option<(TempRepo, TestApp)> {
    let (repo, test) = two_changes(name)?;
    repo.git(&["add", "a.txt"]);
    repo.write(".git/hooks/pre-commit", "#!/bin/sh\nsleep 0.5\nexit 1\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = repo.path().join(".git/hooks/pre-commit");
        std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    test.run(|app, _| app.request_changes());
    test.until("the read", |app| sides(app, "a.txt") == STAGED);
    test.run(|app, _| {
        app.scm_draft_mut().expect("draft").set_text("rejected");
        app.scm_commit(false);
        // Before git answers.
        assert_eq!((sides(app, "a.txt"), sides(app, "b.txt")), (None, UNSTAGED));
        assert_eq!(app.scm_draft_mut().expect("draft").text(), "");
        assert!(app.scm_pending[0].label.starts_with("Committing") && app.scm_spins());
    });
    Some((repo, test))
}

#[test]
fn a_rejected_commit_gives_back_its_files_and_message() {
    let Some((_repo, test)) = rejected_commit("app-rejected") else {
        return;
    };
    test.until("the hook", |app| app.scm_pending.is_empty());
    test.run(|app, _| {
        assert_eq!(
            (sides(app, "a.txt"), sides(app, "b.txt")),
            (STAGED, UNSTAGED)
        );
        assert_eq!(app.scm_draft_mut().expect("draft").text(), "rejected");
        let toasts = app.toasts.toasts();
        assert_eq!(toasts.len(), 1, "{toasts:?}");
        assert!(
            toasts[0].message.starts_with("Commit failed: "),
            "{toasts:?}"
        );
        assert_eq!(toasts[0].action, Some(ToastAction::ShowGitOutput));
    });
}

#[test]
fn a_rejected_commit_respects_another_message() {
    let Some((_repo, test)) = rejected_commit("app-other-message") else {
        return;
    };
    test.run(|app, _| app.scm_draft_mut().expect("draft").set_text("the next one"));
    test.until("the hook", |app| app.scm_pending.is_empty());
    test.run(|app, _| {
        assert_eq!(app.scm_draft_mut().expect("draft").text(), "the next one");
        let toast = app.toasts.toasts()[0].clone();
        assert_eq!(
            toast.action.as_ref().map(ToastAction::label),
            Some("Restore Message")
        );
        app.toast_action(toast.id);
        assert_eq!(app.scm_draft_mut().expect("draft").text(), "rejected");
        assert!(app.toasts.toasts().is_empty());
    });
}

#[test]
fn a_commit_behind_a_failed_stage_gives_its_message_back() {
    let Some((repo, test)) = two_changes("app-skipped-commit") else {
        return;
    };
    let head = repo.git(&["rev-parse", "HEAD"]);
    let lock = repo.path().join(".git/index.lock");
    std::fs::write(&lock, "").expect("lock");
    test.run(|app, _| {
        press(app, "a.txt", false, ScmRowAction::Stage);
        app.scm_draft_mut().expect("draft").set_text("both");
        app.scm_commit(false);
        assert_eq!((sides(app, "a.txt"), sides(app, "b.txt")), (None, UNSTAGED));
    });
    test.until("the failure", |app| app.scm_pending.is_empty());
    test.run(|app, _| {
        assert_eq!(
            (sides(app, "a.txt"), sides(app, "b.txt")),
            (UNSTAGED, UNSTAGED)
        );
        assert_eq!(app.scm_draft_mut().expect("draft").text(), "both");
        let toasts = app.toasts.toasts();
        assert_eq!(toasts.len(), 1, "{toasts:?}");
        assert!(
            toasts[0]
                .message
                .ends_with("1 action after it was not run."),
            "{toasts:?}"
        );
    });
    std::fs::remove_file(lock).expect("unlock");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
}
