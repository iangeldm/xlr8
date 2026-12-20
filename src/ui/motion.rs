//! Entrance of the top overlay (SPEC 12): palette, statistics, profile menu,
//! `Ctrl+R` and the completion popup appear with a fade and a 4 px rise over
//! `BASE`. They leave at once (v1.10.0): a fading copy of something already
//! closed reads as lag.
//!
//! The overlay draws itself as usual; [`OverlayMotion::frame`] then fades
//! and shifts what it drew. `ui.animations` is honored through the
//! [`AnimationMap`]: `"off"` shows at once, `"reduced"` fades without moving.

use std::time::Instant;

use crate::config::Animations;

use super::anim::{AnimKey, AnimationMap, BASE, Easing, MotionKind};
use super::design::SPACE;
use super::primitives::{DrawMark, UiDrawList};
use super::state::WidgetId;

/// Rise of an appearing overlay, in logical pixels.
const RISE: f32 = SPACE[2];

/// Which overlay is on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Palette,
    Stats,
    ProfileMenu,
    HistorySearch,
    Completion,
    Welcome,
    ContextMenu,
}

impl OverlayKind {
    fn key(self) -> AnimKey {
        match self {
            OverlayKind::Palette | OverlayKind::Stats | OverlayKind::Welcome => AnimKey::ModalEnter,
            OverlayKind::ProfileMenu => AnimKey::PopupEnter(WidgetId::NewTabMenu),
            OverlayKind::ContextMenu => AnimKey::PopupEnter(WidgetId::ContextMenuItem(u16::MAX)),
            OverlayKind::HistorySearch | OverlayKind::Completion => {
                AnimKey::PopupEnter(WidgetId::InputEditor)
            }
        }
    }
}

/// State of the overlay transitions.
#[derive(Debug, Default)]
pub struct OverlayMotion {
    current: Option<OverlayKind>,
}

impl OverlayMotion {
    /// Runs once per frame after the overlays are drawn. `drawn` is the
    /// overlay on top this frame and the range it drew in `out`.
    pub fn frame(
        &mut self,
        drawn: Option<(OverlayKind, DrawMark, DrawMark)>,
        out: &mut UiDrawList,
        anims: &mut AnimationMap,
        scale: f32,
        now: Instant,
    ) {
        let kind = drawn.map(|(k, ..)| k);
        if kind != self.current {
            // Context menus show complete on their first frame (SPEC 22).
            if let Some(kind) = kind.filter(|k| *k != OverlayKind::ContextMenu) {
                anims.start(
                    kind.key(),
                    0.0,
                    1.0,
                    BASE,
                    Easing::OutCubic,
                    MotionKind::Fade,
                    now,
                );
            }
            self.current = kind;
        }
        if let Some((kind, from, to)) = drawn {
            let t = anims.value(kind.key(), 1.0, now);
            if t < 1.0 {
                let rise = if anims.mode() == Animations::On {
                    ((1.0 - t) * RISE * scale).round()
                } else {
                    0.0
                };
                out.transform(from, to, t, rise);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::primitives::RectInstance;

    fn draw(out: &mut UiDrawList) -> (DrawMark, DrawMark) {
        let from = out.mark();
        out.push_rect(RectInstance::solid([0.0, 10.0], [4.0, 4.0], [1.0; 4]));
        (from, out.mark())
    }

    #[test]
    fn overlay_fades_in_and_closes_at_once() {
        let t0 = Instant::now();
        let mut anims = AnimationMap::default();
        let mut motion = OverlayMotion::default();

        // Opening: transparent and 4 px low on the first frame.
        let mut out = UiDrawList::default();
        let (a, b) = draw(&mut out);
        motion.frame(
            Some((OverlayKind::Palette, a, b)),
            &mut out,
            &mut anims,
            1.0,
            t0,
        );
        assert_eq!(out.rects[0].color[3], 0.0);
        assert_eq!(out.rects[0].pos[1], 14.0);

        // Settled.
        let t1 = t0 + BASE;
        let mut out = UiDrawList::default();
        let (a, b) = draw(&mut out);
        motion.frame(
            Some((OverlayKind::Palette, a, b)),
            &mut out,
            &mut anims,
            1.0,
            t1,
        );
        assert_eq!(out.rects[0].color[3], 1.0);

        // Closed: nothing of it is left on the next frame.
        let mut out = UiDrawList::default();
        motion.frame(None, &mut out, &mut anims, 1.0, t1);
        assert!(!anims.is_active(t1));
        assert!(out.rects.is_empty());
    }

    #[test]
    fn animations_off_shows_and_hides_at_once() {
        let t0 = Instant::now();
        let mut anims = AnimationMap::default();
        anims.set_mode(Animations::Off);
        let mut motion = OverlayMotion::default();
        let mut out = UiDrawList::default();
        let (a, b) = draw(&mut out);
        motion.frame(
            Some((OverlayKind::Stats, a, b)),
            &mut out,
            &mut anims,
            1.0,
            t0,
        );
        assert_eq!(out.rects[0].color[3], 1.0);
        assert_eq!(out.rects[0].pos[1], 10.0);
        let mut out = UiDrawList::default();
        motion.frame(None, &mut out, &mut anims, 1.0, t0);
        assert!(out.rects.is_empty());
        assert!(!anims.is_active(t0));
    }
}
