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

/// Starts scrolling the grid by `lines` (positive: into the history),
/// retargeting a scroll in progress.
pub fn start_grid<T>(
    term: &Term<T>,
    anims: &mut AnimationMap,
    key: AnimKey,
    lines: i32,
    now: Instant,
) {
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
    now: Instant,
) -> f32 {
    if !anims.has(key) {
        return 0.0;
    }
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
    slide_blocks(blocks, anims, key, from, to, now);
}

/// Moves the blocks view, just rebuilt, to where the scroll `key` is at
/// `now`. A finished scroll is dropped.
pub fn apply_blocks(
    blocks: &mut BlockViewport,
    anims: &mut AnimationMap,
    key: AnimKey,
    viewport_height: f32,
    now: Instant,
) {
    if !anims.has(key) {
        return;
    }
    let max = blocks.max_scroll(viewport_height);
    blocks.scroll_y = anims.value(key, blocks.scroll_y, now).clamp(0.0, max);
    if !anims.is_key_active(key, now) {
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
        blocks.rebuild(
            &running(),
            AbsLine(last),
            AbsLine(oldest),
            None,
            None,
            metrics(),
            VIEW,
        );
        apply_blocks(blocks, anims, KEY, VIEW, now);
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
    #[ignore = "SPEC 39 step 2: the wheel does not unpin the view"]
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
    #[ignore = "SPEC 39 step 2: evicted lines slide the content under the view"]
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

    #[test]
    #[ignore = "SPEC 39 step 2: the animation overwrites the display offset"]
    fn output_during_the_animation_keeps_its_destination() {
        // What the scroll reaches with no output.
        let (mut quiet, _) = term(200, 1_000);
        let mut anims = AnimationMap::default();
        let t0 = Instant::now();
        start_grid(&quiet, &mut anims, KEY, 12, t0);
        apply_grid(&mut quiet, &mut anims, KEY, t0 + anim::FAST);
        let expected = top_text(&quiet);

        let (mut term, mut parser) = term(200, 1_000);
        let mut anims = AnimationMap::default();
        start_grid(&term, &mut anims, KEY, 12, t0);
        apply_grid(&mut term, &mut anims, KEY, t0 + anim::FAST / 3);
        write_lines(&mut term, &mut parser, 200, 100);
        apply_grid(&mut term, &mut anims, KEY, t0 + anim::FAST / 2);
        apply_grid(&mut term, &mut anims, KEY, t0 + anim::FAST);
        assert_eq!(top_text(&term), expected);
    }
}
