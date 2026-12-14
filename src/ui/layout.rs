//! Immediate-mode layout primitives (`Rect`, `Padding`, `Align`, `Row`,
//! `Column`) and color helpers for UI widgets.

use crate::config::theme::Rgb;

/// Axis-aligned rectangle in physical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[allow(dead_code)] // Helpers used across topbar, statusbar, toasts and tooltips.
impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub fn inset(self, pad: Padding) -> Self {
        Self {
            x: self.x + pad.left,
            y: self.y + pad.top,
            w: (self.w - pad.left - pad.right).max(0.0),
            h: (self.h - pad.top - pad.bottom).max(0.0),
        }
    }

    /// The clip of what is drawn inside this rectangle. To the shaders a
    /// clip without size means «no clip», so an empty rectangle (something
    /// scrolled out of its list) becomes one far off screen instead.
    pub fn clip_array(self) -> [f32; 4] {
        if self.is_empty() {
            return [-1.0e6, -1.0e6, 1.0, 1.0];
        }
        [self.x, self.y, self.w, self.h]
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        Self::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }
}

/// Inner spacing in physical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Padding {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[allow(dead_code)] // Helpers used across UI widgets.
impl Padding {
    pub const fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }

    pub const fn xy(x: f32, y: f32) -> Self {
        Self {
            top: y,
            right: x,
            bottom: y,
            left: x,
        }
    }
}

/// Cross-axis alignment inside a [`Row`] or [`Column`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // All variants part of the public layout toolkit.
pub enum Align {
    Start,
    Center,
    End,
}

impl Align {
    pub fn offset(self, available: f32, item: f32) -> f32 {
        match self {
            Self::Start => 0.0,
            Self::Center => ((available - item) * 0.5).floor(),
            Self::End => (available - item).floor(),
        }
    }
}

/// Immediate-mode horizontal layout that allocates slots from the left and/or
/// right edges, leaving the middle available as a flexible spacer.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)] // Used by top bar and status bar in Steps 6–7.
pub struct Row {
    rect: Rect,
    left: f32,
    right: f32,
    gap: f32,
    align: Align,
    has_left: bool,
    has_right: bool,
}

#[allow(dead_code)] // Used by top bar and status bar in Steps 6–7.
impl Row {
    pub fn new(rect: Rect, gap: f32, align: Align) -> Self {
        Self {
            rect,
            left: rect.x,
            right: rect.right(),
            gap,
            align,
            has_left: false,
            has_right: false,
        }
    }

    /// Allocates a slot from the left edge.
    pub fn next(&mut self, width: f32, height: f32) -> Rect {
        if self.has_left {
            self.left += self.gap;
        }
        let x = self.left;
        let y = self.rect.y + self.align.offset(self.rect.h, height);
        self.left += width;
        self.has_left = true;
        Rect::new(x, y, width, height)
    }

    /// Allocates a slot from the right edge (useful for right-aligned action
    /// buttons or git status).
    pub fn next_right(&mut self, width: f32, height: f32) -> Rect {
        if self.has_right {
            self.right -= self.gap;
        }
        self.right -= width;
        let x = self.right;
        let y = self.rect.y + self.align.offset(self.rect.h, height);
        self.has_right = true;
        Rect::new(x, y, width, height)
    }

    /// Remaining horizontal space between left and right cursors.
    pub fn remaining_rect(&self) -> Rect {
        let start = if self.has_left {
            self.left + self.gap
        } else {
            self.left
        };
        let end = if self.has_right {
            self.right - self.gap
        } else {
            self.right
        };
        Rect::new(start, self.rect.y, (end - start).max(0.0), self.rect.h)
    }
}

/// Immediate-mode vertical layout allocating slots from the top or bottom.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)] // Used by toast stack in Step 5.
pub struct Column {
    rect: Rect,
    top: f32,
    bottom: f32,
    gap: f32,
    align: Align,
    has_top: bool,
    has_bottom: bool,
}

#[allow(dead_code)] // Used by toast stack in Step 5.
impl Column {
    pub fn new(rect: Rect, gap: f32, align: Align) -> Self {
        Self {
            rect,
            top: rect.y,
            bottom: rect.bottom(),
            gap,
            align,
            has_top: false,
            has_bottom: false,
        }
    }

    /// Allocates a slot from the top edge.
    pub fn next(&mut self, width: f32, height: f32) -> Rect {
        if self.has_top {
            self.top += self.gap;
        }
        let x = self.rect.x + self.align.offset(self.rect.w, width);
        let y = self.top;
        self.top += height;
        self.has_top = true;
        Rect::new(x, y, width, height)
    }

    /// Allocates a slot from the bottom edge (stacks upward, e.g. toasts).
    pub fn next_bottom(&mut self, width: f32, height: f32) -> Rect {
        if self.has_bottom {
            self.bottom -= self.gap;
        }
        self.bottom -= height;
        let x = self.rect.x + self.align.offset(self.rect.w, width);
        let y = self.bottom;
        self.has_bottom = true;
        Rect::new(x, y, width, height)
    }
}

/// Converts a theme [`Rgb`] + alpha (`0.0..=1.0`) to normalized RGBA floats.
#[allow(dead_code)] // Used by UI rendering in Steps 5–7.
pub fn rgba(rgb: Rgb, alpha: f32) -> [f32; 4] {
    [
        f32::from(rgb.0) / 255.0,
        f32::from(rgb.1) / 255.0,
        f32::from(rgb.2) / 255.0,
        alpha.clamp(0.0, 1.0),
    ]
}

/// Linearly interpolates two RGBA colors by `t` (`0.0..=1.0`).
#[allow(dead_code)] // Used by hover and fade transitions.
pub fn lerp_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_allocates_left_right_and_remaining_space() {
        let bar = Rect::new(0.0, 0.0, 300.0, 34.0).inset(Padding::xy(10.0, 0.0));
        let mut row = Row::new(bar, 8.0, Align::Center);

        let a = row.next(40.0, 20.0);
        assert_eq!(a, Rect::new(10.0, 7.0, 40.0, 20.0));

        let b = row.next(30.0, 20.0);
        assert_eq!(b, Rect::new(58.0, 7.0, 30.0, 20.0));

        let r = row.next_right(24.0, 24.0);
        assert_eq!(r, Rect::new(266.0, 5.0, 24.0, 24.0));

        let rem = row.remaining_rect();
        assert_eq!(rem, Rect::new(96.0, 0.0, 162.0, 34.0));
    }

    #[test]
    fn column_stacks_from_bottom_upward() {
        let area = Rect::new(0.0, 0.0, 300.0, 200.0);
        let mut col = Column::new(area, 8.0, Align::End);

        let first = col.next_bottom(240.0, 40.0);
        assert_eq!(first, Rect::new(60.0, 160.0, 240.0, 40.0));

        let second = col.next_bottom(240.0, 40.0);
        assert_eq!(second, Rect::new(60.0, 112.0, 240.0, 40.0));
    }

    #[test]
    fn an_empty_clip_hides_instead_of_showing_everything() {
        let list = Rect::new(0.0, 100.0, 200.0, 300.0);
        let scrolled_out = Rect::new(0.0, 0.0, 200.0, 80.0).intersect(list);
        let [x, y, w, h] = scrolled_out.clip_array();
        assert!(w > 0.0 && h > 0.0 && x + w < 0.0 && y + h < 0.0);
        assert_eq!(list.clip_array(), [0.0, 100.0, 200.0, 300.0]);
    }
}
