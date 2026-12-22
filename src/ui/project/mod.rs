//! The Project tab of the tools panel (SPEC 32): four folding sections drawn
//! as one scrolling list. The app builds the rows from the project's state;
//! nothing here reads it.

use winit::window::CursorIcon;

use super::design::{
    CAPTION, ICON_SM, LABEL, LABEL_STRONG, SPACE, metric_row_compact_h, radius_md,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::{self, Painter};
use crate::config::theme::{ResolvedUiTokens, Rgb};
use crate::project::commands::CommandScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Commands,
    Tasks,
    Ports,
    Environment,
    /// Shown first; last here so the saved folded mask keeps its bits.
    Alerts,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Alerts,
        Section::Commands,
        Section::Tasks,
        Section::Ports,
        Section::Environment,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Commands => "Commands",
            Section::Tasks => "Tasks",
            Section::Ports => "Ports",
            Section::Environment => "Environment",
            Section::Alerts => "Alerts",
        }
    }

    /// Its bit in the folded mask saved with the session.
    pub fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// What a button of a row or of a section's header does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelAction {
    /// The row itself: what one click on it does.
    Activate,
    /// A new command in the group's scope.
    Add,
    Edit,
    Duplicate,
    Delete,
    ToRepository,
    ToLocal,
    Stop,
    Restart,
    ShowTerminal,
    CloseTerminal,
    /// The row's menu.
    Menu,
    OpenBrowser,
    /// Every port of the machine.
    ShowAll,
    Refresh,
    Kill,
    ForceKill,
    Reveal,
    CopyValue,
    OpenFile,
    /// What fixes an alert.
    Fix,
}

/// A region of the panel: a section's header (`row: None`), a row, or a
/// button of either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectHit {
    pub section: Section,
    pub row: Option<usize>,
    pub action: Option<PanelAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Normal,
    Muted,
    Good,
    Bad,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowButton {
    pub action: PanelAction,
    pub icon: Icon,
    pub tip: &'static str,
}

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowKey {
    #[default]
    None,
    Scope(CommandScope),
    /// Index in the loaded commands.
    Command(usize),
    /// Index in the loaded tasks, through the folders.
    Task(usize),
    /// Index in the listed ports.
    Port(usize),
    /// Index in the `.env`'s keys.
    Env(usize),
    /// Index in the alerts.
    Alert(usize),
}

/// One line of a section.
#[derive(Debug, Clone, Default)]
pub struct PanelRow {
    pub key: RowKey,
    pub title: String,
    /// Muted, after the title.
    pub detail: String,
    /// Colors the detail.
    pub tone: Tone,
    /// Before the title, in its own color.
    pub icon: Option<(Icon, Tone)>,
    /// A title of a group of rows (a scope, a folder): not clickable.
    pub group: bool,
    pub buttons: Vec<RowButton>,
}

impl PanelRow {
    pub fn group(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            group: true,
            ..Self::default()
        }
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self {
            detail: text.into(),
            tone: Tone::Muted,
            group: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone)]
pub struct SectionView {
    pub section: Section,
    /// Shown in the header: how many, or how many are missing.
    pub badge: Option<String>,
    pub buttons: Vec<RowButton>,
    pub rows: Vec<PanelRow>,
}

/// View state of the tab. The folded sections outlive the project's state
/// and go into the session.
#[derive(Debug, Default)]
pub struct ProjectPanel {
    pub sections: Vec<SectionView>,
    /// [`Section::bit`] of each folded section.
    pub folded: u8,
    /// First line shown.
    pub first: usize,
    pub list: Rect,
    pub row_h: f32,
    /// The command row being dragged.
    pub drag: Option<ProjectHit>,
}

/// A line of the flattened list.
#[derive(Clone, Copy)]
enum Line {
    /// The air between two sections.
    Gap,
    Header(usize),
    Row(usize, usize),
}

impl ProjectPanel {
    pub fn is_open(&self, section: Section) -> bool {
        self.folded & section.bit() == 0
    }

    pub fn toggle(&mut self, section: Section) {
        self.folded ^= section.bit();
    }

    fn lines(&self) -> Vec<Line> {
        let mut out = Vec::new();
        for (s, view) in self.sections.iter().enumerate() {
            if s > 0 {
                out.push(Line::Gap);
            }
            out.push(Line::Header(s));
            if self.is_open(view.section) {
                out.extend((0..view.rows.len()).map(|r| Line::Row(s, r)));
            }
        }
        out
    }

    fn visible(&self) -> usize {
        (self.list.h / self.row_h.max(1.0)) as usize
    }

    pub fn scroll_by(&mut self, delta: i32) -> bool {
        let max = self.lines().len().saturating_sub(self.visible().max(1));
        let next = (self.first as i64 + i64::from(delta)).clamp(0, max as i64) as usize;
        let moved = next != self.first;
        self.first = next;
        moved
    }
}

pub fn draw(
    p: &mut Painter,
    panel: &mut ProjectPanel,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
) {
    let t = *p.tokens();
    let h = p.s(metric_row_compact_h());
    let pad = p.s(SPACE[3]);
    panel.list = area;
    panel.row_h = h;
    // Every project has its sections: none means there is no folder.
    if panel.sections.is_empty() {
        widgets::panel_empty(
            p,
            ui,
            hits,
            area,
            Icon::Folder,
            "No project folder",
            "Commands, tasks and ports show here once the terminal is in a folder.",
            &[],
        );
        return;
    }
    let lines = panel.lines();
    let visible = panel.visible().max(1);
    panel.first = panel.first.min(lines.len().saturating_sub(visible));
    let mut y = area.y;
    for line in lines.into_iter().skip(panel.first) {
        if y + h > area.bottom() + 1.0 {
            break;
        }
        let row = Rect::new(
            area.x + p.s(SPACE[2]),
            y,
            (area.w - p.s(SPACE[2]) * 2.0).max(0.0),
            h,
        );
        y += h;
        match line {
            Line::Gap => y -= (h * 0.5).floor(),
            Line::Header(s) => {
                let Some(view) = panel.sections.get(s) else {
                    continue;
                };
                let hit = ProjectHit {
                    section: view.section,
                    row: None,
                    action: None,
                };
                let id = WidgetId::Project(hit);
                widgets::list_row(p, ui, hits, row, false, Some(id), area);
                let on = hovered(ui, hit);
                let right = buttons(p, ui, hits, row, &view.buttons, hit, on, area);
                let icon = p.s(ICON_SM);
                let chevron = if panel.is_open(view.section) {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let muted = rgba(t.text_muted, 1.0);
                p.icon(
                    chevron,
                    Rect::new(row.x, row.y, icon, row.h),
                    icon,
                    muted,
                    area,
                );
                let mut x = row.x + icon + p.s(SPACE[2]);
                let title = p.styled(view.section.title(), LABEL_STRONG, None);
                p.emit_centered_y(&title, x, row.y, row.h, p.fg(0.9), row);
                x += title.width.ceil() + p.s(SPACE[3]);
                if let Some(badge) = &view.badge
                    && x < right
                {
                    let badge = p.styled(badge, CAPTION, Some(right - x));
                    p.emit_centered_y(&badge, x, row.y, row.h, muted, row);
                }
            }
            Line::Row(s, r) => {
                let Some(view) = panel.sections.get(s) else {
                    continue;
                };
                let Some(item) = view.rows.get(r) else {
                    continue;
                };
                let hit = ProjectHit {
                    section: view.section,
                    row: Some(r),
                    action: None,
                };
                let id = WidgetId::Project(hit);
                if !item.group {
                    widgets::list_row(p, ui, hits, row, false, Some(id), area);
                }
                let on = hovered(ui, hit);
                let right = buttons(p, ui, hits, row, &item.buttons, hit, on, area);
                // Under the section's title.
                let mut x = row.x + p.s(ICON_SM + SPACE[2]);
                if let Some((icon, tone)) = item.icon {
                    let px = p.s(ICON_SM);
                    let slot = Rect::new(x, row.y, px, row.h);
                    p.icon(icon, slot, px, rgba(tone_color(&t, tone), 1.0), area);
                    x = slot.right() + p.s(SPACE[3]);
                }
                if !item.title.is_empty() && right - x > 4.0 {
                    let style = if item.group { CAPTION } else { LABEL };
                    let title = p.styled(&item.title, style, Some(right - x));
                    let fg = if item.group {
                        rgba(t.text_muted, 1.0)
                    } else {
                        p.fg(1.0)
                    };
                    let clip = Rect::new(x, row.y, (right - x).max(0.0), row.h);
                    p.emit_centered_y(&title, x, row.y, row.h, fg, clip);
                    x += title.width.ceil() + pad;
                }
                if !item.detail.is_empty() && right - x > p.s(SPACE[6]) {
                    let detail = p.styled(&item.detail, CAPTION, Some(right - x));
                    let color = tone_color(&t, item.tone);
                    let clip = Rect::new(x, row.y, right - x, row.h);
                    p.emit_centered_y(&detail, x, row.y, row.h, rgba(color, 1.0), clip);
                }
            }
        }
    }
}

fn tone_color(t: &ResolvedUiTokens, tone: Tone) -> Rgb {
    match tone {
        Tone::Normal | Tone::Muted => t.text_muted,
        Tone::Good => t.success,
        Tone::Bad => t.error,
        Tone::Warn => t.warning,
    }
}

/// Whether the pointer is on the row or on one of its buttons.
fn hovered(ui: &UiState, row: ProjectHit) -> bool {
    matches!(
        ui.hovered,
        Some(WidgetId::Project(h)) if h.section == row.section && h.row == row.row
    )
}

/// The row's buttons while it is hovered (`+` and the stop of a running task
/// always show), right-aligned; returns where the text must end.
#[allow(clippy::too_many_arguments)]
fn buttons(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    row: Rect,
    buttons: &[RowButton],
    of: ProjectHit,
    hovered: bool,
    clip: Rect,
) -> f32 {
    let size = row.h.min(p.s(ICON_SM + SPACE[2] * 2.0));
    let icon = p.s(ICON_SM);
    let mut x = row.right() - p.s(SPACE[1]);
    let always = [PanelAction::Stop, PanelAction::Add];
    let shown = |b: &&RowButton| hovered || always.contains(&b.action);
    for button in buttons.iter().rev().filter(shown) {
        x -= size;
        let rect = Rect::new(x, row.y + ((row.h - size) * 0.5).floor(), size, size);
        let id = WidgetId::Project(ProjectHit {
            action: Some(button.action),
            ..of
        });
        let mut color = rgba(p.tokens().text_muted, 1.0);
        if ui.hovered == Some(id) {
            let danger = matches!(
                button.action,
                PanelAction::Delete
                    | PanelAction::Kill
                    | PanelAction::ForceKill
                    | PanelAction::CloseTerminal
            );
            if danger {
                color = widgets::danger_hover(p, rect, clip);
            } else {
                let tint = p.hover_fill(1.0);
                let radius = p.s(radius_md());
                p.rect(rect, tint, None, radius, clip);
            }
        }
        p.icon(button.icon, rect, icon, color, clip);
        hits.push(HitRegion {
            id,
            rect: rect.intersect(clip),
            cursor: CursorIcon::Pointer,
            tooltip: Some(button.tip.to_owned()),
            enabled: true,
        });
    }
    x - p.s(SPACE[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_hides_rows_and_scrolling_stops_at_the_end() {
        let mut panel = ProjectPanel {
            sections: Section::ALL
                .into_iter()
                .map(|section| SectionView {
                    section,
                    badge: None,
                    buttons: Vec::new(),
                    rows: vec![PanelRow::note("-"); 3],
                })
                .collect(),
            row_h: 10.0,
            list: Rect::new(0.0, 0.0, 100.0, 50.0),
            ..ProjectPanel::default()
        };
        assert_eq!(panel.lines().len(), 24, "a gap between sections");
        panel.toggle(Section::Ports);
        assert!(!panel.is_open(Section::Ports) && panel.is_open(Section::Tasks));
        assert_eq!(panel.lines().len(), 21);
        assert!(panel.scroll_by(100));
        assert_eq!(panel.first, 16);
        assert!(!panel.scroll_by(1));
    }
}
