//! The one scrollbar of the interface (SPEC 12), for the grid, the blocks,
//! the palette, the popups, the settings and the statistics.
//!
//! Every frame each scrollable surface registers its area and extent with
//! [`Scrollbars::draw`], which draws the shared scrollbar
//! ([`widgets::scrollbar`]) and keeps its track for the pointer: hover
//! widens it, the thumb drags and a press on the track moves one page. The
//! scrollbar shows when its surface scrolls (its offset changed since the
//! last frame) and hides [`widgets::SCROLLBAR_HIDE_MS`] later, with one
//! wakeup and no frames in between.

use std::collections::HashMap;
use std::time::Instant;

use super::design::SCROLLBAR_MIN_THUMB;
use super::layout::Rect;
use super::widgets::{self, Painter, ScrollMetrics, ScrollbarState, TrackHit};

/// What a scrollbar scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScrollTarget {
    Grid,
    Blocks,
    Palette,
    Completion,
    HistorySearch,
    Settings,
    Stats,
    /// The detail of the Extensions view.
    Extensions,
    /// The file viewer of the active tab (SPEC 13).
    Viewer,
}

/// One scrollbar drawn this frame.
#[derive(Debug, Clone, Copy)]
struct Track {
    target: ScrollTarget,
    track: Rect,
    metrics: ScrollMetrics,
    /// Shortest thumb, in physical pixels.
    min_thumb: f32,
}

/// Scrollbars of the frame and their state across frames.
#[derive(Debug, Default)]
pub struct Scrollbars {
    states: HashMap<ScrollTarget, ScrollbarState>,
    /// Offset of each target last frame (a change shows its scrollbar).
    offsets: HashMap<ScrollTarget, f32>,
    tracks: Vec<Track>,
    /// Target whose thumb is being dragged.
    dragging: Option<ScrollTarget>,
}

impl Scrollbars {
    /// Forgets last frame's tracks; call before drawing a frame.
    pub fn begin_frame(&mut self) {
        self.tracks.clear();
    }

    /// Draws the scrollbar of `target` at the right of `area` (nothing when
    /// nothing scrolls) and registers it for the pointer.
    pub fn draw(
        &mut self,
        p: &mut Painter,
        target: ScrollTarget,
        area: Rect,
        metrics: ScrollMetrics,
        now: Instant,
    ) {
        let state = self.states.entry(target).or_default();
        if let Some(prev) = self.offsets.insert(target, metrics.offset)
            && (prev - metrics.offset).abs() >= 0.5
        {
            state.scrolled(now);
        }
        if !metrics.scrollable() || area.is_empty() {
            state.hovered = false;
            return;
        }
        let track = widgets::scrollbar(p, area, metrics, state, now, area);
        self.tracks.push(Track {
            target,
            track,
            metrics,
            min_thumb: p.s(SCROLLBAR_MIN_THUMB),
        });
    }

    fn track_at(&self, x: f32, y: f32) -> Option<Track> {
        self.tracks
            .iter()
            .rev()
            .find(|t| t.track.contains(x, y))
            .copied()
    }

    /// Whether `(x, y)` is on a scrollbar.
    pub fn over(&self, x: f32, y: f32) -> bool {
        self.dragging.is_some() || self.track_at(x, y).is_some()
    }

    /// Hover at `(x, y)`; returns whether a scrollbar changed (a redraw).
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        let over = self.track_at(x, y).map(|t| t.target);
        let mut changed = false;
        for (target, state) in &mut self.states {
            let hovered = over == Some(*target);
            if state.hovered != hovered {
                state.hovered = hovered;
                changed = true;
            }
        }
        changed
    }

    /// Left press at `(x, y)`. `None` when it is not on a scrollbar;
    /// otherwise the target and, for a press on the track, its new offset
    /// (one page up or down). A press on the thumb starts a drag.
    pub fn press(&mut self, x: f32, y: f32, now: Instant) -> Option<(ScrollTarget, Option<f32>)> {
        let t = self.track_at(x, y)?;
        let state = self.states.entry(t.target).or_default();
        state.scrolled(now);
        let offset = match widgets::scrollbar_hit(t.track, t.metrics, t.min_thumb, y)? {
            TrackHit::Thumb { grab } => {
                state.drag_grab = Some(grab);
                self.dragging = Some(t.target);
                None
            }
            TrackHit::PageUp => Some((t.metrics.offset - t.metrics.view).max(0.0)),
            TrackHit::PageDown => {
                Some((t.metrics.offset + t.metrics.view).min(t.metrics.max_offset()))
            }
        };
        Some((t.target, offset))
    }

    /// Pointer at `y` while dragging a thumb: the target and its offset.
    pub fn drag_to(&mut self, y: f32, now: Instant) -> Option<(ScrollTarget, f32)> {
        let target = self.dragging?;
        let t = self.tracks.iter().find(|t| t.target == target).copied()?;
        let state = self.states.get_mut(&target)?;
        state.scrolled(now);
        let grab = state.drag_grab?;
        Some((
            target,
            widgets::scrollbar_offset_at(t.track, t.metrics, t.min_thumb, y, grab),
        ))
    }

    /// Left release; returns whether it ended a drag.
    pub fn release(&mut self) -> bool {
        let Some(target) = self.dragging.take() else {
            return false;
        };
        if let Some(state) = self.states.get_mut(&target) {
            state.drag_grab = None;
        }
        true
    }

    /// When the next shown scrollbar hides (one redraw), if any.
    pub fn next_hide(&self, now: Instant) -> Option<Instant> {
        self.states
            .values()
            .filter(|s| !s.hovered && s.drag_grab.is_none())
            .filter_map(ScrollbarState::hide_at)
            .filter(|at| *at > now)
            .min()
    }
}

/// Extent of a list scrolled by whole rows: `len` rows of `row_h` pixels,
/// `visible` of them shown, the first one `first`.
pub fn row_metrics(len: usize, visible: usize, first: usize, row_h: f32) -> ScrollMetrics {
    ScrollMetrics {
        content: len as f32 * row_h,
        view: visible.min(len) as f32 * row_h,
        offset: first as f32 * row_h,
    }
}

/// First row for a scroll `offset` of a list with rows `row_h` high, at most
/// `max_first`.
pub fn row_for_offset(offset: f32, row_h: f32, max_first: usize) -> usize {
    if row_h <= 0.0 {
        return 0;
    }
    ((offset / row_h).round().max(0.0) as usize).min(max_first)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A registered track without drawing (the painter needs a GPU).
    fn register(bars: &mut Scrollbars, target: ScrollTarget, offset: f32, now: Instant) {
        let metrics = ScrollMetrics {
            content: 400.0,
            view: 100.0,
            offset,
        };
        let state = bars.states.entry(target).or_default();
        if let Some(prev) = bars.offsets.insert(target, offset)
            && (prev - offset).abs() >= 0.5
        {
            state.scrolled(now);
        }
        bars.tracks.push(Track {
            target,
            track: Rect::new(92.0, 0.0, 8.0, 100.0),
            metrics,
            min_thumb: 10.0,
        });
    }

    #[test]
    fn shows_after_a_scroll_and_hides_a_second_later() {
        let t0 = Instant::now();
        let mut bars = Scrollbars::default();
        register(&mut bars, ScrollTarget::Palette, 0.0, t0);
        // First sight: no scroll yet, nothing to hide.
        assert_eq!(bars.next_hide(t0), None);
        bars.begin_frame();
        register(&mut bars, ScrollTarget::Palette, 50.0, t0);
        assert_eq!(bars.next_hide(t0), Some(t0 + Duration::from_secs(1)));
        assert_eq!(bars.next_hide(t0 + Duration::from_secs(2)), None);
    }

    #[test]
    fn hover_track_press_pages_and_thumb_drags() {
        let t0 = Instant::now();
        let mut bars = Scrollbars::default();
        register(&mut bars, ScrollTarget::Settings, 150.0, t0);
        assert!(bars.hover(95.0, 50.0));
        assert!(!bars.hover(95.0, 50.0));
        assert!(bars.over(95.0, 50.0));
        assert!(!bars.over(10.0, 50.0));
        assert!(bars.hover(10.0, 50.0));

        // Thumb: offset 150 of 300 → thumb 25 px high at y 37.5 (38).
        assert_eq!(
            bars.press(95.0, 2.0, t0),
            Some((ScrollTarget::Settings, Some(50.0)))
        );
        assert_eq!(
            bars.press(95.0, 99.0, t0),
            Some((ScrollTarget::Settings, Some(250.0)))
        );
        assert_eq!(bars.press(10.0, 50.0, t0), None);
        assert_eq!(
            bars.press(95.0, 40.0, t0),
            Some((ScrollTarget::Settings, None))
        );
        let (target, offset) = bars.drag_to(500.0, t0).unwrap();
        assert_eq!(target, ScrollTarget::Settings);
        assert_eq!(offset, 300.0);
        assert!(bars.over(10.0, 10.0), "a drag owns the pointer");
        assert!(bars.release());
        assert!(!bars.release());
        assert!(bars.drag_to(0.0, t0).is_none());
    }

    #[test]
    fn row_lists_map_offsets_to_rows() {
        let m = row_metrics(30, 10, 5, 28.0);
        assert_eq!((m.content, m.view, m.offset), (840.0, 280.0, 140.0));
        assert_eq!(row_for_offset(140.0, 28.0, 20), 5);
        assert_eq!(row_for_offset(10_000.0, 28.0, 20), 20);
        assert_eq!(row_for_offset(-5.0, 28.0, 20), 0);
        assert!(!row_metrics(5, 10, 0, 28.0).scrollable());
    }
}
