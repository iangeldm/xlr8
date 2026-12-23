//! Reusable context menu (SPEC 13): a level 2 popup of [`metric_row_compact_h()`]
//! rows with an optional icon, separators between groups, keyboard
//! navigation (`↑`/`↓`/`Home`/`End`, `Enter`, `Esc`) and hover selection.
//! What each item does is the caller's `A`.

use std::borrow::Cow;

use crate::config::theme::Theme;
use crate::renderer::Renderer;

use super::brands::Brand;
use super::design::{
    BODY, CAPTION, DANGER, Elevation, ICON_SM, MENU_W, MIN_POPUP_W, SPACE, WHITE, metric_control_h,
    metric_row_compact_h, radius_lg, radius_md,
};
use super::icons::Icon;
use super::layout::{Padding, Rect, rgba};
use super::primitives::UiDrawList;
use super::profile_menu::place_menu;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::TextCache;
use super::widgets::{self, Painter};

/// What is drawn before an item's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuIcon {
    Glyph(Icon),
    /// A logo in its own colors.
    Brand(Brand),
}

/// One entry of a [`ContextMenu`].
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem<A> {
    pub label: String,
    pub icon: Option<MenuIcon>,
    pub action: A,
    /// A hairline above this item (it starts a group).
    pub separator: bool,
    /// Optional shortcut hint drawn muted on the right.
    pub shortcut: Option<Cow<'static, str>>,
    /// What it shows is open: a check mark before the shortcut.
    pub checked: bool,
    /// Disabled items render muted and cannot be selected or activated.
    pub enabled: bool,
    /// It deletes or closes something: red icon and text, and white on red
    /// while it is selected.
    pub danger: bool,
}

impl<A> MenuItem<A> {
    pub fn new(label: impl Into<String>, icon: Option<Icon>, action: A) -> Self {
        Self {
            label: label.into(),
            icon: icon.map(MenuIcon::Glyph),
            action,
            separator: false,
            shortcut: None,
            checked: false,
            enabled: true,
            danger: false,
        }
    }

    /// Marks the item as destructive.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// The logo of what the item opens, in place of its icon.
    pub fn brand(mut self, brand: Option<Brand>) -> Self {
        if let Some(brand) = brand {
            self.icon = Some(MenuIcon::Brand(brand));
        }
        self
    }

    /// The same item starting a new group.
    pub fn group(mut self) -> Self {
        self.separator = true;
        self
    }

    /// Adds a right-aligned shortcut hint (e.g. `"F2"`).
    pub fn shortcut(mut self, hint: &'static str) -> Self {
        self.shortcut = Some(Cow::Borrowed(hint));
        self
    }

    /// The hint of a configurable shortcut, if it has one.
    pub fn shortcut_of(mut self, hint: Option<String>) -> Self {
        self.shortcut = hint.map(Cow::Owned);
        self
    }

    /// Marks what the item opens as open.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Sets whether this item can be selected and activated.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// An open context menu.
#[derive(Debug, Clone)]
pub struct ContextMenu<A> {
    pub items: Vec<MenuItem<A>>,
    pub selected: usize,
    /// Where it opens: a point (right click) or a row (keyboard), as a
    /// rectangle the menu is placed below.
    pub anchor: Rect,
    /// Where it was drawn last frame (clicks outside close it).
    pub rect: Rect,
    /// Narrowest it is drawn, physical pixels.
    pub min_width: f32,
    /// Taller rows, for menus that drop from a control.
    pub roomy: bool,
}

impl<A: Copy> ContextMenu<A> {
    pub fn new(items: Vec<MenuItem<A>>, anchor: Rect) -> Self {
        let selected = items.iter().position(|item| item.enabled).unwrap_or(0);
        Self {
            items,
            selected,
            anchor,
            rect: Rect::default(),
            min_width: 0.0,
            roomy: false,
        }
    }

    pub fn move_by(&mut self, delta: isize) {
        let n = self.items.len();
        if n == 0 || !self.items.iter().any(|item| item.enabled) {
            return;
        }
        let step = if delta < 0 { -1 } else { 1 };
        let mut idx = self.selected as isize;
        let mut remaining = delta.abs().max(1);
        for _ in 0..n * 2 {
            idx = (idx + step).rem_euclid(n as isize);
            if self.items[idx as usize].enabled {
                remaining -= 1;
                if remaining == 0 {
                    self.selected = idx as usize;
                    return;
                }
            }
        }
    }

    pub fn select(&mut self, i: usize) {
        if self.items.get(i).is_some_and(|item| item.enabled) {
            self.selected = i;
        }
    }

    pub fn selected_action(&self) -> Option<A> {
        self.items
            .get(self.selected)
            .filter(|item| item.enabled)
            .map(|item| item.action)
    }

    pub fn action_at(&self, i: usize) -> Option<A> {
        self.items
            .get(i)
            .filter(|item| item.enabled)
            .map(|item| item.action)
    }
}

/// Draws `menu` on top of everything else, inside `viewport`.
#[allow(clippy::too_many_arguments)]
pub fn render_context_menu<A: Copy>(
    menu: &mut ContextMenu<A>,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if menu.items.is_empty() {
        menu.rect = Rect::default();
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let pad = p.s(SPACE[2]);
    let item_h = if menu.roomy {
        p.s(metric_control_h() + 4.0)
    } else {
        p.s(metric_row_compact_h())
    };
    let sep_h = p.s(SPACE[3]);
    let icon_px = p.s(ICON_SM);
    let row_pad = p.s(SPACE[3]);
    // Every menu has the app's menu width; a long label widens it, up to a
    // limit.
    let mut label_w: f32 = 0.0;
    for item in &menu.items {
        let hint = item
            .shortcut
            .as_deref()
            .map_or(0.0, |hint| p.styled(hint, CAPTION, None).width + row_pad);
        let mark = if item.checked { icon_px + row_pad } else { 0.0 };
        label_w = label_w.max(p.styled(&item.label, BODY, None).width + hint + mark);
    }
    let width = (label_w + icon_px + row_pad * 3.0 + pad * 2.0)
        .clamp(p.s(MENU_W), p.s(MENU_W) * 1.4)
        .max(menu.min_width)
        .min((viewport.w - p.s(SPACE[5])).max(p.s(MIN_POPUP_W)));
    let seps = menu.items.iter().skip(1).filter(|i| i.separator).count();
    let height = menu.items.len() as f32 * item_h + seps as f32 * sep_h + pad * 2.0;
    let rect = place_menu(Some(menu.anchor), width, height, p.s(SPACE[3]), viewport);
    menu.rect = rect;
    let style = p.design.elevation(Elevation::Floating);
    p.surface(rect, &style, p.s(radius_lg()), viewport);

    let inner = rect.inset(Padding::all(pad));
    let mut y = inner.y;
    for (i, item) in menu.items.iter().enumerate() {
        if item.separator && i > 0 {
            let line = p.hairline();
            p.rect(
                Rect::new(
                    inner.x + row_pad,
                    y + ((sep_h - line) * 0.5).floor(),
                    inner.w - row_pad * 2.0,
                    line,
                ),
                rgba(t.border, 1.0),
                None,
                0.0,
                rect,
            );
            y += sep_h;
        }
        let row = Rect::new(inner.x, y, inner.w, item_h);
        y += item_h;
        let id = WidgetId::ContextMenuItem(u16::try_from(i).unwrap_or(u16::MAX));
        let selected = item.enabled && i == menu.selected;
        widgets::list_row(
            &mut p,
            ui_state,
            hits,
            row,
            selected,
            item.enabled.then_some(id),
            rect,
        );
        let alpha = if item.enabled { 1.0 } else { 0.4 };
        let danger = item.danger && item.enabled;
        let filled = danger && selected;
        if filled {
            p.rect(row, rgba(DANGER, 1.0), None, p.s(radius_md()), rect);
        }
        if let Some(icon) = item.icon {
            let slot = Rect::new(row.x + row_pad, row.y, icon_px, row.h);
            let color = match (danger, selected) {
                (true, true) => WHITE,
                (true, false) => t.error,
                (false, true) => t.accent,
                (false, false) => t.text_muted,
            };
            match icon {
                MenuIcon::Glyph(icon) => p.icon(icon, slot, icon_px, rgba(color, alpha), rect),
                MenuIcon::Brand(brand) => p.brand(brand, slot, icon_px, alpha, rect),
            }
        }
        let x = row.x + row_pad * 2.0 + icon_px;
        let mut right = row.right() - row_pad;
        if let Some(hint) = item.shortcut.as_deref() {
            let shaped = p.styled(hint, CAPTION, None);
            right -= shaped.width;
            p.emit_centered_y(
                &shaped,
                right,
                row.y,
                row.h,
                if filled {
                    rgba(WHITE, 0.85)
                } else {
                    rgba(t.text_muted, 0.85 * alpha)
                },
                rect,
            );
            right -= row_pad;
        }
        if item.checked {
            right -= icon_px;
            let slot = Rect::new(right, row.y, icon_px, row.h);
            p.icon(Icon::Check, slot, icon_px, rgba(t.accent, alpha), rect);
            right -= row_pad;
        }
        let w = (right - x).max(0.0);
        if w > 4.0 {
            let shaped = p.styled(&item.label, BODY, Some(w));
            let fg = match (filled, danger) {
                (true, _) => rgba(WHITE, 1.0),
                (false, true) => rgba(t.error, 1.0),
                (false, false) => p.fg(alpha),
            };
            p.emit_centered_y(&shaped, x, row.y, row.h, fg, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_wraps_and_returns_actions() {
        let mut menu = ContextMenu::new(
            vec![
                MenuItem::new("Open", None, 1),
                MenuItem::new("Copy", Some(Icon::Copy), 2).group(),
                MenuItem::new("Reveal", None, 3),
            ],
            Rect::default(),
        );
        assert_eq!(menu.selected_action(), Some(1));
        menu.move_by(-1);
        assert_eq!(menu.selected_action(), Some(3));
        menu.move_by(1);
        assert_eq!(menu.selected_action(), Some(1));
        menu.select(1);
        assert_eq!(menu.selected_action(), Some(2));
        menu.select(9);
        assert_eq!(menu.selected, 1);
        assert_eq!(menu.action_at(2), Some(3));
        assert!(menu.items[1].separator);
    }

    #[test]
    fn disabled_items_are_skipped_by_navigation_and_cannot_activate() {
        let mut menu = ContextMenu::new(
            vec![
                MenuItem::new("Cut", None, 1).enabled(false),
                MenuItem::new("Copy", None, 2).enabled(false),
                MenuItem::new("Paste", None, 3),
                MenuItem::new("Undo", None, 4).enabled(false),
                MenuItem::new("Select All", None, 5),
            ],
            Rect::default(),
        );
        // Initial selection skips disabled leading items.
        assert_eq!(menu.selected, 2);
        assert_eq!(menu.selected_action(), Some(3));
        assert_eq!(menu.action_at(0), None);
        assert_eq!(menu.action_at(1), None);

        // Moving forward skips Undo (disabled) and lands on Select All.
        menu.move_by(1);
        assert_eq!(menu.selected_action(), Some(5));

        // Moving forward wraps past Cut and Copy back to Paste.
        menu.move_by(1);
        assert_eq!(menu.selected_action(), Some(3));

        // Moving backward wraps to Select All.
        menu.move_by(-1);
        assert_eq!(menu.selected_action(), Some(5));

        // Direct select on a disabled item is ignored.
        menu.select(0);
        assert_eq!(menu.selected_action(), Some(5));
    }

    #[test]
    fn danger_and_logos_of_an_item() {
        let item = MenuItem::new("Move to Trash", Some(Icon::Trash), 1);
        assert!(!item.danger && item.clone().danger().danger);
        // Without a logo the icon stays.
        let plain = item.clone().brand(None);
        assert_eq!(plain.icon, Some(MenuIcon::Glyph(Icon::Trash)));
        let logo = item.brand(Some(Brand::Git));
        assert_eq!(logo.icon, Some(MenuIcon::Brand(Brand::Git)));
    }
}
