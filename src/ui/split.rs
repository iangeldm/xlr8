//! The split tree of a group arranged by hand (SPEC 35): placing its windows,
//! adding and removing them, and turning the automatic tiling into a tree.

use crate::event::TabId;

use super::layout::Rect;

/// A share a split never goes beyond, either way.
pub const MIN_RATIO: f32 = 0.05;
pub const MAX_RATIO: f32 = 0.95;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    /// The halves side by side.
    Horizontal,
    /// One on top of the other.
    Vertical,
}

impl SplitAxis {
    /// The axis that halves the longer side of `rect`.
    pub fn longer(rect: Rect) -> Self {
        if rect.w >= rect.h {
            Self::Horizontal
        } else {
            Self::Vertical
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SplitNode {
    Pane(TabId),
    Split {
        axis: SplitAxis,
        /// Share of `first`.
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

/// A divider of the last layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Divider {
    /// Of the split in pre-order.
    pub index: u16,
    pub axis: SplitAxis,
    pub rect: Rect,
    /// What the split shares out, for a drag.
    pub area: Rect,
}

/// The two halves of `area` and the gap between them.
fn halves(area: Rect, axis: SplitAxis, ratio: f32, gap: f32) -> (Rect, Rect, Rect) {
    match axis {
        SplitAxis::Horizontal => {
            let usable = (area.w - gap).max(0.0);
            let w = (usable * ratio).round();
            (
                Rect::new(area.x, area.y, w, area.h),
                Rect::new(area.x + w, area.y, gap, area.h),
                Rect::new(area.x + w + gap, area.y, usable - w, area.h),
            )
        }
        SplitAxis::Vertical => {
            let usable = (area.h - gap).max(0.0);
            let h = (usable * ratio).round();
            (
                Rect::new(area.x, area.y, area.w, h),
                Rect::new(area.x, area.y + h, area.w, gap),
                Rect::new(area.x, area.y + h + gap, area.w, usable - h),
            )
        }
    }
}

/// The share of the first half when a drag puts the divider's center at
/// `pos`, keeping both halves at least `min` long when they fit.
pub fn ratio_at(divider: &Divider, pos: f32, gap: f32, min: f32) -> f32 {
    let (start, length) = match divider.axis {
        SplitAxis::Horizontal => (divider.area.x, divider.area.w),
        SplitAxis::Vertical => (divider.area.y, divider.area.h),
    };
    let usable = (length - gap).max(1.0);
    let low = (min / usable).clamp(MIN_RATIO, 0.5);
    ((pos - gap * 0.5 - start) / usable).clamp(low, 1.0 - low)
}

impl SplitNode {
    /// Every window, in reading order.
    pub fn panes(&self) -> Vec<TabId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<TabId>) {
        match self {
            Self::Pane(id) => out.push(*id),
            Self::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    pub fn contains(&self, id: TabId) -> bool {
        match self {
            Self::Pane(pane) => *pane == id,
            Self::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    /// Halves the window `target`: `new` takes the second half. Whether
    /// `target` is in the tree.
    pub fn split(&mut self, target: TabId, new: TabId, axis: SplitAxis) -> bool {
        match self {
            Self::Pane(id) if *id == target => {
                *self = Self::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(Self::Pane(target)),
                    second: Box::new(Self::Pane(new)),
                };
                true
            }
            Self::Pane(_) => false,
            Self::Split { first, second, .. } => {
                first.split(target, new, axis) || second.split(target, new, axis)
            }
        }
    }

    /// The tree without `id`, its space given to the other half of its
    /// split. `None`: nothing is left.
    pub fn without(self, id: TabId) -> Option<Self> {
        match self {
            Self::Pane(pane) => (pane != id).then_some(Self::Pane(pane)),
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => match (first.without(id), second.without(id)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    axis,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (one, other) => one.or(other),
            },
        }
    }

    /// Exchanges the places of two windows.
    pub fn swap(&mut self, a: TabId, b: TabId) {
        match self {
            Self::Pane(id) if *id == a => *id = b,
            Self::Pane(id) if *id == b => *id = a,
            Self::Pane(_) => {}
            Self::Split { first, second, .. } => {
                first.swap(a, b);
                second.swap(a, b);
            }
        }
    }

    /// Sets the share of the split `index` (pre-order).
    pub fn set_ratio(&mut self, index: u16, ratio: f32) -> bool {
        let mut next = 0;
        self.set_ratio_from(index, ratio, &mut next)
    }

    fn set_ratio_from(&mut self, index: u16, value: f32, next: &mut u16) -> bool {
        let Self::Split {
            ratio,
            first,
            second,
            ..
        } = self
        else {
            return false;
        };
        if *next == index {
            *ratio = value.clamp(MIN_RATIO, MAX_RATIO);
            return true;
        }
        *next += 1;
        first.set_ratio_from(index, value, next) || second.set_ratio_from(index, value, next)
    }

    /// Places the windows `shown` says in `area`, with `gap` between them. A
    /// half with none of them leaves its space to the other one.
    pub fn layout(
        &self,
        area: Rect,
        gap: f32,
        shown: &dyn Fn(TabId) -> bool,
        panes: &mut Vec<(TabId, Rect)>,
        dividers: &mut Vec<Divider>,
    ) {
        let mut next = 0;
        self.place(area, gap, shown, panes, dividers, &mut next);
    }

    fn any(&self, shown: &dyn Fn(TabId) -> bool) -> bool {
        match self {
            Self::Pane(id) => shown(*id),
            Self::Split { first, second, .. } => first.any(shown) || second.any(shown),
        }
    }

    fn splits(&self) -> u16 {
        match self {
            Self::Pane(_) => 0,
            Self::Split { first, second, .. } => 1 + first.splits() + second.splits(),
        }
    }

    fn place(
        &self,
        area: Rect,
        gap: f32,
        shown: &dyn Fn(TabId) -> bool,
        panes: &mut Vec<(TabId, Rect)>,
        dividers: &mut Vec<Divider>,
        next: &mut u16,
    ) {
        match self {
            Self::Pane(id) => {
                if shown(*id) {
                    panes.push((*id, area));
                }
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let index = *next;
                *next += 1;
                match (first.any(shown), second.any(shown)) {
                    (true, true) => {
                        let (a, rect, b) = halves(area, *axis, *ratio, gap);
                        dividers.push(Divider {
                            index,
                            axis: *axis,
                            rect,
                            area,
                        });
                        first.place(a, gap, shown, panes, dividers, next);
                        second.place(b, gap, shown, panes, dividers, next);
                    }
                    (true, false) => {
                        first.place(area, gap, shown, panes, dividers, next);
                        *next += second.splits();
                    }
                    (false, true) => {
                        *next += first.splits();
                        second.place(area, gap, shown, panes, dividers, next);
                    }
                    (false, false) => *next += first.splits() + second.splits(),
                }
            }
        }
    }

    /// The tree that places `ids` where the automatic tiling with these
    /// column and row weights does in `area`. `None`: no windows.
    pub fn from_auto(
        cols: &[f32],
        rows: &[Vec<f32>],
        ids: &[TabId],
        area: Rect,
        gap: f32,
    ) -> Option<Self> {
        let mut columns = Vec::new();
        let mut ids = ids.iter();
        let widths = sizes(cols, area.w, gap);
        for (width, weights) in widths.into_iter().zip(rows) {
            let heights = sizes(weights, area.h, gap);
            let stacked: Vec<(Self, f32)> = heights
                .into_iter()
                .filter_map(|h| ids.next().map(|&id| (Self::Pane(id), h)))
                .collect();
            if let Some(column) = chain(stacked, SplitAxis::Vertical, area.h, gap) {
                columns.push((column, width));
            }
        }
        chain(columns, SplitAxis::Horizontal, area.w, gap)
    }

    fn rects(&self, area: Rect, gap: f32, shown: &dyn Fn(TabId) -> bool) -> Vec<(TabId, Rect)> {
        let (mut panes, mut dividers) = (Vec::new(), Vec::new());
        self.layout(area, gap, shown, &mut panes, &mut dividers);
        panes
    }

    /// Whether every window shown is at least `min` (`[width, height]`).
    pub fn fits(&self, area: Rect, gap: f32, min: [f32; 2], shown: &dyn Fn(TabId) -> bool) -> bool {
        self.rects(area, gap, shown)
            .iter()
            .all(|(_, r)| r.w >= min[0] && r.h >= min[1])
    }

    /// The shown window with the most area (the first on a tie).
    pub fn largest(&self, area: Rect, gap: f32, shown: &dyn Fn(TabId) -> bool) -> Option<TabId> {
        let mut best: Option<(TabId, f32)> = None;
        for (id, r) in self.rects(area, gap, shown) {
            if best.is_none_or(|(_, a)| r.w * r.h > a) {
                best = Some((id, r.w * r.h));
            }
        }
        best.map(|(id, _)| id)
    }

    /// An explicit split (`split_right`, `split_down`): `new` halves `target`
    /// on `axis`. Nothing changes, and `false` comes back, when a window would
    /// end up under `min`.
    pub fn try_split(
        &mut self,
        target: TabId,
        new: TabId,
        axis: SplitAxis,
        area: Rect,
        gap: f32,
        min: [f32; 2],
    ) -> bool {
        let mut next = self.clone();
        if !next.split(target, new, axis) || !next.fits(area, gap, min, &|_| true) {
            return false;
        }
        *self = next;
        true
    }

    /// A new window (a terminal, a file, a diff): it halves the focused one
    /// along its longer side; if that leaves a window under `min`, the largest
    /// one; and if nothing fits, it opens there anyway.
    pub fn add_window(
        &mut self,
        focused: Option<TabId>,
        new: TabId,
        area: Rect,
        gap: f32,
        min: [f32; 2],
    ) {
        let panes = self.rects(area, gap, &|_| true);
        let along = |id: TabId| {
            let rect = panes.iter().find(|(p, _)| *p == id)?.1;
            Some(SplitAxis::longer(rect))
        };
        let largest = self.largest(area, gap, &|_| true);
        let first = focused.filter(|&id| self.contains(id));
        for target in [first, largest].into_iter().flatten() {
            let axis = along(target).unwrap_or(SplitAxis::Horizontal);
            if self.try_split(target, new, axis, area, gap, min) {
                return;
            }
        }
        if let Some(target) = largest.or(first).or_else(|| self.panes().first().copied()) {
            let axis = along(target).unwrap_or(SplitAxis::Horizontal);
            self.split(target, new, axis);
        }
    }

    /// Levels of the tree.
    #[allow(dead_code)] // Checked when a session is restored, next step.
    pub fn depth(&self) -> usize {
        match self {
            Self::Pane(_) => 1,
            Self::Split { first, second, .. } => 1 + first.depth().max(second.depth()),
        }
    }
}

/// The pixels the automatic tiling gives each weight of `length`.
fn sizes(weights: &[f32], length: f32, gap: f32) -> Vec<f32> {
    let total: f32 = weights.iter().sum();
    let usable = (length - gap * (weights.len() as f32 - 1.0)).max(0.0);
    let mut at = 0.0;
    weights
        .iter()
        .enumerate()
        .map(|(i, weight)| {
            let size = if i + 1 == weights.len() {
                (length - at).max(0.0)
            } else {
                (usable * weight / total).round()
            };
            at += size + gap;
            size
        })
        .collect()
}

/// `parts` with their sizes, as splits one after the other.
fn chain(
    mut parts: Vec<(SplitNode, f32)>,
    axis: SplitAxis,
    length: f32,
    gap: f32,
) -> Option<SplitNode> {
    if parts.len() <= 1 {
        return parts.pop().map(|(node, _)| node);
    }
    let (first, size) = parts.remove(0);
    let usable = (length - gap).max(1.0);
    let second = chain(parts, axis, length - size - gap, gap)?;
    Some(SplitNode::Split {
        axis,
        ratio: (size / usable).clamp(MIN_RATIO, MAX_RATIO),
        first: Box::new(first),
        second: Box::new(second),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 10.0,
        y: 20.0,
        w: 1593.0,
        h: 907.0,
    };

    fn ids(n: u64) -> Vec<TabId> {
        (1..=n).map(TabId).collect()
    }

    fn place(tree: &SplitNode) -> (Vec<(TabId, Rect)>, Vec<Divider>) {
        let (mut panes, mut dividers) = (Vec::new(), Vec::new());
        tree.layout(AREA, 6.0, &|_| true, &mut panes, &mut dividers);
        (panes, dividers)
    }

    #[test]
    fn splitting_halves_only_the_target() {
        let mut tree = SplitNode::Pane(TabId(1));
        assert!(tree.split(TabId(1), TabId(2), SplitAxis::Horizontal));
        assert!(tree.split(TabId(2), TabId(3), SplitAxis::Vertical));
        assert!(!tree.split(TabId(9), TabId(4), SplitAxis::Vertical));
        let (panes, dividers) = place(&tree);
        assert_eq!(panes[0].1, Rect::new(10.0, 20.0, 794.0, 907.0));
        assert_eq!(panes[1].1, Rect::new(810.0, 20.0, 793.0, 451.0));
        assert_eq!(panes[2].1.bottom(), AREA.bottom());
        assert_eq!(dividers.len(), 2);
        assert_eq!(dividers[1].index, 1);
    }

    #[test]
    fn closing_gives_the_space_to_the_other_half_only() {
        let mut tree = SplitNode::Pane(TabId(1));
        tree.split(TabId(1), TabId(2), SplitAxis::Horizontal);
        tree.split(TabId(2), TabId(3), SplitAxis::Vertical);
        let before = place(&tree).0;
        let tree = tree.without(TabId(3)).expect("tree");
        let after = place(&tree).0;
        assert_eq!(after[0], before[0]);
        assert_eq!(after[1].1, Rect::new(810.0, 20.0, 793.0, 907.0));
        assert_eq!(
            tree.clone().without(TabId(1)),
            Some(SplitNode::Pane(TabId(2)))
        );
        assert_eq!(SplitNode::Pane(TabId(1)).without(TabId(1)), None);
    }

    #[test]
    fn a_hidden_window_leaves_its_space_and_takes_it_back() {
        let mut tree = SplitNode::Pane(TabId(1));
        tree.split(TabId(1), TabId(2), SplitAxis::Horizontal);
        tree.split(TabId(2), TabId(3), SplitAxis::Vertical);
        let (mut panes, mut dividers) = (Vec::new(), Vec::new());
        tree.layout(AREA, 6.0, &|id| id != TabId(1), &mut panes, &mut dividers);
        assert_eq!(panes[0].1.w, AREA.w);
        // The split left keeps its number.
        assert_eq!(dividers[0].index, 1);
    }

    #[test]
    fn the_automatic_tiling_converts_without_moving_anything() {
        for n in 1..=9 {
            let shape = crate::ui::mosaic::columns(n);
            let cols: Vec<f32> = (0..shape.len()).map(|i| 1.0 + i as f32 * 0.3).collect();
            let rows: Vec<Vec<f32>> = shape
                .iter()
                .map(|&r| (0..r).map(|i| 1.0 + i as f32 * 0.5).collect())
                .collect();
            let ids = ids(n as u64);
            let tree = SplitNode::from_auto(&cols, &rows, &ids, AREA, 6.0).expect("tree");
            let (panes, _) = place(&tree);
            let widths = sizes(&cols, AREA.w, 6.0);
            let mut x = AREA.x;
            let mut at = 0;
            for (width, weights) in widths.iter().zip(&rows) {
                let mut y = AREA.y;
                for height in sizes(weights, AREA.h, 6.0) {
                    let (id, got) = panes[at];
                    assert_eq!(id, ids[at]);
                    let want = Rect::new(x, y, *width, height);
                    for (g, w) in [
                        (got.x, want.x),
                        (got.y, want.y),
                        (got.w, want.w),
                        (got.h, want.h),
                    ] {
                        assert!((g - w).abs() <= 1.0, "{n}: {got:?} {want:?}");
                    }
                    y += height + 6.0;
                    at += 1;
                }
                x += width + 6.0;
            }
        }
    }

    #[test]
    fn a_split_that_does_not_fit_is_not_made() {
        let mut tree = SplitNode::Pane(TabId(1));
        let small = Rect::new(0.0, 0.0, 300.0, 200.0);
        let min = [160.0, 90.0];
        assert!(!tree.try_split(TabId(1), TabId(2), SplitAxis::Horizontal, small, 6.0, min));
        assert_eq!(tree, SplitNode::Pane(TabId(1)));
        assert!(tree.try_split(TabId(1), TabId(2), SplitAxis::Vertical, small, 6.0, min));
        assert_eq!(tree.panes(), [TabId(1), TabId(2)]);
        assert!(!tree.try_split(TabId(2), TabId(3), SplitAxis::Vertical, small, 6.0, min));
    }

    #[test]
    fn a_new_window_halves_the_focused_one_along_its_longer_side() {
        let min = [160.0, 90.0];
        let mut tree = SplitNode::Pane(TabId(1));
        tree.add_window(Some(TabId(1)), TabId(2), AREA, 6.0, min);
        // A wide window is halved side by side; then the tall half stacks.
        tree.add_window(Some(TabId(2)), TabId(3), AREA, 6.0, min);
        let (panes, _) = place(&tree);
        assert_eq!(panes.len(), 3);
        assert_eq!(panes[1].1.w, panes[2].1.w);
        assert!(panes[1].1.h < AREA.h && panes[2].1.y > panes[1].1.y);
    }

    #[test]
    fn a_new_window_goes_to_the_largest_when_the_focused_cannot_split() {
        let min = [160.0, 90.0];
        let area = Rect::new(0.0, 0.0, 330.0, 100.0);
        let mut tree = SplitNode::Pane(TabId(1));
        tree.split(TabId(1), TabId(2), SplitAxis::Horizontal);
        tree.set_ratio(0, 0.25);
        // The focused one is the small half; the largest takes the new one
        // only if it fits, and when nothing does the window opens anyway.
        tree.add_window(Some(TabId(1)), TabId(3), area, 6.0, min);
        assert_eq!(tree.panes().len(), 3);
        assert!(!tree.fits(area, 6.0, min, &|_| true));
    }

    #[test]
    fn a_drag_stops_at_the_minimum() {
        let mut tree = SplitNode::Pane(TabId(1));
        tree.split(TabId(1), TabId(2), SplitAxis::Horizontal);
        let divider = place(&tree).1[0];
        let ratio = ratio_at(&divider, 0.0, 6.0, 160.0);
        assert!((ratio - 160.0 / 1587.0).abs() < 1e-4);
        assert!(tree.set_ratio(0, ratio));
        assert_eq!(place(&tree).0[0].1.w, 160.0);
        assert!(!tree.set_ratio(1, 0.5));
    }
}
