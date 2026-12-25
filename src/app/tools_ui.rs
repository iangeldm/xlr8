//! The tools panel (v0.17.0): Source Control (Changes until v0.17.0), Files and the built-in browser as
//! tabs of one side panel (kept in the dock under `Files`). `Ctrl+Shift+X`,
//! `Ctrl+Shift+E` and `Ctrl+Shift+B` open it on their tab (or close it when
//! it already shows that tab); `Ctrl+Alt+B` shows or hides it.

use super::{App, Prompt};
use crate::ports::PortState;
use crate::ui::sidebar::{SidebarSection, ToolsTab};

impl App {
    /// Whether the tools panel is on screen.
    pub(super) fn tools_visible(&self) -> bool {
        // In a window of its own it shows too (v0.19.0).
        self.panel_visible(SidebarSection::Files) || self.tools_detached()
    }

    /// Opens or closes the tools panel on `tab`: closes it when it shows
    /// that tab already, else opens it there.
    pub(super) fn toggle_tools(&mut self, tab: ToolsTab) {
        if self.tools_visible() && self.tools_tab == tab && !self.tools_detached() {
            self.close_panel(SidebarSection::Files);
        } else {
            self.open_tools(tab);
        }
    }

    /// `toggle_panel` (`Ctrl+Alt+B`) and the menu of the app: the tools
    /// panel on its last tab, or closed.
    pub(super) fn toggle_tools_panel(&mut self) {
        if self.tools_visible() && !self.tools_detached() {
            self.close_panel(SidebarSection::Files);
        } else {
            // Closed, or in its own window (which comes to the front).
            self.open_tools(self.tools_tab);
        }
    }

    /// Shows the tools panel on `tab`. Files gets the keyboard.
    pub(super) fn open_tools(&mut self, tab: ToolsTab) {
        use super::detach_ui::DetachKind;
        // Of an extension that is off (a saved layout): Files.
        let tab = match tab.extension() {
            Some(id) if !self.extension_on(id) => ToolsTab::Files,
            _ => tab,
        };
        if matches!(tab, ToolsTab::Files | ToolsTab::Changes) {
            self.warm_highlight_worker();
        }
        // The panel in a window of its own (v0.19.0): the browser brings it
        // back to the main window; any other tab shows there.
        let detached = self.solo.is_none() && self.tools_detached();
        if detached && !matches!(tab, ToolsTab::Files | ToolsTab::Changes) {
            self.request_detach(DetachKind::Tools);
        }
        self.tools_tab = tab;
        // A panel never moved by hand opens at its configured side.
        if self.tools_side_from_config && !self.dock.is_open(SidebarSection::Files) {
            let side = super::tools_side(self.settings.config.layout.panels, tab);
            self.dock.set_side(SidebarSection::Files, side.into());
        }
        self.dock.set_open(SidebarSection::Files, true);
        if matches!(
            self.prompt,
            Prompt::FilesTree
                | Prompt::ScmList
                | Prompt::ScmMessage
                | Prompt::SidebarSearch
                | Prompt::FloatSearch
                | Prompt::ApiTree
        ) {
            self.prompt = Prompt::None;
        }
        if let Some(section) = tab.section() {
            self.sidebar.section = section;
            self.detect_editors(false);
            self.sync_files_root(false);
            self.request_changes();
            if section == SidebarSection::Files {
                self.prompt = Prompt::FilesTree;
                if self.sidebar.files.cursor.is_none() {
                    self.sidebar.files.move_cursor(1);
                }
            } else if section == SidebarSection::Changes {
                // Source Control gets the keyboard (SPEC 17).
                self.prompt = Prompt::ScmList;
            }
        }
        self.sync_tools_browser();
        self.sync_watch();
        self.sync_layout_anims();
        self.mark_session_dirty();
        self.schedule_redraw();
        if detached
            && matches!(tab, ToolsTab::Files | ToolsTab::Changes)
            && let Some(index) = self.detached_of(DetachKind::Tools)
        {
            // Its keyboard focus is in that window.
            if !matches!(self.prompt, Prompt::None) {
                self.prompt_ctx = Some(DetachKind::Tools);
            }
            self.detached[index].focus();
            self.detached[index].request_redraw();
        }
    }

    /// Keeps the browser shown exactly while the tools panel shows its
    /// Browser tab: the first time on the active terminal's local server,
    /// or with the address field ready.
    pub(super) fn sync_tools_browser(&mut self) {
        let want =
            self.tools_visible() && self.tools_tab == ToolsTab::Browser && self.browser_embedded();
        if want == self.browser.open {
            return;
        }
        if !want {
            self.browser.open = false;
            self.browser.field = None;
            if matches!(self.prompt, Prompt::BrowserUrl) {
                self.prompt = Prompt::None;
            }
            if let Some(web) = &mut self.web {
                web.set_visible(false);
                web.focus_parent();
            }
            self.schedule_redraw();
            return;
        }
        self.browser.open = true;
        if self.browser.page.url.is_empty() {
            let first = self
                .active_tab()
                .and_then(|t| {
                    t.ports
                        .urls
                        .iter()
                        .rev()
                        .find(|u| u.state == PortState::Listening)
                })
                .map(|u| u.url.clone());
            match first {
                Some(url) => self.navigate(url),
                None => self.browser_focus_url(),
            }
        }
        if let Some(id) = self.tabs.active_id() {
            self.recheck_ports(id);
        }
        self.schedule_redraw();
    }
}
