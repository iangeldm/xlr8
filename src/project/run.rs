//! A task running in its terminal (SPEC 32): what its row says, from the
//! command records the shell integration already keeps.

use std::path::Path;
use std::time::Instant;

use super::tasks::TaskKey;
use crate::shell::profiles::ShellKind;
use crate::shell::record::{CommandLog, CommandState};

/// What a terminal remembers about its task; it goes with the terminal.
#[derive(Debug, Clone)]
pub struct TaskRun {
    pub key: TaskKey,
    /// What was typed, to type it again on `Restart`.
    pub command: String,
    /// The first record id that can be this run's.
    pub first_record: u64,
    /// `Stop` was asked for.
    pub stopped: bool,
    /// The stop sequence in progress: since when, and whether the second
    /// `Ctrl+C` went out.
    pub stopping: Option<(Instant, bool)>,
    /// Still running after the whole sequence: the row offers to close the
    /// terminal.
    pub stuck: bool,
    /// Run it again once the prompt is back.
    pub restart: bool,
}

impl TaskRun {
    pub fn new(key: TaskKey, command: String, first_record: u64) -> Self {
        Self {
            key,
            command,
            first_record,
            stopped: false,
            stopping: None,
            stuck: false,
            restart: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    /// Without integration nothing more is known.
    Started,
    Running,
    Done,
    Failed(i32),
    Stopped,
}

pub fn status(run: &TaskRun, log: &CommandLog) -> TaskStatus {
    if !log.is_integrated() {
        return if run.stopped {
            TaskStatus::Stopped
        } else {
            TaskStatus::Started
        };
    }
    let record = log.records().iter().find(|r| r.id >= run.first_record);
    let ended = record.and_then(|r| (r.state != CommandState::Running).then_some(r.exit_code));
    of(ended, run.stopped)
}

/// `ended`: `None` while there is no finished record yet.
fn of(ended: Option<Option<i32>>, stopped: bool) -> TaskStatus {
    match ended {
        None => TaskStatus::Running,
        Some(_) if stopped => TaskStatus::Stopped,
        Some(Some(code)) if code != 0 => TaskStatus::Failed(code),
        Some(_) => TaskStatus::Done,
    }
}

/// `command` run in `folder` from a shell that is somewhere else, leaving it
/// where it was.
pub fn in_folder(shell: ShellKind, folder: &Path, command: &str) -> String {
    let dir = folder.to_string_lossy();
    match shell {
        ShellKind::Pwsh | ShellKind::PowerShell => format!(
            "Push-Location '{}'; {command}; Pop-Location",
            dir.replace('\'', "''")
        ),
        ShellKind::Other if cfg!(windows) => format!("pushd \"{dir}\" && {command} & popd"),
        ShellKind::Fish => format!("pushd '{}'; and {command}; popd", dir.replace('\'', "\\'")),
        _ => format!("(cd '{}' && {command})", dir.replace('\'', r"'\''")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_follows_its_record() {
        assert_eq!(of(None, false), TaskStatus::Running);
        assert_eq!(of(Some(Some(0)), false), TaskStatus::Done);
        assert_eq!(of(Some(None), false), TaskStatus::Done);
        assert_eq!(of(Some(Some(1)), false), TaskStatus::Failed(1));
        assert_eq!(of(Some(Some(130)), true), TaskStatus::Stopped);
    }

    #[test]
    fn the_folder_is_entered_in_each_shells_way() {
        let dir = Path::new("/a b/it's");
        assert_eq!(
            in_folder(ShellKind::Bash, dir, "make x"),
            r"(cd '/a b/it'\''s' && make x)"
        );
        assert_eq!(
            in_folder(ShellKind::Pwsh, dir, "make x"),
            "Push-Location '/a b/it''s'; make x; Pop-Location"
        );
    }
}
