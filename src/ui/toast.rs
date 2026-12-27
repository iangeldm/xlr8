//! Stackable toast notifications in the bottom-right corner (above the status
//! bar), with auto-dismiss, hover-pause, manual close and entrance fade.

#[allow(unused_imports)]
use crate::ui::design::*;
use std::time::{Duration, Instant};

use winit::window::CursorIcon;

use crate::config::Animations;
use crate::config::theme::Theme;
use crate::renderer::Renderer;

use super::anim::{self, BASE, FAST, MotionKind, ease_out_cubic};
use super::design::{
    BODY, Elevation, ICON_MD, ICON_SM, SPACE, metric_control_h, radius_lg, radius_sm,
};
use super::icons::Icon;
use super::layout::{Align, Column, Padding, Rect, lerp_color, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::{TextCache, UiFont};
use super::widgets::Painter;

/// Default lifetime of a toast before it auto-dismisses.
pub const TOAST_DURATION: Duration = Duration::from_secs(5);

/// Maximum number of toasts visible simultaneously.
pub const MAX_TOASTS: usize = 4;

/// Severity / visual style of a toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Info used by future callers and tests.
pub enum ToastKind {
    Info,
    Warning,
    Error,
}

impl ToastKind {
    fn icon(self) -> Icon {
        match self {
            Self::Info => Icon::Info,
            Self::Warning => Icon::Warning,
            Self::Error => Icon::Error,
        }
    }
}

/// A link under a toast's message (SPEC 17): what clicking it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastAction {
    /// «Show Output»: opens the Git Output window.
    ShowGitOutput,
    /// «Run in Terminal»: a new terminal in `dir` running `command`.
    RunInTerminal {
        dir: std::path::PathBuf,
        command: String,
    },
    /// «Restore Message»: the message of a commit that failed goes back to
    /// the box of `repo`, in the place of what was written since.
    RestoreMessage {
        repo: std::path::PathBuf,
        message: String,
    },
    /// «Open Guide»: opens a documentation page.
    OpenGuide(&'static str),
    /// «Open»: the Extensions view.
    OpenExtensions,
}

impl ToastAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::ShowGitOutput => "Show Output",
            Self::RunInTerminal { .. } => "Run in Terminal",
            Self::RestoreMessage { .. } => "Restore Message",
            Self::OpenGuide(_) => "Open Guide",
            Self::OpenExtensions => "Open",
        }
    }
}

/// One active toast notification.
#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
    /// A link under the message.
    pub action: Option<ToastAction>,
    pub created_at: Instant,
    pub expires_at: Instant,
    pub paused: bool,
    remaining: Duration,
}

/// Manages the active toast stack (at most [`MAX_TOASTS`]), plus the
/// toasts fading out after they expired or were dismissed.
#[derive(Debug, Default)]
pub struct ToastManager {
    toasts: Vec<Toast>,
    /// Toasts leaving, and since when.
    leaving: Vec<(Toast, Instant)>,
    next_id: u64,
    /// `ui.animations`.
    mode: Animations,
}

impl ToastManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies `ui.animations` to the entrance and exit of toasts.
    pub fn set_mode(&mut self, mode: Animations) {
        self.mode = mode;
    }

    fn enter(&self) -> Duration {
        anim::allowed(self.mode, MotionKind::Fade, BASE)
    }

    fn exit(&self) -> Duration {
        anim::allowed(self.mode, MotionKind::Fade, FAST)
    }

    /// Appends a toast, evicting the oldest if [`MAX_TOASTS`] are already
    /// visible. Returns the new toast's id.
    pub fn push(&mut self, kind: ToastKind, message: String, now: Instant) -> u64 {
        self.push_with_action(kind, message, None, now)
    }

    /// [`Self::push`] with a link under the message.
    pub fn push_with_action(
        &mut self,
        kind: ToastKind,
        message: String,
        action: Option<ToastAction>,
        now: Instant,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        if self.toasts.len() >= MAX_TOASTS {
            self.toasts.remove(0);
        }
        self.toasts.push(Toast {
            id,
            kind,
            message,
            action,
            created_at: now,
            expires_at: now + TOAST_DURATION,
            paused: false,
            remaining: TOAST_DURATION,
        });
        id
    }

    /// Manually dismisses toast `id` (it fades out). Returns whether it
    /// existed.
    pub fn dismiss(&mut self, id: u64) -> bool {
        self.dismiss_at(id, Instant::now())
    }

    fn dismiss_at(&mut self, id: u64, now: Instant) -> bool {
        let Some(i) = self.toasts.iter().position(|t| t.id == id) else {
            return false;
        };
        let toast = self.toasts.remove(i);
        self.leave(toast, now);
        true
    }

    fn leave(&mut self, toast: Toast, now: Instant) {
        if !self.exit().is_zero() {
            self.leaving.push((toast, now));
        }
    }

    /// Pauses the countdown of the hovered toast (if any) and resumes all
    /// others.
    pub fn set_hovered(&mut self, hovered_id: Option<u64>, now: Instant) {
        for toast in &mut self.toasts {
            let want_pause = hovered_id == Some(toast.id);
            if want_pause && !toast.paused {
                toast.remaining = toast.expires_at.saturating_duration_since(now);
                toast.paused = true;
            } else if !want_pause && toast.paused {
                toast.expires_at = now + toast.remaining;
                toast.paused = false;
            }
        }
    }

    /// Starts the exit of expired (unpaused) toasts and drops the ones that
    /// finished leaving. Returns `true` if anything changed.
    pub fn expire(&mut self, now: Instant) -> bool {
        let (expired, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.toasts)
            .into_iter()
            .partition(|t| !t.paused && now >= t.expires_at);
        self.toasts = kept;
        let changed = !expired.is_empty();
        for toast in expired {
            self.leave(toast, now);
        }
        let exit = self.exit();
        let before = self.leaving.len();
        self.leaving.retain(|(_, since)| now < *since + exit);
        changed || self.leaving.len() != before
    }

    /// The link of toast `id`.
    pub fn action_of(&self, id: u64) -> Option<ToastAction> {
        self.toasts
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.action.clone())
    }

    /// Earliest instant when an unpaused toast expires or a leaving one is
    /// gone, if any.
    pub fn next_expiry(&self) -> Option<Instant> {
        let exit = self.exit();
        self.toasts
            .iter()
            .filter(|t| !t.paused)
            .map(|t| t.expires_at)
            .chain(self.leaving.iter().map(|(_, since)| *since + exit))
            .min()
    }

    /// `true` while any toast is still fading in or out.
    pub fn is_animating(&self, now: Instant) -> bool {
        let enter = self.enter();
        !self.leaving.is_empty() || self.toasts.iter().any(|t| now < t.created_at + enter)
    }

    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty() && self.leaving.is_empty()
    }

    #[cfg(test)]
    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    /// Active and leaving toasts, oldest first, with their opacity at `now`
    /// and whether they are leaving.
    fn visible(&self, now: Instant) -> Vec<(&Toast, f32, bool)> {
        let (enter, exit) = (self.enter(), self.exit());
        let progress = |from: Instant, d: Duration| {
            if d.is_zero() {
                1.0
            } else {
                (now.saturating_duration_since(from).as_secs_f32() / d.as_secs_f32())
                    .clamp(0.0, 1.0)
            }
        };
        let mut all: Vec<(&Toast, f32, bool)> = self
            .toasts
            .iter()
            .map(|t| (t, ease_out_cubic(progress(t.created_at, enter)), false))
            .chain(self.leaving.iter().map(|(t, since)| {
                let out = 1.0 - anim::ease_in_cubic(progress(*since, exit));
                (t, out, true)
            }))
            .collect();
        all.sort_by_key(|(t, ..)| t.id);
        all
    }
}

/// Splits `message` into at most two lines that fit `max_w` (measured via
/// `text_cache`), breaking on whitespace where possible.
fn wrap_two_lines(
    message: &str,
    fonts: &mut crate::renderer::FontSet,
    text_cache: &mut TextCache,
    size_px: f32,
    max_w: f32,
) -> (String, Option<String>) {
    let clean: String = message
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text_cache
        .shape(fonts, &clean, UiFont::Sans, size_px, 400, None)
        .width
        <= max_w
    {
        return (clean, None);
    }

    // Find the longest prefix (preferring word boundaries) that fits line 1.
    let mut best_split = 0usize;
    for (idx, ch) in clean.char_indices() {
        if ch.is_whitespace() && idx > 0 {
            let w = text_cache
                .shape(fonts, &clean[..idx], UiFont::Sans, size_px, 400, None)
                .width;
            if w <= max_w {
                best_split = idx;
            } else {
                break;
            }
        }
    }
    if best_split == 0 {
        // No whitespace fit; split at the last character that fits.
        for (idx, _) in clean.char_indices().skip(1) {
            let w = text_cache
                .shape(fonts, &clean[..idx], UiFont::Sans, size_px, 400, None)
                .width;
            if w <= max_w {
                best_split = idx;
            } else {
                break;
            }
        }
    }
    if best_split == 0 {
        return (clean, None);
    }
    let line1 = clean[..best_split].trim_end().to_owned();
    let line2 = clean[best_split..].trim_start().to_owned();
    if line2.is_empty() {
        (line1, None)
    } else {
        (line1, Some(line2))
    }
}

/// Renders the toasts into `out` (in their own z-layer), bottom right above
/// the status bar: level 2 cards that fade in rising 4 px and fade out, and
/// appends their hit regions to `hits`.
#[allow(clippy::too_many_arguments)]
pub fn render_toasts(
    manager: &ToastManager,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    bottom_inset: f32,
    scale: f32,
    now: Instant,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if manager.is_empty() {
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let margin = p.s(SPACE[4]);
    let gap = p.s(SPACE[3]);
    let max_toast_w = p
        .s(TOAST_W)
        .min((viewport.w - 2.0 * margin).max(p.s(MIN_POPUP_W)));
    let pad_x = p.s(SPACE[4]);
    let pad_y = p.s(SPACE[3] + SPACE[1]);
    let icon_px = p.s(ICON_MD);
    let close_size = p.s(metric_control_h() - SPACE[2]);
    let item_gap = p.s(SPACE[3]);
    let radius = p.s(radius_lg());
    let font_px = (BODY.size * crate::ui::design::shape().text_scale() * scale)
        .round()
        .max(8.0);
    let line_h = p.s(BODY.line());
    let rise = if manager.mode == Animations::On {
        p.s(SPACE[2])
    } else {
        0.0
    };

    let stack_area = Rect::new(
        viewport.x + margin,
        viewport.y + margin,
        (viewport.w - 2.0 * margin).max(0.0),
        (viewport.h - bottom_inset - 2.0 * margin).max(0.0),
    );
    let mut col = Column::new(stack_area, gap, Align::End);
    let text_max_w = (max_toast_w - 2.0 * pad_x - icon_px - close_size - 2.0 * item_gap).max(40.0);

    for (toast, alpha, leaving) in manager.visible(now).into_iter().rev() {
        let (line1, line2) = wrap_two_lines(
            &toast.message,
            p.renderer.fonts_mut(),
            p.text_cache,
            font_px,
            text_max_w,
        );
        let text_lines = if line2.is_some() { 2.0 } else { 1.0 };
        let link_lines = if toast.action.is_some() { 1.0 } else { 0.0 };
        let lines_h = line_h * (text_lines + link_lines);
        let toast_h = (lines_h + 2.0 * pad_y).max(icon_px + 2.0 * pad_y).round();
        let mut card = col.next_bottom(max_toast_w, toast_h);
        card.y += ((1.0 - alpha) * rise).round();

        let mut style = p.design.elevation(Elevation::Floating);
        style.surface[3] *= alpha;
        style.border[3] *= alpha;
        if let Some(shadow) = &mut style.shadow {
            shadow.color[3] *= alpha;
        }
        p.surface(card, &style, radius, viewport);

        let accent = match toast.kind {
            ToastKind::Info => t.accent,
            ToastKind::Warning => t.warning,
            ToastKind::Error => t.error,
        };
        let inner = card.inset(Padding::xy(pad_x, pad_y));
        p.icon(
            toast.kind.icon(),
            Rect::new(inner.x, card.y, icon_px, card.h),
            icon_px,
            rgba(accent, alpha),
            card,
        );

        let close_slot = Rect::new(
            inner.right() - close_size,
            card.y + ((card.h - close_size) * 0.5).floor(),
            close_size,
            close_size,
        );
        let close_id = WidgetId::ToastClose(toast.id);
        let close_hover = if leaving {
            0.0
        } else {
            ui_state.hover_t(close_id, now)
        };
        if close_hover > 0.01 {
            let tint = p.pressed_fill(close_hover * alpha);
            let r = p.s(radius_sm());
            p.rect(close_slot, tint, None, r, card);
        }
        let close_color = lerp_color(rgba(t.text_muted, alpha), p.fg(alpha), close_hover);
        let icon_sm = p.s(ICON_SM);
        p.icon(Icon::Close, close_slot, icon_sm, close_color, card);

        let text_x = inner.x + icon_px + item_gap;
        let text_w = (close_slot.x - item_gap - text_x).max(0.0);
        let text_top = card.y + ((card.h - lines_h) * 0.5).floor();
        let fg = p.fg(alpha);
        let l1 = p.styled(&line1, BODY, Some(text_w));
        p.emit_centered_y(&l1, text_x, text_top, line_h, fg, card);
        if let Some(l2) = &line2 {
            let l2 = p.styled(l2, BODY, Some(text_w));
            p.emit_centered_y(&l2, text_x, text_top + line_h, line_h, fg, card);
        }
        if let Some(action) = &toast.action {
            let link_id = WidgetId::ToastAction(toast.id);
            let hover = if leaving {
                0.0
            } else {
                ui_state.hover_t(link_id, now)
            };
            let style = TypeStyle {
                weight: WEIGHT_MEDIUM,
                ..BODY
            };
            let shaped = p.styled(action.label(), style, Some(text_w));
            let y = text_top + line_h * text_lines;
            let color = lerp_color(rgba(accent, alpha), p.fg(alpha), hover * 0.4);
            p.emit_centered_y(&shaped, text_x, y, line_h, color, card);
            if !leaving {
                hits.push(HitRegion {
                    id: link_id,
                    rect: Rect::new(text_x, y, shaped.width.ceil(), line_h),
                    cursor: CursorIcon::Pointer,
                    tooltip: None,
                    enabled: true,
                });
            }
        }

        if !leaving {
            hits.push(HitRegion {
                id: WidgetId::ToastBody(toast.id),
                rect: card,
                cursor: CursorIcon::Default,
                tooltip: None,
                enabled: false,
            });
            hits.push(HitRegion {
                id: close_id,
                rect: close_slot,
                cursor: CursorIcon::Pointer,
                tooltip: Some("Dismiss".into()),
                enabled: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_caps_at_max_toasts_evicting_oldest() {
        let mut mgr = ToastManager::new();
        let t0 = Instant::now();
        let mut ids = Vec::new();
        for i in 0..6 {
            ids.push(mgr.push(ToastKind::Info, format!("msg {i}"), t0));
        }
        assert_eq!(mgr.toasts().len(), MAX_TOASTS);
        assert_eq!(mgr.toasts()[0].id, ids[2]);
        assert_eq!(mgr.toasts()[3].id, ids[5]);
    }

    #[test]
    fn toast_expires_after_duration_and_pauses_on_hover() {
        let mut mgr = ToastManager::new();
        let t0 = Instant::now();
        let id = mgr.push(ToastKind::Warning, "config warning".into(), t0);

        // Hover at t0 + 3 s (2 s remaining).
        let t_hover = t0 + Duration::from_secs(3);
        mgr.set_hovered(Some(id), t_hover);
        assert!(!mgr.expire(t0 + Duration::from_secs(10)));
        assert_eq!(mgr.toasts().len(), 1);
        assert_eq!(mgr.next_expiry(), None);

        // Unhover at t0 + 10 s: should expire at t0 + 12 s.
        let t_leave = t0 + Duration::from_secs(10);
        mgr.set_hovered(None, t_leave);
        assert!(!mgr.expire(t_leave + Duration::from_secs(1)));
        let gone = t_leave + Duration::from_secs(2);
        assert!(mgr.expire(gone));
        // Fading out for FAST, then gone.
        assert!(mgr.toasts().is_empty());
        assert!(!mgr.is_empty());
        assert!(mgr.is_animating(gone));
        assert!(mgr.expire(gone + FAST));
        assert!(mgr.is_empty());
    }

    #[test]
    fn actions_are_kept_per_toast() {
        let mut mgr = ToastManager::new();
        let t0 = Instant::now();
        let plain = mgr.push(ToastKind::Info, "a".into(), t0);
        let linked = mgr.push_with_action(
            ToastKind::Error,
            "b".into(),
            Some(ToastAction::ShowGitOutput),
            t0,
        );
        assert_eq!(mgr.action_of(plain), None);
        assert_eq!(mgr.action_of(linked), Some(ToastAction::ShowGitOutput));
        assert_eq!(ToastAction::ShowGitOutput.label(), "Show Output");
    }

    #[test]
    fn manual_dismiss_removes_toast() {
        let mut mgr = ToastManager::new();
        let t0 = Instant::now();
        let id = mgr.push(ToastKind::Error, "syntax error".into(), t0);
        assert!(mgr.dismiss_at(id, t0));
        assert!(!mgr.dismiss_at(id, t0));
        assert!(mgr.toasts().is_empty());
        assert_eq!(mgr.next_expiry(), Some(t0 + FAST));
        assert!(mgr.expire(t0 + FAST));
        assert!(mgr.is_empty());
    }

    #[test]
    fn animations_off_removes_toasts_at_once() {
        let mut mgr = ToastManager::new();
        mgr.set_mode(Animations::Off);
        let t0 = Instant::now();
        let id = mgr.push(ToastKind::Info, "saved".into(), t0);
        assert!(!mgr.is_animating(t0));
        assert!(mgr.dismiss_at(id, t0));
        assert!(mgr.is_empty());
        let mut mgr = ToastManager::new();
        mgr.set_mode(Animations::Reduced);
        mgr.push(ToastKind::Info, "saved".into(), t0);
        assert!(!mgr.is_animating(t0 + FAST));
    }
}
