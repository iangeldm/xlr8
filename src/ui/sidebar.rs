//! Resizable and collapsible left sidebar with extensible sections
//! (`Sessions` in SPEC 07; `Files` and `Changes` in SPEC 13).

use std::time::Instant;

use winit::window::CursorIcon;

use crate::bindings::Action;
use crate::config::SIDEBAR_WIDTH_RANGE;
use crate::config::theme::Theme;
use crate::event::TabId;
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::renderer::Renderer;
use crate::tabs::TabActivity;

use super::anim::{AnimKey, BASE};
use super::brands::Brand;
use super::design::{
    ACTIVITY_DOT, CAPTION, ICON_MD, ICON_SM, INDICATOR, LABEL, SIDEBAR_ITEM_H, SPACE, StateAlpha,
    metric_control_h, radius_md, radius_sm,
};
use super::files::panel::{self, FilesPanel};
use super::icons::Icon;
use super::layout::{Align, Padding, Rect, Row, rgba};
use super::primitives::UiDrawList;
use super::scm::view::render_scm;
use super::scm::{ScmPanel, ScmView};
use super::state::{HitRegion, UiState, WidgetId};
use super::text::TextCache;
use super::text::UiFont;
use super::topbar::activity_color;
use super::widgets::{self, EditView, Painter};
#[allow(unused_imports)]
use crate::ui::design::*;

/// Maximum fraction of the window width the sidebar may occupy.
const MAX_WIDTH_FRACTION: f32 = 0.45;

/// Gap between session rows, in logical pixels.
const ITEM_GAP: f32 = SPACE[1];

/// Clamps a logical sidebar width to `160..=480` and at most 45 % of the
/// window's logical width.
pub fn clamp_width_logical(width_logical: f32, viewport_w_px: f32, scale: f32) -> f32 {
    let (min_w, max_w) = SIDEBAR_WIDTH_RANGE;
    let max_by_window = if scale > 0.0 && viewport_w_px > 0.0 {
        (viewport_w_px / scale) * MAX_WIDTH_FRACTION
    } else {
        max_w
    };
    let upper = max_w.min(max_by_window).max(min_w.min(max_by_window));
    let lower = min_w.min(upper);
    width_logical.clamp(lower, upper)
}

/// Section shown in the sidebar (SPEC 13). Saved in `session.json`
/// (SPEC 14) as `"sessions"`, `"files"` or `"changes"`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSection {
    #[default]
    Sessions,
    Files,
    Changes,
}

impl SidebarSection {
    pub fn title(self) -> &'static str {
        match self {
            SidebarSection::Sessions => "Sessions",
            SidebarSection::Files => "Files",
            SidebarSection::Changes => "Source Control",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            SidebarSection::Sessions => Icon::SquareTerminal,
            SidebarSection::Files => Icon::Files,
            SidebarSection::Changes => Icon::GitCompare,
        }
    }
}

/// A tab of the tools panel (v0.17.0): Changes, Files and the browser in
/// one panel, like the views of a code editor's side bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolsTab {
    Changes,
    #[default]
    Files,
    Browser,
    /// The API client (SPEC 28).
    Api,
    /// Saved commands, tasks, ports and environment (SPEC 32).
    Project,
    /// SQL connections and their schemas (SPEC 37).
    #[cfg(feature = "sql")]
    Sql,
}

impl ToolsTab {
    pub const ALL: [ToolsTab; TOOLS_TABS] = [
        ToolsTab::Files,
        ToolsTab::Changes,
        ToolsTab::Project,
        ToolsTab::Api,
        #[cfg(feature = "sql")]
        ToolsTab::Sql,
        ToolsTab::Browser,
    ];

    /// The extension it belongs to (SPEC 42); `None`: the core.
    pub fn extension(self) -> Option<ExtensionId> {
        match self {
            ToolsTab::Files | ToolsTab::Changes | ToolsTab::Project => None,
            ToolsTab::Browser => Some(ExtensionId::Browser),
            ToolsTab::Api => Some(ExtensionId::Api),
            #[cfg(feature = "sql")]
            ToolsTab::Sql => Some(ExtensionId::Sql),
        }
    }

    /// The tabs to show with the extensions of `on`, in their order.
    pub fn shown(on: ExtensionSet) -> impl Iterator<Item = ToolsTab> {
        Self::ALL
            .into_iter()
            .filter(move |tab| tab.extension().is_none_or(|id| on.contains(id)))
    }

    /// What its shortcut does.
    pub fn action(self) -> Action {
        match self {
            ToolsTab::Files => Action::ToggleFiles,
            ToolsTab::Changes => Action::OpenChanges,
            ToolsTab::Project => Action::ToggleProjectPanel,
            ToolsTab::Api => Action::ToggleApiPanel,
            #[cfg(feature = "sql")]
            ToolsTab::Sql => Action::ToggleSqlPanel,
            ToolsTab::Browser => Action::OpenBrowser,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            ToolsTab::Changes => "Source Control",
            ToolsTab::Files => "Files",
            ToolsTab::Browser => "Browser",
            ToolsTab::Api => "API",
            #[cfg(feature = "sql")]
            ToolsTab::Sql => "SQL",
            ToolsTab::Project => "Project",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            ToolsTab::Changes => Icon::GitCompare,
            ToolsTab::Files => Icon::Files,
            ToolsTab::Browser => Icon::Globe,
            ToolsTab::Api => Icon::Send,
            #[cfg(feature = "sql")]
            ToolsTab::Sql => Icon::Database,
            ToolsTab::Project => Icon::FolderCog,
        }
    }

    /// The section the tab shows (`None`: the browser or the API client).
    pub fn section(self) -> Option<SidebarSection> {
        match self {
            ToolsTab::Changes => Some(SidebarSection::Changes),
            ToolsTab::Files => Some(SidebarSection::Files),
            ToolsTab::Browser | ToolsTab::Api | ToolsTab::Project => None,
            #[cfg(feature = "sql")]
            ToolsTab::Sql => None,
        }
    }
}

/// Tabs of the tools panel.
pub const TOOLS_TABS: usize = 5 + cfg!(feature = "sql") as usize;

/// Persistent UI state of the sidebar (filter, vertical scroll, hit rects).
#[derive(Debug, Default)]
pub struct SidebarState {
    /// Active section.
    pub section: SidebarSection,
    /// The Files section (SPEC 13).
    pub files: FilesPanel,
    /// The Source Control panel (SPEC 17; Changes until v0.17.0).
    pub scm: ScmPanel,
    /// The API tab (SPEC 28).
    /// The Project tab (SPEC 32).
    pub project: super::project::ProjectPanel,
    pub api: super::api::tree::ApiPanel,
    /// The SQL tab (SPEC 37).
    #[cfg(feature = "sql")]
    pub sql: super::sql::panel::SqlPanel,
    /// Text of the search field while Changes is the active section.
    pub changes_filter: String,
    /// Text of the search field in Sessions: sessions whose title, cwd or
    /// branch contain it (case ignored) are listed.
    pub filter: String,
    pub scroll_y: f32,
    pub max_scroll: f32,
    pub panel_rect: Rect,
    /// Where the browser goes in the tools panel (its Browser tab), drawn
    /// last frame; empty otherwise.
    pub tools_body: Rect,
    pub list_rect: Rect,
    /// Slots of the session rows (drop targets), not where they slide.
    pub item_rects: Vec<(TabId, Rect)>,
    /// Sessions drawn last frame: a new one appears at its slot at once.
    pub seen: Vec<TabId>,
    /// Sessions whose windows are folded.
    pub folded_windows: std::collections::HashSet<TabId>,
    /// The panels' headers drawn last frame, for their menu.
    pub headers: Vec<(SidebarSection, Rect)>,
    /// A session, or one of its windows, to scroll into view.
    pub reveal: Option<TabId>,
}

impl SidebarState {
    /// Forgets last frame's rectangles; the panels drawn this frame set
    /// them again.
    /// Per-frame rectangles of the Sessions panel, cleared before a frame.
    pub fn begin_sessions_frame(&mut self) {
        self.headers.clear();
        self.item_rects.clear();
        self.panel_rect = Rect::default();
        self.list_rect = Rect::default();
    }

    /// Per-frame rectangles of the tools panel, cleared by the window that
    /// draws it (its own one while detached, v0.19.0).
    pub fn begin_tools_frame(&mut self) {
        self.files.list_rect = Rect::default();
        if let Some(search) = &mut self.files.search {
            search.list_rect = Rect::default();
        }
        self.scm.list_rect = Rect::default();
    }

    /// The side panel whose header is at `pos`.
    pub fn header_at(&self, pos: [f32; 2]) -> Option<SidebarSection> {
        self.headers
            .iter()
            .find(|(_, rect)| rect.contains(pos[0], pos[1]))
            .map(|(section, _)| *section)
    }

    /// The search text of the active section (each section keeps its own).
    pub fn active_filter_mut(&mut self) -> &mut String {
        self.filter_mut_for(self.section)
    }

    pub fn active_filter(&self) -> &str {
        self.filter_for(self.section)
    }

    /// The search text of `section`.
    pub fn filter_mut_for(&mut self, section: SidebarSection) -> &mut String {
        match section {
            SidebarSection::Files => &mut self.files.filter,
            SidebarSection::Changes => &mut self.changes_filter,
            SidebarSection::Sessions => &mut self.filter,
        }
    }

    pub fn filter_for(&self, section: SidebarSection) -> &str {
        match section {
            SidebarSection::Files => &self.files.filter,
            SidebarSection::Changes => &self.changes_filter,
            SidebarSection::Sessions => &self.filter,
        }
    }

    /// Whether a session matches the search field.
    pub fn matches(&self, title: &str, cwd: Option<&str>, branch: Option<&str>) -> bool {
        let needle = self.filter.trim().to_lowercase();
        needle.is_empty()
            || [Some(title), cwd, branch]
                .into_iter()
                .flatten()
                .any(|h| h.to_lowercase().contains(&needle))
    }

    pub fn scroll_by(&mut self, delta_px: f32) -> bool {
        let next = (self.scroll_y + delta_px).clamp(0.0, self.max_scroll);
        if (next - self.scroll_y).abs() < 0.5 {
            return false;
        }
        self.scroll_y = next;
        true
    }

    /// Scrolls `id` into view in the next frame.
    pub fn ensure_visible(&mut self, id: TabId) {
        self.reveal = Some(id);
    }

    /// Scrolls so `top..bottom` (list coordinates) shows.
    fn scroll_to(&mut self, top: f32, bottom: f32) {
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + self.list_rect.h {
            self.scroll_y = bottom - self.list_rect.h;
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);
    }

    /// The session whose slot's center is nearest to `center_y`: where a
    /// dragged row whose center is there drops.
    pub fn nearest_session(&self, center_y: f32) -> Option<TabId> {
        let centers = self.item_rects.iter().map(|(_, r)| r.y + r.h * 0.5);
        let i = nearest(centers, center_y)?;
        self.item_rects.get(i).map(|(id, _)| *id)
    }
}

/// View model for one session row in the sidebar.
pub struct SidebarTabItem<'a> {
    pub id: TabId,
    pub title: &'a str,
    pub cwd: Option<&'a str>,
    pub git_branch: Option<&'a str>,
    pub git_dirty: bool,
    pub icon: Icon,
    /// Logo of what runs in the session (SPEC 12); `None`: `icon`.
    pub brand: Option<Brand>,
    pub activity: TabActivity,
    /// A notification is waiting (SPEC 14): an `accent` dot.
    pub attention: bool,
    pub active: bool,
    pub renaming: Option<&'a str>,
    /// The first row of a group: its header is drawn above (v0.17.0).
    pub group_head: Option<GroupHead<'a>>,
}

/// What a window that is not a terminal shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    File,
    Diff,
    Api,
    /// A query window (SPEC 37).
    #[cfg(feature = "sql")]
    Sql,
    Output,
}

/// A file, diff or endpoint open from a session: a line under its terminal
/// (v1.10.0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRow {
    pub tab: TabId,
    /// The file, in a window with several.
    pub index: u16,
    pub group: u64,
    /// The terminal it goes under; `None` in a group without any.
    pub owner: Option<TabId>,
    pub title: String,
    pub kind: WindowKind,
    pub active: bool,
    pub dirty: bool,
}

/// The header of a group of windows in the Sessions list.
#[derive(Debug, Clone, Copy)]
pub struct GroupHead<'a> {
    pub id: u64,
    pub name: &'a str,
    pub count: usize,
    /// The mosaic shows this group.
    pub active: bool,
}

/// Height of a group's header, logical pixels.
const GROUP_HEAD_H: f32 = 26.0;
/// Height of a window's line under its session, logical pixels.
const WINDOW_ROW_H: f32 = 24.0;

/// Parameters for rendering one side panel (v0.16.0).
pub struct SidebarParams<'a> {
    /// The API tree has the keyboard (SPEC 28).
    pub api_focused: bool,
    /// The SQL tree has the keyboard (SPEC 37).
    #[cfg(feature = "sql")]
    pub sql_focused: bool,
    pub tabs: &'a [SidebarTabItem<'a>],
    /// The files, diffs and endpoints open from the sessions.
    pub windows: &'a [WindowRow],
    /// The headers of the groups that only have windows of those.
    pub window_groups: &'a [GroupHead<'a>],
    /// The panel's section.
    pub section: SidebarSection,
    /// Where the panel is drawn, physical pixels.
    pub rect: Rect,
    /// The side it docks to: its inner edge (border, resize handle) faces
    /// the terminal.
    pub side: super::dock::DockSide,
    /// Clip of the side (the panels' animated width).
    pub clip: Rect,
    pub dragging_tab: Option<TabId>,
    /// Where the dragged row's top follows the pointer (physical y).
    pub drag_y: Option<f32>,
    /// The search field has the keyboard.
    pub search_focused: bool,
    /// Sections offered by the floating explorer's switcher.
    pub sections: &'a [SidebarSection],
    /// What the Source Control panel shows.
    pub changes: ScmView<'a>,
    /// The Source Control list has the keyboard.
    pub scm_focused: bool,
    /// The project search has the keyboard (SPEC 35).
    pub project_search_focused: bool,
    /// The commit message box has the keyboard.
    pub scm_message_focused: bool,
    /// Branch, upstream and the rest of the panel's repo (SPEC 17).
    pub scm_info: Option<&'a crate::git::RepoInfo>,
    /// What the message box's AI button can do.
    pub scm_ai: &'a super::scm::view::AiButton,
    /// Buttons of the Source Control panel whose operation is running.
    pub scm_busy: &'a [super::scm::ScmTarget],
    pub scm_busy_label: Option<&'a str>,
    /// Changed files: the badge of the Changes switcher icon.
    pub changes_count: usize,
    /// The tools show inside the Sessions panel: its header has every tab.
    pub merged: bool,
    /// `Some`: the tools panel, on this tab (its header shows the tabs).
    pub tools: Option<ToolsTab>,
    /// The tools panel is in a window of its own (v0.19.0), whose title bar
    /// brings it back: no move or detach button.
    pub detached: bool,
    /// The tools tabs to show, with their shortcut labels for the tooltips.
    pub tools_tips: &'a [(ToolsTab, String)],
    /// Tooltip of the Files button that opens the project search.
    pub search_tip: &'a str,
    /// Listening local servers: the badge of the Browser tab.
    pub servers_count: usize,
    /// Alerts of the project: the red number on the Project tab.
    pub alerts_count: usize,
    /// Tooltip of the Sessions tab of merged panels (with its shortcut).
    pub sessions_tip: &'a str,
    /// Tooltip of the «New group» button (with its shortcut).
    pub new_group_tip: &'a str,
    pub now: Instant,
}

/// Renders one side panel (Sessions, Files or Changes) into `out`: a
/// header with its icon, title and buttons (`+` on Sessions, move to the
/// other side, float for Files and Changes, close), the search field and
/// the section. Updates `state` and appends hit regions to `hits`.
#[allow(clippy::too_many_arguments)]
pub fn render_panel(
    params: &SidebarParams<'_>,
    state: &mut SidebarState,
    ui_state: &mut UiState,
    theme: &Theme,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    use super::dock::DockSide;
    let section = params
        .tools
        .and_then(ToolsTab::section)
        .unwrap_or(params.section);
    let dock_section = params.section;
    let panel = params.rect;
    let clip = panel.intersect(params.clip);
    if clip.is_empty() {
        return;
    }
    if section == SidebarSection::Sessions {
        state.panel_rect = panel;
    }
    if params.tools.is_some() {
        state.tools_body = Rect::default();
    }
    let mut painter = Painter::new(renderer, text_cache, out, theme, scale);
    let p = &mut painter;
    let t = *p.tokens();
    let now = params.now;
    let border_w = p.hairline();

    // Pure chrome surface; the resize handle draws itself over the panels.
    p.base(panel, rgba(t.chrome, 1.0), clip);
    let resize_id = WidgetId::PanelResize(dock_section);
    let handle_w = p.s(SPACE[3]).max(4.0);
    let handle_rect = match params.side {
        DockSide::Left => Rect::new(panel.right() - handle_w * 0.5, panel.y, handle_w, panel.h),
        DockSide::Right => Rect::new(panel.x - handle_w * 0.5, panel.y, handle_w, panel.h),
    };
    let content = match params.side {
        DockSide::Left => Rect::new(panel.x, panel.y, (panel.w - border_w).max(0.0), panel.h),
        DockSide::Right => Rect::new(
            panel.x + border_w,
            panel.y,
            (panel.w - border_w).max(0.0),
            panel.h,
        ),
    };
    let pad_x = p.s(SPACE[3]);

    // Header: icon and title, the buttons at the right.
    let header = Rect::new(
        content.x + pad_x,
        content.y + p.s(SPACE[2]),
        (content.w - pad_x * 2.0).max(0.0),
        p.s(metric_control_h()),
    );
    let mut hrow = Row::new(header, p.s(SPACE[1]), Align::Center);
    let btn = p.s(metric_control_h()).min(header.h);
    let icon_px = p.s(ICON_SM);
    state.headers.push((
        dock_section,
        Rect::new(content.x, content.y, content.w, header.bottom() - content.y).intersect(clip),
    ));
    if params.detached || params.tools.is_some() {
        // The tools panel: its tabs take the room.
    } else if section != SidebarSection::Sessions {
        let detach = hrow.next_right(btn, btn);
        widgets::bar_button(
            p,
            ui_state,
            hits,
            detach,
            Icon::PictureInPicture,
            icon_px,
            WidgetId::SidebarDetach,
            false,
            Some("Float Files and Source Control".to_owned()),
            clip,
        );
    } else {
        // `+` opens the menu of every terminal profile.
        let plus = hrow.next_right(btn, btn);
        let plus_px = icon_px;
        widgets::bar_button(
            p,
            ui_state,
            hits,
            plus,
            Icon::Plus,
            plus_px,
            WidgetId::NewTab,
            false,
            Some("New terminal in this group".to_owned()),
            clip,
        );
        let group = hrow.next_right(btn, btn);
        widgets::bar_button(
            p,
            ui_state,
            hits,
            group,
            Icon::LayersPlus,
            icon_px,
            WidgetId::NewGroup,
            false,
            Some(params.new_group_tip.to_owned()),
            clip,
        );
    }
    let title_area = hrow.remaining_rect();
    if params.merged && params.tools.is_none() {
        render_tools_tabs(p, params, ui_state, hits, title_area, None, clip);
    }
    if let Some(active) = params.tools {
        render_tools_tabs(p, params, ui_state, hits, title_area, Some(active), clip);
        if active == ToolsTab::Api {
            let top = header.bottom() + p.s(SPACE[3]);
            let area = Rect::new(
                content.x,
                top,
                content.w,
                (content.bottom() - top - p.s(SPACE[2])).max(0.0),
            );
            super::api::tree::draw(
                p,
                &mut state.api,
                ui_state,
                hits,
                area.intersect(clip),
                params.api_focused,
            );
            hits.push(HitRegion {
                id: resize_id,
                rect: handle_rect.intersect(params.clip),
                cursor: CursorIcon::ColResize,
                tooltip: None,
                enabled: true,
            });
            return;
        }
        #[cfg(feature = "sql")]
        if active == ToolsTab::Sql {
            let top = header.bottom() + p.s(SPACE[3]);
            let area = Rect::new(
                content.x,
                top,
                content.w,
                (content.bottom() - top - p.s(SPACE[2])).max(0.0),
            );
            super::sql::panel::draw(
                p,
                &mut state.sql,
                ui_state,
                hits,
                area.intersect(clip),
                params.sql_focused,
            );
            hits.push(HitRegion {
                id: resize_id,
                rect: handle_rect.intersect(params.clip),
                cursor: CursorIcon::ColResize,
                tooltip: None,
                enabled: true,
            });
            return;
        }
        if active == ToolsTab::Project {
            let top = header.bottom() + p.s(SPACE[2]);
            let area = Rect::new(
                content.x,
                top,
                content.w,
                (content.bottom() - top - p.s(SPACE[2])).max(0.0),
            );
            super::project::draw(p, &mut state.project, ui_state, hits, area.intersect(clip));
            hits.push(HitRegion {
                id: resize_id,
                rect: handle_rect.intersect(params.clip),
                cursor: CursorIcon::ColResize,
                tooltip: None,
                enabled: true,
            });
            return;
        }
        if active == ToolsTab::Browser {
            // The browser fills the panel under its header.
            let top = header.bottom() + p.s(SPACE[2]);
            // The body stops short of the resize handle: the native web view
            // and the browser's hit regions would cover it.
            let grip = (handle_w * 0.5).ceil();
            let x = match params.side {
                DockSide::Left => content.x,
                DockSide::Right => content.x + grip,
            };
            state.tools_body = Rect::new(
                x,
                top,
                (content.w - grip).max(0.0),
                (content.bottom() - top).max(0.0),
            );
            hits.push(HitRegion {
                id: resize_id,
                rect: handle_rect.intersect(params.clip),
                cursor: CursorIcon::ColResize,
                tooltip: None,
                enabled: true,
            });
            return;
        }
    } else if !params.merged {
        let title_icon = Rect::new(title_area.x, title_area.y, icon_px, title_area.h);
        p.icon(
            section.icon(),
            title_icon,
            icon_px,
            rgba(t.text_muted, 1.0),
            clip,
        );
        let title_x = title_icon.right() + p.s(SPACE[2]);
        let title = p.styled(
            &section.title().to_uppercase(),
            LABEL_STRONG,
            Some((title_area.right() - title_x).max(8.0)),
        );
        let fg = rgba(t.text_muted, 1.0);
        p.emit_centered_y(&title, title_x, title_area.y, title_area.h, fg, clip);
        if section == SidebarSection::Changes && params.changes_count > 0 {
            let text = if params.changes_count > 99 {
                "99+".to_owned()
            } else {
                params.changes_count.to_string()
            };
            let shaped = p.styled(&text, CAPTION, None);
            let h = p.s(CAPTION.line());
            let w = (shaped.width + p.s(SPACE[3])).max(h);
            let x = title_x + title.width + p.s(SPACE[2]);
            if x + w < title_area.right() {
                let pill = Rect::new(x, title_area.y + ((title_area.h - h) * 0.5).floor(), w, h);
                p.rect(pill, rgba(t.accent_soft, 1.0), None, h * 0.5, clip);
                let c = p.fg(0.9);
                p.emit_centered_y(
                    &shaped,
                    pill.x + ((pill.w - shaped.width) * 0.5).floor(),
                    pill.y,
                    pill.h,
                    c,
                    clip,
                );
            }
        }
    }

    // Files shows its tree or the project search (SPEC 35).
    let under_header = header.bottom() + p.s(SPACE[2]);
    let searching = section == SidebarSection::Files && state.files.searching;
    if searching {
        let area = Rect::new(
            content.x,
            under_header,
            content.w,
            content.bottom() - under_header,
        );
        project_search(p, params, state, ui_state, area, clip, now, hits);
    }
    let search_shown = !searching;

    // The search field.
    let search_rect = Rect::new(header.x, under_header, header.w, p.s(metric_control_h()));
    let filter = state.filter_for(section).to_owned();
    if search_shown && search_rect.w > p.s(SPACE[7]) {
        let edit = params.search_focused.then_some(EditView {
            text: &filter,
            cursor: filter.len(),
            all_selected: false,
        });
        let icon_w = icon_px + p.s(SPACE[2]);
        widgets::field_box(p, search_rect, params.search_focused, false, clip);
        let icon_slot = Rect::new(
            search_rect.x + p.s(SPACE[3]),
            search_rect.y,
            icon_px,
            search_rect.h,
        );
        let muted = rgba(t.text_muted, 1.0);
        p.icon(Icon::Search, icon_slot, icon_px, muted, clip);
        let text_rect = Rect::new(
            search_rect.x + icon_w + p.s(SPACE[2]),
            search_rect.y,
            (search_rect.w - icon_w - p.s(SPACE[2])).max(0.0),
            search_rect.h,
        );
        let placeholder = match section {
            SidebarSection::Sessions => "Search sessions",
            SidebarSection::Files => "Filter files",
            SidebarSection::Changes => "Filter source control",
        };
        widgets::field_text(
            p,
            text_rect,
            &filter,
            edit,
            placeholder,
            UiFont::Sans,
            search_rect.intersect(clip),
        );
        hits.push(HitRegion {
            id: WidgetId::PanelSearch(section),
            rect: search_rect.intersect(clip),
            cursor: CursorIcon::Text,
            tooltip: None,
            enabled: true,
        });
    }

    let list_top = search_rect.bottom() + p.s(SPACE[3]);
    let area = Rect::new(
        content.x,
        list_top,
        content.w,
        (content.bottom() - list_top - p.s(SPACE[2])).max(0.0),
    );
    match section {
        SidebarSection::Sessions => {
            render_sessions(p, params, state, ui_state, area, clip, hits);
        }
        SidebarSection::Changes => {
            render_scm(
                p,
                &mut state.scm,
                params.changes,
                &state.changes_filter,
                ui_state,
                area.intersect(clip),
                params.scm_focused,
                params.scm_message_focused,
                params.scm_info,
                params.scm_ai,
                params.scm_busy,
                params.scm_busy_label,
                now,
                hits,
            );
        }
        SidebarSection::Files if search_shown => {
            panel::render_files(
                p,
                &mut state.files,
                ui_state,
                area.intersect(clip),
                params.search_tip,
                now,
                hits,
            );
        }
        SidebarSection::Files => {}
    }

    // Resize handle last, so it wins along the inner edge.
    hits.push(HitRegion {
        id: resize_id,
        rect: handle_rect.intersect(params.clip),
        cursor: CursorIcon::ColResize,
        tooltip: None,
        enabled: true,
    });
}

/// The tabs of the tools panel's header, icons only, the active one on
/// `accent_soft`; Changes and Browser with a dot while they have something,
/// Project with the number of alerts. With the panels merged, Sessions comes
/// first (`active: None` while it shows).
fn render_tools_tabs(
    p: &mut Painter,
    params: &SidebarParams<'_>,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    area: Rect,
    active: Option<ToolsTab>,
    clip: Rect,
) {
    let t = *p.tokens();
    let icon_px = p.s(ICON_SM);
    let pad = p.s(SPACE[2]);
    let gap = p.s(SPACE[1]);
    let h = area.h;
    let mut x = area.x;
    if params.merged {
        let rect = Rect::new(x, area.y, h, h);
        x += h + gap;
        let selected = active.is_none();
        widgets::bar_button(
            p,
            ui_state,
            hits,
            rect,
            SidebarSection::Sessions.icon(),
            icon_px,
            WidgetId::SessionsTab,
            selected,
            Some(params.sessions_tip.to_owned()),
            clip,
        );
        if selected {
            tab_line(p, rect, pad, clip);
        }
    }
    for (tab, keys) in params.tools_tips {
        let tab = *tab;
        let rect = Rect::new(x, area.y, h, h);
        x += h + gap;
        if rect.x >= area.right() {
            break;
        }
        let id = WidgetId::ToolsTab(tab);
        let selected = active == Some(tab);
        let hover = ui_state.hovered == Some(id);
        let radius = p.s(radius_md());
        if selected {
            p.rect(rect, rgba(t.accent_soft, 1.0), None, radius, clip);
            tab_line(p, rect, pad, clip);
        } else if hover {
            let tint = p.hover_fill(1.0);
            p.rect(rect, tint, None, radius, clip);
        }
        let color = if selected || hover {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.icon(tab.icon(), rect, icon_px, color, clip);
        let count = match tab {
            ToolsTab::Changes => params.changes_count,
            ToolsTab::Browser => params.servers_count,
            ToolsTab::Project => params.alerts_count,
            ToolsTab::Files | ToolsTab::Api => 0,
            #[cfg(feature = "sql")]
            ToolsTab::Sql => 0,
        };
        if tab == ToolsTab::Project && count > 0 {
            alerts_badge(p, rect, count, clip);
        } else if count > 0 {
            let dot = p.s(ACTIVITY_DOT).max(4.0);
            let at = Rect::new(
                rect.right() - dot - p.s(SPACE[1]),
                rect.y + p.s(SPACE[1]),
                dot,
                dot,
            );
            p.rect(at, rgba(t.accent, 1.0), None, dot * 0.5, clip);
        }
        let tip = match (count, keys.as_str()) {
            (0, "") => tab.title().to_owned(),
            (0, keys) => format!("{} ({keys})", tab.title()),
            (n, "") => format!("{} · {n}", tab.title()),
            (n, keys) => format!("{} · {n} ({keys})", tab.title()),
        };
        hits.push(HitRegion {
            id,
            rect: rect.intersect(clip),
            cursor: CursorIcon::Pointer,
            tooltip: Some(tip),
            enabled: true,
        });
    }
}

/// The accent line under the active tab of a panel's header.
fn tab_line(p: &mut Painter, tab: Rect, pad: f32, clip: Rect) {
    let accent = rgba(p.tokens().accent, 1.0);
    let line = p.s(INDICATOR).max(1.0);
    let rect = Rect::new(
        tab.x + pad,
        tab.bottom() - line,
        (tab.w - pad * 2.0).max(1.0),
        line,
    );
    p.rect(rect, accent, None, line * 0.5, clip);
}

/// The number of alerts at the top right of the Project tab, in red.
fn alerts_badge(p: &mut Painter, tab: Rect, count: usize, clip: Rect) {
    let t = *p.tokens();
    let text = if count > 9 {
        "9+".to_owned()
    } else {
        count.to_string()
    };
    let small = TypeStyle {
        size: 9.0,
        weight: WEIGHT_SEMIBOLD,
        ..CAPTION
    };
    let shaped = p.styled(&text, small, None);
    let h = p.s(12.0);
    let w = (shaped.width + p.s(SPACE[2])).max(h).ceil();
    let badge = Rect::new(tab.right() - w + p.s(SPACE[1]), tab.y, w, h);
    p.rect(badge, rgba(t.error, 1.0), None, h * 0.5, clip);
    let x = badge.x + ((badge.w - shaped.width) * 0.5).floor();
    p.emit_centered_y(&shaped, x, badge.y, badge.h, rgba(WHITE, 1.0), clip);
}

/// Files and Changes floating over the terminal (SPEC 14): the frame of
/// `ui::float`, the Files/Changes switcher, the search field and the
/// section. `params.sections` is `[Files, Changes]`.
#[allow(clippy::too_many_arguments)]
pub fn render_explorer_float(
    params: &SidebarParams<'_>,
    state: &mut SidebarState,
    ui_state: &mut UiState,
    theme: &Theme,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    clip: Rect,
) {
    use super::float::{self, PanelKind};
    state.files.list_rect = Rect::default();
    state.scm.list_rect = Rect::default();
    let mut painter = Painter::new(renderer, text_cache, out, theme, scale);
    let p = &mut painter;
    let t = *p.tokens();
    let now = params.now;
    let title = state.section.title();
    let content = float::render_frame(
        p,
        ui_state,
        hits,
        PanelKind::Explorer,
        rect,
        state.section.icon(),
        title,
        "Dock in the sidebar",
        clip,
    );
    let panel = content.intersect(clip);
    let pad_x = p.s(SPACE[3]);
    let bar = Rect::new(
        content.x + pad_x,
        content.y + p.s(SPACE[3]),
        (content.w - pad_x * 2.0).max(0.0),
        p.s(metric_control_h()),
    );
    render_section_switcher(p, params, state.section, ui_state, bar, panel, hits);
    let under_bar = bar.bottom() + p.s(SPACE[2]);
    if state.section == SidebarSection::Files && state.files.searching {
        let area = Rect::new(
            content.x,
            under_bar,
            content.w,
            content.bottom() - under_bar,
        );
        project_search(p, params, state, ui_state, area, panel, now, hits);
        float::push_edges(p, hits, PanelKind::Explorer, rect);
        return;
    }
    let search_rect = Rect::new(bar.x, under_bar, bar.w, p.s(metric_control_h()));
    let filter = state.active_filter().to_owned();
    if search_rect.w > p.s(SPACE[7]) {
        let edit = params.search_focused.then_some(EditView {
            text: &filter,
            cursor: filter.len(),
            all_selected: false,
        });
        widgets::field_box(p, search_rect, params.search_focused, false, panel);
        let icon_px = p.s(ICON_SM);
        let icon_w = icon_px + p.s(SPACE[2]);
        let icon_slot = Rect::new(
            search_rect.x + p.s(SPACE[3]),
            search_rect.y,
            icon_px,
            search_rect.h,
        );
        let muted = rgba(t.text_muted, 1.0);
        p.icon(Icon::Search, icon_slot, icon_px, muted, panel);
        let text_rect = Rect::new(
            search_rect.x + icon_w,
            search_rect.y,
            (search_rect.w - icon_w).max(0.0),
            search_rect.h,
        );
        let placeholder = if state.section == SidebarSection::Changes {
            "Filter source control"
        } else {
            "Filter files"
        };
        widgets::field_text(
            p,
            text_rect,
            &filter,
            edit,
            placeholder,
            UiFont::Sans,
            search_rect.intersect(panel),
        );
        hits.push(HitRegion {
            id: WidgetId::FloatSearch,
            rect: search_rect.intersect(panel),
            cursor: CursorIcon::Text,
            tooltip: None,
            enabled: true,
        });
    }
    let top = search_rect.bottom() + p.s(SPACE[3]);
    let area = Rect::new(
        content.x,
        top,
        content.w,
        (content.bottom() - top - p.s(SPACE[2])).max(0.0),
    );
    if state.section == SidebarSection::Changes {
        render_scm(
            p,
            &mut state.scm,
            params.changes,
            &state.changes_filter,
            ui_state,
            area,
            params.scm_focused,
            params.scm_message_focused,
            params.scm_info,
            params.scm_ai,
            params.scm_busy,
            params.scm_busy_label,
            now,
            hits,
        );
    } else {
        panel::render_files(
            p,
            &mut state.files,
            ui_state,
            area,
            params.search_tip,
            now,
            hits,
        );
    }
    float::push_edges(p, hits, PanelKind::Explorer, rect);
}

/// The search view of Files (SPEC 35), in place of the filter and the tree.
#[allow(clippy::too_many_arguments)]
fn project_search(
    p: &mut Painter,
    params: &SidebarParams<'_>,
    state: &mut SidebarState,
    ui_state: &UiState,
    area: Rect,
    clip: Rect,
    now: Instant,
    hits: &mut Vec<HitRegion>,
) {
    if let Some(open) = state.files.search.as_deref_mut() {
        let area = area.intersect(clip);
        let focused = params.project_search_focused;
        super::files::search::render(p, open, ui_state, area, focused, now, hits);
    }
}

/// The segmented section switcher: icon and name per section (the name
/// only when it fits), the active one raised.
fn render_section_switcher(
    p: &mut Painter,
    params: &SidebarParams<'_>,
    active: SidebarSection,
    ui_state: &UiState,
    bar: Rect,
    panel: Rect,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let radius = p.s(radius_md());
    p.rect(bar, p.fg(0.04), None, radius, panel);
    let n = params.sections.len().max(1) as f32;
    let inset = p.s(SPACE[1]);
    let seg_w = ((bar.w - inset * 2.0) / n).floor();
    let icon_px = p.s(ICON_SM);
    for (i, &section) in params.sections.iter().enumerate() {
        let seg = Rect::new(
            bar.x + inset + i as f32 * seg_w,
            bar.y + inset,
            seg_w,
            (bar.h - inset * 2.0).max(0.0),
        );
        let id = WidgetId::SidebarSectionTab(section);
        let is_active = section == active;
        if is_active {
            p.rect(
                seg,
                rgba(t.surface_elevated, 1.0),
                Some(rgba(t.border, 1.0)),
                p.s(radius_sm()),
                panel,
            );
        } else {
            let hover = ui_state.hover_t(id, params.now);
            if hover > 0.001 {
                let tint = p.hover_fill(hover);
                p.rect(seg, tint, None, p.s(radius_sm()), panel);
            }
        }
        let fg = if is_active || ui_state.hovered == Some(id) {
            p.fg(1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        let label = p.styled(section.title(), CAPTION, None);
        let gap = p.s(SPACE[2]);
        let with_label = icon_px + gap + label.width + p.s(SPACE[3]) <= seg.w;
        let content_w = if with_label {
            icon_px + gap + label.width
        } else {
            icon_px
        };
        let x = seg.x + ((seg.w - content_w) * 0.5).floor();
        p.icon(
            section.icon(),
            Rect::new(x, seg.y, icon_px, seg.h),
            icon_px,
            fg,
            panel,
        );
        if with_label {
            p.emit_centered_y(
                &label,
                x + icon_px + gap,
                seg.y,
                seg.h,
                fg,
                seg.intersect(panel),
            );
        }
        // The number of changed files on the Changes icon.
        if section == SidebarSection::Changes && params.changes_count > 0 {
            let text = if params.changes_count > 99 {
                "99+".to_owned()
            } else {
                params.changes_count.to_string()
            };
            let shaped = p.styled(&text, CAPTION, None);
            let h = shaped.height.max(p.s(ICON_SM) * 0.8);
            let w = (shaped.width + p.s(SPACE[2])).max(h);
            let pill = Rect::new(x + icon_px - w * 0.35, seg.y + p.s(SPACE[1]), w, h);
            p.rect(pill, rgba(t.accent, 1.0), None, h * 0.5, panel);
            p.emit_centered_y(
                &shaped,
                pill.x + ((pill.w - shaped.width) * 0.5).floor(),
                pill.y,
                pill.h,
                rgba(t.on_accent, 1.0),
                panel,
            );
        }
        hits.push(HitRegion {
            id,
            rect: seg.intersect(panel),
            cursor: CursorIcon::Pointer,
            tooltip: (!with_label).then(|| section.title().to_owned()),
            enabled: true,
        });
    }
}

/// The session rows: the active one on deep blue, activity dots, close on hover or on
/// the active row, and rows that slide when the list reorders.
#[allow(clippy::too_many_arguments)]
fn render_sessions(
    p: &mut Painter,
    params: &SidebarParams<'_>,
    state: &mut SidebarState,
    ui_state: &mut UiState,
    area: Rect,
    clip: Rect,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let now = params.now;
    let list_rect = area.intersect(clip);
    state.list_rect = list_rect;

    let item_h = p.s(SIDEBAR_ITEM_H);
    let item_gap = p.s(ITEM_GAP);
    let head_h = p.s(GROUP_HEAD_H);
    let window_h = p.s(WINDOW_ROW_H);
    // Each row's top: a group's header above its first session, and the
    // windows of a session under it.
    let mut tops = Vec::with_capacity(params.tabs.len());
    let mut windows: Vec<(f32, &WindowRow, bool)> = Vec::new();
    let mut heads: Vec<(f32, GroupHead<'_>)> = Vec::new();
    let mut y = 0.0;
    let owned = |owner: Option<TabId>, group: Option<u64>| {
        let same = |w: &&WindowRow| w.owner == owner && group.is_none_or(|g| w.group == g);
        params.windows.iter().filter(same).collect::<Vec<_>>()
    };
    for tab in params.tabs {
        if tab.group_head.is_some() {
            y += head_h;
        }
        tops.push(y);
        y += item_h;
        if !state.folded_windows.contains(&tab.id) {
            let rows = owned(Some(tab.id), None);
            windows.extend(place_windows(&mut y, rows, window_h));
        }
        y += item_gap;
    }
    for head in params.window_groups {
        heads.push((y, *head));
        y += head_h;
        let rows = owned(None, Some(head.id));
        windows.extend(place_windows(&mut y, rows, window_h));
        y += item_gap;
    }
    let total_h = (y - item_gap).max(0.0);
    state.max_scroll = (total_h - list_rect.h).max(0.0);
    state.scroll_y = state.scroll_y.clamp(0.0, state.max_scroll);
    if let Some(id) = state.reveal.take() {
        let session = params.tabs.iter().position(|t| t.id == id);
        let window = windows.iter().find(|(_, w, _)| w.tab == id && w.active);
        if let Some((top, ..)) = window {
            state.scroll_to(*top, top + window_h);
        } else if let Some(i) = session {
            state.scroll_to(tops[i], tops[i] + item_h);
        }
    }

    let item_pad_x = p.s(SPACE[2]);
    let radius = p.s(radius_md());
    let icon_px = p.s(ICON_SM);
    let close_size = p.s(LABEL.line() + SPACE[1]);
    let row_w = (list_rect.w - item_pad_x * 2.0).max(0.0);

    let seen = std::mem::take(&mut state.seen);
    // The dragged row, drawn again on top under the pointer, faded.
    let mut lifted = None;
    for (i, tab) in params.tabs.iter().enumerate() {
        let target = tops[i];
        if let Some(head) = tab.group_head {
            let rect = Rect::new(
                list_rect.x + item_pad_x,
                list_rect.y + target - head_h - state.scroll_y,
                row_w,
                head_h,
            );
            render_group_head(p, ui_state, hits, &head, rect, list_rect);
        }
        let snap = !seen.contains(&tab.id) || params.dragging_tab == Some(tab.id);
        let offset =
            ui_state
                .anims
                .slide(AnimKey::SidebarOffset(tab.id.0), target, BASE, snap, now);
        state.seen.push(tab.id);
        let slot = Rect::new(
            list_rect.x + item_pad_x,
            list_rect.y + target - state.scroll_y,
            row_w,
            item_h,
        );
        state.item_rects.push((tab.id, slot));

        let row_rect = Rect::new(slot.x, list_rect.y + offset - state.scroll_y, row_w, item_h);
        if row_rect.bottom() <= list_rect.y || row_rect.y >= list_rect.bottom() {
            continue;
        }
        let clip = row_rect.intersect(list_rect);
        if clip.is_empty() {
            continue;
        }

        let tab_widget = WidgetId::SidebarTab(tab.id);
        let close_widget = WidgetId::SidebarTabClose(tab.id);
        // The row's own buttons are the row too: leaving it out would hide the
        // close button and move the other under the pointer.
        let on_button = ui_state.hovered == Some(close_widget)
            || ui_state.hovered == Some(WidgetId::SidebarWindows(tab.id));
        let hovered = on_button || ui_state.hovered == Some(tab_widget);
        let hover_t = if on_button {
            1.0
        } else {
            ui_state.hover_t(tab_widget, now)
        };
        let is_dragged = params.dragging_tab == Some(tab.id);
        let lift_from = is_dragged.then(|| p.out.mark());

        if ui_state.pressed == Some(tab_widget) && !is_dragged {
            p.rect(row_rect, p.pressed_fill(1.0), None, radius, list_rect);
        } else if tab.active {
            let fill = rgba(t.accent_soft, 1.0);
            p.rect(row_rect, fill, None, radius, list_rect);
        } else if hover_t > 0.001 || is_dragged {
            let tint = if is_dragged {
                p.fg(StateAlpha::SELECTED)
            } else {
                p.hover_fill(hover_t)
            };
            p.rect(row_rect, tint, None, radius, list_rect);
        }
        hits.push(HitRegion {
            id: tab_widget,
            rect: clip,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });

        // The logo of what runs (its own colors), or the profile's icon;
        // no disc and no ring around it.
        let inner = row_rect.inset(Padding::xy(p.s(SPACE[3]), 0.0));
        let avatar = p.s(AVATAR);
        let avatar_rect = Rect::new(
            inner.x,
            inner.y + ((inner.h - avatar) * 0.5).floor(),
            avatar,
            avatar,
        );
        let logo_px = p.s(AVATAR_ICON);
        match tab.brand {
            Some(brand) => {
                let a = if tab.active || hovered { 1.0 } else { 0.85 };
                p.brand(brand, avatar_rect, logo_px, a, clip);
            }
            None => {
                let c = if tab.active { p.fg(1.0) } else { p.fg(0.7) };
                p.icon(tab.icon, avatar_rect, p.s(ICON_MD), c, clip);
            }
        }
        let dot_color = if tab.attention {
            Some(t.accent)
        } else if tab.active {
            None
        } else {
            activity_color(&t, tab.activity)
        };
        if let Some(color) = dot_color {
            let dot = p.s(ACTIVITY_DOT).max(4.0);
            let ring = p.s(SPACE[1]);
            let outer = dot + ring * 2.0;
            let at = Rect::new(
                avatar_rect.right() - outer + ring,
                avatar_rect.bottom() - outer + ring,
                outer,
                outer,
            );
            let under = if tab.active { t.accent_soft } else { t.chrome };
            p.rect(at, rgba(under, 1.0), None, outer * 0.5, clip);
            let dot_rect = Rect::new(at.x + ring, at.y + ring, dot, dot);
            p.rect(dot_rect, rgba(color, 1.0), None, dot * 0.5, clip);
        }

        // Title over a sublegend (the branch, else the cwd).
        let text_x = avatar_rect.right() + p.s(SPACE[3]);
        let mut text_right = inner.right();
        let count = params
            .windows
            .iter()
            .filter(|w| w.owner == Some(tab.id))
            .count();
        if tab.active || hovered {
            let close_slot = Rect::new(
                inner.right() - close_size,
                inner.y + ((inner.h - close_size) * 0.5).floor(),
                close_size,
                close_size,
            );
            text_right = close_slot.x - p.s(SPACE[2]);
            let close_clipped = close_slot.intersect(list_rect);
            if !close_clipped.is_empty() {
                let close_hover = ui_state.hovered == Some(close_widget);
                if close_hover {
                    let tint = p.pressed_fill(1.0);
                    let r = p.s(radius_sm());
                    p.rect(close_slot, tint, None, r, clip);
                }
                let fg = widgets::state_color(p, close_hover, false);
                p.icon(Icon::Close, close_slot, icon_px, fg, clip);
                hits.push(HitRegion {
                    id: close_widget,
                    rect: close_clipped,
                    cursor: CursorIcon::Pointer,
                    tooltip: Some("Close Tab".to_owned()),
                    enabled: true,
                });
            }
        } else if count > 0 {
            // The close button's place stays, so the count never moves.
            text_right -= close_size + p.s(SPACE[2]);
        }
        if count > 0 {
            let folded = state.folded_windows.contains(&tab.id);
            text_right = windows_toggle(
                p, ui_state, hits, tab.id, count, folded, text_right, row_rect, clip,
            );
        }
        let text_w = (text_right - text_x).max(0.0);
        let top_h = p.s(LABEL.line());
        let sub_h = p.s(CAPTION.line());
        let text_y = inner.y + ((inner.h - top_h - sub_h) * 0.5).floor();
        let top_rect = Rect::new(text_x, text_y, text_w, top_h);
        let bot_rect = Rect::new(text_x, text_y + top_h, text_w, sub_h);

        if top_rect.w > 4.0 {
            if let Some(editing) = tab.renaming {
                widgets::field_box(p, top_rect, true, false, clip);
                widgets::field_text(
                    p,
                    top_rect,
                    editing,
                    Some(EditView {
                        text: editing,
                        cursor: editing.len(),
                        all_selected: false,
                    }),
                    "",
                    UiFont::Sans,
                    top_rect.intersect(list_rect),
                );
            } else {
                let style = if tab.active { LABEL_STRONG } else { LABEL };
                let shaped = p.styled(tab.title, style, Some(top_rect.w));
                let fg = if tab.active { p.fg(1.0) } else { p.fg(0.86) };
                p.emit_centered_y(
                    &shaped,
                    top_rect.x,
                    top_rect.y,
                    top_rect.h,
                    fg,
                    top_rect.intersect(list_rect),
                );
            }
        }

        if bot_rect.w > 8.0 {
            let mut brow = Row::new(bot_rect, p.s(SPACE[1]), Align::Center);
            let (icon, text, color) = match tab.git_branch {
                Some(branch) => {
                    let label = if tab.git_dirty {
                        format!("{branch}*")
                    } else {
                        branch.to_owned()
                    };
                    let color = if tab.git_dirty {
                        t.warning
                    } else {
                        t.chip_branch
                    };
                    (Some(Icon::GitBranch), label, color)
                }
                None => (None, tab.cwd.unwrap_or_default().to_owned(), t.text_muted),
            };
            if let Some(icon) = icon {
                let slot = brow.next(icon_px, icon_px);
                p.icon(icon, slot, icon_px, rgba(color, 1.0), clip);
            }
            let area = brow.remaining_rect();
            if !text.is_empty() && area.w > 4.0 {
                let shaped = p.styled(&text, CAPTION, Some(area.w));
                p.emit_centered_y(
                    &shaped,
                    area.x,
                    area.y,
                    area.h,
                    rgba(color, 1.0),
                    area.intersect(list_rect),
                );
            }
        }
        if let Some(from) = lift_from {
            lifted = Some((from, p.out.mark(), row_rect.y));
        }
    }
    for (top, head) in heads {
        let rect = Rect::new(
            list_rect.x + item_pad_x,
            list_rect.y + top - state.scroll_y,
            row_w,
            head_h,
        );
        render_group_head(p, ui_state, hits, &head, rect, list_rect);
    }
    for (top, window, more) in windows {
        let row = Rect::new(
            list_rect.x + item_pad_x,
            list_rect.y + top - state.scroll_y,
            row_w,
            window_h,
        );
        if row.bottom() > list_rect.y && row.y < list_rect.bottom() {
            render_window_row(p, ui_state, hits, window, more, row, list_rect);
        }
    }
    if let (Some((from, to, y)), Some(drag_y)) = (lifted, params.drag_y) {
        let top = list_rect.y - item_h * 0.5;
        let bottom = list_rect.bottom() - item_h * 0.5;
        let dy = drag_y.clamp(top, bottom.max(top)) - y;
        p.out.lift(from, to, DRAG_ALPHA, 0.0, dy);
    }
}

/// Each of `rows` with its top, stacked from `y`, and whether another follows.
fn place_windows<'a>(
    y: &mut f32,
    rows: Vec<&'a WindowRow>,
    height: f32,
) -> Vec<(f32, &'a WindowRow, bool)> {
    let last = rows.len().saturating_sub(1);
    let mut out = Vec::with_capacity(rows.len());
    for (i, row) in rows.into_iter().enumerate() {
        out.push((*y, row, i < last));
        *y += height;
    }
    out
}

/// The button that folds a session's windows: how many there are and a
/// chevron. Returns where the row's text must end.
#[allow(clippy::too_many_arguments)]
fn windows_toggle(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    session: TabId,
    count: usize,
    folded: bool,
    right: f32,
    row: Rect,
    clip: Rect,
) -> f32 {
    let t = *p.tokens();
    let id = WidgetId::SidebarWindows(session);
    let hovered = ui.hovered == Some(id);
    let icon = p.s(ICON_SM);
    let number = p.styled(&count.to_string(), CAPTION, None);
    let pad = p.s(SPACE[2]);
    let h = p.s(CAPTION.line() + SPACE[2]);
    let w = number.width + icon + pad * 2.0;
    let rect = Rect::new(right - w, row.y + ((row.h - h) * 0.5).floor(), w, h);
    if hovered {
        let tint = p.pressed_fill(1.0);
        p.rect(rect, tint, None, p.s(radius_sm()), clip);
    }
    let color = if hovered {
        p.fg(1.0)
    } else {
        rgba(t.text_muted, 1.0)
    };
    p.emit_centered_y(&number, rect.x + pad, rect.y, rect.h, color, clip);
    let chevron = if folded {
        Icon::ChevronRight
    } else {
        Icon::ChevronDown
    };
    let slot = Rect::new(rect.right() - icon - pad * 0.5, rect.y, icon, rect.h);
    p.icon(chevron, slot, icon, color, clip);
    hits.push(HitRegion {
        id,
        rect: rect.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip: Some(if folded {
            "Show its open files".to_owned()
        } else {
            "Hide its open files".to_owned()
        }),
        enabled: true,
    });
    rect.x - pad
}

/// A file, diff or endpoint under its session: a bracket from the session,
/// its icon and name, and a close button on hover.
fn render_window_row(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    window: &WindowRow,
    more: bool,
    row: Rect,
    list: Rect,
) {
    let t = *p.tokens();
    let clip = row.intersect(list);
    let id = WidgetId::SidebarWindow(window.tab, window.index);
    let close = WidgetId::SidebarWindowClose(window.tab, window.index);
    let hovered = ui.hovered == Some(id) || ui.hovered == Some(close);
    // From the middle of the session's logo.
    let guide_x = row.x + p.s(SPACE[3] + AVATAR * 0.5);
    let x = guide_x + p.s(AVATAR * 0.5 + SPACE[2]);
    let body = Rect::new(x, row.y, (row.right() - x).max(0.0), row.h);
    let radius = p.s(radius_sm());
    if window.active {
        let fill = rgba(t.accent_soft, 1.0);
        p.rect(body, fill, None, radius, list);
    } else if hovered {
        let tint = p.hover_fill(1.0);
        p.rect(body, tint, None, radius, list);
    }
    super::guides::draw(
        p,
        row,
        guide_x,
        0.0,
        1,
        u64::from(more) << 1,
        x - p.s(SPACE[1]),
        clip,
    );
    hits.push(HitRegion {
        id,
        rect: body.intersect(list),
        cursor: CursorIcon::Pointer,
        tooltip: Some(window.title.clone()),
        enabled: true,
    });
    let icon_px = p.s(ICON_SM);
    let pad = p.s(SPACE[2]);
    let slot = Rect::new(body.x + pad, row.y, icon_px, row.h);
    let muted = rgba(t.text_muted, 1.0);
    match window.kind {
        WindowKind::File => {
            let icon = super::files::file_icons::file_icon(&window.title);
            p.file_icon(icon, slot, icon_px, 1.0, clip);
        }
        WindowKind::Diff => p.icon(Icon::GitCompare, slot, icon_px, muted, clip),
        WindowKind::Api => p.icon(Icon::Send, slot, icon_px, muted, clip),
        #[cfg(feature = "sql")]
        WindowKind::Sql => p.icon(Icon::Database, slot, icon_px, muted, clip),
        WindowKind::Output => p.icon(Icon::FileText, slot, icon_px, muted, clip),
    }
    let mut right = body.right() - pad;
    if hovered {
        let button = Rect::new(right - row.h + pad, row.y, row.h - pad, row.h);
        let over = ui.hovered == Some(close);
        let color = widgets::state_color(p, over, false);
        p.icon(Icon::Close, button, icon_px, color, clip);
        hits.push(HitRegion {
            id: close,
            rect: button.intersect(list),
            cursor: CursorIcon::Pointer,
            tooltip: Some("Close".to_owned()),
            enabled: true,
        });
        right = button.x;
    } else if window.dirty {
        let dot = p.s(ACTIVITY_DOT).max(4.0);
        let at = Rect::new(right - dot, row.y + ((row.h - dot) * 0.5).floor(), dot, dot);
        p.rect(at, p.fg(0.8), None, dot * 0.5, clip);
        right = at.x - pad;
    }
    let text_x = slot.right() + pad;
    let width = (right - text_x).max(0.0);
    if width > 4.0 {
        let shaped = p.styled(&window.title, CAPTION, Some(width));
        let color = if window.active { p.fg(1.0) } else { p.fg(0.8) };
        p.emit_centered_y(&shaped, text_x, row.y, row.h, color, clip);
    }
}

/// Index of the value of `centers` nearest to `at`.
pub fn nearest(centers: impl Iterator<Item = f32>, at: f32) -> Option<usize> {
    centers
        .enumerate()
        .min_by(|a, b| (a.1 - at).abs().total_cmp(&(b.1 - at).abs()))
        .map(|(i, _)| i)
}

/// A group's header: its name and window count, `+` (a new terminal in
/// it) on hover; a press focuses the group, a right click opens its menu.
fn render_group_head(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    head: &GroupHead<'_>,
    rect: Rect,
    clip: Rect,
) {
    if rect.bottom() <= clip.y || rect.y >= clip.bottom() {
        return;
    }
    let t = *p.tokens();
    let id = WidgetId::SessionGroup(head.id);
    let add = WidgetId::SessionGroupAdd(head.id);
    let hovered = ui.hovered == Some(id) || ui.hovered == Some(add);
    hits.push(HitRegion {
        id,
        rect: rect.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip: None,
        enabled: true,
    });
    // A chevron (the rows below belong to it), the name and the window
    // count in a pill; the group the mosaic shows sits on a soft tint.
    let pad = p.s(SPACE[2]);
    let radius = p.s(radius_md());
    if hovered {
        let tint = p.hover_fill(1.0);
        p.rect(rect, tint, None, radius, clip);
    }
    let (fg, muted) = (p.fg(0.95), rgba(t.text_muted, 1.0));
    let color = if head.active { fg } else { muted };
    let icon_px = p.s(ICON_SM);
    let chevron = Rect::new(rect.x + pad, rect.y, icon_px, rect.h);
    p.icon(Icon::ChevronDown, chevron, icon_px, muted, clip);
    let x = chevron.right() + p.s(SPACE[2]);
    let name = p.styled(head.name, LABEL_STRONG, Some((rect.w * 0.6).max(8.0)));
    p.emit_centered_y(&name, x, rect.y, rect.h, color, clip);
    let count = p.styled(&head.count.to_string(), CAPTION, None);
    let pill_h = p.s(CAPTION.line());
    let pill_w = (count.width + p.s(SPACE[3])).max(pill_h);
    let pill = Rect::new(
        x + name.width + p.s(SPACE[2]),
        rect.y + ((rect.h - pill_h) * 0.5).floor(),
        pill_w,
        pill_h,
    );
    let pill_bg = p.fg(0.08);
    p.rect(pill, pill_bg, None, pill_h * 0.5, clip);
    p.emit_centered_y(
        &count,
        pill.x + ((pill.w - count.width) * 0.5).floor(),
        pill.y,
        pill.h,
        muted,
        clip,
    );
    if hovered {
        let btn = (rect.h - p.s(SPACE[1])).max(1.0);
        let r = Rect::new(rect.right() - btn, rect.y + (rect.h - btn) * 0.5, btn, btn);
        let icon_px = p.s(ICON_SM);
        widgets::bar_button(
            p,
            ui,
            hits,
            r,
            Icon::Plus,
            icon_px,
            add,
            false,
            Some(format!("New terminal in {}", head.name)),
            clip,
        );
    }
}

/// Opacity of a session or tab while it is dragged (v0.17.0).
pub const DRAG_ALPHA: f32 = 0.6;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_width_respects_range_and_45_percent_cap() {
        assert_eq!(clamp_width_logical(100.0, 1200.0, 1.0), 160.0);
        assert_eq!(clamp_width_logical(600.0, 1200.0, 1.0), 480.0);
        // 45% of 800 logical px = 360.
        assert_eq!(clamp_width_logical(450.0, 800.0, 1.0), 360.0);
        // 45% of 800 physical px at 2x scale (400 logical px) = 180.
        assert_eq!(clamp_width_logical(300.0, 800.0, 2.0), 180.0);
    }

    #[test]
    fn sidebar_scroll_and_drop_index() {
        let mut state = SidebarState {
            max_scroll: 200.0,
            item_rects: vec![
                (TabId(1), Rect::new(6.0, 40.0, 200.0, 48.0)),
                (TabId(2), Rect::new(6.0, 90.0, 200.0, 48.0)),
                (TabId(3), Rect::new(6.0, 140.0, 200.0, 48.0)),
            ],
            ..Default::default()
        };
        assert!(state.scroll_by(60.0));
        assert_eq!(state.scroll_y, 60.0);
        assert!(state.scroll_by(500.0));
        assert_eq!(state.scroll_y, 200.0);
        assert_eq!(state.nearest_session(50.0), Some(TabId(1)));
        assert_eq!(state.nearest_session(64.0), Some(TabId(1)));
        assert_eq!(state.nearest_session(200.0), Some(TabId(3)));
        state.list_rect = Rect::new(0.0, 0.0, 200.0, 100.0);
        state.scroll_to(150.0, 180.0);
        assert_eq!(state.scroll_y, 150.0, "above the view: at its top");
        state.scroll_to(260.0, 280.0);
        assert_eq!(state.scroll_y, 180.0, "below it: at its bottom");
    }

    #[test]
    fn filter_matches_title_cwd_or_branch() {
        let mut state = SidebarState::default();
        assert!(state.matches("Bash", None, None));
        state.filter = "PNPM".to_owned();
        assert!(state.matches("pnpm dev", None, None));
        assert!(!state.matches("Bash", Some("~/dev"), Some("main")));
        state.filter = "feat".to_owned();
        assert!(state.matches("Bash", Some("~/dev"), Some("feat/stats")));
    }
}
