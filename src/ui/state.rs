//! UI interaction state: hit-testing, hover/press/focus tracking, cursor
//! icons, tooltip timing and clamping, and demand-driven frame scheduling.

use std::time::{Duration, Instant};

use winit::window::CursorIcon;

use crate::event::TabId;
use crate::extensions::ExtensionId;

use super::anim::{AnimKey, AnimationMap};
use super::layout::Rect;
use super::settings::SettingsButton;
use super::settings::controls::ControlPart;
use super::settings::fields::SettingsPage;

/// Delay before a hovered widget's tooltip appears.
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(400);

/// Duration of hover tint transitions.
pub const HOVER_ANIM_DURATION: Duration = super::anim::FAST;

/// Duration of tooltip/toast fade transitions.
pub const FADE_ANIM_DURATION: Duration = Duration::from_millis(150);

/// The buttons of the bar of a disconnected SSH tab (SPEC 36).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SshButton {
    Reconnect,
    WithoutIntegration,
    AlwaysClassic,
    /// Turns the SSH extension on (SPEC 42).
    TurnOn,
}

/// Stable identifier of an interactive UI region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
// Variants used across topbar, sidebar, overlays, statusbar and toasts.
pub enum WidgetId {
    /// The status bar's `⇄ N` of an SSH tab (SPEC 36).
    StatusForwards,
    /// «Copy address» and «Open in Browser» of forwarding `n`.
    ForwardCopy(u16),
    ForwardOpen(u16),
    /// A button of the bar of a disconnected SSH tab (SPEC 36).
    SshBar {
        tab: u64,
        button: SshButton,
    },
    /// A part of the API client (SPEC 28).
    Api(super::api::ApiWidget),
    #[cfg(feature = "sql")]
    Sql(super::sql::SqlWidget),
    /// `xlr8`, at the left of the top bar (SPEC 40).
    AppMenu,
    /// `Get started` of the welcome screen (SPEC 12).
    WelcomeStart,
    /// «Open Extensions», in the welcome screen.
    WelcomeExtensions,
    /// Minimize, maximize/restore or close of the custom title bar.
    WindowButton(super::chrome::WindowButton),
    Tab(TabId),
    TabClose(TabId),
    NewTab,
    NewTabMenu,
    ProfileMenuItem(usize),
    /// The inner edge of a side panel: drag to resize (v0.16.0).
    PanelResize(super::sidebar::SidebarSection),
    /// The search field of a side panel.
    PanelSearch(super::sidebar::SidebarSection),
    /// «Close» in a side panel's header.
    PanelClose(super::sidebar::SidebarSection),
    SidebarTab(TabId),
    SidebarTabClose(TabId),
    /// A window open from a session (a file, a diff, an endpoint): its tab
    /// and, in a file window, the file (v1.10.0).
    SidebarWindow(TabId, u16),
    SidebarWindowClose(TabId, u16),
    /// Folds and unfolds the windows of a session.
    SidebarWindows(TabId),
    PaletteItem(usize),
    /// A part of the Project tab (SPEC 32).
    Project(super::project::ProjectHit),
    /// A field of the modal's form (SPEC 32).
    PaletteField(usize),
    /// A direct button of the quick search (SPEC 32).
    PaletteButton(usize),
    /// A part of a window of the mosaic (v0.17.0).
    Pane(TabId, super::mosaic::PanePart),
    /// A group's header in the Sessions list (v0.17.0).
    SessionGroup(u64),
    /// The `+` of a group's header: a new terminal in it.
    SessionGroupAdd(u64),
    /// The Sessions panel's «New group» button.
    NewGroup,
    /// A gutter of the mosaic, by index in its last layout.
    MosaicGutter(u16),
    /// The Sessions tab of the merged panels (v1.10.0).
    SessionsTab,
    /// A tab of the tools panel's header (v0.17.0).
    ToolsTab(super::sidebar::ToolsTab),
    /// The status line's folder: the menu that opens it.
    StatusCwd,
    StatusGit,
    /// App resource usage (CPU, GPU, RAM) in the status line.
    StatusUsage,
    /// «Cancel» of a running network operation in the status line.
    StatusScmCancel,
    ToastBody(u64),
    ToastClose(u64),
    /// The link under a toast's message (SPEC 17).
    ToastAction(u64),
    BlockHeader(u64),
    BlockCopyCmd(u64),
    BlockCopyOut(u64),
    BlockRerun(u64),
    /// `Close`, `Cancel` or `Don't ask again` of the close dialog (SPEC 14).
    CloseDialogButton(u8),
    /// A button (or `Don't ask again`) of a confirmation dialog (SPEC 17).
    ConfirmButton(u8),
    /// «New update» in the title bar (v1.7.1).
    UpdateButton,
    /// The connected phone's chip (SPEC 29).
    RemoteIndicator,
    /// «Take back» on a terminal sized by the phone.
    RemoteTakeBack,
    /// A URL of the Browser menu, most recent first (SPEC 14).
    BrowserMenuItem(u16),
    /// `Open port…` of the Browser menu.
    BrowserPortField,
    /// A control of the built-in browser panel (SPEC 14).
    Browser(super::browser_panel::BrowserPart),
    /// A part of a floating panel's frame (SPEC 14).
    Float(super::float::PanelKind, super::float::FloatPart),
    /// The search field of the floating explorer (SPEC 14).
    FloatSearch,
    /// «Float» in the sidebar header of Files and Changes (SPEC 14).
    SidebarDetach,
    BlockToggleCollapse(u64),
    InputEditor,
    DirectCancel,
    /// The floating button that goes back to the end of the terminal
    /// (SPEC 39).
    ScrollToBottom,
    /// Visible row of the `Tab` completion popup (SPEC 09).
    CompletionItem(usize),
    /// Visible row of the `Ctrl+R` history search (SPEC 09).
    HistorySearchItem(usize),
    /// The statistics modal (SPEC 09).
    StatsPanel,
    /// A page of the Stats view's navigation (v0.16.0).
    StatsNav(u8),
    /// A tab of the AI section.
    StatsTab(u8),
    /// A value of the Stats view with details on hover (its tooltip).
    StatsItem(u32),
    /// «Close» of the Stats view.
    StatsClose,
    /// The Extensions view (SPEC 42) and its parts: a row of the list, its
    /// switch, and the controls of the detail.
    ExtensionsPanel,
    ExtensionsSearch,
    ExtensionRow(ExtensionId),
    ExtensionSwitch(ExtensionId),
    ExtensionDetailSwitch,
    ExtensionSettings,
    ExtensionOffNow,
    /// Installs, repairs or removes a tool, by its index.
    ExtensionTool(u8),
    ExtensionToolsRefresh,
    ExtensionsClose,
    /// Its button in the top bar.
    ExtensionsButton,
    /// Category of the settings screen (SPEC 10).
    SettingsPage(SettingsPage),
    /// Button of the settings screen not tied to a field (SPEC 10).
    SettingsButton(SettingsButton),
    /// Search box of the settings screen (SPEC 10).
    SettingsSearch,
    /// Main area of a settings control (index in `FIELDS`, or a form id
    /// from `controls::FORM_BASE`).
    SettingsField(u16),
    /// Row of the settings profile list (SPEC 10).
    ProfileRow(usize),
    /// Card of the settings theme gallery (SPEC 10).
    ThemeCard(usize),
    /// Card of the «Code theme» section (SPEC 22).
    CodeThemeCard(usize),
    /// Action link of a theme card (SPEC 10).
    ThemeCardAction(usize, super::settings::themes::ThemeAction),
    /// Text of the settings config.json editor (SPEC 10).
    JsonEditor,
    /// Row of the config.json diagnostics panel (SPEC 10).
    JsonDiagnostic(usize),
    /// Row of the settings keybinding list (SPEC 10).
    KeybindingRow(crate::bindings::Action),
    /// Secondary part of a settings control (`−`, `+`, `↺`, list items…).
    SettingsPart(u16, ControlPart),
    /// Section switcher of the sidebar header (SPEC 13).
    SidebarSectionTab(super::sidebar::SidebarSection),
    /// A row of the Files tree (SPEC 13).
    FileRow(crate::files::tree::NodeId),
    /// Header action button in the Files section (SPEC 18).
    FilesHeaderAction(super::files::panel::FilesHeaderAction),
    /// Inline create/rename input box inside the Files tree (SPEC 18).
    FilesInlineInput,
    /// Empty background area of the Files list (right-click menu, root drop).
    FilesListBg,
    /// «Go to repo root» in the Files header.
    FilesRepoRoot,
    /// The project search of the Files tab (SPEC 35).
    Search(super::files::search::SearchWidget),
    /// A part of the utilities' modal (SPEC 35).
    Utility(super::palette_utility::UtilityPart),
    /// Shell integration docs link of the Files empty state.
    FilesDocsLink,
    /// A file row of the Source Control panel (`scm::row_id`, SPEC 17).
    ScmFile(u32),
    /// The header of a Source Control section: folds it.
    ScmSectionHeader(super::scm::ScmSection),
    /// «Refresh» of the Source Control repo header.
    ScmRefresh,
    /// `…` of the Source Control repo header: the panel's menu.
    ScmMore,
    /// The branch chip of the Source Control repo header.
    ScmBranchChip,
    /// A row of the branch picker (its visible index).
    BranchPickerItem(u32),
    /// The branch picker's surface (clicks on it do nothing).
    BranchPickerSurface,
    /// `↓N ↑M` of the Source Control repo header (the sync button).
    ScmSync,
    /// «Publish Repository» of a repo without remotes.
    ScmPublishRepo,
    /// The split button's «Sync Changes» / «Publish Branch» (v0.18.0).
    ScmSyncChanges,
    /// «Initialize Repository» outside a repo.
    ScmInit,
    /// «Clone Repository» outside a repo.
    ScmClone,
    /// A stash entry row (its index): opens or closes its files.
    ScmStash(u32),
    /// A button of a hovered stash row.
    ScmStashAction(u32, super::scm::StashAction),
    /// A file of an expanded stash: its diff.
    ScmStashFile(u32, u32),
    /// The top edge of the Graph section: resizes it.
    ScmGraphResize,
    /// A button of the Graph bar.
    ScmGraphButton(super::scm::graph::GraphButton),
    /// A commit row of the Graph (its index in the loaded rows).
    ScmGraphRow(u32),
    /// A file of the expanded commit: commit index, file index.
    ScmGraphFile(u32, u32),
    /// Continue of the merge/rebase banner.
    ScmContinue,
    /// Abort of the merge/rebase banner.
    ScmAbort,
    /// The commit message box.
    ScmMessageBox,
    /// The AI (sparkle) button of the message box.
    ScmAiGenerate,
    /// The main part of the split Commit button.
    ScmCommit,
    /// `▾` of the split Commit button.
    ScmCommitMenu,
    /// A button of a hovered Source Control file row (`scm::row_id`).
    ScmRowAction(u32, super::scm::ScmRowAction),
    /// A button of a hovered Source Control section header.
    ScmSectionAction(super::scm::ScmSection, super::scm::ScmSectionAction),
    /// A filter result of the Files section (index in its results).
    FileHit(u32),
    /// An item of the open context menu (SPEC 13).
    ContextMenuItem(u16),
    /// A button of the file viewer (SPEC 13).
    ViewerAction(super::viewer::ViewerAction),
    /// An internal tab in an editor window (`pane_id`, tab index) (SPEC 18).
    EditorTab(TabId, u16),
    /// The `×` close button of an internal editor tab (SPEC 18).
    EditorTabClose(TabId, u16),
    /// The horizontal tab strip background of an editor window (SPEC 18).
    EditorTabBar(TabId),
    /// Top resize edge of the collapsible Problems tray (SPEC 19).
    ProblemsResize,
    /// Quick filter pill inside the Problems tray (SPEC 19).
    ProblemsFilter(super::viewer::problems::ProblemsFilter),
    /// A clickable diagnostic row inside the Problems tray (SPEC 19).
    ProblemsRow(u32),
    /// A candidate row inside the floating code-editor word completion popup (SPEC 19).
    EditorCompletionItem(u16),
    /// A control of the color palette of the code editor (SPEC 40).
    EditorColor(super::viewer::color_popup::ColorPart),
    /// Gutter chevron or `⋯` of the fold starting at this line (SPEC 22).
    EditorFold(u32),
    /// The text of the file viewer (selection, context menu).
    ViewerText,
    /// A part of it with something to say on hover: a broken image.
    ViewerTip(u16),
    /// An image in the viewer: drags it (SPEC 23).
    ViewerImage,
    /// A row of the details panel, its copy button and its map button.
    DetailRow(u16),
    DetailCopy(u16),
    DetailMap(u16),
    /// A page of the PDF thumbnail column (its index).
    PdfThumb(u32),
    /// A mode of the diff view's selector (SPEC 13).
    DiffModeSelect(crate::files::diff::DiffMode),
    /// A folded row of the diff view (its display row).
    DiffFold(u32),
    /// A hunk button of the diff view (SPEC 17): hunk index and action.
    DiffHunk(u16, crate::scm::patch::HunkAction),
}

/// Hit-testable rectangle registered during UI layout.
#[derive(Debug, Clone, PartialEq)]
pub struct HitRegion {
    pub id: WidgetId,
    pub rect: Rect,
    pub cursor: CursorIcon,
    pub tooltip: Option<String>,
    pub enabled: bool,
}

/// Outcome of routing a pointer move to [`UiState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Used by App pointer routing in Steps 5–7.
pub struct PointerMoveOutcome {
    /// Whether the pointer is currently over a registered UI hit region.
    pub over_ui: bool,
    /// Whether visual UI state changed and a redraw is needed.
    pub redraw: bool,
    /// Desired mouse cursor icon when `over_ui` is `true`.
    pub cursor: CursorIcon,
}

impl WidgetId {
    /// Whether it resizes what is at its two sides (a panel's edge, a gutter
    /// between terminals…): all of them look the same.
    pub fn is_resize_handle(self) -> bool {
        use super::api::ApiWidget;
        use super::browser_panel::BrowserPart;
        matches!(
            self,
            WidgetId::PanelResize(_)
                | WidgetId::Browser(BrowserPart::Resize)
                | WidgetId::MosaicGutter(_)
                | WidgetId::ScmGraphResize
                | WidgetId::ProblemsResize
                | WidgetId::Api(ApiWidget::Splitter | ApiWidget::SplitterX)
        )
    }
}

/// Interaction state shared across UI frames.
#[derive(Debug, Default)]
pub struct UiState {
    pub hovered: Option<WidgetId>,
    pub pressed: Option<WidgetId>,
    // Used by keyboard-focusable widgets in SPEC 07/10.
    pub focused: Option<WidgetId>,
    pub hover_since: Option<Instant>,
    pub cursor_pos: Option<[f32; 2]>,
    pub anims: AnimationMap,
    hits: Vec<HitRegion>,
}

// Wired into App in Steps 5–7.
impl UiState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the previous frame's hit-region buffer cleared for reuse so
    /// `RedrawRequested` avoids reallocating `Vec<HitRegion>` every frame.
    pub fn take_hits_scratch(&mut self) -> Vec<HitRegion> {
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();
        hits
    }

    /// Replaces the hit regions with those emitted during the latest layout
    /// pass (in draw order: topmost regions last).
    ///
    /// The hover follows the new layout: a list that scrolled, reordered or
    /// grew under a still pointer would otherwise keep lighting the widget
    /// that used to be there (often the row below). Returns whether the
    /// hovered widget changed, so the caller can draw once more.
    pub fn set_hits(&mut self, hits: Vec<HitRegion>, now: Instant) -> bool {
        self.hits = hits;
        let Some(pos) = self.cursor_pos else {
            return false;
        };
        let hit = self.hit_test(pos[0], pos[1]).cloned();
        let new_hovered = hit.as_ref().map(|h| h.id);
        if new_hovered == self.hovered {
            return false;
        }
        if let Some(old) = self.hovered {
            self.anims
                .set_target(AnimKey::Hover(old), 0.0, Duration::ZERO, now);
        }
        if let Some(id) = new_hovered
            && hit.as_ref().is_some_and(|h| h.enabled)
        {
            self.anims
                .set_target(AnimKey::Hover(id), 1.0, Duration::ZERO, now);
        }
        self.hovered = new_hovered;
        self.hover_since = new_hovered.map(|_| now);
        self.anims
            .set_target(AnimKey::TooltipFade, 0.0, Duration::ZERO, now);
        true
    }

    /// Replaces the hit regions without touching the hover (tests).
    /// The hit regions of the last frame.
    pub fn hits(&self) -> &[HitRegion] {
        &self.hits
    }

    #[cfg(test)]
    pub fn set_hits_for_test(&mut self, hits: Vec<HitRegion>) {
        self.hits = hits;
    }

    /// Finds the topmost hit region under `(x, y)`.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<&HitRegion> {
        self.hits.iter().rev().find(|h| h.rect.contains(x, y))
    }

    /// Returns the rectangle of the topmost registered hit region matching `id`.
    pub fn rect_of(&self, id: WidgetId) -> Option<Rect> {
        self.hits.iter().rev().find(|h| h.id == id).map(|h| h.rect)
    }

    /// Updates hover state on pointer motion.
    pub fn on_cursor_move(&mut self, pos: [f32; 2], now: Instant) -> PointerMoveOutcome {
        self.cursor_pos = Some(pos);
        let hit = self.hit_test(pos[0], pos[1]).cloned();
        let new_hovered = hit.as_ref().map(|h| h.id);
        let mut redraw = false;

        if new_hovered != self.hovered {
            if let Some(old) = self.hovered {
                self.anims
                    .set_target(AnimKey::Hover(old), 0.0, HOVER_ANIM_DURATION, now);
            }
            if let Some(new_id) = new_hovered
                && hit.as_ref().is_some_and(|h| h.enabled)
            {
                self.anims
                    .set_target(AnimKey::Hover(new_id), 1.0, HOVER_ANIM_DURATION, now);
            }
            self.hovered = new_hovered;
            self.hover_since = new_hovered.map(|_| now);
            self.anims
                .set_target(AnimKey::TooltipFade, 0.0, Duration::ZERO, now);
            redraw = true;
        }

        let cursor = hit.as_ref().map_or(CursorIcon::Default, |h| {
            if h.enabled {
                h.cursor
            } else {
                CursorIcon::Default
            }
        });
        PointerMoveOutcome {
            over_ui: hit.is_some(),
            redraw,
            cursor,
        }
    }

    /// Clears hover/press state when the cursor leaves the window.
    pub fn on_cursor_leave(&mut self, now: Instant) -> bool {
        self.cursor_pos = None;
        let had = self.hovered.is_some() || self.pressed.is_some();
        if let Some(old) = self.hovered.take() {
            self.anims
                .set_target(AnimKey::Hover(old), 0.0, HOVER_ANIM_DURATION, now);
        }
        self.pressed = None;
        self.hover_since = None;
        had
    }

    /// Handles a left mouse button press at `pos`. Returns `true` if a UI hit
    /// region consumed the press.
    pub fn on_mouse_down(&mut self, pos: [f32; 2], now: Instant) -> bool {
        self.cursor_pos = Some(pos);
        self.hover_since = None;
        self.anims
            .set_target(AnimKey::TooltipFade, 0.0, Duration::ZERO, now);
        if let Some(hit) = self.hit_test(pos[0], pos[1]) {
            if hit.enabled {
                self.pressed = Some(hit.id);
            }
            true
        } else {
            self.pressed = None;
            false
        }
    }

    /// Handles a left mouse button release at `pos`. Returns `Some(id)` when
    /// the release completes a click on an enabled widget.
    pub fn on_mouse_up(&mut self, pos: [f32; 2]) -> Option<WidgetId> {
        let pressed = self.pressed.take()?;
        let hit = self.hit_test(pos[0], pos[1])?;
        (hit.enabled && hit.id == pressed).then_some(pressed)
    }

    /// Hover animation factor (`0.0..=1.0`) for `id`.
    pub fn hover_t(&self, id: WidgetId, now: Instant) -> f32 {
        self.anims.value(AnimKey::Hover(id), 0.0, now)
    }

    /// Returns the hovered region and fade alpha (`0.0..=1.0`) if its tooltip
    /// should be visible at `now`.
    pub fn active_tooltip(&mut self, now: Instant) -> Option<(&HitRegion, f32)> {
        let hovered = self.hovered?;
        let since = self.hover_since?;
        if self.pressed.is_some() || now.saturating_duration_since(since) < TOOLTIP_DELAY {
            return None;
        }
        let idx = self
            .hits
            .iter()
            .rposition(|h| h.id == hovered && h.tooltip.is_some())?;
        self.anims
            .set_target(AnimKey::TooltipFade, 1.0, FADE_ANIM_DURATION, now);
        let alpha = self.anims.value(AnimKey::TooltipFade, 0.0, now);
        Some((&self.hits[idx], alpha))
    }

    /// Next instant when the UI needs a redraw (active animation or pending
    /// tooltip delay). Returns `None` when idle so the app uses 0 % CPU.
    pub fn next_frame_at(&mut self, now: Instant, frame_interval: Duration) -> Option<Instant> {
        self.anims.prune(now);
        if let Some(pace) = self.anims.pace(now, frame_interval) {
            return Some(now + pace);
        }
        if let (Some(hovered), Some(since)) = (self.hovered, self.hover_since)
            && self.pressed.is_none()
            && self
                .hits
                .iter()
                .any(|h| h.id == hovered && h.tooltip.is_some())
        {
            let show_at = since + TOOLTIP_DELAY;
            if now < show_at {
                return Some(show_at);
            }
        }
        None
    }
}

/// Computes a tooltip box anchored to `anchor`, clamped inside `viewport` with
/// `margin` px clearance from the window edges. Prefers below `anchor` and
/// flips above if it would overflow the bottom edge.
// Used when rendering tooltips in Steps 5–7.
pub fn place_tooltip(
    anchor: Rect,
    box_w: f32,
    box_h: f32,
    gap: f32,
    margin: f32,
    viewport: Rect,
) -> Rect {
    let below_y = anchor.bottom() + gap;
    let y = if below_y + box_h + margin <= viewport.bottom() {
        below_y
    } else {
        (anchor.y - gap - box_h).max(viewport.y + margin)
    };
    let ideal_x = anchor.x + (anchor.w - box_w) * 0.5;
    let min_x = viewport.x + margin;
    let max_x = (viewport.right() - margin - box_w).max(min_x);
    let x = ideal_x.clamp(min_x, max_x).round();
    Rect::new(x, y.round(), box_w, box_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(id: WidgetId, rect: Rect, enabled: bool, tooltip: Option<&str>) -> HitRegion {
        HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: tooltip.map(str::to_owned),
            enabled,
        }
    }

    #[test]
    fn hit_test_prefers_topmost_region_and_tracks_click() {
        let mut ui = UiState::new();
        let now = Instant::now();
        ui.set_hits_for_test(vec![
            region(
                WidgetId::StatusCwd,
                Rect::new(0.0, 0.0, 100.0, 30.0),
                true,
                None,
            ),
            region(
                WidgetId::ToastClose(1),
                Rect::new(50.0, 0.0, 30.0, 30.0),
                true,
                Some("Dismiss"),
            ),
        ]);

        let out = ui.on_cursor_move([60.0, 10.0], now);
        assert!(out.over_ui);
        assert!(out.redraw);
        assert_eq!(out.cursor, CursorIcon::Pointer);
        assert_eq!(ui.hovered, Some(WidgetId::ToastClose(1)));

        assert!(ui.on_mouse_down([60.0, 10.0], now));
        assert_eq!(ui.on_mouse_up([60.0, 10.0]), Some(WidgetId::ToastClose(1)));
    }

    #[test]
    fn disabled_widget_shows_default_cursor_and_does_not_click() {
        let mut ui = UiState::new();
        let now = Instant::now();
        ui.set_hits_for_test(vec![region(
            WidgetId::AppMenu,
            Rect::new(10.0, 4.0, 26.0, 26.0),
            false,
            Some("Not yet"),
        )]);

        let out = ui.on_cursor_move([20.0, 12.0], now);
        assert!(out.over_ui);
        assert_eq!(out.cursor, CursorIcon::Default);
        assert!(ui.on_mouse_down([20.0, 12.0], now));
        assert_eq!(ui.on_mouse_up([20.0, 12.0]), None);
    }

    #[test]
    fn tooltip_clamps_within_viewport_and_flips_above_bottom_bar() {
        let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
        // Top-right button: stays below, clamped to right margin.
        let r1 = place_tooltip(Rect::new(770.0, 4.0, 26.0, 26.0), 160.0, 28.0, 6.0, 8.0, vp);
        assert_eq!(r1.x, 632.0);
        assert_eq!(r1.y, 36.0);

        // Bottom status bar item: flips above anchor.
        let r2 = place_tooltip(
            Rect::new(10.0, 574.0, 100.0, 26.0),
            160.0,
            28.0,
            6.0,
            8.0,
            vp,
        );
        assert_eq!(r2.x, 8.0);
        assert_eq!(r2.y, 540.0);
    }

    #[test]
    fn idle_ui_schedules_no_wakeups() {
        let mut ui = UiState::new();
        let t0 = Instant::now();
        let interval = Duration::from_millis(16);
        assert_eq!(ui.next_frame_at(t0, interval), None);

        ui.set_hits_for_test(vec![region(
            WidgetId::StatusCwd,
            Rect::new(0.0, 0.0, 100.0, 26.0),
            false,
            Some("/home/user"),
        )]);
        ui.on_cursor_move([20.0, 10.0], t0);
        // Pending tooltip wakeup at t0 + 400 ms.
        assert_eq!(ui.next_frame_at(t0, interval), Some(t0 + TOOLTIP_DELAY));

        // Once tooltip has appeared and finished fading in, no more wakeups.
        let t_show = t0 + TOOLTIP_DELAY;
        assert!(ui.active_tooltip(t_show).is_some());
        let t_done = t_show + FADE_ANIM_DURATION;
        assert_eq!(ui.next_frame_at(t_done, interval), None);
    }

    #[test]
    fn animation_wakeup_is_fixed_to_the_last_frame() {
        let mut ui = UiState::default();
        let shown = Instant::now();
        let interval = Duration::from_millis(20);
        ui.anims
            .set_target(AnimKey::TooltipFade, 1.0, FADE_ANIM_DURATION, shown);
        // Asked again on a later wakeup, the deadline does not move.
        assert_eq!(ui.next_frame_at(shown, interval), Some(shown + interval));
        assert_eq!(ui.next_frame_at(shown, interval), Some(shown + interval));
        // A frame presented after the end stops the wakeups.
        assert_eq!(ui.next_frame_at(shown + FADE_ANIM_DURATION, interval), None);
    }
}
