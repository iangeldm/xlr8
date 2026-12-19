//! The Project tab as the app sees it (SPEC 32): when its state exists, and
//! what its rows do.

use super::*;
use crate::project::ProjectState;
use crate::ui::project::{PanelRow, ProjectHit, Section, SectionView};
use crate::ui::sidebar::ToolsTab;

impl App {
    /// Whether the tab is on screen (never in a window of its own).
    fn project_wanted(&self) -> bool {
        wanted(self.tools_visible(), self.tools_tab, self.tools_detached())
    }

    /// Creates the state when the tab shows, drops it when it goes, and
    /// loads again when the focused terminal is in another folder. Cheap:
    /// it runs before every wait of the event loop.
    pub(super) fn sync_project(&mut self) {
        if !self.project_wanted() {
            if self.project.take().is_some() {
                self.sidebar.project.sections = Vec::new();
                self.sidebar.project.first = 0;
            }
            return;
        }
        let Some(tab) = self.search_terminal() else {
            return;
        };
        let Some(cwd) = tab.cwd.as_ref() else {
            return;
        };
        let root = tab.project_root.as_ref().unwrap_or(cwd);
        if self
            .project
            .as_ref()
            .is_some_and(|s| s.cwd == *cwd && s.root == *root)
        {
            return;
        }
        let (root, cwd) = (root.clone(), cwd.clone());
        self.project_generation += 1;
        self.project = Some(Box::new(ProjectState {
            root,
            cwd,
            generation: self.project_generation,
        }));
        self.sidebar.project.first = 0;
        self.project_refresh_rows();
    }

    /// Rebuilds the rows from the state and redraws.
    pub(super) fn project_refresh_rows(&mut self) {
        if self.project.is_none() {
            return;
        }
        self.sidebar.project.sections = Section::ALL
            .into_iter()
            .map(|section| self.section_view(section))
            .collect();
        self.schedule_redraw();
    }

    fn section_view(&self, section: Section) -> SectionView {
        SectionView {
            section,
            badge: None,
            buttons: Vec::new(),
            rows: vec![PanelRow::note("Nothing here yet")],
        }
    }

    pub(super) fn project_click(&mut self, hit: ProjectHit) {
        if hit.row.is_none() && hit.action.is_none() {
            self.sidebar.project.toggle(hit.section);
            self.mark_session_dirty();
            self.schedule_redraw();
        }
    }

    /// The wheel over the list; `false` elsewhere.
    pub(super) fn project_wheel(&mut self, rows: i32, x: f32, y: f32) -> bool {
        if self.project.is_none() || !self.sidebar.project.list.contains(x, y) {
            return false;
        }
        if self.sidebar.project.scroll_by(rows) {
            self.schedule_redraw();
        }
        true
    }
}

/// Whether the Project tab's state must exist.
fn wanted(tools_visible: bool, tab: ToolsTab, detached: bool) -> bool {
    tools_visible && tab == ToolsTab::Project && !detached
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_exists_only_with_the_tab_on_screen() {
        assert!(wanted(true, ToolsTab::Project, false));
        assert!(!wanted(false, ToolsTab::Project, false), "panel closed");
        assert!(!wanted(true, ToolsTab::Files, false), "another tab");
        assert!(!wanted(true, ToolsTab::Project, true), "own window");
    }
}
