//! Command records built from shell integration marks.
//!
//! The `pty-reader` thread is the only writer: it applies each [`Mark`] at
//! the cursor's [`AbsLine`] and the UI thread reads the [`CommandLog`] when
//! it needs it. Everything stays in memory.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use super::marks::Mark;

/// Absolute line: lines that entered the history + the cursor's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AbsLine(pub u64);

/// Saved in `session.json` (SPEC 14) as `"running"`, `"succeeded"`,
/// `"failed"` or `"interrupted"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandState {
    Running,
    Succeeded,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRange {
    /// `OSC 133;A`.
    pub prompt: AbsLine,
    /// `OSC 133;B`.
    pub input: Option<AbsLine>,
    /// `OSC 133;C`.
    pub output: AbsLine,
    /// `OSC 133;D`; `None` while running.
    pub end: Option<AbsLine>,
}

/// Where a record comes from (SPEC 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordOrigin {
    /// Seen in this session.
    #[default]
    Live,
    /// From `session.json`; `interrupted` says why it stopped running when
    /// it was saved as running.
    Restored { interrupted: Option<InterruptCause> },
}

impl RecordOrigin {
    pub fn is_restored(self) -> bool {
        matches!(self, RecordOrigin::Restored { .. })
    }
}

/// Why a restored record that was running stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptCause {
    /// xlr8 stopped it with Ctrl+C (or killed it) when it closed.
    ClosedByXlr8,
    /// xlr8 did not close cleanly (crash, kill, power off).
    UncleanExit,
}

impl InterruptCause {
    /// The label of the block's header.
    pub fn label(self) -> &'static str {
        match self {
            InterruptCause::ClosedByXlr8 => "^C · interrupted when xlr8 closed",
            InterruptCause::UncleanExit => "interrupted · xlr8 did not close cleanly",
        }
    }
}

/// The restored output of a session (SPEC 14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredOutput {
    /// The blank line after the restored output, where the separator is
    /// drawn; everything before it is restored.
    pub separator: AbsLine,
    /// When the session was saved.
    pub saved_at: SystemTime,
    /// `folder not found, started in <dir>` when the saved cwd was gone.
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CommandRecord {
    /// Increasing per session, from 1.
    pub id: u64,
    /// `OSC 633;E` with a valid nonce.
    pub command: Option<String>,
    /// The cwd when the command started.
    pub cwd: Option<PathBuf>,
    /// At `C`.
    pub started_at: SystemTime,
    pub finished_at: Option<SystemTime>,
    /// Measured with `Instant`.
    pub duration: Option<Duration>,
    pub exit_code: Option<i32>,
    pub lines: LineRange,
    pub state: CommandState,
    pub origin: RecordOrigin,
}

/// Records kept per session; the oldest is dropped when full.
pub const MAX_RECORDS: usize = 10_000;

pub struct CommandLog {
    records: VecDeque<CommandRecord>,
    /// `A` and `B` lines before `C`.
    pending_prompt: Option<(AbsLine, Option<AbsLine>)>,
    /// `E` before `C`.
    pending_command: Option<String>,
    cwd: Option<PathBuf>,
    /// Copy of the line tracker's count.
    lines_to_history: u64,
    history_size: usize,
    /// At least one 133 mark arrived.
    integrated: bool,
    /// First `OSC 133;A` line seen in this session (marks end of pre-command banner).
    first_prompt: Option<AbsLine>,
    next_id: u64,
    /// When the running record started.
    running_since: Option<Instant>,
    /// Output restored from the saved session (SPEC 14).
    restored: Option<RestoredOutput>,
}

impl CommandLog {
    /// An empty log; `cwd` is the profile's until the first OSC 7.
    pub fn new(cwd: Option<PathBuf>) -> Self {
        Self {
            records: VecDeque::new(),
            pending_prompt: None,
            pending_command: None,
            cwd,
            lines_to_history: 0,
            history_size: 0,
            integrated: false,
            first_prompt: None,
            next_id: 1,
            running_since: None,
            restored: None,
        }
    }

    /// Adds the records of a restored session (SPEC 14), already mapped to
    /// this grid's lines, before any live one: they get ids `1..=k` and the
    /// live ones go on from `k + 1`. Their first prompt starts the blocks.
    pub(crate) fn restore(&mut self, records: Vec<CommandRecord>, output: RestoredOutput) {
        debug_assert!(self.records.is_empty(), "restore before any live record");
        let mut restored: VecDeque<CommandRecord> = records
            .into_iter()
            .enumerate()
            .map(|(i, mut record)| {
                record.id = i as u64 + 1;
                record
            })
            .collect();
        self.next_id = restored.len() as u64 + 1;
        if let Some(first) = restored.front() {
            self.first_prompt = Some(first.lines.prompt);
        }
        restored.extend(self.records.drain(..));
        self.records = restored;
        self.restored = Some(output);
    }

    /// The restored output, if this session has one.
    pub fn restored(&self) -> Option<&RestoredOutput> {
        self.restored.as_ref()
    }

    pub fn records(&self) -> &VecDeque<CommandRecord> {
        &self.records
    }

    /// Id the next record will get.
    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    /// The running record, if any.
    pub fn current(&self) -> Option<&CommandRecord> {
        self.records
            .back()
            .filter(|record| record.state == CommandState::Running)
    }

    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    /// Whether the shell emitted at least one OSC 133 mark.
    pub fn is_integrated(&self) -> bool {
        self.integrated
    }

    /// Whether `line` already left the scrollback.
    pub fn is_evicted(&self, line: AbsLine) -> bool {
        line.0
            < self
                .lines_to_history
                .saturating_sub(self.history_size as u64)
    }

    /// Total lines that have scrolled into history in this session.
    #[allow(dead_code)]
    pub fn lines_to_history(&self) -> u64 {
        self.lines_to_history
    }

    /// Current number of lines retained in `alacritty_terminal`'s scrollback.
    #[allow(dead_code)]
    pub fn history_size(&self) -> usize {
        self.history_size
    }

    /// Oldest [`AbsLine`] still present in the scrollback buffer.
    #[allow(dead_code)]
    pub fn oldest_available_line(&self) -> AbsLine {
        AbsLine(
            self.lines_to_history
                .saturating_sub(self.history_size as u64),
        )
    }

    /// First `OSC 133;A` line seen in this session, if any.
    #[allow(dead_code)]
    pub fn first_prompt_line(&self) -> Option<AbsLine> {
        self.first_prompt
    }

    /// Elapsed duration of the currently running command, if any.
    #[allow(dead_code)]
    pub fn running_elapsed(&self) -> Option<Duration> {
        self.running_since.map(|since| since.elapsed())
    }

    /// Updates the copy of the line count and the scrollback size, used by
    /// [`Self::is_evicted`].
    pub(crate) fn set_history(&mut self, lines_to_history: u64, history_size: usize) {
        self.lines_to_history = lines_to_history;
        self.history_size = history_size;
    }

    /// Applies a mark found at line `at`; returns true if something visible
    /// changed (record created or closed, new cwd).
    pub(crate) fn apply(&mut self, mark: Mark, at: AbsLine, now: (SystemTime, Instant)) -> bool {
        match mark {
            Mark::PromptStart => {
                self.integrated = true;
                if self.first_prompt.is_none() {
                    self.first_prompt = Some(at);
                }
                // A new prompt with the command still running: it never
                // reported its end (killed shell function, lost `D`).
                let closed = self.close(None, Some(at), now, Some(CommandState::Interrupted));
                // A repeated `A` (or `A B A`, an empty line) just moves the
                // pending prompt.
                self.pending_prompt = Some((at, None));
                self.pending_command = None;
                closed
            }
            Mark::InputStart => {
                self.integrated = true;
                match &mut self.pending_prompt {
                    Some((_, input)) => *input = Some(at),
                    None => log::debug!("OSC 133;B without A ignored"),
                }
                false
            }
            Mark::CommandText(text) => {
                // fish >= 4 emits its own `133;C` before `fish_preexec`
                // runs, so the text can arrive after the command started.
                if let Some(record) = self
                    .records
                    .back_mut()
                    .filter(|r| r.state == CommandState::Running && r.command.is_none())
                {
                    record.command = Some(text);
                    return true;
                }
                self.pending_command = Some(text);
                false
            }
            Mark::OutputStart => {
                self.integrated = true;
                if self.current().is_some() {
                    log::debug!("repeated OSC 133;C ignored");
                    return false;
                }
                self.start(at, now);
                true
            }
            Mark::CommandEnd(exit) => {
                self.integrated = true;
                if self.current().is_none() {
                    log::debug!("OSC 133;D without C ignored");
                    return false;
                }
                self.close(exit, Some(at), now, None)
            }
            Mark::Cwd(path) => {
                if self.cwd.as_ref() == Some(&path) {
                    return false;
                }
                self.cwd = Some(path);
                true
            }
            // Notifications go to the app, not to the log (SPEC 14).
            Mark::Notify { .. } => false,
            // The reader takes them (SPEC 36).
            Mark::Boot | Mark::RemoteCwd { .. } => false,
        }
    }

    /// The shell died: a running command was interrupted.
    pub(crate) fn shell_exited(&mut self) -> bool {
        self.close(
            None,
            None,
            (SystemTime::now(), Instant::now()),
            Some(CommandState::Interrupted),
        )
    }

    fn start(&mut self, at: AbsLine, (wall, instant): (SystemTime, Instant)) {
        let (prompt, input) = self.pending_prompt.take().unwrap_or((at, None));
        let record = CommandRecord {
            id: self.next_id,
            command: self.pending_command.take(),
            cwd: self.cwd.clone(),
            started_at: wall,
            finished_at: None,
            duration: None,
            exit_code: None,
            lines: LineRange {
                prompt,
                input,
                output: at,
                end: None,
            },
            state: CommandState::Running,
            origin: RecordOrigin::Live,
        };
        self.next_id += 1;
        if self.records.len() == MAX_RECORDS {
            self.records.pop_front();
        }
        self.records.push_back(record);
        self.running_since = Some(instant);
    }

    /// Closes the running record, if any; `state` overrides the one derived
    /// from `exit`.
    fn close(
        &mut self,
        exit: Option<i32>,
        end: Option<AbsLine>,
        (wall, instant): (SystemTime, Instant),
        state: Option<CommandState>,
    ) -> bool {
        let Some(record) = self
            .records
            .back_mut()
            .filter(|record| record.state == CommandState::Running)
        else {
            return false;
        };
        record.exit_code = exit;
        record.lines.end = end;
        record.finished_at = Some(wall);
        record.duration = self
            .running_since
            .take()
            .map(|since| instant.saturating_duration_since(since));
        record.state = state.unwrap_or_else(|| state_for(exit, cfg!(unix)));
        true
    }
}

/// `0` → succeeded; `130`, or above 128 on Unix (killed by a signal) →
/// interrupted; anything else failed. A `D` without a code counts as
/// succeeded: the shell reported an end and no failure.
fn state_for(exit: Option<i32>, unix: bool) -> CommandState {
    match exit {
        None | Some(0) => CommandState::Succeeded,
        Some(130) => CommandState::Interrupted,
        Some(code) if unix && code > 128 => CommandState::Interrupted,
        Some(_) => CommandState::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A log fed with marks at increasing lines and times.
    struct Feed {
        log: CommandLog,
        line: u64,
        start: Instant,
        tick: u64,
    }

    impl Feed {
        fn new() -> Self {
            Self {
                log: CommandLog::new(Some(PathBuf::from("/home"))),
                line: 0,
                start: Instant::now(),
                tick: 0,
            }
        }

        fn mark(&mut self, mark: Mark) -> bool {
            self.line += 1;
            self.tick += 1;
            let now = (
                SystemTime::UNIX_EPOCH + Duration::from_secs(self.tick),
                self.start + Duration::from_millis(10 * self.tick),
            );
            self.log.apply(mark, AbsLine(self.line), now)
        }

        fn command(&mut self, text: &str, exit: i32) {
            self.mark(Mark::PromptStart);
            self.mark(Mark::InputStart);
            self.mark(Mark::CommandText(text.to_owned()));
            self.mark(Mark::OutputStart);
            self.mark(Mark::CommandEnd(Some(exit)));
        }

        fn last(&self) -> &CommandRecord {
            self.log.records().back().expect("a record")
        }
    }

    fn restored_record(prompt: u64, state: CommandState) -> CommandRecord {
        CommandRecord {
            id: 99,
            command: Some("make".to_owned()),
            cwd: None,
            started_at: SystemTime::UNIX_EPOCH,
            finished_at: None,
            duration: None,
            exit_code: None,
            lines: LineRange {
                prompt: AbsLine(prompt),
                input: None,
                output: AbsLine(prompt + 1),
                end: Some(AbsLine(prompt + 2)),
            },
            state,
            origin: RecordOrigin::Restored { interrupted: None },
        }
    }

    #[test]
    fn live_ids_follow_the_restored_ones() {
        let mut f = Feed::new();
        f.log.restore(
            vec![
                restored_record(0, CommandState::Succeeded),
                restored_record(3, CommandState::Interrupted),
            ],
            RestoredOutput {
                separator: AbsLine(6),
                saved_at: SystemTime::UNIX_EPOCH,
                note: None,
            },
        );
        let ids: Vec<u64> = f.log.records().iter().map(|r| r.id).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(f.log.first_prompt_line(), Some(AbsLine(0)));
        assert_eq!(f.log.restored().map(|r| r.separator), Some(AbsLine(6)));
        f.line = 10;
        f.command("ls", 0);
        let last = f.last();
        assert_eq!(last.id, 3);
        assert_eq!(last.origin, RecordOrigin::Live);
        assert_eq!(f.log.first_prompt_line(), Some(AbsLine(0)));
    }

    #[test]
    fn full_sequence_succeeds() {
        let mut f = Feed::new();
        assert!(!f.mark(Mark::PromptStart));
        assert!(!f.mark(Mark::InputStart));
        assert!(!f.mark(Mark::CommandText("ls -la".to_owned())));
        assert!(f.mark(Mark::OutputStart));
        assert_eq!(f.log.current().map(|r| r.id), Some(1));
        assert!(f.mark(Mark::CommandEnd(Some(0))));
        assert!(f.log.current().is_none());
        let record = f.last();
        assert_eq!(record.id, 1);
        assert_eq!(record.command.as_deref(), Some("ls -la"));
        assert_eq!(record.cwd.as_deref(), Some(Path::new("/home")));
        assert_eq!(record.exit_code, Some(0));
        assert_eq!(record.state, CommandState::Succeeded);
        assert_eq!(
            record.lines,
            LineRange {
                prompt: AbsLine(1),
                input: Some(AbsLine(2)),
                output: AbsLine(4),
                end: Some(AbsLine(5)),
            }
        );
        assert_eq!(
            record.started_at,
            SystemTime::UNIX_EPOCH + Duration::from_secs(4)
        );
        assert_eq!(
            record.finished_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(5))
        );
        assert_eq!(record.duration, Some(Duration::from_millis(10)));
        assert!(f.log.is_integrated());
    }

    #[test]
    fn exit_codes_map_to_states() {
        let mut f = Feed::new();
        f.command("false", 2);
        assert_eq!(f.last().state, CommandState::Failed);
        assert_eq!(f.last().exit_code, Some(2));
        f.command("sleep 30", 130);
        assert_eq!(f.last().state, CommandState::Interrupted);
        assert_eq!(f.last().id, 2);
        assert_eq!(state_for(Some(137), true), CommandState::Interrupted);
        assert_eq!(state_for(Some(137), false), CommandState::Failed);
        assert_eq!(state_for(Some(-1), true), CommandState::Failed);
        assert_eq!(state_for(None, true), CommandState::Succeeded);
    }

    #[test]
    fn prompt_while_running_interrupts() {
        let mut f = Feed::new();
        f.mark(Mark::PromptStart);
        f.mark(Mark::OutputStart);
        assert!(f.mark(Mark::PromptStart));
        let record = f.last();
        assert_eq!(record.state, CommandState::Interrupted);
        assert_eq!(record.exit_code, None);
        assert_eq!(record.lines.end, Some(AbsLine(3)));
        assert!(record.finished_at.is_some());
    }

    #[test]
    fn empty_line_creates_no_record() {
        let mut f = Feed::new();
        f.mark(Mark::PromptStart);
        f.mark(Mark::InputStart);
        f.mark(Mark::PromptStart);
        f.mark(Mark::InputStart);
        assert!(f.log.records().is_empty());
        // The next command takes the latest prompt.
        f.mark(Mark::OutputStart);
        assert_eq!(f.last().lines.prompt, AbsLine(3));
        assert_eq!(f.last().lines.input, Some(AbsLine(4)));
    }

    #[test]
    fn repeated_prompt_moves_the_pending_line() {
        let mut f = Feed::new();
        f.mark(Mark::PromptStart);
        f.mark(Mark::PromptStart);
        f.mark(Mark::InputStart);
        f.mark(Mark::OutputStart);
        assert_eq!(f.last().lines.prompt, AbsLine(2));
    }

    #[test]
    fn stray_marks_are_ignored() {
        let mut f = Feed::new();
        assert!(!f.mark(Mark::CommandEnd(Some(0))));
        assert!(!f.mark(Mark::InputStart));
        assert!(f.log.records().is_empty());
        f.mark(Mark::PromptStart);
        assert!(f.mark(Mark::OutputStart));
        assert!(!f.mark(Mark::OutputStart));
        assert_eq!(f.log.records().len(), 1);
        assert_eq!(f.last().lines.output, AbsLine(4));
        f.mark(Mark::CommandEnd(Some(0)));
        assert!(!f.mark(Mark::CommandEnd(Some(1))));
        assert_eq!(f.last().exit_code, Some(0));
    }

    #[test]
    fn command_text_is_dropped_by_a_new_prompt() {
        let mut f = Feed::new();
        f.mark(Mark::PromptStart);
        f.mark(Mark::CommandText("stale".to_owned()));
        f.mark(Mark::PromptStart);
        f.mark(Mark::OutputStart);
        assert_eq!(f.last().command, None);
    }

    #[test]
    fn command_text_after_output_start_fills_the_running_record() {
        // fish >= 4: native `C`, then our `E` and `C`, then two `D`.
        let mut f = Feed::new();
        f.mark(Mark::PromptStart);
        f.mark(Mark::OutputStart);
        assert!(f.mark(Mark::CommandText("true".to_owned())));
        assert!(!f.mark(Mark::OutputStart));
        f.mark(Mark::CommandEnd(Some(0)));
        assert!(!f.mark(Mark::CommandEnd(Some(0))));
        assert_eq!(f.log.records().len(), 1);
        assert_eq!(f.last().command.as_deref(), Some("true"));
        // The text of a finished command does not leak into the next one.
        f.mark(Mark::PromptStart);
        f.mark(Mark::OutputStart);
        assert_eq!(f.last().command, None);
    }

    #[test]
    fn output_without_prompt_still_records() {
        // Third-party integrations may emit only C and D.
        let mut f = Feed::new();
        f.mark(Mark::OutputStart);
        f.mark(Mark::CommandEnd(Some(1)));
        assert_eq!(f.last().lines.prompt, AbsLine(1));
        assert_eq!(f.last().lines.input, None);
        assert_eq!(f.last().state, CommandState::Failed);
    }

    #[test]
    fn cwd_changes_are_reported_once() {
        let mut f = Feed::new();
        assert_eq!(f.log.cwd(), Some(Path::new("/home")));
        assert!(f.mark(Mark::Cwd(PathBuf::from("/tmp"))));
        assert!(!f.mark(Mark::Cwd(PathBuf::from("/tmp"))));
        assert_eq!(f.log.cwd(), Some(Path::new("/tmp")));
        f.command("pwd", 0);
        assert_eq!(f.last().cwd.as_deref(), Some(Path::new("/tmp")));
        // OSC 7 alone does not mean the shell is integrated.
        let mut g = Feed::new();
        g.mark(Mark::Cwd(PathBuf::from("/x")));
        assert!(!g.log.is_integrated());
    }

    #[test]
    fn shell_exit_interrupts_the_running_command() {
        let mut f = Feed::new();
        f.mark(Mark::PromptStart);
        f.mark(Mark::OutputStart);
        assert!(f.log.shell_exited());
        assert_eq!(f.last().state, CommandState::Interrupted);
        assert_eq!(f.last().lines.end, None);
        assert!(!f.log.shell_exited());
    }

    #[test]
    fn ring_drops_the_oldest_record() {
        let mut f = Feed::new();
        for _ in 0..=MAX_RECORDS {
            f.mark(Mark::OutputStart);
            f.mark(Mark::CommandEnd(Some(0)));
        }
        assert_eq!(f.log.records().len(), MAX_RECORDS);
        assert_eq!(f.log.records().front().map(|r| r.id), Some(2));
        assert_eq!(f.last().id, MAX_RECORDS as u64 + 1);
    }

    #[test]
    fn eviction_follows_the_scrollback() {
        let mut log = CommandLog::new(None);
        log.set_history(100, 1000);
        assert!(!log.is_evicted(AbsLine(0)));
        log.set_history(20_000, 1000);
        assert!(log.is_evicted(AbsLine(0)));
        assert!(log.is_evicted(AbsLine(18_999)));
        assert!(!log.is_evicted(AbsLine(19_000)));
    }
}
