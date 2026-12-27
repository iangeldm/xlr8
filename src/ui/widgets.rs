//! Shared components of the design system (SPEC 12): buttons (primary,
//! secondary, ghost, danger and icon), chip, status badge, keycap, switch,
//! text field, selectable list row, tooltip, empty state and scrollbar.
//!
//! Every surface draws through a [`Painter`], which carries the resolved
//! [`Design`] of the active theme and scale. Measures come from
//! [`super::design`], colors from [`ResolvedUiTokens`] and the theme's
//! `foreground`/`background`; components never pick their own.

#[allow(unused_imports)]
use crate::ui::design::*;
use std::time::{Duration, Instant};

use winit::window::CursorIcon;

use crate::config::contrast::contrast_ratio;
use crate::config::theme::{ResolvedUiTokens, Rgb, Theme, resolve_ui};
use crate::renderer::Renderer;

use super::design::{
    self, BODY, BORDER_HAIRLINE, CAPTION, Design, ElevationStyle, ICON_LG, ICON_MD, ICON_SM, LABEL,
    SPACE, StateAlpha, TITLE, TypeStyle, metric_control_h, radius_md, radius_sm,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::primitives::{RectInstance, UiDrawList};
use super::state::{HitRegion, UiState, WidgetId};
use super::text::{CutAt, ShapedText, TextCache, UiFont};

/// Between the edge of the window and the frame of a whole view.
const VIEW_FRAME_GAP: f32 = 6.0;

fn same_rgb(a: [f32; 4], b: [f32; 4]) -> bool {
    a[..3] == b[..3]
}

/// Drawing helpers shared by every surface.
pub(crate) struct Painter<'a> {
    pub renderer: &'a mut Renderer,
    pub text_cache: &'a mut TextCache,
    pub out: &'a mut UiDrawList,
    pub theme: &'a Theme,
    /// Effective scale: `ui_scale` × the window's scale factor.
    pub scale: f32,
    pub design: Design,
    /// Grey lines draw (v1.10.0). Only the frames of the windows, the guides
    /// of the trees and the lines of a document have them: everywhere else a
    /// border or separator in the `border` color is left out.
    pub lines: bool,
    /// The popup being drawn: a fill in its own color would not show on it.
    raised: Option<[f32; 4]>,
}

/// How much lighter a fill gets on a popup of its same color.
const RAISED_FILL: f32 = 0.07;

impl<'a> Painter<'a> {
    pub fn new(
        renderer: &'a mut Renderer,
        text_cache: &'a mut TextCache,
        out: &'a mut UiDrawList,
        theme: &'a Theme,
        scale: f32,
    ) -> Self {
        Self {
            renderer,
            text_cache,
            out,
            theme,
            scale,
            design: Design::new(scale, resolve_ui(theme)),
            lines: false,
            raised: None,
        }
    }

    /// Runs `draw` with the grey lines on.
    pub fn with_lines<T>(&mut self, draw: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.lines, true);
        let out = draw(self);
        self.lines = before;
        out
    }

    /// Whether `color` is a grey line this painter leaves out.
    fn left_out(&self, color: [f32; 4]) -> bool {
        !self.lines && same_rgb(color, rgba(self.design.tokens.border, 1.0))
    }

    /// The frame of a whole view (Settings, Stats), like a window's. Returns
    /// the room inside it.
    pub fn view_frame(&mut self, area: Rect) -> Rect {
        let gap = self.s(VIEW_FRAME_GAP);
        let inner = Rect::new(
            area.x + gap,
            area.y + gap,
            (area.w - gap * 2.0).max(0.0),
            (area.h - gap * 2.0).max(0.0),
        );
        let (color, width) = (rgba(self.design.tokens.border, 1.0), self.hairline());
        let radius = self.s(radius_lg());
        self.ring(inner, color, width, radius, area);
        Rect::new(
            inner.x + width,
            inner.y + width,
            (inner.w - width * 2.0).max(0.0),
            (inner.h - width * 2.0).max(0.0),
        )
    }

    /// The resolved interface colors.
    pub fn tokens(&self) -> &ResolvedUiTokens {
        &self.design.tokens
    }

    /// Logical pixels to rounded physical pixels.
    pub fn s(&self, v: f32) -> f32 {
        (v * self.scale).round()
    }

    /// A hairline: one logical pixel, never thinner than one physical pixel.
    pub fn hairline(&self) -> f32 {
        self.s(BORDER_HAIRLINE).max(1.0)
    }

    pub fn text(
        &mut self,
        text: &str,
        font: UiFont,
        size: f32,
        weight: u16,
        max_w: Option<f32>,
    ) -> ShapedText {
        self.shape(text, font, glyph_px(size * self.scale), weight, max_w)
    }

    /// `text` at `px` physical pixels.
    fn shape(
        &mut self,
        text: &str,
        font: UiFont,
        px: f32,
        weight: u16,
        max_w: Option<f32>,
    ) -> ShapedText {
        self.text_cache
            .shape(self.renderer.fonts_mut(), text, font, px, weight, max_w)
            .clone()
    }

    /// Text in a step of the type scale.
    pub fn styled(&mut self, text: &str, style: TypeStyle, max_w: Option<f32>) -> ShapedText {
        let size = style.size * design::shape().text_scale();
        self.text(text, style.font, size, style.weight, max_w)
    }

    /// [`Self::styled`], cut in the middle to fit `max_w`.
    pub fn styled_middle(&mut self, text: &str, style: TypeStyle, max_w: f32) -> ShapedText {
        let px = glyph_px(style.size * design::shape().text_scale() * self.scale);
        let (fonts, max_w) = (self.renderer.fonts_mut(), Some(max_w));
        self.text_cache
            .shape_cut(
                fonts,
                text,
                style.font,
                px,
                style.weight,
                max_w,
                CutAt::Middle,
            )
            .clone()
    }

    pub fn emit(&mut self, shaped: &ShapedText, x: f32, y: f32, color: [f32; 4], clip: Rect) {
        self.renderer.emit_ui_text(
            shaped,
            [x.round(), y.round()],
            color,
            clip.clip_array(),
            self.out,
        );
    }

    /// `shaped` centered vertically in a band starting at `y` of height `h`.
    pub fn emit_centered_y(
        &mut self,
        shaped: &ShapedText,
        x: f32,
        y: f32,
        h: f32,
        color: [f32; 4],
        clip: Rect,
    ) {
        let ty = y + ((h - shaped.height) * 0.5).floor();
        self.emit(shaped, x, ty, color, clip);
    }

    /// Filled (optionally bordered) rounded rectangle clipped to `clip`.
    pub fn rect(
        &mut self,
        rect: Rect,
        color: [f32; 4],
        border: Option<[f32; 4]>,
        radius: f32,
        clip: Rect,
    ) {
        let border = border.filter(|&c| !self.left_out(c));
        let thin = rect.w.min(rect.h) <= self.hairline() * 1.5;
        if border.is_none() && thin && self.left_out(color) {
            return;
        }
        let color = match self.raised {
            Some(popup) if same_rgb(color, popup) => {
                let light = rgba(self.theme.foreground, 1.0);
                let mixed: [f32; 3] =
                    std::array::from_fn(|i| popup[i] + (light[i] - popup[i]) * RAISED_FILL);
                [mixed[0], mixed[1], mixed[2], color[3]]
            }
            _ => color,
        };
        let border_width = if border.is_some() {
            self.hairline()
        } else {
            0.0
        };
        self.out.push_rect(RectInstance {
            pos: [rect.x, rect.y],
            size: [rect.w, rect.h],
            color,
            border_color: border.unwrap_or([0.0; 4]),
            clip: clip.clip_array(),
            radius: [radius; 4],
            border_width,
            shadow_blur: 0.0,
            shadow_offset: [0.0; 2],
            shadow_color: [0.0; 4],
        });
    }

    /// A surface of the window itself (a bar, a panel, the background of a
    /// file): [`Painter::rect`], translucent with `appearance.opacity`.
    pub fn base(&mut self, rect: Rect, color: [f32; 4], clip: Rect) {
        let mut instance = RectInstance::solid([rect.x, rect.y], [rect.w, rect.h], color);
        instance.clip = clip.clip_array();
        self.out.push_surface(instance, design::window_opacity());
    }

    /// Only the border of a rounded rectangle, `width` pixels inwards.
    pub fn ring(&mut self, rect: Rect, color: [f32; 4], width: f32, radius: f32, clip: Rect) {
        self.out.push_rect(RectInstance {
            pos: [rect.x, rect.y],
            size: [rect.w, rect.h],
            color: [0.0; 4],
            border_color: color,
            clip: clip.clip_array(),
            radius: [radius; 4],
            border_width: width,
            shadow_blur: 0.0,
            shadow_offset: [0.0; 2],
            shadow_color: [0.0; 4],
        });
    }

    /// A surface of an elevation level: its fill, hairline border and
    /// shadow (the scrim is the caller's, it covers the whole window).
    pub fn surface(&mut self, rect: Rect, style: &ElevationStyle, radius: f32, clip: Rect) {
        let instance = self.surface_instance(rect, style, radius, clip);
        self.raised = Some(style.surface);
        self.out.push_rect(instance);
    }

    /// [`Painter::surface`] on top of the text already drawn: popups over
    /// the editor's code (SPEC 22).
    pub fn floating_surface(
        &mut self,
        rect: Rect,
        style: &ElevationStyle,
        radius: f32,
        clip: Rect,
    ) {
        let instance = self.surface_instance(rect, style, radius, clip);
        self.raised = Some(style.surface);
        self.out.push_floating(instance);
    }

    fn surface_instance(
        &self,
        rect: Rect,
        style: &ElevationStyle,
        radius: f32,
        clip: Rect,
    ) -> RectInstance {
        let (blur, offset, shadow) = style
            .shadow
            .map_or((0.0, 0.0, [0.0; 4]), |s| (s.blur, s.offset_y, s.color));
        RectInstance {
            pos: [rect.x, rect.y],
            size: [rect.w, rect.h],
            color: style.surface,
            border_color: style.border,
            clip: clip.clip_array(),
            radius: [radius; 4],
            border_width: if self.left_out(style.border) {
                0.0
            } else {
                self.hairline()
            },
            shadow_blur: blur,
            shadow_offset: [0.0, offset],
            shadow_color: shadow,
        }
    }

    /// Icon centered in `slot` by its drawn pixels (v0.17.0), so it sits in
    /// the middle of a button's background; `size` in physical pixels.
    pub fn icon(&mut self, icon: Icon, slot: Rect, size: f32, color: [f32; 4], clip: Rect) {
        let mut buf = [0u8; 4];
        let glyph = icon.codepoint().encode_utf8(&mut buf);
        let shaped = self.shape(glyph, UiFont::Icon, glyph_px(size), 400, None);
        self.renderer.emit_ui_icon(
            &shaped,
            [slot.x, slot.y, slot.w, slot.h],
            color,
            clip.clip_array(),
            self.out,
        );
    }

    /// Draws a tool logo of `size` pixels centered in `slot`, in its own
    /// colors (the variant for the theme's background) at `alpha`.
    pub fn brand(
        &mut self,
        brand: super::brands::Brand,
        slot: Rect,
        size: f32,
        alpha: f32,
        clip: Rect,
    ) {
        let size = size.round();
        let x = slot.x + ((slot.w - size) * 0.5).floor();
        let y = slot.y + ((slot.h - size) * 0.5).floor();
        let light = self.theme.variant == crate::config::theme::Variant::Light;
        self.renderer.emit_brand(
            brand,
            light,
            [x, y],
            size,
            alpha,
            clip.clip_array(),
            self.out,
        );
    }

    /// Draws a file or folder icon centered in `slot` at integer `size` px:
    /// uses its layered colored artwork when available, falling back to the
    /// Lucide icon in its ANSI tint (SPEC 18).
    pub fn file_icon(
        &mut self,
        file_icon: super::files::file_icons::FileIcon,
        slot: Rect,
        size: f32,
        alpha: f32,
        clip: Rect,
    ) {
        if let Some(sprite) = file_icon.sprite {
            let size = size.round();
            let x = slot.x + ((slot.w - size) * 0.5).floor();
            let y = slot.y + ((slot.h - size) * 0.5).floor();
            let light = self.theme.variant == crate::config::theme::Variant::Light;
            self.renderer.emit_file_icon(
                sprite,
                light,
                [x, y],
                size,
                alpha,
                clip.clip_array(),
                self.out,
            );
        } else {
            let ansi = self.theme.ansi.to_array();
            let color = file_icon
                .ansi
                .map_or(self.theme.ui.text_muted, |i| ansi[usize::from(i) & 15]);
            self.icon(file_icon.icon, slot, size, rgba(color, alpha), clip);
        }
    }

    /// A ring filling `rect` (square), `share` of the way round.
    pub fn progress_ring(&mut self, rect: Rect, share: f32, color: [f32; 4], clip: Rect) {
        self.renderer.emit_ring(
            share,
            [rect.x, rect.y],
            rect.w,
            color,
            clip.clip_array(),
            self.out,
        );
    }

    /// The xlr8 logo, `size` px square, centered in `slot`.
    pub fn logo(&mut self, slot: Rect, size: f32, alpha: f32, clip: Rect) {
        let size = size.round();
        let x = slot.x + ((slot.w - size) * 0.5).floor();
        let y = slot.y + ((slot.h - size) * 0.5).floor();
        self.renderer
            .emit_logo([x, y], size, alpha, clip.clip_array(), self.out);
    }

    /// `foreground` at `alpha`: the hover, press and selection overlays.
    pub fn fg(&self, alpha: f32) -> [f32; 4] {
        rgba(self.theme.foreground, alpha)
    }

    /// The solid hover fill (SPEC 27) at `progress` of the hover animation.
    pub fn hover_fill(&self, progress: f32) -> [f32; 4] {
        rgba(self.design.tokens.fill, progress)
    }

    /// The hairline of what is selected or focused: a step lighter than
    /// `border`, still a dark gray (light: a step darker).
    pub fn selected_edge(&self) -> [f32; 4] {
        let t = &self.design.tokens;
        let (a, b) = (rgba(t.border, 1.0), rgba(t.switch_off, 1.0));
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * 0.35)
    }

    /// The solid pressed fill (SPEC 27), also for a hovered control that
    /// sits on a filled row.
    pub fn pressed_fill(&self, progress: f32) -> [f32; 4] {
        rgba(self.design.tokens.border, progress)
    }
}

fn push_hit(hits: &mut Vec<HitRegion>, id: WidgetId, rect: Rect, cursor: CursorIcon) {
    hits.push(HitRegion {
        id,
        rect,
        cursor,
        tooltip: None,
        enabled: true,
    });
}

/// Interaction state of a clickable widget this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Interaction {
    pub hovered: bool,
    pub pressed: bool,
}

impl Interaction {
    pub fn of(ui: &UiState, id: WidgetId) -> Self {
        Self {
            hovered: ui.hovered == Some(id),
            pressed: ui.pressed == Some(id),
        }
    }

    /// Solid background of a control without a fill of its own (SPEC 27):
    /// `fill` while hovered, `border` while pressed.
    pub fn tint(self, t: &ResolvedUiTokens) -> Option<[f32; 4]> {
        if self.pressed {
            Some(rgba(t.border, 1.0))
        } else if self.hovered {
            Some(rgba(t.fill, 1.0))
        } else {
            None
        }
    }

    /// Opacity of the overlay on a colored fill (0 at rest).
    pub fn overlay(self) -> f32 {
        if self.pressed {
            StateAlpha::PRESSED
        } else if self.hovered {
            StateAlpha::HOVER
        } else {
            0.0
        }
    }
}

/// `#ffffff` or `#000000`, whichever contrasts more with `bg`.
pub fn text_on(bg: Rgb) -> Rgb {
    let (white, black) = (design::WHITE, design::BLACK);
    if contrast_ratio(white, bg) >= contrast_ratio(black, bg) {
        white
    } else {
        black
    }
}

// ---------------------------------------------------------------------------
// Buttons

/// Look of a [`button`].
/// Text on a red fill: white on every theme, as on the accent buttons.
const ON_DANGER: Rgb = Rgb(0xff, 0xff, 0xff);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The main action: `accent` fill, `on_accent` text.
    Primary,
    /// Other actions: raised fill and a hairline border.
    Secondary,
    /// Low emphasis: no fill until hovered.
    // Part of the component set; SPEC 13 uses it.
    Ghost,
    /// Destructive actions, and the second step of a confirmation.
    Danger,
}

/// Text button with an optional leading icon, [`metric_control_h()`] high and sized
/// to its label; `x`/`y` is its top-left corner. Returns its rectangle.
#[allow(clippy::too_many_arguments)]
pub fn button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    x: f32,
    y: f32,
    label: &str,
    icon: Option<Icon>,
    kind: ButtonKind,
    id: WidgetId,
    clip: Rect,
) -> Rect {
    let t = *p.tokens();
    let h = p.s(metric_control_h());
    let pad = p.s(SPACE[4]);
    let icon_px = p.s(ICON_MD);
    let icon_w = if icon.is_some() {
        icon_px + p.s(SPACE[2])
    } else {
        0.0
    };
    let label_t = p.styled(label, LABEL, None);
    let rect = Rect::new(x, y, (label_t.width + pad * 2.0 + icon_w).ceil(), h);
    let state = Interaction::of(ui, id);
    let (fill, text, border) = match kind {
        ButtonKind::Primary => (rgba(t.accent, 1.0), t.on_accent, None),
        ButtonKind::Danger => (rgba(t.error, 1.0), ON_DANGER, None),
        ButtonKind::Secondary => (
            rgba(t.surface_elevated, 1.0),
            p.theme.foreground,
            Some(rgba(t.border, 1.0)),
        ),
        ButtonKind::Ghost => ([0.0; 4], p.theme.foreground, None),
    };
    let radius = p.s(radius_md());
    p.rect(rect, fill, border, radius, clip);
    state_layer(p, state, kind, rect, text, radius, clip);
    let color = rgba(text, 1.0);
    let mut tx = rect.x + pad;
    if let Some(icon) = icon {
        p.icon(
            icon,
            Rect::new(tx, rect.y, icon_px, h),
            icon_px,
            color,
            clip,
        );
        tx += icon_w;
    }
    p.emit_centered_y(&label_t, tx, rect.y, h, color, clip);
    push_hit(hits, id, rect, CursorIcon::Pointer);
    rect
}

/// Hover and pressed layer of a text button.
fn state_layer(
    p: &mut Painter,
    state: Interaction,
    kind: ButtonKind,
    rect: Rect,
    text: Rgb,
    radius: f32,
    clip: Rect,
) {
    let tint = match kind {
        // On a colored fill the overlay uses the text color, so it lightens
        // a dark accent and darkens a light one.
        ButtonKind::Primary | ButtonKind::Danger => {
            let overlay = state.overlay();
            (overlay > 0.0).then(|| rgba(text, overlay * 2.0))
        }
        ButtonKind::Secondary | ButtonKind::Ghost => state.tint(p.tokens()),
    };
    if let Some(tint) = tint {
        p.rect(rect, tint, None, radius, clip);
    }
}

/// Text button fitted into `rect`: centers its label (ellipsizing if it does
/// not fit) and clips both drawing and hit-testing to `clip`.
#[allow(clippy::too_many_arguments)]
pub fn button_in_rect(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    label: &str,
    kind: ButtonKind,
    id: WidgetId,
    tooltip: Option<&str>,
    clip: Rect,
) -> Rect {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return rect;
    }
    let t = *p.tokens();
    let state = Interaction::of(ui, id);
    let (fill, text, border) = match kind {
        ButtonKind::Primary => (rgba(t.accent, 1.0), t.on_accent, None),
        ButtonKind::Danger => (rgba(t.error, 1.0), ON_DANGER, None),
        ButtonKind::Secondary => (
            rgba(t.surface_elevated, 1.0),
            p.theme.foreground,
            Some(rgba(t.border, 1.0)),
        ),
        ButtonKind::Ghost => ([0.0; 4], p.theme.foreground, None),
    };
    let radius = p.s(radius_md());
    p.rect(rect, fill, border, radius, clip);
    state_layer(p, state, kind, rect, text, radius, clip);
    let pad = p.s(SPACE[2]).min((rect.w * 0.15).floor());
    let text_w = (rect.w - pad * 2.0).max(0.0);
    if text_w > 0.0 {
        let label_t = p.styled(label, LABEL, Some(text_w));
        let tx = rect.x + ((rect.w - label_t.width) * 0.5).floor().max(pad);
        let text_clip = rect.intersect(clip);
        p.emit_centered_y(&label_t, tx, rect.y, rect.h, rgba(text, 1.0), text_clip);
    }
    let hit = rect.intersect(clip);
    if hit.w > 0.0 && hit.h > 0.0 {
        hits.push(HitRegion {
            id,
            rect: hit,
            cursor: CursorIcon::Pointer,
            tooltip: tooltip.map(str::to_owned),
            enabled: true,
        });
    }
    rect
}

/// How many buttons of a header go in `room`, each `button` wide with `gap`
/// between them. The first, which closes, is always there.
pub fn buttons_that_fit(room: f32, button: f32, gap: f32) -> usize {
    (((room + gap) / (button + gap)).floor().max(1.0)) as usize
}

/// The size a font is drawn at for `px` physical pixels.
fn glyph_px(px: f32) -> f32 {
    px.round().max(8.0)
}

/// Square ghost button with an [`ICON_MD`] icon centered in `rect`.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    icon: Icon,
    id: WidgetId,
    clip: Rect,
) {
    if let Some(tint) = Interaction::of(ui, id).tint(p.tokens()) {
        let radius = p.s(radius_md());
        p.rect(rect, tint, None, radius, clip);
    }
    let size = p.s(ICON_MD);
    let color = state_color(p, ui.hovered == Some(id), true);
    p.icon(icon, rect, size, color, clip);
    push_hit(hits, id, rect, CursorIcon::Pointer);
}

/// Where [`scroll_to_bottom_button`] goes in `area`: its bottom-right corner,
/// clear of the scrollbar. `None` when it does not fit.
fn scroll_to_bottom_rect(area: Rect, scale: f32) -> Option<Rect> {
    let s = |v: f32| (v * scale).round();
    let size = s(metric_control_h());
    let margin = s(SPACE[3]);
    let right = area.right() - s(design::SCROLLBAR_HIT_W) - margin;
    let rect = Rect::new(right - size, area.bottom() - margin - size, size, size);
    (rect.x >= area.x + margin && rect.y >= area.y + margin).then_some(rect)
}

/// The round button that goes back to the end of a terminal (SPEC 39), over
/// its content at the bottom-right corner of `area`.
pub fn scroll_to_bottom_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
    tooltip: &str,
) {
    let Some(rect) = scroll_to_bottom_rect(area, p.scale) else {
        return;
    };
    let id = WidgetId::ScrollToBottom;
    p.out.finish_layer();
    let style = p.design.elevation(design::Elevation::Floating);
    let radius = (rect.h * 0.5).floor();
    p.surface(rect, &style, radius, area);
    if let Some(tint) = Interaction::of(ui, id).tint(p.tokens()) {
        p.rect(rect, tint, None, radius, area);
    }
    let color = state_color(p, ui.hovered == Some(id), true);
    let size = p.s(ICON_MD);
    p.icon(Icon::ArrowDown, rect, size, color, area);
    hits.push(HitRegion {
        id,
        rect,
        cursor: CursorIcon::Pointer,
        tooltip: Some(tooltip.to_owned()),
        enabled: true,
    });
}

/// Color of the icon or label of a hoverable control (v0.16.0): `accent`
/// while hovered, so the control in use reads at a glance; the foreground
/// when `active`; `text_muted` at rest.
pub fn state_color(p: &Painter, hovered: bool, active: bool) -> [f32; 4] {
    let t = p.tokens();
    if hovered {
        rgba(t.accent, 1.0)
    } else if active {
        p.fg(1.0)
    } else {
        rgba(t.text_muted, 1.0)
    }
}

/// A square icon button of a panel header or bar (v0.16.0): a neutral tint
/// and the `accent` icon while hovered, the foreground icon when `active`.
#[allow(clippy::too_many_arguments)]
pub fn bar_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    icon: Icon,
    icon_px: f32,
    id: WidgetId,
    active: bool,
    tooltip: Option<String>,
    clip: Rect,
) {
    tinted_bar_button(
        p, ui, hits, rect, icon, icon_px, id, active, None, tooltip, clip,
    );
}

/// Hover of an icon that deletes or stops something: the red strip of the
/// destructive menu items. Returns the icon's color.
pub fn danger_hover(p: &mut Painter, rect: Rect, clip: Rect) -> [f32; 4] {
    let radius = p.s(radius_sm());
    p.rect(rect, rgba(design::DANGER, 1.0), None, radius, clip);
    rgba(design::WHITE, 1.0)
}

/// [`bar_button`] whose icon keeps `tint` when given, to show a live state.
#[allow(clippy::too_many_arguments)]
pub fn tinted_bar_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    icon: Icon,
    icon_px: f32,
    id: WidgetId,
    active: bool,
    tint: Option<[f32; 4]>,
    tooltip: Option<String>,
    clip: Rect,
) {
    let hovered = ui.hovered == Some(id);
    let hover = ui.hover_t(id, Instant::now());
    let radius = p.s(radius_md());
    if active {
        let fill = rgba(p.tokens().accent_soft, 1.0);
        p.rect(rect, fill, None, radius, clip);
    }
    if hover > 0.001 {
        let tint = if active {
            p.pressed_fill(hover)
        } else {
            p.hover_fill(hover)
        };
        p.rect(rect, tint, None, radius, clip);
    }
    let color = tint.unwrap_or_else(|| state_color(p, hovered, active));
    p.icon(icon, rect, icon_px, color, clip);
    hits.push(HitRegion {
        id,
        rect: rect.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip,
        enabled: true,
    });
}

// ---------------------------------------------------------------------------
// Chip, badge, keycap

/// Height of chips, badges and keycaps: a [`CAPTION`] line plus 2 px above
/// and below.
fn tag_h(p: &Painter) -> f32 {
    p.s(CAPTION.line() + SPACE[1] * 2.0)
}

/// Pill with an optional [`ICON_SM`] icon and a [`CAPTION`] label (cwd,
/// branch, last status). `x`/`y` is its top-left corner; returns its
/// rectangle.
pub fn chip(
    p: &mut Painter,
    x: f32,
    y: f32,
    icon: Option<Icon>,
    label: &str,
    color: Rgb,
    clip: Rect,
) -> Rect {
    let t = *p.tokens();
    let h = tag_h(p);
    let pad = p.s(SPACE[3]);
    let icon_px = p.s(ICON_SM);
    let gap = p.s(SPACE[2]);
    let label_t = p.styled(label, CAPTION, None);
    let icon_w = if icon.is_some() { icon_px + gap } else { 0.0 };
    let rect = Rect::new(x, y, (label_t.width + icon_w + pad * 2.0).ceil(), h);
    p.rect(
        rect,
        rgba(t.chip_background, 1.0),
        Some(rgba(t.border, 1.0)),
        p.s(design::radius_sm()),
        clip,
    );
    let mut tx = rect.x + pad;
    let c = rgba(color, 1.0);
    if let Some(icon) = icon {
        p.icon(icon, Rect::new(tx, rect.y, icon_px, h), icon_px, c, clip);
        tx += icon_w;
    }
    p.emit_centered_y(&label_t, tx, rect.y, h, c, clip);
    rect
}

/// Tone of a status [`badge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// `Warning` is part of the component set.
pub enum Tone {
    Neutral,
    Success,
    Warning,
    Error,
}

/// Status badge (`✓`, `✗ 1`): the tone's color as text on a 14 % tint of it.
pub fn badge(
    p: &mut Painter,
    x: f32,
    y: f32,
    icon: Option<Icon>,
    label: &str,
    tone: Tone,
    clip: Rect,
) -> Rect {
    let t = *p.tokens();
    let color = match tone {
        Tone::Neutral => t.text_muted,
        Tone::Success => t.success,
        Tone::Warning => t.warning,
        Tone::Error => t.error,
    };
    let h = tag_h(p);
    let w = badge_width(p, icon, label);
    let rect = Rect::new(x, y, w, h);
    let radius = p.s(radius_sm());
    p.rect(rect, rgba(color, StateAlpha::SELECTED), None, radius, clip);
    let pad = p.s(SPACE[2] + SPACE[1]);
    let mut tx = rect.x + pad;
    let c = rgba(color, 1.0);
    if let Some(icon) = icon {
        let px = p.s(ICON_SM);
        p.icon(icon, Rect::new(tx, rect.y, px, h), px, c, clip);
        tx += px + if label.is_empty() { 0.0 } else { p.s(SPACE[1]) };
    }
    if !label.is_empty() {
        let label_t = p.styled(label, badge_style(), None);
        p.emit_centered_y(&label_t, tx, rect.y, h, c, clip);
    }
    rect
}

fn badge_style() -> TypeStyle {
    TypeStyle {
        weight: design::WEIGHT_MEDIUM,
        ..CAPTION
    }
}

/// Width [`badge`] takes for an icon and a label.
pub fn badge_width(p: &mut Painter, icon: Option<Icon>, label: &str) -> f32 {
    let pad = p.s(SPACE[2] + SPACE[1]);
    let mut w = pad * 2.0;
    if icon.is_some() {
        w += p.s(ICON_SM);
        if !label.is_empty() {
            w += p.s(SPACE[1]);
        }
    }
    if !label.is_empty() {
        w += p.styled(label, badge_style(), None).width;
    }
    w.ceil()
}

/// A key of a shortcut (`Ctrl`, `Shift`, `P`), at least as wide as high.
pub fn keycap(p: &mut Painter, x: f32, y: f32, label: &str, clip: Rect) -> Rect {
    let t = *p.tokens();
    let h = tag_h(p);
    let pad = p.s(SPACE[2] + SPACE[1]);
    let style = TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let label_t = p.styled(label, style, None);
    let w = (label_t.width + pad * 2.0).ceil().max(h);
    let rect = Rect::new(x, y, w, h);
    let radius = p.s(radius_sm());
    // A slightly deeper bottom edge, so it reads as a key.
    let depth = p.hairline();
    p.rect(
        Rect::new(rect.x, rect.y + depth, rect.w, rect.h),
        rgba(t.border, 1.0),
        None,
        radius,
        clip,
    );
    p.rect(
        rect,
        rgba(t.surface_elevated, 1.0),
        Some(rgba(t.border, 1.0)),
        radius,
        clip,
    );
    let tx = rect.x + ((rect.w - label_t.width) * 0.5).floor();
    let fg = p.fg(0.9);
    p.emit_centered_y(&label_t, tx, rect.y, h, fg, clip);
    rect
}

/// Width [`keycaps`] takes for `shortcut`.
pub fn keycaps_width(p: &mut Painter, shortcut: &str) -> f32 {
    let style = TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let pad = p.s(SPACE[2] + SPACE[1]) * 2.0;
    let gap = p.s(SPACE[2]);
    let h = tag_h(p);
    let keys: Vec<f32> = shortcut
        .split('+')
        .filter(|k| !k.is_empty())
        .map(|k| (p.styled(k, style, None).width + pad).ceil().max(h))
        .collect();
    keys.iter().sum::<f32>() + gap * keys.len().saturating_sub(1) as f32
}

/// Keycaps of a shortcut, `+`-separated (`"Ctrl+Shift+P"`), left to right
/// from `x`. Returns the total width.
pub fn keycaps(p: &mut Painter, x: f32, y: f32, shortcut: &str, clip: Rect) -> f32 {
    let gap = p.s(SPACE[2]);
    let mut cx = x;
    for key in shortcut.split('+').filter(|k| !k.is_empty()) {
        let r = keycap(p, cx, y, key, clip);
        cx = r.right() + gap;
    }
    (cx - gap - x).max(0.0)
}

// ---------------------------------------------------------------------------
// Switch and text field

/// On/off switch, right-aligned and vertically centered in `rect`.
#[allow(clippy::too_many_arguments)]
pub fn switch(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    on: bool,
    id: WidgetId,
    clip: Rect,
) {
    let t = *p.tokens();
    let (w, h) = (p.s(SWITCH_W), p.s(SWITCH_H));
    let track = Rect::new(
        rect.right() - w,
        rect.y + ((rect.h - h) * 0.5).floor(),
        w,
        h,
    );
    let fill = if on { t.accent } else { t.switch_off };
    p.rect(track, rgba(fill, 1.0), None, h * 0.5, clip);
    let overlay = Interaction::of(ui, id).overlay();
    if overlay > 0.0 {
        let tint = p.fg(overlay * 2.0);
        p.rect(track, tint, None, h * 0.5, clip);
    }
    let inset = p.s(SPACE[1]);
    let knob = h - inset * 2.0;
    let kx = if on {
        track.right() - inset - knob
    } else {
        track.x + inset
    };
    let knob_color = if on {
        rgba(t.on_accent, 1.0)
    } else {
        rgba(p.theme.background, 1.0)
    };
    p.rect(
        Rect::new(kx, track.y + inset, knob, knob),
        knob_color,
        None,
        knob * 0.5,
        clip,
    );
    push_hit(hits, id, track, CursorIcon::Pointer);
}

/// What a text field shows while it is being edited.
#[derive(Debug, Clone, Copy)]
pub struct EditView<'a> {
    pub text: &'a str,
    /// Byte offset of the caret in `text`.
    pub cursor: usize,
    pub all_selected: bool,
}

/// Box of a text field: a `fill` well with a hairline border, in
/// `focus` while editing and in `error` when invalid.
pub fn field_box(p: &mut Painter, rect: Rect, editing: bool, error: bool, clip: Rect) {
    let t = *p.tokens();
    let edge = if error {
        t.error
    } else if editing {
        t.focus
    } else {
        t.border
    };
    let radius = p.s(radius_md());
    p.rect(rect, rgba(t.fill, 1.0), Some(rgba(edge, 1.0)), radius, clip);
}

/// Text of a field (or the edit in progress, with its caret and select-all
/// highlight), scrolled so the caret stays visible.
#[allow(clippy::too_many_arguments)]
pub fn field_text(
    p: &mut Painter,
    rect: Rect,
    text: &str,
    edit: Option<EditView>,
    placeholder: &str,
    font: UiFont,
    clip: Rect,
) {
    let t = *p.tokens();
    let pad = p.s(SPACE[3]);
    let inner = Rect::new(rect.x + pad, rect.y, (rect.w - pad * 2.0).max(0.0), rect.h);
    let clip = inner.intersect(clip);
    let shown = edit.map_or(text, |e| e.text);
    let style = TypeStyle { font, ..BODY };
    let (label, color) = if shown.is_empty() {
        (placeholder, rgba(t.text_muted, 1.0))
    } else {
        (shown, rgba(p.theme.foreground, 1.0))
    };
    let shaped = p.styled(label, style, None);
    let ty = rect.y + ((rect.h - shaped.height) * 0.5).floor();
    let cursor_x = edit.map(|e| {
        if e.all_selected || shown.is_empty() {
            0.0
        } else {
            let end = e.cursor.min(e.text.len());
            p.styled(e.text.get(..end).unwrap_or(""), style, None).width
        }
    });
    let shift = cursor_x.map_or(0.0, |cx| (cx - inner.w + p.s(SPACE[1])).max(0.0));
    if let Some(e) = edit
        && e.all_selected
        && !shown.is_empty()
    {
        let selection = rgba(p.theme.selection_background, 0.9);
        p.rect(
            Rect::new(inner.x, ty, shaped.width.min(inner.w), shaped.height),
            selection,
            None,
            0.0,
            clip,
        );
    }
    p.emit(&shaped, inner.x - shift, ty, color, clip);
    if let Some(cx) = cursor_x {
        let caret_w = p.hairline();
        let caret = rgba(p.theme.cursor, 1.0);
        p.rect(
            Rect::new(inner.x + cx - shift, ty, caret_w, shaped.height),
            caret,
            None,
            0.0,
            clip,
        );
    }
}

/// One-line text field.
#[allow(clippy::too_many_arguments)]
pub fn text_field(
    p: &mut Painter,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    text: &str,
    edit: Option<EditView>,
    placeholder: &str,
    error: bool,
    id: WidgetId,
    clip: Rect,
) {
    field_box(p, rect, edit.is_some(), error, clip);
    field_text(p, rect, text, edit, placeholder, UiFont::Sans, clip);
    push_hit(hits, id, rect, CursorIcon::Text);
}

/// Keyboard focus ring around `rect` (only when focus came from the
/// keyboard; the caller decides).
pub fn focus_ring(p: &mut Painter, rect: Rect, radius: f32, clip: Rect) {
    let t = *p.tokens();
    let w = p.s(design::FOCUS_RING).max(1.0);
    p.out.push_rect(RectInstance {
        pos: [rect.x - w, rect.y - w],
        size: [rect.w + w * 2.0, rect.h + w * 2.0],
        color: [0.0; 4],
        border_color: rgba(t.focus, 1.0),
        clip: clip.clip_array(),
        radius: [radius + w; 4],
        border_width: w,
        shadow_blur: 0.0,
        shadow_offset: [0.0; 2],
        shadow_color: [0.0; 4],
    });
}

// ---------------------------------------------------------------------------
// List row

/// Background of a selectable list row: `accent_soft` when selected, the
/// hover/press overlay otherwise. Registers the row's hit region when `id`
/// is given.
#[allow(clippy::too_many_arguments)]
pub fn list_row(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    selected: bool,
    id: Option<WidgetId>,
    clip: Rect,
) {
    let t = *p.tokens();
    let radius = p.s(radius_md());
    if selected {
        p.rect(rect, rgba(t.accent_soft, 1.0), None, radius, clip);
    }
    if let Some(id) = id {
        if let Some(tint) = Interaction::of(ui, id).tint(&t)
            && !selected
        {
            p.rect(rect, tint, None, radius, clip);
        }
        push_hit(hits, id, rect, CursorIcon::Pointer);
    }
}

// ---------------------------------------------------------------------------
// Tooltip

/// A tooltip box at level 2 with `text` in [`CAPTION`], at `alpha`
/// (fading), placed by `place` from its size. Returns its rectangle.
pub fn tooltip(
    p: &mut Painter,
    text: &str,
    alpha: f32,
    viewport: Rect,
    place: impl FnOnce(f32, f32) -> Rect,
) -> Rect {
    let pad_x = p.s(SPACE[3]);
    let pad_y = p.s(SPACE[2]);
    let max_w = p
        .s(TOOLTIP_MAX_W)
        .min((viewport.w - p.s(SPACE[7])).max(p.s(MIN_TEXT_W)));
    let shaped = p.styled(text, CAPTION, Some(max_w));
    let w = (shaped.width + pad_x * 2.0).ceil();
    let h = (shaped.height + pad_y * 2.0).ceil();
    let rect = place(w, h);
    let mut style = p.design.elevation(design::Elevation::Floating);
    style.surface[3] *= alpha;
    style.border[3] *= alpha;
    if let Some(shadow) = &mut style.shadow {
        shadow.color[3] *= alpha;
    }
    let radius = p.s(radius_md());
    p.surface(rect, &style, radius, viewport);
    let fg = p.fg(alpha);
    p.emit(&shaped, rect.x + pad_x, rect.y + pad_y, fg, rect);
    rect
}

// ---------------------------------------------------------------------------
// Empty state

/// Empty state centered in `rect`: an [`ICON_LG`] icon, a [`TITLE`] and a
/// [`BODY`] hint in `text_muted`. No images.
/// Returns the bottom of the hint, for a link below it.
/// Period of one turn of [`spinner`].
pub const SPINNER_PERIOD_MS: u128 = 960;

/// A busy indicator (SPEC 17): eight dots on a circle centered in `slot`,
/// `size` across, the brightest one turning with time. Drawn with rects, so
/// it costs no new pipeline; the caller keeps redrawing while it shows.
pub fn spinner(p: &mut Painter, slot: Rect, size: f32, color: [f32; 4], clip: Rect, now: Instant) {
    const DOTS: usize = 8;
    let phase = (now.saturating_duration_since(spinner_epoch()).as_millis() % SPINNER_PERIOD_MS)
        as f32
        / SPINNER_PERIOD_MS as f32;
    let head = (phase * DOTS as f32).floor() as usize % DOTS;
    let cx = slot.x + slot.w * 0.5;
    let cy = slot.y + slot.h * 0.5;
    let dot = (size * 0.2).max(2.0);
    let r = (size - dot) * 0.5;
    for i in 0..DOTS {
        let angle = i as f32 / DOTS as f32 * std::f32::consts::TAU;
        let age = (head + DOTS - i) % DOTS;
        let alpha = 1.0 - age as f32 / DOTS as f32 * 0.85;
        let x = cx + r * angle.sin() - dot * 0.5;
        let y = cy - r * angle.cos() - dot * 0.5;
        let mut c = color;
        c[3] *= alpha;
        p.rect(Rect::new(x, y, dot, dot), c, None, dot * 0.5, clip);
    }
}

/// A fixed origin so every spinner turns in step.
fn spinner_epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Top of a block `h` high centered in `area`; one that does not fit starts
/// at the top.
fn centered_top(area: Rect, h: f32) -> f32 {
    area.y + ((area.h - h) * 0.5).floor().max(0.0)
}

/// `text` in lines of at most `max_w`, broken between words.
pub(super) fn wrapped(
    p: &mut Painter,
    text: &str,
    style: TypeStyle,
    max_w: f32,
) -> Vec<ShapedText> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let longer = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && p.styled(&longer, style, None).width > max_w {
            lines.push(p.styled(&line, style, Some(max_w)));
            line = word.to_owned();
        } else {
            line = longer;
        }
    }
    if !line.is_empty() {
        lines.push(p.styled(&line, style, Some(max_w)));
    }
    lines
}

/// The empty state of a side panel (Files, Search, Source Control, SQL, API,
/// Project, Browser): a plain icon, a title, a hint and, when there is
/// something to do, buttons stacked across the panel, all of it centered in
/// `area`: what is left of the panel under its header and controls.
#[allow(clippy::too_many_arguments)]
pub fn panel_empty(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
    icon: Icon,
    title: &str,
    hint: &str,
    buttons: &[(&str, ButtonKind, WidgetId)],
) {
    let h = p.s(metric_control_h());
    let small = p.s(SPACE[2]);
    let n = buttons.len() as f32;
    let y = panel_empty_above(p, area, icon, title, hint, n * (h + small) - small);
    let pad = p.s(SPACE[3]);
    let w = (area.w - pad * 2.0).max(0.0);
    for (i, &(label, kind, id)) in buttons.iter().enumerate() {
        let rect = Rect::new(area.x + pad, y + i as f32 * (h + small), w, h);
        button_in_rect(p, ui, hits, rect, label, kind, id, None, area);
    }
}

/// The icon and texts of [`panel_empty`] over something `below` high that the
/// caller draws (none: 0 or less), centered with it. Returns where that goes.
pub fn panel_empty_above(
    p: &mut Painter,
    area: Rect,
    icon: Icon,
    title: &str,
    hint: &str,
    below: f32,
) -> f32 {
    let t = *p.tokens();
    let pad = p.s(SPACE[3]);
    let inner = Rect::new(area.x + pad, area.y, (area.w - pad * 2.0).max(0.0), area.h);
    let icon_px = p.s(ICON_LG);
    let gap = p.s(SPACE[4]);
    let small = p.s(SPACE[2]);
    let title = wrapped(p, title, TITLE, inner.w);
    let hint = wrapped(p, hint, BODY, inner.w);
    let height = |lines: &[ShapedText]| lines.iter().map(|l| l.height).sum::<f32>();
    let mut total = icon_px + gap + height(&title);
    if !hint.is_empty() {
        total += small + height(&hint);
    }
    if below > 0.0 {
        total += small + gap + below;
    }
    let mut y = centered_top(area, total);
    let muted = rgba(t.text_muted, 1.0);
    let slot = Rect::new(inner.x, y, inner.w, icon_px);
    p.icon(icon, slot, icon_px, muted, area);
    y += icon_px + gap;
    for (lines, color) in [(title, p.fg(1.0)), (hint, muted)] {
        if lines.is_empty() {
            continue;
        }
        for line in lines {
            let x = inner.x + ((inner.w - line.width) * 0.5).floor();
            p.emit(&line, x, y, color, area);
            y += line.height;
        }
        y += small;
    }
    y + gap
}

pub fn empty_state(p: &mut Painter, rect: Rect, icon: Icon, title: &str, hint: &str) -> f32 {
    let t = *p.tokens();
    let max_w = (rect.w - p.s(SPACE[6]) * 2.0).max(0.0);
    let title_t = p.styled(title, TITLE, Some(max_w));
    let hint_t = p.styled(hint, BODY, Some(max_w));
    let icon_px = p.s(ICON_LG);
    let gap = p.s(SPACE[4]);
    let small_gap = p.s(SPACE[2]);
    let total = icon_px + gap + title_t.height + small_gap + hint_t.height;
    let mut y = rect.y + ((rect.h - total) * 0.5).floor().max(0.0);
    let muted = rgba(t.text_muted, 1.0);
    p.icon(
        icon,
        Rect::new(rect.x, y, rect.w, icon_px),
        icon_px,
        muted,
        rect,
    );
    y += icon_px + gap;
    let fg = p.fg(1.0);
    p.emit(
        &title_t,
        rect.x + ((rect.w - title_t.width) * 0.5).floor(),
        y,
        fg,
        rect,
    );
    y += title_t.height + small_gap;
    p.emit(
        &hint_t,
        rect.x + ((rect.w - hint_t.width) * 0.5).floor(),
        y,
        muted,
        rect,
    );
    y + hint_t.height
}

// ---------------------------------------------------------------------------
// Scrollbar

/// What is drawn over the resize handle under the pointer or being dragged:
/// a thin grey line and, in its middle, a grip with three lines. `handle` is
/// the area that takes the pointer, along the edge it moves.
pub fn resize_handle(p: &mut Painter, handle: Rect, clip: Rect) {
    const GRIP: (f32, f32) = (9.0, 28.0);
    let t = *p.tokens();
    let vertical = handle.h >= handle.w;
    let line = p.hairline();
    let (long, short) = (p.s(GRIP.1).round(), p.s(GRIP.0).round());
    let (cx, cy) = (handle.x + handle.w * 0.5, handle.y + handle.h * 0.5);
    // A rect `along` from the middle of the edge, `len` long on it.
    let place = |along: f32, len: f32, thick: f32| {
        let (w, h, x, y) = if vertical {
            (thick, len, cx, cy + along)
        } else {
            (len, thick, cx + along, cy)
        };
        Rect::new((x - w * 0.5).round(), (y - h * 0.5).round(), w, h)
    };
    p.with_lines(|p| {
        let edge = rgba(t.border, 1.0);
        let whole = place(0.0, handle.h.max(handle.w), line);
        p.rect(whole, edge, None, 0.0, clip);
        let grip = place(0.0, long, short);
        let fill = rgba(t.surface_elevated, 1.0);
        p.rect(grip, fill, Some(edge), short * 0.5, clip);
        // The three lines cross the edge, as on any grip.
        let (step, mark) = (p.s(4.0).round(), p.s(4.0).round());
        for i in [-1.0, 0.0, 1.0] {
            let r = place(i * step, line, mark);
            p.rect(r, rgba(t.text_muted, 1.0), None, 0.0, clip);
        }
    });
}

/// The scrollbar hides this long after the last scroll.
pub const SCROLLBAR_HIDE_MS: u64 = 1_000;

/// Extent of a scrollable view, in physical pixels: `offset` is how far the
/// view is from the top of the content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollMetrics {
    pub content: f32,
    pub view: f32,
    pub offset: f32,
}

impl ScrollMetrics {
    /// Largest `offset`.
    pub fn max_offset(self) -> f32 {
        (self.content - self.view).max(0.0)
    }

    pub fn scrollable(self) -> bool {
        self.content > self.view + 0.5
    }
}

/// Thumb of a vertical scrollbar in `track`; `None` when nothing scrolls.
pub fn scrollbar_thumb(track: Rect, m: ScrollMetrics, min_thumb: f32) -> Option<Rect> {
    if !m.scrollable() || track.h <= 0.0 {
        return None;
    }
    let h = (track.h * m.view / m.content)
        .max(min_thumb)
        .min(track.h)
        .round();
    let travel = track.h - h;
    let frac = (m.offset / m.max_offset()).clamp(0.0, 1.0);
    Some(Rect::new(
        track.x,
        (track.y + travel * frac).round(),
        track.w,
        h,
    ))
}

/// Offset that puts the thumb's top at `thumb_y`, for a drag (`grab` is
/// where the pointer holds the thumb, from its top).
pub fn scrollbar_offset_at(
    track: Rect,
    m: ScrollMetrics,
    min_thumb: f32,
    pointer_y: f32,
    grab: f32,
) -> f32 {
    let Some(thumb) = scrollbar_thumb(track, m, min_thumb) else {
        return 0.0;
    };
    let travel = (track.h - thumb.h).max(0.0);
    if travel <= 0.0 {
        return 0.0;
    }
    let frac = ((pointer_y - grab - track.y) / travel).clamp(0.0, 1.0);
    (frac * m.max_offset()).round()
}

/// What a press on the scrollbar track hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackHit {
    /// The thumb, held `grab` pixels below its top.
    Thumb { grab: f32 },
    /// Above the thumb: one page up.
    PageUp,
    /// Below the thumb: one page down.
    PageDown,
}

pub fn scrollbar_hit(track: Rect, m: ScrollMetrics, min_thumb: f32, y: f32) -> Option<TrackHit> {
    let thumb = scrollbar_thumb(track, m, min_thumb)?;
    Some(if y < thumb.y {
        TrackHit::PageUp
    } else if y >= thumb.bottom() {
        TrackHit::PageDown
    } else {
        TrackHit::Thumb { grab: y - thumb.y }
    })
}

/// Visibility of a scrollbar: shown while hovered or dragged and for
/// [`SCROLLBAR_HIDE_MS`] after the last scroll.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollbarState {
    pub last_scroll: Option<Instant>,
    pub hovered: bool,
    /// While the thumb is dragged: where the pointer holds it.
    pub drag_grab: Option<f32>,
}

impl ScrollbarState {
    pub fn scrolled(&mut self, now: Instant) {
        self.last_scroll = Some(now);
    }

    pub fn visible(&self, now: Instant) -> bool {
        self.hovered || self.drag_grab.is_some() || self.hide_at().is_some_and(|at| now < at)
    }

    /// When it hides (one wakeup, no animation in between).
    pub fn hide_at(&self) -> Option<Instant> {
        self.last_scroll
            .map(|t| t + Duration::from_millis(SCROLLBAR_HIDE_MS))
    }
}

/// Draws the thumb of a scrollbar at the right edge of `area` (the hit band
/// is always [`SCROLLBAR_HIT_W`] wide). Returns the track, for hits.
pub fn scrollbar(
    p: &mut Painter,
    area: Rect,
    m: ScrollMetrics,
    state: &ScrollbarState,
    now: Instant,
    clip: Rect,
) -> Rect {
    let band = p.s(SCROLLBAR_HIT_W);
    let inset = p.s(SPACE[1]);
    let track = Rect::new(
        area.right() - band - inset,
        area.y + inset,
        band,
        (area.h - inset * 2.0).max(0.0),
    );
    if !state.visible(now) {
        return track;
    }
    let min_thumb = p.s(SCROLLBAR_MIN_THUMB);
    if let Some(thumb) = scrollbar_thumb(track, m, min_thumb) {
        let w = p.s(SCROLLBAR_W);
        let bar = Rect::new(track.right() - w, thumb.y, w, thumb.h);
        let t = *p.tokens();
        p.rect(bar, rgba(t.text_muted, 0.5), None, w * 0.5, clip);
    }
    track
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: Rect = Rect {
        x: 100.0,
        y: 0.0,
        w: 8.0,
        h: 100.0,
    };

    #[test]
    fn a_narrow_header_drops_buttons_but_the_first() {
        assert_eq!(buttons_that_fit(100.0, 20.0, 5.0), 4);
        assert_eq!(buttons_that_fit(94.0, 20.0, 5.0), 3);
        assert_eq!(buttons_that_fit(95.0, 20.0, 5.0), 4);
        assert_eq!(buttons_that_fit(10.0, 20.0, 5.0), 1);
        assert_eq!(buttons_that_fit(-50.0, 20.0, 5.0), 1);
    }

    /// The scale was applied to them twice (SPEC 41).
    #[test]
    fn icons_grow_like_the_text_around_them() {
        for logical in [design::ICON_SM, ICON_MD, 20.0, 24.0] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                // What `Painter::s` gives to `Painter::icon`.
                let size = (logical * scale).round();
                let drawn = glyph_px(size) / scale;
                assert!(
                    (drawn - logical).abs() <= 0.5,
                    "{logical} at {scale}: {drawn}"
                );
            }
        }
    }

    #[test]
    fn thumb_is_proportional_and_follows_the_offset() {
        let m = |offset| ScrollMetrics {
            content: 400.0,
            view: 100.0,
            offset,
        };
        let top = scrollbar_thumb(TRACK, m(0.0), 10.0).unwrap();
        assert_eq!((top.y, top.h), (0.0, 25.0));
        let bottom = scrollbar_thumb(TRACK, m(300.0), 10.0).unwrap();
        assert_eq!(bottom.bottom(), 100.0);
        // Long content: the thumb keeps its minimum size.
        let long = ScrollMetrics {
            content: 100_000.0,
            view: 100.0,
            offset: 0.0,
        };
        assert_eq!(scrollbar_thumb(TRACK, long, 24.0).unwrap().h, 24.0);
        // Nothing to scroll: no thumb.
        let fits = ScrollMetrics {
            content: 80.0,
            view: 100.0,
            offset: 0.0,
        };
        assert!(scrollbar_thumb(TRACK, fits, 10.0).is_none());
    }

    #[test]
    fn track_clicks_page_and_drags_map_back_to_offsets() {
        let m = ScrollMetrics {
            content: 400.0,
            view: 100.0,
            offset: 150.0,
        };
        let thumb = scrollbar_thumb(TRACK, m, 10.0).unwrap();
        assert_eq!(scrollbar_hit(TRACK, m, 10.0, 1.0), Some(TrackHit::PageUp));
        assert_eq!(
            scrollbar_hit(TRACK, m, 10.0, 99.0),
            Some(TrackHit::PageDown)
        );
        assert_eq!(
            scrollbar_hit(TRACK, m, 10.0, thumb.y + 3.0),
            Some(TrackHit::Thumb { grab: 3.0 })
        );
        // Dragging the thumb to the top and the bottom.
        assert_eq!(scrollbar_offset_at(TRACK, m, 10.0, 3.0, 3.0), 0.0);
        assert_eq!(scrollbar_offset_at(TRACK, m, 10.0, 500.0, 3.0), 300.0);
        // Holding it where it is keeps the offset, within one track pixel
        // (the thumb sits on whole pixels; here 1 px = 4 px of content).
        let same = scrollbar_offset_at(TRACK, m, 10.0, thumb.y + 3.0, 3.0);
        assert!((same - 150.0).abs() <= 4.0, "{same}");
    }

    #[test]
    fn scrollbar_hides_a_second_after_the_last_scroll_unless_hovered() {
        let t0 = Instant::now();
        let mut s = ScrollbarState::default();
        assert!(!s.visible(t0));
        s.scrolled(t0);
        assert!(s.visible(t0 + Duration::from_millis(999)));
        assert!(!s.visible(t0 + Duration::from_millis(1_000)));
        s.hovered = true;
        assert!(s.visible(t0 + Duration::from_secs(5)));
    }

    #[test]
    fn state_overlays_follow_the_design_system() {
        let rest = Interaction::default();
        let hover = Interaction {
            hovered: true,
            pressed: false,
        };
        let press = Interaction {
            hovered: true,
            pressed: true,
        };
        assert_eq!(rest.overlay(), 0.0);
        assert_eq!(hover.overlay(), StateAlpha::HOVER);
        assert_eq!(press.overlay(), StateAlpha::PRESSED);
        assert_eq!(text_on(Rgb(0x10, 0x20, 0x40)), Rgb(0xff, 0xff, 0xff));
        assert_eq!(text_on(Rgb(0xf0, 0xe0, 0x90)), Rgb(0, 0, 0));
    }

    #[test]
    fn scroll_to_bottom_button_stays_in_its_corner_and_off_the_scrollbar() {
        for scale in [1.0, 1.5, 2.0] {
            let area = Rect::new(50.0, 40.0, 600.0, 400.0);
            let r = scroll_to_bottom_rect(area, scale).expect("it fits");
            assert_eq!(r.w, r.h);
            assert!(r.right() <= area.right() - design::SCROLLBAR_HIT_W * scale);
            assert!(r.bottom() < area.bottom());
        }
        let small = Rect::new(0.0, 0.0, 30.0, 30.0);
        assert_eq!(scroll_to_bottom_rect(small, 1.0), None);
    }

    #[test]
    fn an_empty_state_has_the_same_room_above_and_below() {
        let area = Rect::new(10.0, 90.0, 300.0, 501.0);
        for h in [40.0, 133.0, 500.0] {
            let top = centered_top(area, h);
            let (above, below) = (top - area.y, area.bottom() - top - h);
            assert!((above - below).abs() <= 1.0, "{h}: {above} {below}");
        }
        // It does not fit: from the top.
        assert_eq!(centered_top(area, 900.0), area.y);
    }
}
