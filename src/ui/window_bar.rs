//! Title bar of a window of its own (SPEC 39): the same height, surface and
//! window buttons as the main window's top bar, with what the window shows
//! at its left and the button that brings it back. The hairline under it is
//! the only line around the content.

use super::brands::Brand;
use super::chrome;
use super::design::{ICON_MD, ICON_SM, LABEL_STRONG, SPACE, metric_control_h};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::topbar::WindowButtons;
use super::widgets::{self, Painter};

/// What the title bar shows.
pub struct WindowBar<'a> {
    pub title: &'a str,
    pub icon: Icon,
    pub brand: Option<Brand>,
    /// The window has the keyboard: otherwise its title is muted.
    pub focused: bool,
    /// The button that returns the content to the main window.
    pub back: WidgetId,
    /// `None` with the system's own title bar (and on macOS).
    pub buttons: Option<WindowButtons>,
}

/// Where each part of the bar goes: the icon, the title and the button that
/// brings the window back.
fn parts(bar: Rect, buttons_w: f32, s: impl Fn(f32) -> f32) -> (Rect, Rect, Rect) {
    #[cfg(target_os = "macos")]
    let left = s(super::design::MACOS_TRAFFIC_LIGHT_INSET) + s(SPACE[3]);
    #[cfg(not(target_os = "macos"))]
    let left = s(SPACE[4]);
    let icon_w = s(ICON_MD);
    let btn = s(metric_control_h()).min(bar.h);
    let icon = Rect::new(bar.x + left, bar.y, icon_w, bar.h);
    let back = Rect::new(
        bar.right() - buttons_w - s(SPACE[2]) - btn,
        bar.y + ((bar.h - btn) * 0.5).floor(),
        btn,
        btn,
    );
    let x = icon.right() + s(SPACE[3]);
    let title = Rect::new(x, bar.y, (back.x - x - s(SPACE[3])).max(0.0), bar.h);
    (icon, title, back)
}

/// Draws the title bar over `bar` and registers its buttons. Its free space
/// has no hit region: a press there moves the window.
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    item: &WindowBar<'_>,
    bar: Rect,
) {
    if bar.is_empty() {
        return;
    }
    let t = *p.tokens();
    p.base(bar, rgba(t.chrome, 1.0), bar);
    let line = p.hairline();
    p.with_lines(|p| {
        let under = Rect::new(bar.x, bar.bottom() - line, bar.w, line);
        p.rect(under, rgba(t.border, 1.0), None, 0.0, bar);
    });
    let buttons_w = item
        .buttons
        .as_ref()
        .map_or(0.0, |_| chrome::window_buttons_width(bar));
    let (icon, title, back) = parts(bar, buttons_w, |v| p.s(v));
    let fg = if item.focused {
        p.fg(1.0)
    } else {
        rgba(t.text_muted, 1.0)
    };
    match item.brand {
        Some(brand) => {
            let alpha = if item.focused { 1.0 } else { 0.7 };
            p.brand(brand, icon, icon.w, alpha, bar);
        }
        None => p.icon(item.icon, icon, icon.w, fg, bar),
    }
    if title.w > 4.0 {
        let shaped = p.styled(item.title, LABEL_STRONG, Some(title.w));
        p.emit_centered_y(&shaped, title.x, title.y, title.h, fg, title);
    }
    let icon_px = p.s(ICON_SM);
    widgets::bar_button(
        p,
        ui,
        hits,
        back,
        Icon::PictureInPicture,
        icon_px,
        item.back,
        false,
        Some("Return to the main window".to_owned()),
        bar,
    );
    if let Some(buttons) = &item.buttons {
        chrome::draw_window_buttons(p, ui, hits, bar, buttons.maximized, buttons.max_hovered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_the_bar_never_overlap() {
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            // From the narrowest window up.
            for w in [360.0, 900.0] {
                let bar = Rect::new(0.0, 0.0, w * scale, (40.0 * scale).round());
                let buttons_w = chrome::window_buttons_width(bar);
                let (icon, title, back) = parts(bar, buttons_w, |v| (v * scale).round());
                assert!(icon.right() <= title.x, "{w} at {scale}");
                assert!(title.w > 0.0 && title.right() <= back.x, "{w} at {scale}");
                assert!(back.right() <= bar.right() - buttons_w, "{w} at {scale}");
                assert!(back.y >= bar.y && back.bottom() <= bar.bottom());
            }
        }
    }
}
