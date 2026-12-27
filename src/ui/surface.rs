//! The parts of the window that can be drawn again on their own (SPEC 43).
//!
//! A frame draws the surfaces something changed in and repeats what the last
//! one drew for the others: neither their text is laid out nor their lists
//! walked again. [`Reuse::ask_all`] is the safe default; only what knows what
//! it changes asks for less with [`Reuse::ask`].

use std::time::{Duration, Instant};

use super::primitives::{DrawMark, UiDrawList};
use super::state::{HitRegion, WidgetId};

/// Everything is drawn again at least this often while there are frames, for
/// what only time changes (a counter, «2 min ago»).
const WHOLE_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The terminal or the file with the focus.
    Pane,
    /// The other windows of the session, and the frames of all of them.
    Windows,
    TopBar,
    LeftPanels,
    RightPanels,
    StatusBar,
}

impl Surface {
    pub const ALL: [Surface; 6] = [
        Surface::Pane,
        Surface::Windows,
        Surface::TopBar,
        Surface::LeftPanels,
        Surface::RightPanels,
        Surface::StatusBar,
    ];
}

/// What the next frame has to draw again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dirty(u8);

impl Dirty {
    pub const NONE: Dirty = Dirty(0);
    pub const ALL: Dirty = Dirty((1 << Surface::ALL.len()) - 1);
    /// Every window of the session.
    pub const PANES: Dirty = Dirty(1 << Surface::Pane as u8 | 1 << Surface::Windows as u8);
    /// Both sides, for what is on the one or the other.
    pub const PANELS: Dirty =
        Dirty(1 << Surface::LeftPanels as u8 | 1 << Surface::RightPanels as u8);

    pub fn has(self, surface: Surface) -> bool {
        self.0 & 1 << surface as u8 != 0
    }
}

impl From<Surface> for Dirty {
    fn from(surface: Surface) -> Self {
        Self(1 << surface as u8)
    }
}

impl std::ops::BitOr for Dirty {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Dirty {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

/// What a surface drew in a frame.
#[derive(Debug, Clone, Copy, Default)]
struct Span {
    from: DrawMark,
    to: DrawMark,
    /// Its range in the hit regions of the window.
    hits: (usize, usize),
}

/// The layer a surface ends at, in a frame and in the next one.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cut {
    pub old: usize,
    pub new: usize,
    /// It was repeated: nothing in it changed.
    pub same: bool,
}

/// The frame before the one to paint.
pub struct LastFrame<'a> {
    pub list: &'a mut UiDrawList,
    /// Where each surface ends.
    pub cuts: Vec<Cut>,
    /// The number of the new one.
    pub number: u64,
}

/// The last frame of a window, for the next one.
#[derive(Debug)]
pub struct Reuse<K> {
    /// `None`: nobody said what changed, which is everything.
    asked: Option<Dirty>,
    /// Surfaces with something in motion when they were drawn.
    moving: Dirty,
    /// Something was drawn over the surfaces.
    covered: bool,
    /// What the place of every surface depends on.
    key: Option<K>,
    whole_at: Option<Instant>,
    last: UiDrawList,
    last_hits: Vec<HitRegion>,
    spans: [Span; Surface::ALL.len()],
    /// Those of the last frame.
    last_spans: [Span; Surface::ALL.len()],
    /// Of the frame being drawn.
    again: Dirty,
    number: u64,
}

impl<K> Default for Reuse<K> {
    fn default() -> Self {
        Self {
            asked: None,
            moving: Dirty::NONE,
            covered: false,
            key: None,
            whole_at: None,
            last: UiDrawList::default(),
            last_hits: Vec::new(),
            spans: Default::default(),
            last_spans: Default::default(),
            again: Dirty::ALL,
            number: 0,
        }
    }
}

impl<K: PartialEq> Reuse<K> {
    pub fn ask_all(&mut self) {
        self.asked = Some(Dirty::ALL);
    }

    pub fn ask(&mut self, dirty: Dirty) {
        self.asked = Some(self.asked.unwrap_or(Dirty::NONE) | dirty);
    }

    /// The frame about to start has to draw `dirty` too, whatever asked for it.
    pub fn widen(&mut self, dirty: Dirty) {
        self.asked = self.asked.map(|asked| asked | dirty);
    }

    /// Starts a frame: `list` and `hits` have the last one, and end up empty.
    /// `key` changes with whatever moves every surface.
    pub fn start(
        &mut self,
        list: &mut UiDrawList,
        hits: &mut Vec<HitRegion>,
        key: K,
        whole: bool,
        now: Instant,
    ) {
        let asked = self.asked.take().unwrap_or(Dirty::ALL) | self.moving;
        let recent = |at: Instant| now.duration_since(at) < WHOLE_EVERY;
        let same = self.key.as_ref() == Some(&key)
            && !self.covered
            && !whole
            && self.whole_at.is_some_and(recent);
        self.again = if same { asked } else { Dirty::ALL };
        if self.again == Dirty::ALL {
            self.whole_at = Some(now);
        }
        self.key = Some(key);
        self.number += 1;
        self.last_spans = std::mem::take(&mut self.spans);
        std::mem::swap(list, &mut self.last);
        std::mem::swap(hits, &mut self.last_hits);
        list.clear();
        hits.clear();
    }

    /// The last frame, to paint the one that ends now.
    pub fn last(&mut self) -> LastFrame<'_> {
        let mut cuts: Vec<Cut> = Vec::with_capacity(self.spans.len());
        for surface in Surface::ALL {
            let at = surface as usize;
            let last = cuts.last().copied().unwrap_or_default();
            cuts.push(Cut {
                old: self.last_spans[at].to.layer().max(last.old),
                new: self.spans[at].to.layer().max(last.new),
                same: !self.draws(surface),
            });
        }
        LastFrame {
            list: &mut self.last,
            cuts,
            number: self.number,
        }
    }

    /// Whether this frame draws `surface` again.
    pub fn draws(&self, surface: Surface) -> bool {
        self.again.has(surface)
    }

    /// Puts in `list` and `hits` what `surface` drew in the last frame.
    pub fn repeat(&mut self, surface: Surface, list: &mut UiDrawList, hits: &mut Vec<HitRegion>) {
        let span = self.last_spans[surface as usize];
        list.repeat(&self.last, span.from, span.to);
        let last = self.last_hits.get_mut(span.hits.0..span.hits.1);
        hits.extend(last.into_iter().flatten().map(|h| HitRegion {
            tooltip: h.tooltip.take(),
            ..*h
        }));
    }

    /// `surface` is drawn, from `from` and the hit region `first`.
    pub fn drawn(
        &mut self,
        surface: Surface,
        from: DrawMark,
        first: usize,
        list: &mut UiDrawList,
        hits: usize,
    ) {
        self.spans[surface as usize] = Span {
            from,
            to: list.mark(),
            hits: (first, hits),
        };
    }

    /// The frame is ready: `covered` if something is over the surfaces, and
    /// `moving` what an animation is changing.
    pub fn end(&mut self, covered: bool, moving: Dirty) {
        self.covered = covered;
        self.moving = moving;
    }

    /// The surfaces `id` is in; every one when it is in none of them. `hits`
    /// are the regions of the last frame.
    pub fn surfaces_of(&self, id: WidgetId, hits: &[HitRegion]) -> Dirty {
        let mut found = Dirty::NONE;
        for (i, _) in hits.iter().enumerate().filter(|(_, h)| h.id == id) {
            let on = |s: &Surface| {
                let (from, to) = self.spans[*s as usize].hits;
                (from..to).contains(&i)
            };
            match Surface::ALL.into_iter().find(on) {
                Some(surface) => found |= surface.into(),
                None => return Dirty::ALL,
            }
        }
        if found == Dirty::NONE {
            Dirty::ALL
        } else {
            found
        }
    }
}

#[cfg(test)]
mod tests {
    use winit::window::CursorIcon;

    use super::super::layout::Rect;
    use super::super::primitives::RectInstance;
    use super::*;

    struct Window {
        reuse: Reuse<u8>,
        list: UiDrawList,
        hits: Vec<HitRegion>,
        now: Instant,
    }

    impl Window {
        /// A frame where every surface draws a rectangle `size` wide and a
        /// region; returns the surfaces it drew.
        fn frame(&mut self, key: u8, size: f32, covered: bool) -> Vec<Surface> {
            let Self {
                reuse, list, hits, ..
            } = self;
            reuse.start(list, hits, key, false, self.now);
            let mut drew = Vec::new();
            for (i, surface) in Surface::ALL.into_iter().enumerate() {
                let (from, first) = (list.mark(), hits.len());
                if reuse.draws(surface) {
                    drew.push(surface);
                    list.push_rect(RectInstance::solid([i as f32, 0.0], [size, 1.0], [1.0; 4]));
                    hits.push(HitRegion {
                        id: WidgetId::SidebarTab(crate::event::TabId(i as u64)),
                        rect: Rect::new(i as f32, 0.0, size, 1.0),
                        cursor: CursorIcon::Default,
                        tooltip: Some(format!("{size}")),
                        enabled: true,
                    });
                } else {
                    reuse.repeat(surface, list, hits);
                }
                reuse.drawn(surface, from, first, list, hits.len());
            }
            reuse.end(covered, Dirty::NONE);
            drew
        }

        fn widths(&self) -> Vec<(f32, String)> {
            let rects = self.list.rects.iter().map(|r| r.size[0]);
            let tips = self.hits.iter().filter_map(|h| h.tooltip.clone());
            rects.zip(tips).collect()
        }
    }

    fn window() -> Window {
        let mut window = Window {
            reuse: Reuse::default(),
            list: UiDrawList::default(),
            hits: Vec::new(),
            now: Instant::now(),
        };
        assert_eq!(window.frame(0, 1.0, false), Surface::ALL);
        window
    }

    #[test]
    fn only_what_was_asked_is_drawn_again() {
        let mut window = window();
        window.reuse.ask(Surface::TopBar.into());
        window.reuse.ask(Surface::StatusBar.into());
        let drew = window.frame(0, 2.0, false);
        assert_eq!(drew, [Surface::TopBar, Surface::StatusBar]);
        // The others are the same, with their regions, frame after frame.
        window.reuse.ask(Surface::Pane.into());
        assert_eq!(window.frame(0, 3.0, false), [Surface::Pane]);
        let wide = [3.0, 1.0, 2.0, 1.0, 1.0, 2.0].map(|w: f32| (w, format!("{w}")));
        assert_eq!(window.widths(), wide);
        assert_eq!(window.list.layers().len(), 6);
    }

    #[test]
    fn everything_is_drawn_when_in_doubt() {
        let all = |change: fn(&mut Window) -> u8| {
            let mut window = window();
            window.reuse.ask(Surface::Pane.into());
            let key = change(&mut window);
            assert_eq!(window.frame(key, 2.0, false), Surface::ALL);
        };
        all(|w| {
            w.reuse.ask_all();
            0
        });
        // Moved, covered by something, a while later, or nobody asked.
        all(|_| 1);
        all(|w| {
            w.reuse.end(true, Dirty::NONE);
            0
        });
        all(|w| {
            w.now += WHOLE_EVERY;
            0
        });
        all(|w| {
            w.reuse.asked = None;
            0
        });
    }

    #[test]
    fn what_was_moving_is_drawn_again() {
        let mut window = window();
        window.reuse.end(false, Dirty::PANELS);
        window.reuse.ask(Dirty::NONE);
        let panels = [Surface::LeftPanels, Surface::RightPanels];
        assert_eq!(window.frame(0, 2.0, false), panels);
    }

    #[test]
    fn a_widget_is_found_in_its_surface() {
        let window = window();
        let of = |i| {
            let id = WidgetId::SidebarTab(crate::event::TabId(i));
            window.reuse.surfaces_of(id, &window.hits)
        };
        assert_eq!(of(3), Surface::LeftPanels.into());
        assert_eq!(of(9), Dirty::ALL);
    }
}
