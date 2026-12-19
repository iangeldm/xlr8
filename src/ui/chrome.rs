//! Custom window decorations (SPEC 12): on Windows and Linux with
//! `window.decorations: "custom"` the window has no system title bar and
//! the top bar is the title bar. This module decides what a point of the
//! window is (drag zone, resize border, window button) and draws the
//! minimize / maximize-restore / close buttons.
//!
//! macOS keeps the transparent title bar of SPEC 06 with the native traffic
//! lights; nothing here applies there.

#[allow(unused_imports)]
use crate::ui::design::*;
use winit::window::{CursorIcon, ResizeDirection};

use super::design::{SPACE, metric_titlebar_h};
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::{Interaction, Painter};
use crate::config::theme::Rgb;

#[cfg(windows)]
pub mod win;

/// The red of Windows' own close button.
const CLOSE_HOVER: Rgb = Rgb(0xc4, 0x2b, 0x1c);

/// What a point of the window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeHit {
    /// Free area of the title bar.
    Drag,
    /// Resize border (none while maximized).
    Resize(ResizeDirection),
    Minimize,
    MaximizeRestore,
    Close,
    None,
}

/// One of the window buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowButton {
    Minimize,
    MaximizeRestore,
    Close,
}

impl WindowButton {
    pub const ALL: [WindowButton; 3] = [
        WindowButton::Minimize,
        WindowButton::MaximizeRestore,
        WindowButton::Close,
    ];

    fn hit(self) -> ChromeHit {
        match self {
            WindowButton::Minimize => ChromeHit::Minimize,
            WindowButton::MaximizeRestore => ChromeHit::MaximizeRestore,
            WindowButton::Close => ChromeHit::Close,
        }
    }
}

/// Logical-to-physical factor of a title bar `titlebar_h` physical pixels
/// high.
fn scale_of(titlebar: Rect) -> f32 {
    (titlebar.h / metric_titlebar_h()).max(0.1)
}

/// Rectangles of the window buttons, left to right, flush with the right
/// edge of the title bar and as high as it.
pub fn window_buttons(titlebar: Rect) -> [(WindowButton, Rect); 3] {
    let w = (WINDOW_BUTTON_W * scale_of(titlebar)).round();
    let right = titlebar.right();
    WindowButton::ALL.map(|b| {
        let i = match b {
            WindowButton::Minimize => 3.0,
            WindowButton::MaximizeRestore => 2.0,
            WindowButton::Close => 1.0,
        };
        (b, Rect::new(right - w * i, titlebar.y, w, titlebar.h))
    })
}

/// Width the window buttons take from the right of the title bar.
pub fn window_buttons_width(titlebar: Rect) -> f32 {
    (WINDOW_BUTTON_W * scale_of(titlebar)).round() * 3.0
}

/// What `pos` (physical pixels in the window) is, with the window rect
/// `window`, the title bar `titlebar` and whether the window is maximized.
/// Widgets inside the title bar (tabs, `+`, actions) are the caller's: it
/// asks here only where no widget is.
pub fn hit_test(pos: (f32, f32), window: Rect, titlebar: Rect, maximized: bool) -> ChromeHit {
    let (x, y) = pos;
    if !window.contains(x, y) {
        return ChromeHit::None;
    }
    if !maximized {
        let b = (RESIZE_BORDER * scale_of(titlebar)).round().max(1.0);
        let left = x < window.x + b;
        let right = x >= window.right() - b;
        let top = y < window.y + b;
        let bottom = y >= window.bottom() - b;
        let dir = match (top, bottom, left, right) {
            (true, _, true, _) => Some(ResizeDirection::NorthWest),
            (true, _, _, true) => Some(ResizeDirection::NorthEast),
            (_, true, true, _) => Some(ResizeDirection::SouthWest),
            (_, true, _, true) => Some(ResizeDirection::SouthEast),
            (true, ..) => Some(ResizeDirection::North),
            (_, true, ..) => Some(ResizeDirection::South),
            (_, _, true, _) => Some(ResizeDirection::West),
            (_, _, _, true) => Some(ResizeDirection::East),
            _ => None,
        };
        if let Some(dir) = dir {
            return ChromeHit::Resize(dir);
        }
    }
    if !titlebar.contains(x, y) {
        return ChromeHit::None;
    }
    for (button, rect) in window_buttons(titlebar) {
        if rect.contains(x, y) {
            return button.hit();
        }
    }
    ChromeHit::Drag
}

/// Cursor shown over a resize border.
pub fn resize_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North => CursorIcon::NResize,
        ResizeDirection::South => CursorIcon::SResize,
        ResizeDirection::East => CursorIcon::EResize,
        ResizeDirection::West => CursorIcon::WResize,
        ResizeDirection::NorthEast => CursorIcon::NeResize,
        ResizeDirection::NorthWest => CursorIcon::NwResize,
        ResizeDirection::SouthEast => CursorIcon::SeResize,
        ResizeDirection::SouthWest => CursorIcon::SwResize,
    }
}

/// Draws the window buttons at the right of `titlebar` and registers them.
/// `max_hovered` is the hover the OS reports for the maximize button on
/// Windows, where it is a non-client area (snap layouts).
pub fn draw_window_buttons(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    titlebar: Rect,
    maximized: bool,
    max_hovered: bool,
) {
    let t = *p.tokens();
    for (button, rect) in window_buttons(titlebar) {
        let id = WidgetId::WindowButton(button);
        let mut state = Interaction::of(ui, id);
        if button == WindowButton::MaximizeRestore {
            state.hovered |= max_hovered;
        }
        let mut fg = p.fg(0.85);
        if button == WindowButton::Close && (state.hovered || state.pressed) {
            // Close turns red, as on every OS.
            let alpha = if state.pressed { 0.85 } else { 1.0 };
            p.rect(rect, rgba(CLOSE_HOVER, alpha), None, 0.0, titlebar);
            fg = [1.0; 4];
        } else {
            if let Some(tint) = state.tint(&t) {
                p.rect(rect, tint, None, 0.0, titlebar);
            }
        }
        draw_glyph(p, button, maximized, rect, fg, titlebar);
        let tooltip = match button {
            WindowButton::Minimize => "Minimize",
            WindowButton::MaximizeRestore if maximized => "Restore",
            WindowButton::MaximizeRestore => "Maximize",
            WindowButton::Close => "Close",
        };
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Default,
            tooltip: Some(tooltip.to_owned()),
            enabled: true,
        });
    }
}

/// The 10 px glyph of a window button, drawn with one pixel rects like
/// Windows' own: thin and sharp at any scale.
fn draw_glyph(
    p: &mut Painter,
    button: WindowButton,
    maximized: bool,
    rect: Rect,
    color: [f32; 4],
    clip: Rect,
) {
    let size = p.s(SPACE[3] + SPACE[1]);
    let line = p.hairline();
    let x = rect.x + ((rect.w - size) * 0.5).floor();
    let y = rect.y + ((rect.h - size) * 0.5).floor();
    match button {
        WindowButton::Minimize => {
            let my = y + (size * 0.5).floor();
            p.rect(Rect::new(x, my, size, line), color, None, 0.0, clip);
        }
        WindowButton::MaximizeRestore if maximized => {
            // A square with the top and right edges of a second one behind.
            let off = p.s(SPACE[1]);
            let front = Rect::new(x, y + off, size - off, size - off);
            p.rect(front, [0.0; 4], Some(color), 0.0, clip);
            let top = Rect::new(x + off, y, size - off, line);
            let side = Rect::new(x + size - line, y, line, size - off);
            p.rect(top, color, None, 0.0, clip);
            p.rect(side, color, None, 0.0, clip);
        }
        WindowButton::MaximizeRestore => {
            p.rect(
                Rect::new(x, y, size, size),
                [0.0; 4],
                Some(color),
                0.0,
                clip,
            );
        }
        WindowButton::Close => {
            // Two diagonals, a pixel per step.
            let steps = (size / line).round().max(1.0) as u32;
            for i in 0..steps {
                let along = i as f32 * line;
                let back = size - line - along;
                for dx in [along, back] {
                    let dot = Rect::new(x + dx, y + along, line, line);
                    p.rect(dot, color, None, 0.0, clip);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1000.0,
        h: 600.0,
    };
    /// Title bar at scale 1.5: 60 px high, so the border is 9 px and each
    /// button 69 px wide.
    const BAR: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1000.0,
        h: 60.0,
    };

    fn hit(x: f32, y: f32) -> ChromeHit {
        hit_test((x, y), WINDOW, BAR, false)
    }

    #[test]
    fn borders_resize_and_corners_resize_diagonally() {
        assert_eq!(hit(500.0, 0.0), ChromeHit::Resize(ResizeDirection::North));
        assert_eq!(hit(500.0, 8.0), ChromeHit::Resize(ResizeDirection::North));
        assert_eq!(hit(500.0, 599.0), ChromeHit::Resize(ResizeDirection::South));
        assert_eq!(hit(0.0, 300.0), ChromeHit::Resize(ResizeDirection::West));
        assert_eq!(hit(995.0, 300.0), ChromeHit::Resize(ResizeDirection::East));
        assert_eq!(hit(2.0, 2.0), ChromeHit::Resize(ResizeDirection::NorthWest));
        assert_eq!(
            hit(998.0, 1.0),
            ChromeHit::Resize(ResizeDirection::NorthEast)
        );
        assert_eq!(
            hit(1.0, 598.0),
            ChromeHit::Resize(ResizeDirection::SouthWest)
        );
        assert_eq!(
            hit(999.0, 599.0),
            ChromeHit::Resize(ResizeDirection::SouthEast)
        );
        // Just inside the 9 px border.
        assert_eq!(hit(500.0, 9.0), ChromeHit::Drag);
        assert_eq!(hit(500.0, 300.0), ChromeHit::None);
    }

    #[test]
    fn free_title_bar_drags_and_each_button_is_itself() {
        assert_eq!(hit(400.0, 30.0), ChromeHit::Drag);
        let buttons = window_buttons(BAR);
        assert_eq!(buttons[2].1.right(), 1000.0);
        assert_eq!(buttons[0].1.w, 69.0);
        for (button, rect) in buttons {
            let (cx, cy) = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
            assert_eq!(hit(cx, cy), button.hit(), "{button:?}");
        }
        assert_eq!(hit(1000.0 - 69.0 * 3.0 - 1.0, 30.0), ChromeHit::Drag);
        assert_eq!(window_buttons_width(BAR), 207.0);
    }

    #[test]
    fn maximized_windows_have_no_resize_border() {
        let max = |x, y| hit_test((x, y), WINDOW, BAR, true);
        for (x, y) in [(500.0, 0.0), (0.0, 300.0), (999.0, 599.0), (0.0, 0.0)] {
            assert!(!matches!(max(x, y), ChromeHit::Resize(_)), "({x}, {y})");
        }
        assert_eq!(max(500.0, 0.0), ChromeHit::Drag);
        assert_eq!(max(999.0, 1.0), ChromeHit::Close);
        assert_eq!(max(500.0, 300.0), ChromeHit::None);
        assert_eq!(hit_test((-5.0, 10.0), WINDOW, BAR, true), ChromeHit::None);
    }

    #[test]
    fn every_border_has_a_resize_cursor() {
        assert_eq!(
            resize_cursor(ResizeDirection::NorthWest),
            CursorIcon::NwResize
        );
        assert_eq!(resize_cursor(ResizeDirection::East), CursorIcon::EResize);
    }
}
