//! The guides of a tree (v1.10.0): a thin bracket in the `border` color from
//! each folder to its rows. Shared by Files, the API tree and the windows
//! open from a session.

use super::layout::{Rect, rgba};
use super::widgets::Painter;

/// Deepest level that draws guides (one bit each).
const MAX_LEVELS: u16 = 63;

/// The levels whose line goes on below each row of `visible` (its depths, in
/// order): bit `l` says that a row of depth `l` with the same parent follows.
/// `rest` are the depths after the visible rows, read only as far as needed.
pub fn continued(visible: &[u16], rest: impl Iterator<Item = u16>) -> Vec<u64> {
    let mut open = 0u64;
    let mut shallowest = u16::MAX;
    for depth in rest {
        if depth < shallowest {
            shallowest = depth;
            open |= 1 << depth.min(MAX_LEVELS);
        }
        if depth <= 1 {
            break;
        }
    }
    let mut out = vec![0; visible.len()];
    for (slot, &depth) in out.iter_mut().zip(visible).rev() {
        *slot = open;
        let depth = depth.min(MAX_LEVELS);
        // Deeper lines end here: this row closes their folders.
        open = (open & ((1 << depth) - 1)) | (1 << depth);
    }
    out
}

/// Draws the guides of a row of `depth` in `row`. `left` is the x of the line
/// of level 1, `indent` the step of each level, `end` where the row's own
/// bracket stops (its icon).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter,
    row: Rect,
    left: f32,
    indent: f32,
    depth: u16,
    open: u64,
    end: f32,
    clip: Rect,
) {
    let before = std::mem::replace(&mut p.lines, true);
    let depth = depth.min(MAX_LEVELS);
    let color = rgba(p.tokens().border, 1.0);
    let w = p.hairline();
    let middle = (row.y + row.h * 0.5).floor();
    for level in 1..=depth {
        let x = (left + f32::from(level - 1) * indent).round();
        let goes_on = open & (1 << level) != 0;
        let bottom = match (level == depth, goes_on) {
            (_, true) => row.bottom(),
            (true, false) => middle + w,
            (false, false) => continue,
        };
        p.rect(
            Rect::new(x, row.y, w, bottom - row.y),
            color,
            None,
            0.0,
            clip,
        );
        if level == depth && end > x + w {
            p.rect(
                Rect::new(x + w, middle, end - x - w, w),
                color,
                None,
                0.0,
                clip,
            );
        }
    }
    p.lines = before;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_go_on_while_a_sibling_follows() {
        // src(0) a(1) b(2) c(1) readme(0)
        let open = continued(&[0, 1, 2, 1, 0], std::iter::empty());
        assert_eq!(open[1] & 0b10, 0b10, "a has c below");
        assert_eq!(open[2] & 0b110, 0b10, "b is the last of a, level 1 goes on");
        assert_eq!(open[3] & 0b10, 0, "c is the last of src");
        assert_eq!(open[4], 0);
    }

    #[test]
    fn rows_below_the_view_keep_the_lines_open() {
        let open = continued(&[1, 2], [2u16, 1, 0].into_iter());
        assert_eq!(open[1] & 0b110, 0b110);
        let closed = continued(&[1, 2], [0u16, 1].into_iter());
        assert_eq!(closed[1] & 0b110, 0);
    }
}
