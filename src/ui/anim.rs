//! Lightweight time-based UI animations (hover tint, toast/tooltip fade)
//! and the motion tokens of the design system (SPEC 12).
//!
//! Animations are strictly demand-driven: once all transitions reach their
//! target, [`AnimationMap::is_active`] returns `false` and the event loop
//! schedules zero wakeups. `ui.animations` is applied here, in one place:
//! `"off"` settles every animation at once and `"reduced"` keeps only short
//! fades.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::config::Animations;

use super::state::WidgetId;

/// Hover and press.
pub const FAST: Duration = Duration::from_millis(90);
/// Popups and dialogs appearing.
pub const BASE: Duration = Duration::from_millis(160);
/// Panels and the sidebar.
pub const SLOW: Duration = Duration::from_millis(240);
/// Smooth cursor slide.
#[allow(dead_code)] // Smooth cursor (SPEC 12 step 13).
pub const CURSOR: Duration = Duration::from_millis(80);
/// An exit lasts this fraction of its entrance.
#[allow(dead_code)] // The exit of an entrance (`exit`); overlays use `FAST`.
pub const EXIT_FACTOR: f32 = 0.75;

/// Duration of the exit matching an entrance of `entrance`.
#[allow(dead_code)] // Popup and dialog exits (SPEC 12 step 10).
pub fn exit(entrance: Duration) -> Duration {
    entrance.mul_f32(EXIT_FACTOR)
}

/// Easing curve of an animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // `InCubic` and `InOutCubic` arrive with exits and scrolling.
#[allow(clippy::enum_variant_names)] // The spec's names: every curve is cubic.
pub enum Easing {
    /// Entrances.
    OutCubic,
    /// Exits.
    InCubic,
    /// Movements from one place to another.
    InOutCubic,
}

impl Easing {
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Easing::OutCubic => ease_out_cubic(t),
            Easing::InCubic => ease_in_cubic(t),
            Easing::InOutCubic => ease_in_out_cubic(t),
        }
    }
}

/// What an animation changes, which decides how `ui.animations` treats it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionKind {
    /// Opacity: kept by `"reduced"`, capped at [`FAST`].
    Fade,
    /// Position, size, scroll or cursor: instant with `"reduced"`.
    Move,
}

/// Identifies one animated scalar channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(dead_code)] // Variants used across hover, tooltips, toasts, sidebar and overlays.
pub enum AnimKey {
    Hover(WidgetId),
    TooltipFade,
    ToastFade(u64),
    /// Width of the left side panels.
    SidebarWidth,
    /// Width of the right side panels (v0.16.0).
    DockRightWidth,
    TabBarOpacity,
    OverlayFade,
    /// Active tab indicator position (SPEC 12).
    TabIndicator,
    /// Position of a tab in the strip, so reordering slides it (tab id).
    TabOffset(u64),
    /// Active session indicator of the sidebar (vertical).
    SidebarIndicator,
    /// Position of a session row in the sidebar (tab id).
    SidebarOffset(u64),
    /// Entrance progress of a popup or menu.
    PopupEnter(WidgetId),
    /// Entrance progress of a dialog (palette, statistics, welcome).
    ModalEnter,
    /// Pixel scroll offset of a session.
    SmoothScroll(u64),
    /// Cursor slide of a session.
    SmoothCursor(u64),
    /// First visible line of a tab's file viewer (SPEC 13).
    ViewerScroll(u64),
    /// Copy feedback of a button (a single wakeup, no frames in between).
    CopyFeedback(WidgetId),
    /// Position and size of a window of the mosaic (tab id; 0 x, 1 y,
    /// 2 width, 3 height), so windows slide when they move (v0.17.0).
    Pane(u64, u8),
}

impl AnimKey {
    /// Kind of motion of this channel, used by [`AnimationMap::set_target`].
    pub fn kind(self) -> MotionKind {
        match self {
            AnimKey::SidebarWidth
            | AnimKey::DockRightWidth
            | AnimKey::TabIndicator
            | AnimKey::TabOffset(_)
            | AnimKey::SidebarIndicator
            | AnimKey::SidebarOffset(_)
            | AnimKey::SmoothScroll(_)
            | AnimKey::SmoothCursor(_)
            | AnimKey::ViewerScroll(_)
            | AnimKey::Pane(..) => MotionKind::Move,
            AnimKey::Hover(_)
            | AnimKey::TooltipFade
            | AnimKey::ToastFade(_)
            | AnimKey::TabBarOpacity
            | AnimKey::OverlayFade
            | AnimKey::PopupEnter(_)
            | AnimKey::ModalEnter
            | AnimKey::CopyFeedback(_) => MotionKind::Fade,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Anim {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    easing: Easing,
}

impl Anim {
    fn value(self, now: Instant) -> f32 {
        if self.duration.is_zero() || now >= self.start + self.duration {
            return self.to;
        }
        let t =
            now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32();
        let eased = self.easing.apply(t.clamp(0.0, 1.0));
        self.from + (self.to - self.from) * eased
    }

    fn is_done(self, now: Instant) -> bool {
        self.duration.is_zero() || now >= self.start + self.duration
    }
}

/// Smooth ease-out curve (`1 - (1 - t)^3`).
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Ease-in curve (`t^3`).
pub fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// Ease-in-out curve: cubic in, then cubic out.
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - u * u * u / 2.0
    }
}

/// Duration `ui.animations` allows for a `kind` animation of `duration`.
pub fn allowed(mode: Animations, kind: MotionKind, duration: Duration) -> Duration {
    match (mode, kind) {
        (Animations::On, _) => duration,
        (Animations::Reduced, MotionKind::Fade) => duration.min(FAST),
        (Animations::Reduced, MotionKind::Move) | (Animations::Off, _) => Duration::ZERO,
    }
}

/// Tracks active and settled UI scalar transitions.
#[derive(Debug, Default)]
pub struct AnimationMap {
    items: HashMap<AnimKey, Anim>,
    /// `ui.animations`.
    mode: Animations,
}

#[allow(dead_code)] // Used by UiState, toasts and widgets.
impl AnimationMap {
    /// Applies `ui.animations` to the animations started from now on.
    pub fn set_mode(&mut self, mode: Animations) {
        self.mode = mode;
    }

    pub fn mode(&self) -> Animations {
        self.mode
    }

    /// Starts `key` from `from` to `to`. `ui.animations` decides the real
    /// duration (see [`allowed`]); with none left it settles at `to` at
    /// once, so it never asks for a frame.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        key: AnimKey,
        from: f32,
        to: f32,
        duration: Duration,
        easing: Easing,
        kind: MotionKind,
        now: Instant,
    ) {
        let duration = allowed(self.mode, kind, duration);
        let from = if duration.is_zero() { to } else { from };
        self.items.insert(
            key,
            Anim {
                from,
                to,
                start: now,
                duration,
                easing,
            },
        );
    }

    /// Starts or smoothly retargets an animation toward `target`, from its
    /// current value (`0.0` the first time), easing out, with the kind of
    /// motion of `key`.
    pub fn set_target(&mut self, key: AnimKey, target: f32, duration: Duration, now: Instant) {
        let from = match self.items.get(&key) {
            Some(existing) if (existing.to - target).abs() < f32::EPSILON => return,
            Some(existing) => existing.value(now),
            None if target.abs() < f32::EPSILON => return,
            None => 0.0,
        };
        if (from - target).abs() < f32::EPSILON {
            if target.abs() < f32::EPSILON {
                self.items.remove(&key);
            } else {
                self.set_immediate(key, target, now);
            }
            return;
        }
        self.start(
            key,
            from,
            target,
            duration,
            Easing::OutCubic,
            key.kind(),
            now,
        );
    }

    /// Moves `key` toward `target` over `duration` and returns its value now;
    /// with `snap` it jumps there (a new item, or the one being dragged).
    pub fn slide(
        &mut self,
        key: AnimKey,
        target: f32,
        duration: Duration,
        snap: bool,
        now: Instant,
    ) -> f32 {
        if snap {
            self.set_immediate(key, target, now);
        } else {
            self.set_target(key, target, duration, now);
        }
        self.value(key, target, now)
    }

    /// Whether `key` has a value (animating or settled).
    pub fn has(&self, key: AnimKey) -> bool {
        self.items.contains_key(&key)
    }

    /// Where `key` is heading, if it has a value.
    pub fn target(&self, key: AnimKey) -> Option<f32> {
        self.items.get(&key).map(|a| a.to)
    }

    /// Moves the value and the destination of `key` by `delta`, without
    /// touching its timing: what it animates moved underneath.
    pub fn shift(&mut self, key: AnimKey, delta: f32) {
        if let Some(a) = self.items.get_mut(&key) {
            a.from += delta;
            a.to += delta;
        }
    }

    /// Drops `key`: it stops at once and reads as never started.
    pub fn remove(&mut self, key: AnimKey) {
        self.items.remove(&key);
    }

    /// Sets `key` immediately to `value` without animating.
    pub fn set_immediate(&mut self, key: AnimKey, value: f32, now: Instant) {
        self.items.insert(
            key,
            Anim {
                from: value,
                to: value,
                start: now,
                duration: Duration::ZERO,
                easing: Easing::OutCubic,
            },
        );
    }

    /// Evaluates the current value of `key`, or `default` if never started.
    pub fn value(&self, key: AnimKey, default: f32, now: Instant) -> f32 {
        self.items.get(&key).map_or(default, |a| a.value(now))
    }

    /// Drops settled animations whose target is `0.0` (so the map stays small).
    pub fn prune(&mut self, now: Instant) {
        self.items
            .retain(|_, a| !a.is_done(now) || a.to.abs() > f32::EPSILON);
    }

    /// `true` only while at least one transition is still in progress.
    pub fn is_active(&self, now: Instant) -> bool {
        self.items.values().any(|a| !a.is_done(now))
    }

    /// `true` while the specific animation `key` is still in progress.
    pub fn is_key_active(&self, key: AnimKey, now: Instant) -> bool {
        self.items.get(&key).is_some_and(|a| !a.is_done(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_eases_and_stops_when_done() {
        let mut map = AnimationMap::default();
        let t0 = Instant::now();
        let dur = Duration::from_millis(120);

        assert!(!map.is_active(t0));
        map.set_target(AnimKey::TooltipFade, 1.0, dur, t0);
        assert!(map.is_active(t0));
        assert_eq!(map.value(AnimKey::TooltipFade, 0.0, t0), 0.0);

        let mid = map.value(AnimKey::TooltipFade, 0.0, t0 + Duration::from_millis(60));
        assert!(mid > 0.5 && mid < 1.0);

        let end = t0 + dur;
        assert!(!map.is_active(end));
        assert_eq!(map.value(AnimKey::TooltipFade, 0.0, end), 1.0);
    }

    /// Every key, for the mode tests.
    fn keys() -> Vec<AnimKey> {
        let w = WidgetId::NewTab;
        vec![
            AnimKey::Hover(w),
            AnimKey::TooltipFade,
            AnimKey::ToastFade(1),
            AnimKey::SidebarWidth,
            AnimKey::TabBarOpacity,
            AnimKey::OverlayFade,
            AnimKey::TabIndicator,
            AnimKey::TabOffset(1),
            AnimKey::SidebarIndicator,
            AnimKey::SidebarOffset(1),
            AnimKey::PopupEnter(w),
            AnimKey::ModalEnter,
            AnimKey::SmoothScroll(1),
            AnimKey::SmoothCursor(1),
            AnimKey::CopyFeedback(w),
        ]
    }

    #[test]
    fn off_settles_every_animation_at_once() {
        let t0 = Instant::now();
        for key in keys() {
            for kind in [MotionKind::Fade, MotionKind::Move] {
                let mut map = AnimationMap::default();
                map.set_mode(Animations::Off);
                map.start(key, 0.0, 1.0, SLOW, Easing::OutCubic, kind, t0);
                assert!(!map.is_active(t0), "{key:?} {kind:?}");
                assert_eq!(map.value(key, 0.0, t0), 1.0);
            }
            let mut map = AnimationMap::default();
            map.set_mode(Animations::Off);
            map.set_target(key, 1.0, SLOW, t0);
            assert!(!map.is_active(t0), "{key:?}");
            assert_eq!(map.value(key, 0.0, t0), 1.0);
        }
    }

    #[test]
    fn reduced_keeps_only_fades_capped_at_fast() {
        let t0 = Instant::now();
        let mut map = AnimationMap::default();
        map.set_mode(Animations::Reduced);
        map.start(
            AnimKey::ModalEnter,
            0.0,
            1.0,
            SLOW,
            Easing::OutCubic,
            MotionKind::Fade,
            t0,
        );
        assert!(map.is_active(t0));
        assert!(map.is_active(t0 + FAST - Duration::from_millis(1)));
        assert!(!map.is_active(t0 + FAST));
        // Movement (scroll, cursor, sidebar, tab indicator) is instant.
        for key in keys().into_iter().filter(|k| k.kind() == MotionKind::Move) {
            map.set_target(key, 5.0, BASE, t0);
            assert!(!map.is_key_active(key, t0), "{key:?}");
            assert_eq!(map.value(key, 0.0, t0), 5.0);
        }
        assert_eq!(
            allowed(
                Animations::Reduced,
                MotionKind::Fade,
                Duration::from_millis(40)
            ),
            Duration::from_millis(40)
        );
    }

    #[test]
    fn on_keeps_the_requested_duration_and_easing() {
        let t0 = Instant::now();
        let mut map = AnimationMap::default();
        assert_eq!(map.mode(), Animations::On);
        map.start(
            AnimKey::SmoothScroll(1),
            0.0,
            100.0,
            BASE,
            Easing::InOutCubic,
            MotionKind::Move,
            t0,
        );
        assert!(map.is_active(t0 + BASE / 2));
        let mid = map.value(AnimKey::SmoothScroll(1), 0.0, t0 + BASE / 2);
        assert!((mid - 50.0).abs() < 0.5, "{mid}");
        assert!(!map.is_active(t0 + BASE));
    }

    #[test]
    fn shift_moves_the_value_and_the_target_but_not_the_timing() {
        let t0 = Instant::now();
        let mut map = AnimationMap::default();
        let key = AnimKey::SmoothScroll(1);
        map.shift(key, 5.0);
        assert!(!map.has(key));
        map.start(key, 0.0, 10.0, FAST, Easing::OutCubic, MotionKind::Move, t0);
        let mid = t0 + FAST / 2;
        let before = map.value(key, 0.0, mid);
        map.shift(key, 100.0);
        assert!((map.value(key, 0.0, mid) - before - 100.0).abs() < 1e-3);
        assert_eq!(map.target(key), Some(110.0));
        assert!(map.is_key_active(key, mid) && !map.is_key_active(key, t0 + FAST));
    }

    #[test]
    fn slide_snaps_new_items_and_animates_moves() {
        let t0 = Instant::now();
        let mut map = AnimationMap::default();
        let key = AnimKey::TabOffset(7);
        assert_eq!(map.slide(key, 100.0, BASE, true, t0), 100.0);
        assert!(!map.is_active(t0));
        // Reordered: from 100 to 200, halfway after a while.
        assert_eq!(map.slide(key, 200.0, BASE, false, t0), 100.0);
        let mid = map.slide(key, 200.0, BASE, false, t0 + BASE / 2);
        assert!(mid > 100.0 && mid < 200.0, "{mid}");
        assert_eq!(map.slide(key, 200.0, BASE, false, t0 + BASE), 200.0);
        // With animations off it jumps.
        map.set_mode(Animations::Off);
        assert_eq!(map.slide(key, 300.0, BASE, false, t0 + BASE), 300.0);
    }

    #[test]
    fn easing_curves_start_at_0_and_end_at_1() {
        for e in [Easing::OutCubic, Easing::InCubic, Easing::InOutCubic] {
            assert_eq!(e.apply(0.0), 0.0, "{e:?}");
            assert_eq!(e.apply(1.0), 1.0, "{e:?}");
        }
        assert!(Easing::OutCubic.apply(0.25) > 0.25);
        assert!(Easing::InCubic.apply(0.25) < 0.25);
        assert_eq!(Easing::InOutCubic.apply(0.5), 0.5);
        assert_eq!(exit(Duration::from_millis(160)), Duration::from_millis(120));
    }

    #[test]
    fn zero_target_after_prune_does_not_restart_phantom_animation() {
        let mut map = AnimationMap::default();
        let t0 = Instant::now();

        // Missing keys targeted at 0.0 must never start a 0.0 -> 0.0 animation.
        map.set_target(AnimKey::TabOffset(1), 0.0, BASE, t0);
        map.set_target(AnimKey::TabIndicator, 0.0, SLOW, t0);
        assert!(!map.is_active(t0));

        // Animate away from 0.0, return to 0.0, finish, prune, then retarget 0.0.
        map.set_target(AnimKey::TabOffset(1), 120.0, BASE, t0);
        map.set_target(AnimKey::TabIndicator, 120.0, SLOW, t0);
        let t1 = t0 + SLOW;
        map.set_target(AnimKey::TabOffset(1), 0.0, BASE, t1);
        map.set_target(AnimKey::TabIndicator, 0.0, SLOW, t1);
        let t2 = t1 + SLOW;
        map.prune(t2);
        assert!(!map.is_active(t2));

        // Repeated calls with target 0.0 (as happens every frame after closing
        // the sessions sidebar) must keep 0 active animations.
        for step in 0..10 {
            let t = t2 + Duration::from_millis(step * 16);
            map.set_target(AnimKey::TabOffset(1), 0.0, BASE, t);
            map.set_target(AnimKey::TabIndicator, 0.0, SLOW, t);
            map.prune(t);
            assert!(!map.is_active(t), "phantom animation at step {step}");
        }
    }
}
