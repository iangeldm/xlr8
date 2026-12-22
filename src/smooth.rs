//! Smooth scrolling of a terminal (SPEC 12, `ui.smooth_scroll`): how the
//! animated offset reaches the grid and the blocks view.

use std::time::Instant;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::Term;

use crate::blocks::BlockViewport;
use crate::ui::anim::{self, AnimKey, AnimationMap, Easing, MotionKind};

/// Slides `key` from `from` to `to`.
fn slide(anims: &mut AnimationMap, key: AnimKey, from: f32, to: f32, now: Instant) {
    anims.start(
        key,
        from,
        to,
        anim::FAST,
        Easing::OutCubic,
        MotionKind::Move,
        now,
    );
}

/// Moves the scroll `key` of the grid with the lines that entered the
/// history since `seen` (updated), so its destination is still the same
/// text. One that goes to the bottom keeps going there.
fn follow_output(anims: &mut AnimationMap, key: AnimKey, lines_to_history: u64, seen: &mut u64) {
    let new = lines_to_history.saturating_sub(*seen);
    *seen = lines_to_history;
    if new > 0 && anims.target(key).is_some_and(|to| to > 0.0) {
        anims.shift(key, new as f32);
    }
}

/// Starts scrolling the grid by `lines` (positive: into the history),
/// retargeting a scroll in progress. `lines_to_history` is the count of
/// `term` now, kept in `seen` for [`apply_grid`].
pub fn start_grid<T>(
    term: &Term<T>,
    anims: &mut AnimationMap,
    key: AnimKey,
    lines: i32,
    lines_to_history: u64,
    seen: &mut u64,
    now: Instant,
) {
    follow_output(anims, key, lines_to_history, seen);
    let current = term.grid().display_offset() as f32;
    let history = term.grid().history_size() as f32;
    if !anims.has(key) {
        anims.set_immediate(key, current, now);
    }
    let base = anims.target(key).unwrap_or(current);
    let target = (base + lines as f32).clamp(0.0, history).round();
    let from = anims.value(key, current, now);
    slide(anims, key, from, target, now);
}

/// Moves the grid to where the scroll `key` is at `now`: the whole lines go
/// to the display offset and the fraction left is returned, to move the grid
/// in pixels. A finished scroll is dropped.
pub fn apply_grid<T: EventListener>(
    term: &mut Term<T>,
    anims: &mut AnimationMap,
    key: AnimKey,
    lines_to_history: u64,
    seen: &mut u64,
    now: Instant,
) -> f32 {
    if !anims.has(key) {
        return 0.0;
    }
    follow_output(anims, key, lines_to_history, seen);
    let history = term.grid().history_size() as f32;
    let at = anims.value(key, 0.0, now).clamp(0.0, history);
    let whole = at.floor();
    let delta = whole as i32 - term.grid().display_offset() as i32;
    if delta != 0 {
        term.scroll_display(Scroll::Delta(delta));
    }
    if anims.is_key_active(key, now) {
        at - whole
    } else {
        anims.remove(key);
        0.0
    }
}

/// Smoothly moves the blocks view from `from` to `to` pixels.
pub fn slide_blocks(
    blocks: &mut BlockViewport,
    anims: &mut AnimationMap,
    key: AnimKey,
    from: f32,
    to: f32,
    now: Instant,
) {
    let start = anims.value(key, from, now);
    blocks.scroll_y = start;
    slide(anims, key, start, to, now);
}

/// A wheel notch of `delta` pixels (negative: up) over the blocks view,
/// retargeting a scroll in progress.
pub fn wheel_blocks(
    blocks: &mut BlockViewport,
    anims: &mut AnimationMap,
    key: AnimKey,
    delta: f32,
    viewport_height: f32,
    now: Instant,
) {
    let base = anims.target(key).unwrap_or(blocks.scroll_y);
    let to = (base + delta).clamp(0.0, blocks.max_scroll(viewport_height));
    let from = blocks.scroll_y;
    blocks.pin_for(delta, to, viewport_height);
    slide_blocks(blocks, anims, key, from, to, now);
}

/// Moves the blocks view, just rebuilt, to where the scroll `key` is at
/// `now`. `moved` is what [`BlockViewport::rebuild`] returned. A finished
/// scroll is dropped; if it went to the bottom, the view stays there.
pub fn apply_blocks(
    blocks: &mut BlockViewport,
    anims: &mut AnimationMap,
    key: AnimKey,
    moved: f32,
    viewport_height: f32,
    now: Instant,
) {
    if !anims.has(key) {
        return;
    }
    anims.shift(key, moved);
    let active = anims.is_key_active(key, now);
    if active || !blocks.pinned_to_bottom {
        let max = blocks.max_scroll(viewport_height);
        blocks.scroll_y = anims.value(key, blocks.scroll_y, now).clamp(0.0, max);
    }
    if !active {
        anims.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::{Duration, SystemTime};

    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Column, Line};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;
    use crate::blocks::BlockMetrics;
    use crate::shell::record::{AbsLine, CommandRecord, CommandState, LineRange, RecordOrigin};

    const KEY: AnimKey = AnimKey::SmoothScroll(1);
    const VIEW: f32 = 400.0;

    fn metrics() -> BlockMetrics {
        BlockMetrics::scaled(20.0, 1.0)
    }

    /// A command still running, whose output starts at line 1.
    fn running() -> VecDeque<CommandRecord> {
        VecDeque::from([CommandRecord {
            id: 1,
            command: Some("flood".to_owned()),
            cwd: None,
            started_at: SystemTime::UNIX_EPOCH,
            finished_at: None,
            duration: None,
            exit_code: None,
            lines: LineRange {
                prompt: AbsLine(0),
                input: Some(AbsLine(0)),
                output: AbsLine(1),
                end: None,
            },
            state: CommandState::Running,
            origin: RecordOrigin::Live,
        }])
    }

    /// One frame of the blocks view with output up to `last` and the
    /// scrollback starting at `oldest`.
    fn frame(
        blocks: &mut BlockViewport,
        anims: &mut AnimationMap,
        last: u64,
        oldest: u64,
        now: Instant,
    ) {
        let moved = blocks.rebuild(
            &running(),
            AbsLine(last),
            AbsLine(oldest),
            None,
            None,
            metrics(),
            VIEW,
        );
        apply_blocks(blocks, anims, KEY, moved, VIEW, now);
    }

    /// The first output line in view.
    fn top_line(blocks: &BlockViewport) -> u64 {
        blocks
            .screen_y_to_abs_line(0.0, 0.0, VIEW, metrics())
            .expect("an output line at the top")
            .1
            .0
    }

    #[test]
    fn wheel_up_stays_after_the_animation_and_new_output() {
        let (mut blocks, mut anims) = (BlockViewport::new(), AnimationMap::default());
        let t0 = Instant::now();
        frame(&mut blocks, &mut anims, 200, 0, t0);
        wheel_blocks(&mut blocks, &mut anims, KEY, -180.0, VIEW, t0);
        let end = t0 + anim::FAST;
        frame(&mut blocks, &mut anims, 200, 0, end);
        let top = top_line(&blocks);
        frame(
            &mut blocks,
            &mut anims,
            200,
            0,
            end + Duration::from_secs(1),
        );
        assert_eq!(top_line(&blocks), top);
        frame(
            &mut blocks,
            &mut anims,
            1_200,
            0,
            end + Duration::from_secs(2),
        );
        assert_eq!(top_line(&blocks), top);
    }

    #[test]
    fn blocks_keep_the_top_line_with_a_full_history() {
        let (mut blocks, mut anims) = (BlockViewport::new(), AnimationMap::default());
        let t0 = Instant::now();
        frame(&mut blocks, &mut anims, 2_000, 1_000, t0);
        blocks.scroll_by(-5_007.0, VIEW);
        let top = top_line(&blocks);
        for i in 1..=500 {
            frame(&mut blocks, &mut anims, 2_000 + i, 1_000 + i, t0);
            assert_eq!(top_line(&blocks), top, "after {i} lines");
        }
    }

    fn term(lines: usize, scrollback: usize) -> (Term<VoidListener>, Processor) {
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        let mut term = Term::new(config, &TermSize::new(20, 10), VoidListener);
        let mut parser = Processor::new();
        write_lines(&mut term, &mut parser, 0, lines);
        (term, parser)
    }

    fn write_lines(term: &mut Term<VoidListener>, parser: &mut Processor, from: usize, n: usize) {
        for i in from..from + n {
            parser.advance(term, format!("line {i}\r\n").as_bytes());
        }
    }

    /// Text of the first row in view.
    fn top_text(term: &Term<VoidListener>) -> String {
        let row = &term.grid()[Line(-(term.grid().display_offset() as i32))];
        let text: String = (0..20).map(|c| row[Column(c)].c).collect();
        text.trim_end().to_owned()
    }

    /// Lines that entered the history after `lines` were written.
    fn lth(lines: usize) -> u64 {
        lines as u64 - 9
    }

    #[test]
    fn output_during_the_animation_keeps_its_destination() {
        let t0 = Instant::now();
        // From the bottom and from further up.
        for start in [0, 30] {
            // What the scroll reaches with no output.
            let (mut quiet, _) = term(200, 1_000);
            quiet.scroll_display(Scroll::Delta(start));
            let (mut anims, mut seen) = (AnimationMap::default(), 0);
            start_grid(&quiet, &mut anims, KEY, 12, lth(200), &mut seen, t0);
            let end = t0 + anim::FAST;
            apply_grid(&mut quiet, &mut anims, KEY, lth(200), &mut seen, end);
            let expected = top_text(&quiet);
            assert_eq!(quiet.grid().display_offset() as i32, start + 12);

            // The output comes before the first frame, or in the middle.
            for first in [t0, t0 + anim::FAST / 3] {
                let (mut term, mut parser) = term(200, 1_000);
                term.scroll_display(Scroll::Delta(start));
                let (mut anims, mut seen) = (AnimationMap::default(), 0);
                start_grid(&term, &mut anims, KEY, 12, lth(200), &mut seen, t0);
                apply_grid(&mut term, &mut anims, KEY, lth(200), &mut seen, first);
                write_lines(&mut term, &mut parser, 200, 100);
                let mid = t0 + anim::FAST / 2;
                apply_grid(&mut term, &mut anims, KEY, lth(300), &mut seen, mid);
                apply_grid(&mut term, &mut anims, KEY, lth(300), &mut seen, end);
                assert_eq!(top_text(&term), expected, "from {start}");
                assert!(!anims.has(KEY));
            }
        }
    }

    #[test]
    fn a_scroll_to_the_bottom_gets_there_with_output() {
        let (mut term, mut parser) = term(200, 1_000);
        term.scroll_display(Scroll::Delta(5));
        let (mut anims, mut seen) = (AnimationMap::default(), 0);
        let t0 = Instant::now();
        start_grid(&term, &mut anims, KEY, -30, lth(200), &mut seen, t0);
        write_lines(&mut term, &mut parser, 200, 100);
        let end = t0 + anim::FAST;
        apply_grid(&mut term, &mut anims, KEY, lth(300), &mut seen, end);
        assert_eq!(term.grid().display_offset(), 0);
    }

    #[test]
    fn wheel_down_to_the_end_pins_again() {
        let (mut blocks, mut anims) = (BlockViewport::new(), AnimationMap::default());
        let t0 = Instant::now();
        frame(&mut blocks, &mut anims, 200, 0, t0);
        wheel_blocks(&mut blocks, &mut anims, KEY, -180.0, VIEW, t0);
        assert!(!blocks.pinned_to_bottom);
        let t1 = t0 + anim::FAST;
        frame(&mut blocks, &mut anims, 200, 0, t1);
        assert!(blocks.is_scrolled_up(VIEW));
        wheel_blocks(&mut blocks, &mut anims, KEY, 60.0, VIEW, t1);
        assert!(!blocks.pinned_to_bottom);
        wheel_blocks(&mut blocks, &mut anims, KEY, 500.0, VIEW, t1);
        assert!(blocks.pinned_to_bottom);
        // Output that comes meanwhile does not leave it short of the end.
        frame(&mut blocks, &mut anims, 300, 0, t1 + anim::FAST);
        assert_eq!(blocks.scroll_y, blocks.max_scroll(VIEW));
        assert!(!blocks.is_scrolled_up(VIEW));
    }

    #[test]
    fn blocks_keep_the_destination_of_a_scroll_with_a_full_history() {
        let t0 = Instant::now();
        let end = t0 + anim::FAST;
        let mut tops = Vec::new();
        for new in [0, 300] {
            let (mut blocks, mut anims) = (BlockViewport::new(), AnimationMap::default());
            frame(&mut blocks, &mut anims, 2_000, 1_000, t0);
            wheel_blocks(&mut blocks, &mut anims, KEY, -5_007.0, VIEW, t0);
            let mid = t0 + anim::FAST / 2;
            frame(&mut blocks, &mut anims, 2_000, 1_000, mid);
            frame(&mut blocks, &mut anims, 2_000 + new, 1_000 + new, mid);
            frame(&mut blocks, &mut anims, 2_000 + new, 1_000 + new, end);
            tops.push(top_line(&blocks));
        }
        assert_eq!(tops[0], tops[1]);
    }

    #[test]
    fn an_evicted_top_line_shows_the_oldest_available() {
        let (mut blocks, mut anims) = (BlockViewport::new(), AnimationMap::default());
        let t0 = Instant::now();
        frame(&mut blocks, &mut anims, 2_000, 1_000, t0);
        blocks.scroll_by(-19_000.0, VIEW);
        let top = top_line(&blocks);
        assert!(top < 1_100, "{top}");
        for oldest in [1_200, 1_201, 1_500] {
            frame(&mut blocks, &mut anims, 1_000 + oldest, oldest, t0);
            assert_eq!(top_line(&blocks), oldest);
        }
    }
}
