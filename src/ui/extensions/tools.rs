//! The tools that Language Servers and Linters & Formatters install (SPEC 26,
//! 42), in the detail of each one.

use std::collections::HashSet;

use super::super::design::*;
use super::super::icons::Icon;
use super::super::layout::{Rect, rgba};
use super::super::state::{HitRegion, UiState, WidgetId};
use super::super::widgets::{self, ButtonKind, Painter};
use super::Focus;
use crate::extensions::ExtensionId;
use crate::lsp::extensions::{EXTENSIONS, ExtensionSpec, ExtensionStatus};

/// Which tools are installed, and the ones being installed or removed.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// One per entry of [`EXTENSIONS`]; empty until the first check ends.
    pub statuses: Vec<ExtensionStatus>,
    pub running: HashSet<&'static str>,
}

impl Tools {
    /// The state of the tool at `index`; `None` before the first check.
    pub fn status(&self, index: usize) -> Option<ExtensionStatus> {
        let tool = EXTENSIONS.get(index)?;
        if self.running.contains(tool.id) {
            return Some(ExtensionStatus::Busy);
        }
        self.statuses.get(index).copied()
    }

    /// The button of the tool at `index`; `None` if it has none now.
    pub fn button(&self, index: usize) -> Option<(&'static str, ButtonKind)> {
        match self.status(index)? {
            ExtensionStatus::NotInstalled => Some(("Install", ButtonKind::Primary)),
            ExtensionStatus::NeedsRepair => Some(("Repair", ButtonKind::Primary)),
            ExtensionStatus::InstalledManaged => Some(("Uninstall", ButtonKind::Danger)),
            ExtensionStatus::InstalledExternal | ExtensionStatus::Busy => None,
        }
    }

    /// Whether a tool of `id` is being installed or removed.
    pub fn busy(&self, id: ExtensionId) -> bool {
        tools_of(id).any(|(_, tool)| self.running.contains(tool.id))
    }
}

/// The tools of `id`, with their index in [`EXTENSIONS`].
pub fn tools_of(id: ExtensionId) -> impl Iterator<Item = (usize, &'static ExtensionSpec)> {
    let tools = EXTENSIONS.iter().enumerate();
    tools.filter(move |(_, tool)| tool.kind.owner() == id)
}

/// Draws the tools of `id` at `x`, `y`; returns where the next thing goes.
/// `stops` gets the buttons, for the keyboard.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    id: ExtensionId,
    tools: &Tools,
    on: bool,
    focus: Option<Focus>,
    stops: &mut Vec<(Focus, Rect)>,
    x: f32,
    mut y: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    if tools_of(id).next().is_none() {
        return y;
    }
    let muted = rgba(p.tokens().text_muted, 1.0);
    let title = match id {
        ExtensionId::Linters => "Tools",
        _ => "Servers",
    };
    y = super::section(p, title, x, y, w, clip);
    let intro = "They do not come with xlr8. Install the ones you use into its data folder, or remove them at any time.";
    y = super::paragraph(p, intro, muted, x, y, w, clip) + p.s(SPACE[4]);
    let mut button = |p: &mut Painter, hits: &mut Vec<HitRegion>, x, y, label, icon, kind, at| {
        let id = match at {
            Focus::Tool(index) => WidgetId::ExtensionTool(index),
            _ => WidgetId::ExtensionToolsRefresh,
        };
        let rect = widgets::button(p, ui, hits, x, y, label, icon, kind, id, clip);
        if focus == Some(at) {
            let radius = p.s(radius_md());
            widgets::focus_ring(p, rect, radius, clip);
        }
        stops.push((at, rect));
        rect
    };
    if on {
        let icon = Some(Icon::Refresh);
        let kind = ButtonKind::Secondary;
        let rect = button(p, hits, x, y, "Refresh", icon, kind, Focus::Refresh);
        y = rect.bottom() + p.s(SPACE[4]);
    }
    let pad = p.s(SPACE[4]);
    for (index, tool) in tools_of(id) {
        let status = tools.status(index);
        let t = *p.tokens();
        let (label, color) = match status {
            None => ("Checking\u{2026}", muted),
            Some(ExtensionStatus::NotInstalled) => ("Not installed", muted),
            Some(ExtensionStatus::InstalledManaged) => ("Installed", rgba(t.success, 1.0)),
            Some(ExtensionStatus::InstalledExternal) => ("Installed (PATH)", rgba(t.success, 1.0)),
            Some(ExtensionStatus::NeedsRepair) => (
                "Needs repair: TypeScript without tsserver.js",
                rgba(t.warning, 1.0),
            ),
            Some(ExtensionStatus::Busy) => ("Working\u{2026}", rgba(t.accent, 1.0)),
        };
        // Room for the widest button, so every card has the same shape.
        let text_w = (w - pad * 3.0 - p.s(TOOL_BUTTON_W)).max(0.0);
        let mut lines = vec![(p.styled(tool.title, BODY_MEDIUM, Some(text_w)), p.fg(1.0))];
        for line in widgets::wrapped(p, tool.description, CAPTION, text_w) {
            lines.push((line, muted));
        }
        let state = format!("{}  \u{00b7}  {label}", tool.requirement);
        for line in widgets::wrapped(p, &state, CAPTION, text_w) {
            lines.push((line, color));
        }
        let text_h: f32 = lines.iter().map(|(line, _)| line.height).sum();
        let card = Rect::new(x, y, w, text_h + pad * 2.0);
        let (fill, border) = (rgba(t.surface, 0.7), rgba(t.border, 0.6));
        p.rect(card, fill, Some(border), p.s(radius_md()), clip);
        let mut line_y = y + pad;
        for (line, color) in &lines {
            p.emit(line, x + pad, line_y, *color, clip);
            line_y += line.height;
        }
        if on && let Some((label, kind)) = tools.button(index) {
            let bx = card.right() - pad - p.s(TOOL_BUTTON_W);
            let by = y + ((card.h - p.s(metric_control_h())) * 0.5).floor();
            let at = Focus::Tool(index as u8);
            button(p, hits, bx, by, label, None, kind, at);
        }
        y = card.bottom() + p.s(SPACE[3]);
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_installers_are_in_their_extensions() {
        let ids = |id| -> Vec<&str> { tools_of(id).map(|(_, tool)| tool.id).collect() };
        let servers = ids(ExtensionId::LanguageServers);
        assert_eq!(servers.len(), 6);
        assert!(!servers.contains(&"biome"));
        assert_eq!(ids(ExtensionId::Linters), ["biome"]);
        for &id in ExtensionId::ALL {
            let has = matches!(id, ExtensionId::LanguageServers | ExtensionId::Linters);
            assert_eq!(tools_of(id).next().is_some(), has);
        }
    }

    #[test]
    fn lsp_installers_offer_what_can_be_done() {
        let mut tools = Tools::default();
        assert_eq!(tools.status(0), None);
        assert_eq!(tools.button(0), None, "nothing is known yet");
        tools.statuses = vec![ExtensionStatus::NotInstalled; EXTENSIONS.len()];
        assert_eq!(tools.button(0).map(|b| b.0), Some("Install"));
        tools.statuses[0] = ExtensionStatus::InstalledExternal;
        assert_eq!(tools.button(0), None);
        tools.statuses[0] = ExtensionStatus::InstalledManaged;
        assert_eq!(tools.button(0).map(|b| b.0), Some("Uninstall"));
        // While it runs, its extension cannot turn off.
        tools.running.insert(EXTENSIONS[0].id);
        assert_eq!(tools.button(0), None);
        assert!(tools.busy(ExtensionId::LanguageServers));
        assert!(!tools.busy(ExtensionId::Linters));
    }
}
