//! A terminal's command blocks for the phone (SPEC 30): the last commands and
//! one command's output as plain text, bounded so the `Term` lock is short.

use std::path::Path;

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;

use super::protocol::{BLOCK_ITEMS, BlockItem, OUTPUT_BYTES, OUTPUT_LINES};
use crate::blocks::extract_record_output;
use crate::shell::record::{AbsLine, CommandRecord};

/// The answer to `output`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub text: String,
    /// Only the end is here.
    pub truncated: bool,
    /// It already left the terminal's history.
    pub gone: bool,
}

/// The last commands, oldest first. `cwd` formats a folder for the screen.
pub fn items<'a>(
    records: impl DoubleEndedIterator<Item = &'a CommandRecord>,
    cwd: impl Fn(&Path) -> String,
) -> Vec<BlockItem> {
    let mut items: Vec<BlockItem> = records
        .rev()
        .take(BLOCK_ITEMS)
        .map(|r| BlockItem {
            id: r.id,
            command: r.command.clone().unwrap_or_default(),
            state: r.state,
            exit: r.exit_code,
            duration_ms: r
                .duration
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
            cwd: r.cwd.as_deref().map_or_else(String::new, &cwd),
        })
        .collect();
    items.reverse();
    items
}

/// The output of `record`: at most its last [`OUTPUT_LINES`] rows and
/// [`OUTPUT_BYTES`] bytes. `lines_to_history` belongs to `term` as it is now.
pub fn output<T>(term: &Term<T>, record: &CommandRecord, lines_to_history: u64) -> Output {
    let oldest = lines_to_history.saturating_sub(term.grid().history_size() as u64);
    let cursor = term.grid().cursor.point.line.0.max(0) as u64;
    let current = lines_to_history + cursor;
    let start = record.lines.output.0;
    let end = record.lines.end.map_or(current + 1, |line| line.0);
    if start < oldest && end <= oldest {
        return Output {
            gone: true,
            ..Output::default()
        };
    }
    let first = start
        .max(oldest)
        .max(end.saturating_sub(OUTPUT_LINES as u64));
    let mut bounded = record.clone();
    bounded.lines.output = AbsLine(first);
    let mut text = extract_record_output(term, &bounded, AbsLine(current), lines_to_history);
    let cut = keep_end(&mut text, OUTPUT_BYTES);
    Output {
        truncated: cut || first > start,
        text,
        gone: false,
    }
}

/// Drops the start of `text` so it holds at most `limit` bytes, from a whole
/// line when there is one. Whether it dropped anything.
fn keep_end(text: &mut String, limit: usize) -> bool {
    if text.len() <= limit {
        return false;
    }
    let mut from = text.len() - limit;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    if let Some(newline) = text[from..].find('\n') {
        from += newline + 1;
    }
    text.drain(..from);
    true
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant, SystemTime};

    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;
    use crate::session::TermSize;
    use crate::shell::record::{CommandState, LineRange, RecordOrigin};

    fn record(id: u64, output: u64, end: Option<u64>) -> CommandRecord {
        CommandRecord {
            id,
            command: Some(format!("cmd {id}")),
            cwd: Some("/work".into()),
            started_at: SystemTime::now(),
            finished_at: end.map(|_| SystemTime::now()),
            duration: end.map(|_| Duration::from_millis(1500)),
            exit_code: end.map(|_| 2),
            lines: LineRange {
                prompt: AbsLine(output.saturating_sub(1)),
                input: None,
                output: AbsLine(output),
                end: end.map(AbsLine),
            },
            state: if end.is_some() {
                CommandState::Failed
            } else {
                CommandState::Running
            },
            origin: RecordOrigin::Live,
        }
    }

    /// A terminal after printing `lines` numbered lines, and its
    /// `lines_to_history`.
    fn printed(lines: usize, cols: usize, scrollback: usize) -> (Term<VoidListener>, u64) {
        let size = TermSize { cols, rows: 10 };
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        let mut term = Term::new(config, &size, VoidListener);
        let mut parser: Processor = Processor::new();
        let text: Vec<String> = (0..lines).map(|i| format!("line {i}")).collect();
        parser.advance(&mut term, text.join("\r\n").as_bytes());
        (term, lines.saturating_sub(10) as u64)
    }

    #[test]
    fn the_last_commands_are_listed_oldest_first() {
        let records: Vec<_> = (1..=60).map(|i| record(i, i, Some(i + 1))).collect();
        let listed = items(records.iter(), |p| p.display().to_string());
        assert_eq!(listed.len(), BLOCK_ITEMS);
        assert_eq!((listed[0].id, listed[49].id), (11, 60));
        assert_eq!(listed[0].duration_ms, Some(1500));
        assert_eq!(listed[0].exit, Some(2));
        assert_eq!(listed[0].cwd, "/work");
    }

    #[test]
    fn output_keeps_the_end() {
        let (term, lth) = printed(800, 40, 10_000);
        let out = output(&term, &record(1, 0, Some(800)), lth);
        assert!(out.truncated && !out.gone);
        assert_eq!(out.text.lines().count(), OUTPUT_LINES);
        assert!(out.text.starts_with("line 300\n"), "{:?}", &out.text[..20]);
        assert!(out.text.ends_with("line 799"));

        let short = output(&term, &record(2, 10, Some(12)), lth);
        assert_eq!(short.text, "line 10\nline 11");
        assert!(!short.truncated);

        let running = output(&term, &record(3, 798, None), lth);
        assert_eq!(running.text, "line 798\nline 799");
    }

    #[test]
    fn a_block_that_left_the_history_is_gone() {
        let (term, lth) = printed(300, 40, 100);
        assert!(output(&term, &record(1, 5, Some(20)), lth).gone);
        // Half of it is left.
        let half = output(&term, &record(2, 100, Some(250)), lth);
        assert!(half.truncated && !half.gone);
        assert!(half.text.starts_with("line 190"), "{:?}", &half.text[..20]);
    }

    #[test]
    fn bytes_are_capped_from_a_whole_line() {
        let mut text = "áááá\nbbbb\ncccc".to_owned();
        assert!(keep_end(&mut text, 11));
        assert_eq!(text, "bbbb\ncccc");
        assert!(!keep_end(&mut text, 100));
    }

    /// Acceptance: the `Term` lock of a 500 line answer stays under 2 ms.
    /// Run with `--release --ignored --nocapture` for the number.
    #[test]
    #[ignore = "timing"]
    fn a_full_answer_is_quick() {
        let (term, lth) = printed(10_000, 200, 10_000);
        let block = record(1, 0, Some(10_000));
        let mut worst = Duration::ZERO;
        for _ in 0..100 {
            let started = Instant::now();
            assert!(!output(&term, &block, lth).text.is_empty());
            worst = worst.max(started.elapsed());
        }
        println!("worst of 100: {worst:?}");
        assert!(worst < Duration::from_millis(2), "{worst:?}");
    }
}
