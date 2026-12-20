//! Side panels (v0.16.0): Sessions, Files and Changes are panels docked at
//! the left or right edge of the window, each opened from the top bar,
//! several at once, side by side. Each panel keeps its side and its width;
//! the order on a side runs from the window edge inward.
//!
//! Saved in `session.json` with the rest of the layout.

use serde::{Deserialize, Serialize};

use crate::config::SIDEBAR_WIDTH_RANGE;

use super::sidebar::SidebarSection;

/// Edge of the window a panel docks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockSide {
    #[default]
    Left,
    Right,
}

impl From<crate::config::PanelSide> for DockSide {
    fn from(side: crate::config::PanelSide) -> Self {
        match side {
            crate::config::PanelSide::Left => DockSide::Left,
            crate::config::PanelSide::Right => DockSide::Right,
        }
    }
}

impl DockSide {
    pub fn other(self) -> Self {
        match self {
            DockSide::Left => DockSide::Right,
            DockSide::Right => DockSide::Left,
        }
    }
}

/// One side panel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockPanel {
    pub section: SidebarSection,
    pub side: DockSide,
    pub open: bool,
    /// Logical pixels.
    pub width: f32,
}

impl Default for DockPanel {
    fn default() -> Self {
        Self {
            section: SidebarSection::Sessions,
            side: DockSide::Left,
            open: false,
            width: DEFAULT_WIDTH,
        }
    }
}

/// Width of a panel that was never resized, logical pixels.
pub const DEFAULT_WIDTH: f32 = 260.0;
/// Width of the tools panel that was never resized (room for a page).
pub const TOOLS_WIDTH: f32 = 380.0;
/// The tools panel has no width limit of its own (a page or a diff needs
/// room): only the window bounds it, keeping [`MIN_CONTENT_WIDTH`] for the
/// terminals.
const TOOLS_MAX_WIDTH: f32 = 16_384.0;
/// Narrowest tools panel: its five tabs and three header buttons, uncut
/// (SPEC 32).
pub const TOOLS_MIN_WIDTH: f32 = 280.0;
/// Logical width the terminals always keep beside the side panels.
pub const MIN_CONTENT_WIDTH: f32 = 200.0;

/// Width range of `section`'s panel, logical pixels.
fn width_range(section: SidebarSection) -> (f32, f32) {
    let (min, max) = SIDEBAR_WIDTH_RANGE;
    match section {
        SidebarSection::Files => (TOOLS_MIN_WIDTH, TOOLS_MAX_WIDTH),
        _ => (min.max(SESSIONS_MIN_WIDTH), max),
    }
}

/// The side panels, in order from the window edge inward on each side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockLayout {
    pub panels: Vec<DockPanel>,
    /// The tools show inside the Sessions panel (v1.10.0): both take the same
    /// place, one at a time, with the same side and width.
    pub merged: bool,
}

/// Narrowest Sessions panel: its icon, title and buttons, uncut.
const SESSIONS_MIN_WIDTH: f32 = 200.0;

impl Default for DockLayout {
    fn default() -> Self {
        Self::new(true, DEFAULT_WIDTH)
    }
}

impl DockLayout {
    /// Sessions at the left (open or not, `width` wide), Files beside it and
    /// Changes beside Files, both closed.
    pub fn new(sessions_open: bool, width: f32) -> Self {
        let mut layout = Self {
            panels: vec![
                DockPanel {
                    section: SidebarSection::Sessions,
                    side: DockSide::Left,
                    open: sessions_open,
                    width,
                },
                DockPanel {
                    section: SidebarSection::Files,
                    side: DockSide::Right,
                    open: false,
                    width: TOOLS_WIDTH,
                },
            ],
            merged: false,
        };
        layout.normalize();
        layout
    }

    /// The tools panel `width` wide (`layout.tools_width`).
    pub fn with_tools_width(mut self, width: f32) -> Self {
        self.set_width(SidebarSection::Files, width);
        self
    }

    /// Sessions and the tools panel (kept under `Files`) exactly once,
    /// widths in range (a saved layout may be from another version or
    /// edited by hand). Since v0.17.0 Changes is a tab of the tools panel:
    /// an open Changes panel opens it.
    pub fn normalize(&mut self) {
        if self
            .panels
            .iter()
            .any(|p| p.section == SidebarSection::Changes && p.open)
            && let Some(files) = self
                .panels
                .iter_mut()
                .find(|p| p.section == SidebarSection::Files)
        {
            files.open = true;
        }
        self.panels.retain(|p| p.section != SidebarSection::Changes);
        let mut seen = Vec::new();
        self.panels.retain(|p| {
            let fresh = !seen.contains(&p.section);
            seen.push(p.section);
            fresh
        });
        for section in [SidebarSection::Sessions, SidebarSection::Files] {
            if !self.panels.iter().any(|p| p.section == section) {
                self.panels.push(DockPanel {
                    section,
                    ..DockPanel::default()
                });
            }
        }
        if self.merged {
            let side = self.side_of(SidebarSection::Sessions);
            let tools = self.is_open(SidebarSection::Files);
            for p in &mut self.panels {
                p.side = side;
                p.open = p.open && (p.section == SidebarSection::Files) == tools;
            }
        }
        for p in &mut self.panels {
            let section = if self.merged {
                SidebarSection::Files
            } else {
                p.section
            };
            let (min, max) = width_range(section);
            p.width = if p.width.is_finite() {
                p.width.clamp(min, max)
            } else {
                DEFAULT_WIDTH
            };
        }
    }

    pub fn get(&self, section: SidebarSection) -> Option<&DockPanel> {
        self.panels.iter().find(|p| p.section == section)
    }

    fn get_mut(&mut self, section: SidebarSection) -> Option<&mut DockPanel> {
        self.panels.iter_mut().find(|p| p.section == section)
    }

    pub fn is_open(&self, section: SidebarSection) -> bool {
        self.get(section).is_some_and(|p| p.open)
    }

    pub fn set_open(&mut self, section: SidebarSection, open: bool) {
        for p in &mut self.panels {
            if p.section == section {
                p.open = open;
            } else if self.merged && open {
                // One of them at a time.
                p.open = false;
            }
        }
    }

    /// Puts the tools inside the Sessions panel, or back in their own.
    pub fn set_merged(&mut self, merged: bool) {
        if self.merged == merged {
            return;
        }
        let sessions = SidebarSection::Sessions;
        let tools = SidebarSection::Files;
        self.merged = merged;
        if merged {
            let (side, width) = (self.side_of(sessions), self.width(sessions));
            if let Some(p) = self.get_mut(tools) {
                p.side = side;
            }
            self.set_width(tools, width);
            // The tools stay in view where they are going.
            let shown = if self.is_open(tools) { tools } else { sessions };
            self.set_open(shown, true);
        } else {
            // Apart again, both show: the tools at the other side.
            self.move_to_other_side(tools);
            self.set_width(tools, TOOLS_WIDTH);
            self.set_open(sessions, true);
            self.set_open(tools, true);
        }
    }

    pub fn side_of(&self, section: SidebarSection) -> DockSide {
        self.get(section).map_or(DockSide::Left, |p| p.side)
    }

    /// Docks `section` at `side` (from `layout.panels`), innermost there
    /// when it was on the other one.
    pub fn set_side(&mut self, section: SidebarSection, side: DockSide) {
        if self.side_of(section) != side {
            self.move_to_other_side(section);
        }
    }

    /// Moves a panel to the other side, innermost there (next to the
    /// terminal).
    pub fn move_to_other_side(&mut self, section: SidebarSection) {
        if self.merged {
            for p in &mut self.panels {
                p.side = p.side.other();
            }
            return;
        }
        let Some(i) = self.panels.iter().position(|p| p.section == section) else {
            return;
        };
        let mut panel = self.panels.remove(i);
        panel.side = panel.side.other();
        self.panels.push(panel);
    }

    pub fn set_width(&mut self, section: SidebarSection, width: f32) {
        if self.merged {
            // The tools need more room: their range is the panel's.
            let (min, max) = width_range(SidebarSection::Files);
            for p in &mut self.panels {
                p.width = width.clamp(min, max);
            }
            return;
        }
        let (min, max) = width_range(section);
        if let Some(p) = self.get_mut(section) {
            p.width = width.clamp(min, max);
        }
    }

    /// The widest `section` may be dragged in a `window_w` (logical) window:
    /// its own range, and room for the other shown panels and
    /// [`MIN_CONTENT_WIDTH`].
    pub fn max_drag_width(
        &self,
        section: SidebarSection,
        window_w: f32,
        shown: impl Fn(SidebarSection) -> bool,
    ) -> f32 {
        let (min, max) = width_range(section);
        let others: f32 = self
            .panels
            .iter()
            .filter(|p| p.section != section && p.open && shown(p.section))
            .map(|p| p.width)
            .sum();
        (window_w - MIN_CONTENT_WIDTH - others).min(max).max(min)
    }

    pub fn width(&self, section: SidebarSection) -> f32 {
        self.get(section).map_or(DEFAULT_WIDTH, |p| p.width)
    }

    /// The panels shown on `side`, from the window edge inward, with their
    /// widths in logical pixels. `shown` says which sections may show
    /// (Sessions hides in `layout.mode: "tabs"`, Files and Changes while
    /// they float). The widths shrink together when the panels would leave
    /// the terminals less than [`MIN_CONTENT_WIDTH`] of `window_w` (logical).
    pub fn visible(
        &self,
        side: DockSide,
        window_w: f32,
        shown: impl Fn(SidebarSection) -> bool,
    ) -> Vec<(SidebarSection, f32)> {
        let open: Vec<&DockPanel> = self
            .panels
            .iter()
            .filter(|p| p.open && shown(p.section))
            .collect();
        let total: f32 = open.iter().map(|p| p.width).sum();
        let cap = (window_w - MIN_CONTENT_WIDTH).max(0.0);
        let factor = if total > cap && total > 0.0 {
            cap / total
        } else {
            1.0
        };
        open.into_iter()
            .filter(|p| p.side == side)
            .map(|p| (p.section, (p.width * factor).floor()))
            .collect()
    }

    /// Total width of `side` (see [`DockLayout::visible`]).
    pub fn side_width(
        &self,
        side: DockSide,
        window_w: f32,
        shown: impl Fn(SidebarSection) -> bool,
    ) -> f32 {
        self.visible(side, window_w, shown)
            .iter()
            .map(|(_, w)| w)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_has_sessions_open_at_the_left() {
        let d = DockLayout::default();
        assert!(d.is_open(SidebarSection::Sessions));
        assert!(!d.is_open(SidebarSection::Files));
        assert_eq!(d.side_of(SidebarSection::Files), DockSide::Right);
        assert_eq!(d.panels.len(), 2);
    }

    #[test]
    fn an_open_changes_panel_opens_the_tools_panel() {
        let mut d = DockLayout {
            panels: vec![DockPanel {
                section: SidebarSection::Changes,
                open: true,
                ..DockPanel::default()
            }],
            merged: false,
        };
        d.normalize();
        assert_eq!(d.panels.len(), 2);
        assert!(d.get(SidebarSection::Changes).is_none());
        // Files was missing: added closed (nothing to open).
        assert!(!d.is_open(SidebarSection::Files));
    }

    #[test]
    fn panels_open_side_by_side_and_move_sides() {
        let mut d = DockLayout::default();
        d.set_open(SidebarSection::Files, true);
        d.move_to_other_side(SidebarSection::Files);
        let left = d.visible(DockSide::Left, 2000.0, |_| true);
        assert_eq!(
            left.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
            [SidebarSection::Sessions, SidebarSection::Files]
        );
        d.move_to_other_side(SidebarSection::Files);
        assert_eq!(d.side_of(SidebarSection::Files), DockSide::Right);
        assert_eq!(d.visible(DockSide::Left, 2000.0, |_| true).len(), 1);
        assert_eq!(
            d.side_width(DockSide::Right, 2000.0, |_| true),
            d.width(SidebarSection::Files)
        );
        // Hidden sections take no room.
        assert_eq!(
            d.side_width(DockSide::Right, 2000.0, |s| s != SidebarSection::Files),
            0.0
        );
    }

    #[test]
    fn merged_tools_take_the_place_of_the_sessions() {
        let (sessions, tools) = (SidebarSection::Sessions, SidebarSection::Files);
        let mut d = DockLayout::default();
        d.set_merged(true);
        assert!(d.is_open(sessions) && !d.is_open(tools));
        d.set_open(tools, true);
        assert!(!d.is_open(sessions) && d.is_open(tools));
        assert_eq!(d.side_of(tools), DockSide::Left);
        assert_eq!(d.width(sessions), d.width(tools));
        d.set_width(sessions, 350.0);
        assert_eq!(d.width(tools), 350.0);
        d.move_to_other_side(tools);
        assert_eq!(d.side_of(sessions), DockSide::Right);
        // Closing it closes the panel; a saved layout stays as it was.
        let saved = d.clone();
        d.normalize();
        assert_eq!(d, saved);
        d.set_open(tools, false);
        assert_eq!(d.visible(DockSide::Right, 2000.0, |_| true).len(), 0);
        // Apart again, each at its side.
        d.set_merged(false);
        assert!(d.is_open(sessions) && d.is_open(tools));
        assert_ne!(d.side_of(sessions), d.side_of(tools));
    }

    #[test]
    fn widths_shrink_to_fit_the_window() {
        let mut d = DockLayout::default();
        d.set_open(SidebarSection::Files, true);
        d.move_to_other_side(SidebarSection::Files);
        let total = d.side_width(DockSide::Left, 800.0, |_| true);
        assert!(total <= 800.0 - MIN_CONTENT_WIDTH, "{total}");
    }

    #[test]
    fn the_tools_panel_may_take_all_but_the_terminals_room() {
        let mut d = DockLayout::default();
        d.set_open(SidebarSection::Files, true);
        d.set_width(SidebarSection::Files, 5000.0);
        assert_eq!(d.width(SidebarSection::Files), 5000.0);
        let sessions = d.width(SidebarSection::Sessions);
        let max = d.max_drag_width(SidebarSection::Files, 3000.0, |_| true);
        assert_eq!(max, 3000.0 - MIN_CONTENT_WIDTH - sessions);
        // Without Sessions shown it gets that room too.
        let max = d.max_drag_width(SidebarSection::Files, 3000.0, |s| {
            s != SidebarSection::Sessions
        });
        assert_eq!(max, 3000.0 - MIN_CONTENT_WIDTH);
        // Shown, the panels never cover the terminals' room.
        let total = d.side_width(DockSide::Left, 3000.0, |_| true)
            + d.side_width(DockSide::Right, 3000.0, |_| true);
        assert!(total <= 3000.0 - MIN_CONTENT_WIDTH + 1.0, "{total}");
    }

    #[test]
    fn normalize_repairs_saved_layouts() {
        let mut d = DockLayout {
            panels: vec![
                DockPanel {
                    section: SidebarSection::Files,
                    width: 99_999.0,
                    ..DockPanel::default()
                },
                DockPanel {
                    section: SidebarSection::Files,
                    ..DockPanel::default()
                },
            ],
            merged: false,
        };
        d.normalize();
        assert_eq!(d.panels.len(), 2);
        assert_eq!(d.width(SidebarSection::Files), TOOLS_MAX_WIDTH);
    }
}
