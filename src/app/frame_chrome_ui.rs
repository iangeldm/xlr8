//! Draws what is around and over the windows: bars, panels, menus, dialogs.

use super::frame_ui::{Frame, FrameData, OverlaySpan, shown_activity, tab_icon};
use crate::extensions::ExtensionId;
use crate::ui::sidebar::ToolsTab;
use crate::ui::state::HitRegion;

use crate::bindings::Action;
use crate::history::unix_secs;
use crate::tabs::Tab;
use crate::ui::anim::AnimKey;
#[cfg(windows)]
use crate::ui::chrome;
use crate::ui::dock::DockSide;
use crate::ui::history_search::render_history_search;
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::motion::OverlayKind;
use crate::ui::scm::ScmView;
use crate::ui::scrollbars::{ScrollTarget, row_metrics};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::render_settings;
use crate::ui::sidebar::{self, SidebarParams, SidebarSection, SidebarTabItem};
use crate::ui::state::WidgetId;
use crate::ui::stats::{StatsData, render_stats_panel};
use crate::ui::surface::Surface;
use crate::ui::toast::render_toasts;
use crate::ui::topbar::{self, TabItem, TopbarParams};
use crate::ui::welcome::render_welcome;
use crate::ui::widgets::{Painter, ScrollMetrics};
use crate::ui::{design, palette, profile_menu, statusbar};

use super::{APP_NAME, App, Prompt, ai_ui, detach_ui, remote_ui, ssh_ui};

impl App {
    /// The top bar, or the title bar of a window of its own.
    pub(super) fn draw_top_bar(&mut self, f: &Frame, data: &FrameData, hits: &mut Vec<HitRegion>) {
        let Frame {
            now,
            ui_scale,
            viewport,
            work_insets,
            window_buttons,
            tabs_visible,
            ..
        } = *f;
        let FrameData {
            update_label,
            remote_name,
            session_windows,
            group_heads,
            active_group,
            tab_titles,
            ..
        } = data;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let active_tab = self.tabs.active();
        let bar_title = active_tab.map_or_else(|| APP_NAME.to_owned(), |t| t.display_title());
        let active_id = self.tabs.active_id();
        let renaming = match &self.prompt {
            Prompt::RenameTab { id, text } => Some((*id, text.as_str())),
            _ => None,
        };
        // The strip lists the sessions; with a file focused, the one it
        // goes under is the current one.
        let current_session = session_windows
            .iter()
            .find(|w| w.active)
            .map_or(active_id, |w| w.owner);
        let tab_items: Vec<TabItem<'_>> = self
            .tabs
            .tabs()
            .iter()
            .zip(tab_titles.iter())
            .filter(|(t, _)| !t.is_viewer())
            .map(|(t, title)| TabItem {
                id: t.id,
                title: title.as_str(),
                icon: tab_icon(t),
                brand: t.brand(),
                activity: shown_activity(t),
                attention: t.attention,
                active: Some(t.id) == current_session,
                renaming: renaming.and_then(|(rid, rtxt)| (rid == t.id).then_some(rtxt)),
                // Every group is in the strip, under its name when
                // there are several.
                group: group_heads
                    .iter()
                    .filter(|_| group_heads.len() > 1)
                    .find(|(first, ..)| *first == t.id)
                    .map(|(_, id, name, _)| topbar::TabGroup {
                        id: *id,
                        name,
                        active: Some(*id) == *active_group,
                    }),
            })
            .collect();
        let tab_bar_opacity = self.ui_state.anims.value(
            AnimKey::TabBarOpacity,
            if tabs_visible { 1.0 } else { 0.0 },
            now,
        );
        let topbar_params = TopbarParams {
            title: &bar_title,
            tabs: &tab_items,
            tab_bar_opacity,
            dragging_tab: self.tab_drag.as_ref().filter(|d| d.active).map(|d| d.id),
            drag_x: self
                .tab_drag
                .as_ref()
                .filter(|d| d.active)
                .map(|d| d.x - d.grab),
            now,
            window_buttons,
            menu_open: self.app_menu.is_some(),
            remote_live: remote_name.is_some(),
            menu_tip: &self.nav_tooltips.app_menu,
            update: update_label.as_deref(),
            extensions: Some((
                self.prompt.extensions_panel().is_some(),
                &self.nav_tooltips.extensions,
            )),
        };
        #[cfg(windows)]
        if let Some(snap) = &self.snap {
            let bar = Rect::new(0.0, 0.0, viewport.w, work_insets.top);
            let max = topbar_params
                .window_buttons
                .map(|_| chrome::window_buttons(bar)[1].1)
                .unwrap_or_default();
            snap.set_button(max);
        }
        if self.solo.is_none() {
            topbar::render_topbar(
                &topbar_params,
                &mut self.tab_bar,
                &mut self.ui_state,
                &self.settings.theme,
                viewport.w,
                work_insets.top,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
        }
        if let Some(kind) = self.solo {
            let tab = self.tabs.active();
            let (icon, brand, back) = match kind {
                detach_ui::DetachKind::Tools => (
                    Icon::Files,
                    None,
                    WidgetId::PanelClose(SidebarSection::Files),
                ),
                detach_ui::DetachKind::Tab(id) => (
                    tab.map_or(Icon::Terminal, tab_icon),
                    tab.filter(|t| !t.is_viewer()).and_then(Tab::brand),
                    WidgetId::Pane(id, crate::ui::mosaic::PanePart::Detach),
                ),
            };
            let bar = Rect::new(0.0, 0.0, viewport.w, work_insets.top);
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::window_bar::render(
                &mut p,
                &self.ui_state,
                hits,
                &crate::ui::window_bar::WindowBar {
                    title: &self.title,
                    icon,
                    brand,
                    focused: self.window_focused,
                    back,
                    buttons: window_buttons,
                },
                bar,
            );
        }
    }

    /// The side panels.
    pub(super) fn draw_side_panels(
        &mut self,
        f: &Frame,
        data: &FrameData,
        hits: &mut Vec<HitRegion>,
    ) {
        let Frame {
            now,
            ui_scale,
            viewport,
            work_insets,
            tools_solo,
            tools_away,
            alerts_count,
            right_panels_px,
            sidebar_sections,
            ..
        } = *f;
        let FrameData {
            left_panels,
            right_panels,
            session_windows,
            group_heads,
            active_group,
            tab_titles,
            ..
        } = data;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let active_id = self.tabs.active_id();
        let renaming = match &self.prompt {
            Prompt::RenameTab { id, text } => Some((*id, text.as_str())),
            _ => None,
        };
        let tab_cwds: Vec<Option<String>> = self
            .tabs
            .tabs()
            .iter()
            .map(|t| {
                t.cwd
                    .as_deref()
                    .map(|p| statusbar::abbreviate_cwd(p, self.home_dir.as_deref(), 28))
            })
            .collect();
        let sidebar_items: Vec<SidebarTabItem<'_>> = self
            .tabs
            .tabs()
            .iter()
            .zip(tab_titles.iter())
            .zip(tab_cwds.iter())
            .filter(|((t, _), _)| !t.is_viewer())
            .map(|((t, title), cwd_short)| SidebarTabItem {
                id: t.id,
                title: title.as_str(),
                cwd: cwd_short.as_deref(),
                git_branch: t.git_status.as_ref().map(|g| g.branch.as_str()),
                git_dirty: t.git_status.as_ref().is_some_and(|g| g.dirty),
                icon: tab_icon(t),
                brand: t.brand(),
                activity: shown_activity(t),
                attention: t.attention,
                active: Some(t.id) == active_id,
                renaming: renaming.and_then(|(rid, rtxt)| (rid == t.id).then_some(rtxt)),
                group_head: None,
            })
            .filter(|item| {
                // A session shows for its name, or for a file's.
                self.sidebar.matches(item.title, item.cwd, item.git_branch)
                    || session_windows.iter().any(|w| {
                        w.owner == Some(item.id) && self.sidebar.matches(&w.title, None, None)
                    })
            })
            .collect();
        // A header over each group's first row.
        let mut sidebar_items = sidebar_items;
        {
            let mut last = None;
            for item in &mut sidebar_items {
                let group = self.tabs.get(item.id).map(|t| t.group);
                if group != last
                    && let Some(g) = group
                    && let Some((_, _, name, count)) = group_heads.iter().find(|h| h.1 == g)
                {
                    item.group_head = Some(crate::ui::sidebar::GroupHead {
                        id: g,
                        name,
                        count: *count,
                        active: Some(g) == *active_group,
                    });
                }
                last = group;
            }
        }
        // Groups left with files only: their headers.
        let window_groups: Vec<crate::ui::sidebar::GroupHead<'_>> = self
            .groups
            .iter()
            .filter(|g| {
                session_windows
                    .iter()
                    .any(|w| w.owner.is_none() && w.group == g.id)
            })
            .map(|g| crate::ui::sidebar::GroupHead {
                id: g.id,
                name: &g.name,
                count: 0,
                active: Some(g.id) == *active_group,
            })
            .collect();
        // The tools tabs' shortcuts and the local servers count.
        let tools_tips: Vec<(ToolsTab, String)> = ToolsTab::shown(self.extensions)
            .map(|tab| {
                let keys = self
                    .settings
                    .keymap
                    .combo_label(tab.action(), crate::bindings::Platform::current());
                (tab, keys.unwrap_or_default())
            })
            .collect();
        let tools_servers = self.tabs.active().map_or(0, |t| t.ports.live());
        let new_group_tip = match self
            .settings
            .keymap
            .combo_label(Action::NewGroup, crate::bindings::Platform::current())
        {
            Some(keys) => format!("New group ({keys})"),
            None => "New group".to_owned(),
        };
        // The side panels (v0.16.0): left ones from the window's
        // left edge, right ones from its right edge, each side
        // clipped to its animated width.
        // The tools panel's rectangles belong to its own window
        // while it has one (v0.19.0).
        let draws = |side: DockSide| match side {
            DockSide::Left => self.reuse.draws(Surface::LeftPanels),
            DockSide::Right => self.reuse.draws(Surface::RightPanels),
        };
        // Those of a panel whose side is repeated stay.
        let starts = |sessions: bool| {
            let on = |panels: &[(SidebarSection, f32)]| {
                let is = |s: SidebarSection| (s == SidebarSection::Sessions) == sessions;
                panels.iter().any(|p| is(p.0))
            };
            match (on(left_panels), on(right_panels)) {
                (false, false) => true,
                (left, right) => left && draws(DockSide::Left) || right && draws(DockSide::Right),
            }
        };
        let (sessions_start, tools_start) = (starts(true), starts(false));
        if self.solo.is_none() && sessions_start {
            self.sidebar.begin_sessions_frame();
        }
        if !tools_away && tools_start {
            self.sidebar.begin_tools_frame();
        }
        self.panel_rects.clear();
        {
            let top = work_insets.top;
            let h = (viewport.h - top).max(0.0);
            let sides = [
                (
                    DockSide::Left,
                    &left_panels,
                    Rect::new(0.0, top, work_insets.left, h),
                ),
                (
                    DockSide::Right,
                    &right_panels,
                    Rect::new(viewport.w - right_panels_px, top, right_panels_px, h),
                ),
            ];
            for (side, panels, clip) in sides {
                let surface = match side {
                    DockSide::Left => Surface::LeftPanels,
                    DockSide::Right => Surface::RightPanels,
                };
                let again = self.reuse.draws(surface);
                let (from, first) = (self.ui_draw.mark(), hits.len());
                if !again {
                    self.reuse.repeat(surface, &mut self.ui_draw, hits);
                }
                let mut edge = match side {
                    DockSide::Left => 0.0,
                    DockSide::Right => viewport.w,
                };
                for &(section, width) in panels.iter() {
                    let w = (width * ui_scale).round();
                    let rect = match side {
                        DockSide::Left => {
                            let r = Rect::new(edge, top, w, h);
                            edge += w;
                            r
                        }
                        DockSide::Right => {
                            edge -= w;
                            Rect::new(edge, top, w, h)
                        }
                    };
                    self.panel_rects.push((section, rect));
                    if !again {
                        continue;
                    }
                    let (scm_ai, scm_busy, scm_busy_label) = ai_ui::scm_progress(
                        self.extensions.contains(ExtensionId::AiCommit),
                        self.ai_generating.is_some(),
                        &self.settings.config.source_control.ai.model,
                        self.ai_key_status.as_ref(),
                        &self.scm_pending,
                    );
                    let params = SidebarParams {
                        tabs: &sidebar_items,
                        windows: session_windows,
                        window_groups: &window_groups,
                        section,
                        rect,
                        side,
                        clip,
                        dragging_tab: self
                            .sidebar_tab_drag
                            .as_ref()
                            .filter(|d| d.active)
                            .map(|d| d.id),
                        drag_y: self
                            .sidebar_tab_drag
                            .as_ref()
                            .filter(|d| d.active)
                            .map(|d| d.y - d.grab),
                        search_focused: matches!(self.prompt, Prompt::SidebarSearch)
                            && self.sidebar.section == section,
                        sections: sidebar_sections,
                        scm_focused: matches!(self.prompt, Prompt::ScmList),
                        project_search_focused: matches!(self.prompt, Prompt::ProjectSearch),
                        scm_busy: &scm_busy,
                        scm_busy_label,
                        scm_message_focused: matches!(self.prompt, Prompt::ScmMessage),
                        scm_info: self.repo_info.as_ref(),
                        scm_ai: &scm_ai,
                        changes: match (&self.changes, self.changes_answered) {
                            (_, false) => ScmView::Unknown,
                            (None, true) => ScmView::NotRepo,
                            (Some(changes), true) => ScmView::Repo(changes),
                        },
                        changes_count: self.changes.as_ref().map_or(0, |c| c.files.len()),
                        merged: self.dock.merged,
                        tools: (section == SidebarSection::Files).then_some(self.tools_tab),
                        detached: self.solo == Some(detach_ui::DetachKind::Tools),
                        tools_tips: &tools_tips,
                        search_tip: &self.nav_tooltips.project_search,
                        api_focused: matches!(self.prompt, Prompt::ApiTree),
                        #[cfg(feature = "sql")]
                        sql_focused: matches!(self.prompt, Prompt::SqlTree),
                        servers_count: tools_servers,
                        alerts_count,
                        sessions_tip: &self.nav_tooltips.sessions,
                        new_group_tip: &new_group_tip,
                        now,
                    };
                    let panel_zoom = match params.section {
                        SidebarSection::Sessions => self.settings.config.layout.sessions_zoom,
                        _ => self.settings.config.layout.tools_zoom,
                    };
                    sidebar::render_panel(
                        &params,
                        &mut self.sidebar,
                        &mut self.ui_state,
                        &self.settings.theme,
                        ui_scale * panel_zoom,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        hits,
                    );
                }
                if tools_solo {
                    // The window's own border resizes it.
                    hits.retain(|h| !matches!(h.id, WidgetId::PanelResize(_)));
                }
                self.reuse
                    .drawn(surface, from, first, &mut self.ui_draw, hits.len());
            }
        }
    }

    /// The status line.
    pub(super) fn draw_status_bar(&mut self, f: &Frame, hits: &mut Vec<HitRegion>) {
        let Frame {
            ui_scale,
            viewport,
            work_insets,
            statusbar_h_px,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let active_tab = self.tabs.active();
        let cwd_path = active_tab.and_then(|t| t.cwd.as_deref());
        let active_profile = if self.bench.is_some() {
            None
        } else {
            active_tab.map(|t| &t.profile)
        };
        let profile_name = active_profile.map_or(APP_NAME, |p| p.name.as_str());
        let git_status = active_tab.and_then(|t| t.git_status.as_ref());
        // The status line, under the terminal between the panels.
        let status_rect = Rect::new(
            work_insets.left,
            viewport.h - statusbar_h_px,
            (viewport.w - work_insets.left - work_insets.right).max(0.0),
            statusbar_h_px,
        );
        if self.solo.is_none() {
            statusbar::render_statusbar(
                active_profile,
                profile_name,
                cwd_path,
                self.home_dir.as_deref(),
                git_status,
                self.scm_pending
                    .iter()
                    .find(|p| !p.optimistic && !p.label.is_empty())
                    .map(|p| {
                        (
                            p.label,
                            self.scm_pending.iter().any(|p| p.network.is_some()),
                        )
                    }),
                self.settings
                    .config
                    .ui
                    .show_app_usage
                    .then_some(self.app_usage)
                    .flatten(),
                self.tabs
                    .active()
                    .and_then(|t| t.session.ssh())
                    .map_or(0, |ssh| ssh.forwards.len()),
                &self.settings.config.layout.status_bar.items,
                &self.settings.theme,
                status_rect,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
                self.ui_state.hovered,
            );
        }
    }

    /// The browser and the floating explorer.
    pub(super) fn draw_floats(&mut self, f: &Frame, data: &FrameData, hits: &mut Vec<HitRegion>) {
        let Frame {
            now,
            ui_scale,
            viewport,
            browser_shown,
            browser_float_px,
            explorer_float_px,
            ..
        } = *f;
        let FrameData {
            browser_servers, ..
        } = data;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        // The browser panel (docked under the floats) and the
        // floating panels, the front one last (SPEC 14).
        self.browser_layout = Default::default();
        self.explorer_float_rect = Rect::default();
        let browser_docked =
            browser_shown && self.browser.mode == crate::ui::float::PanelMode::Docked;
        let order = if self.float_front == crate::ui::float::PanelKind::Browser {
            [
                crate::ui::float::PanelKind::Explorer,
                crate::ui::float::PanelKind::Browser,
            ]
        } else {
            [
                crate::ui::float::PanelKind::Browser,
                crate::ui::float::PanelKind::Explorer,
            ]
        };
        let draw_order: Vec<(crate::ui::float::PanelKind, Option<Rect>)> = std::iter::once((
            crate::ui::float::PanelKind::Browser,
            (browser_docked && !self.sidebar.tools_body.is_empty())
                .then_some(self.sidebar.tools_body),
        ))
        .chain(order.into_iter().map(|kind| match kind {
            crate::ui::float::PanelKind::Browser => (kind, browser_float_px),
            crate::ui::float::PanelKind::Explorer => (kind, explorer_float_px),
        }))
        .collect();
        for (kind, rect) in draw_order {
            let Some(rect) = rect else {
                continue;
            };
            self.ui_draw.finish_layer();
            match kind {
                crate::ui::float::PanelKind::Browser => {
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    let params = crate::ui::browser_panel::BrowserParams {
                        state: &self.browser,
                        servers: browser_servers,
                        area: rect,
                        embedded: self.browser.mode == crate::ui::float::PanelMode::Docked,
                    };
                    self.browser_layout = crate::ui::browser_panel::render_browser(
                        &mut p,
                        &params,
                        &self.ui_state,
                        hits,
                        viewport,
                    );
                }
                crate::ui::float::PanelKind::Explorer => {
                    let (scm_ai, scm_busy, scm_busy_label) = ai_ui::scm_progress(
                        self.extensions.contains(ExtensionId::AiCommit),
                        self.ai_generating.is_some(),
                        &self.settings.config.source_control.ai.model,
                        self.ai_key_status.as_ref(),
                        &self.scm_pending,
                    );
                    let params = SidebarParams {
                        tabs: &[],
                        windows: &[],
                        window_groups: &[],
                        section: SidebarSection::Files,
                        rect,
                        side: crate::ui::dock::DockSide::Left,
                        clip: viewport,
                        dragging_tab: None,
                        drag_y: None,
                        search_focused: matches!(self.prompt, Prompt::FloatSearch),
                        sections: &[SidebarSection::Files, SidebarSection::Changes],
                        scm_focused: matches!(self.prompt, Prompt::ScmList),
                        project_search_focused: matches!(self.prompt, Prompt::ProjectSearch),
                        scm_busy: &scm_busy,
                        scm_busy_label,
                        scm_message_focused: matches!(self.prompt, Prompt::ScmMessage),
                        scm_info: self.repo_info.as_ref(),
                        scm_ai: &scm_ai,
                        changes: match (&self.changes, self.changes_answered) {
                            (_, false) => ScmView::Unknown,
                            (None, true) => ScmView::NotRepo,
                            (Some(changes), true) => ScmView::Repo(changes),
                        },
                        changes_count: self.changes.as_ref().map_or(0, |c| c.files.len()),
                        merged: false,
                        tools: None,
                        detached: false,
                        tools_tips: &[],
                        search_tip: &self.nav_tooltips.project_search,
                        api_focused: false,
                        #[cfg(feature = "sql")]
                        sql_focused: false,
                        servers_count: 0,
                        alerts_count: 0,
                        sessions_tip: "",
                        new_group_tip: "",
                        now,
                    };
                    sidebar::render_explorer_float(
                        &params,
                        &mut self.sidebar,
                        &mut self.ui_state,
                        &self.settings.theme,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        hits,
                        rect,
                        viewport,
                    );
                    self.explorer_float_rect = rect;
                }
            }
            self.ui_draw.finish_layer();
        }
    }

    /// What goes over the windows and under every menu: the settings, the SSH
    /// bars and the toasts.
    pub(super) fn draw_over_panes(
        &mut self,
        f: &Frame,
        data: &FrameData,
        hits: &mut Vec<HitRegion>,
    ) {
        let Frame {
            now,
            ui_scale,
            viewport,
            work_insets,
            statusbar_h_px,
            ..
        } = *f;
        let FrameData { settings_ctx, .. } = data;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if let crate::shutdown::ShutdownState::Stopping { busy, .. } = &self.shutdown {
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            Self::draw_shutdown_strip(&mut p, viewport, statusbar_h_px, busy.len());
        }
        if let Some(state) = &mut self.settings_ui {
            // The terminals' place, between the side panels, as the
            // Stats view (v0.19.0): the top bar, the panels and the
            // status line stay in use.
            let settings_area = Rect::new(
                work_insets.left,
                work_insets.top,
                (viewport.w - work_insets.left - work_insets.right).max(0.0),
                (viewport.h - work_insets.top - work_insets.bottom).max(0.0),
            );
            // The SSH page reads `~/.ssh/config` when it shows
            // (SPEC 36).
            if state.page == SettingsPage::Ssh && !state.ssh.requested {
                state.ssh.requested = true;
                crate::ssh::spawn_scan(
                    self.settings.config.ssh.clone(),
                    self.home_dir.clone(),
                    self.proxy.clone(),
                );
            }
            render_settings(
                state,
                settings_ctx,
                &self.ui_state,
                &self.settings.theme,
                settings_area,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let content = state.content_rect;
            let metrics = ScrollMetrics {
                content: content.h + state.max_scroll,
                view: content.h,
                offset: state.scroll,
            };
            self.scrollbars
                .draw(&mut p, ScrollTarget::Settings, content, metrics, now);
        }
        // The bars of the SSH tabs that are not connected (SPEC 36),
        // away from the cursor so the last message stays readable.
        if self.settings_ui.is_none()
            && !matches!(
                self.prompt,
                Prompt::Stats(_)
                    | Prompt::Extensions(_)
                    | Prompt::ExtensionConfirm(_)
                    | Prompt::Welcome(_)
            )
        {
            for pane in &self.mosaic.panes {
                let Some(tab) = self.tabs.get(pane.id) else {
                    continue;
                };
                let Some(ssh) = tab.session.ssh().filter(|_| tab.view.is_terminal()) else {
                    continue;
                };
                let on = self.extensions.contains(ExtensionId::Ssh);
                let Some(bar) = ssh_ui::bar_for(ssh.state(), &ssh.target.host, on) else {
                    continue;
                };
                let low = {
                    use alacritty_terminal::grid::Dimensions;
                    let term = tab.session.term().lock();
                    term.grid().cursor.point.line.0 as usize * 2 >= term.screen_lines()
                };
                self.ui_draw.finish_layer();
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                ssh_ui::draw_bar(
                    &mut p,
                    &self.ui_state,
                    hits,
                    pane.id,
                    &bar,
                    pane.content,
                    low,
                );
            }
        }
    }

    /// The handle under the pointer, over the panels it parts and under every
    /// menu and dialog.
    pub(super) fn draw_handle(&mut self, f: &Frame, hits: &[HitRegion]) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let handle = self.ui_state.pressed.or(self.ui_state.hovered);
        if let Some(id) = handle.filter(|id| id.is_resize_handle())
            && let Some(rect) = hits.iter().rev().find(|h| h.id == id).map(|h| h.rect)
        {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                f.ui_scale,
            );
            crate::ui::widgets::resize_handle(&mut p, rect, f.viewport);
            self.ui_draw.finish_layer();
        }
    }

    pub(super) fn draw_toasts(&mut self, f: &Frame, hits: &mut Vec<HitRegion>) {
        let Frame {
            now,
            ui_scale,
            viewport,
            work_insets,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if self.solo.is_none() {
            render_toasts(
                &self.toasts,
                &self.ui_state,
                &self.settings.theme,
                Rect::new(
                    0.0,
                    0.0,
                    (viewport.w - work_insets.right).max(1.0),
                    viewport.h,
                ),
                work_insets.bottom,
                ui_scale,
                now,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
        }
    }

    /// The menus and the views that open over the windows.
    pub(super) fn draw_prompt_menus(
        &mut self,
        f: &Frame,
        hits: &mut Vec<HitRegion>,
        overlay_drawn: &mut Option<OverlaySpan>,
    ) {
        let Frame {
            now,
            ui_scale,
            viewport,
            insets,
            work_insets,
            hovered_widget,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if let Prompt::BrowserMenu(menu) = &mut self.prompt {
            let urls = self
                .tabs
                .active()
                .map(|t| t.ports.urls.clone())
                .unwrap_or_default();
            let from = self.ui_draw.mark();
            crate::ui::browser_menu::render_browser_menu(
                menu,
                &urls,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::ContextMenu(menu) = &mut self.prompt {
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::Forwards(menu) = &mut self.prompt {
            let ssh = self.tabs.get(menu.tab).and_then(|t| t.session.ssh());
            if let Some(ssh) = ssh {
                let stale = ssh_ui::forwards_changed(&self.settings.config, ssh);
                let from = self.ui_draw.mark();
                crate::ui::forwards_menu::render(
                    menu,
                    &ssh.forwards,
                    stale,
                    &self.ui_state,
                    &self.settings.theme,
                    viewport,
                    ui_scale,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    hits,
                );
                *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
            }
        }
        if let Prompt::ProfileMenu(menu) = &mut self.prompt {
            let from = self.ui_draw.mark();
            profile_menu::render_profile_menu(
                menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ProfileMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::HistorySearch(state) = &mut self.prompt {
            let from = self.ui_draw.mark();
            let bounds = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (self.editor_area.y - insets.top).max(0.0),
            );
            render_history_search(
                state,
                self.suggest.history(),
                unix_secs(std::time::SystemTime::now()),
                self.editor_area,
                bounds,
                &self.ui_state,
                &self.settings.theme,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            {
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                let row_h = p.s(design::metric_row_compact_h());
                let metrics = row_metrics(
                    state.results_len(),
                    crate::ui::history_search::MAX_VISIBLE_ROWS,
                    state.scroll,
                    row_h,
                );
                self.scrollbars.draw(
                    &mut p,
                    ScrollTarget::HistorySearch,
                    state.rect,
                    metrics,
                    now,
                );
            }
            *overlay_drawn = Some((OverlayKind::HistorySearch, from, self.ui_draw.mark()));
        }
        if let Some(state) = self.prompt.extensions_panel_mut() {
            let states = crate::ui::extensions::States {
                on: self.extensions,
                turning_off: self.extensions_ending.with(self.extensions_stopping),
                stopping: self.extensions_stopping,
                installing: super::extensions_ui::installing(&self.tools),
            };
            let area = Rect::new(
                work_insets.left,
                work_insets.top,
                (viewport.w - work_insets.left - work_insets.right).max(0.0),
                (viewport.h - work_insets.top).max(0.0),
            );
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let (ui, tools) = (&self.ui_state, &self.tools);
            let usage = self.extensions_usage.last.as_ref();
            crate::ui::extensions::render(&mut p, ui, hits, state, states, usage, tools, area);
            let metrics = ScrollMetrics {
                content: state.detail_rect.h + state.detail_max_scroll,
                view: state.detail_rect.h,
                offset: state.detail_scroll,
            };
            let target = ScrollTarget::Extensions;
            self.scrollbars
                .draw(&mut p, target, state.detail_rect, metrics, now);
        }
        if let Prompt::Stats(state) = &mut self.prompt {
            let from = self.ui_draw.mark();
            let wall = std::time::SystemTime::now();
            let data = StatsData {
                stats: &self.stats,
                ai: self.ai_stats.as_ref(),
                ai_scanning: self.ai_scanning,
                home: self.home_dir.as_deref(),
                now_secs: i64::try_from(unix_secs(wall)).unwrap_or(i64::MAX),
                offset: crate::localtime::local_offset_secs(wall),
            };
            // The terminal's place, between the side panels.
            let stats_area = Rect::new(
                work_insets.left,
                work_insets.top,
                (viewport.w - work_insets.left - work_insets.right).max(0.0),
                (viewport.h - work_insets.top).max(0.0),
            );
            render_stats_panel(
                state,
                &data,
                hovered_widget,
                &self.settings.theme,
                stats_area,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            {
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                let metrics = ScrollMetrics {
                    content: state.body_rect.h + state.max_scroll,
                    view: state.body_rect.h,
                    offset: state.scroll,
                };
                self.scrollbars
                    .draw(&mut p, ScrollTarget::Stats, state.body_rect, metrics, now);
            }
            *overlay_drawn = Some((OverlayKind::Stats, from, self.ui_draw.mark()));
        }
        if let Prompt::BranchPicker(picker) = &mut self.prompt {
            crate::ui::scm::branch_picker::render_picker(
                picker,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
        }
    }

    /// The palette and the welcome screen.
    pub(super) fn draw_palette_and_welcome(
        &mut self,
        f: &Frame,
        hits: &mut Vec<HitRegion>,
        overlay_drawn: &mut Option<OverlaySpan>,
    ) {
        let Frame {
            now,
            ui_scale,
            viewport,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if let Prompt::Palette(palette) = &mut self.prompt {
            let from = self.ui_draw.mark();
            palette::render_palette(
                palette,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            {
                let mut p = Painter::new(
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                    &self.settings.theme,
                    ui_scale,
                );
                let row_h = p.s(design::metric_row_h());
                let metrics = row_metrics(
                    palette.filtered.len(),
                    palette::MAX_VISIBLE_ROWS,
                    palette.scroll,
                    row_h,
                );
                self.scrollbars.draw(
                    &mut p,
                    ScrollTarget::Palette,
                    palette.list_rect,
                    metrics,
                    now,
                );
            }
            *overlay_drawn = Some((OverlayKind::Palette, from, self.ui_draw.mark()));
        }
        if let Prompt::Welcome(state) = &mut self.prompt {
            let from = self.ui_draw.mark();
            render_welcome(
                state,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::Welcome, from, self.ui_draw.mark()));
        }
    }

    /// The dialogs that ask before doing something, and the phone's chip.
    pub(super) fn draw_dialogs(&mut self, f: &Frame, data: &FrameData, hits: &mut Vec<HitRegion>) {
        let Frame {
            ui_scale,
            viewport,
            insets,
            phone_sized,
            ..
        } = *f;
        let FrameData { remote_name, .. } = data;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if let Prompt::CloseConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::close_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        // «Sized for iPhone», and the indicator of a window without
        // a title bar.
        if let Some(name) = &remote_name
            && (self.solo.is_some() || phone_sized.is_some())
        {
            self.ui_draw.finish_layer();
            let fallback = Rect::new(
                insets.left,
                insets.top,
                (viewport.w - insets.left - insets.right).max(0.0),
                (viewport.h - insets.top - insets.bottom).max(0.0),
            );
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let shown = self.tabs.active().map(|t| t.group);
            let sized = phone_sized
                .and_then(|id| self.tabs.get(id))
                .filter(|t| Some(t.group) == shown);
            if let Some(tab) = sized {
                let area = self
                    .mosaic
                    .panes
                    .iter()
                    .find(|pane| pane.id == tab.id)
                    .map_or(fallback, |pane| pane.content);
                remote_ui::draw_chip(
                    &mut p,
                    &self.ui_state,
                    hits,
                    area,
                    &format!("Sized for {name}"),
                    "Take back",
                    WidgetId::RemoteTakeBack,
                );
            } else if self.solo.is_some() {
                remote_ui::draw_chip(
                    &mut p,
                    &self.ui_state,
                    hits,
                    fallback,
                    name,
                    "Remote",
                    WidgetId::RemoteIndicator,
                );
            }
        }
        if let Prompt::RemoteConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        if let Prompt::KillConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        if let Prompt::ScmConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        if let Prompt::FilesConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        if let Prompt::ExtensionConfirm(confirm) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let dialog = &confirm.dialog;
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
            let focused = WidgetId::ConfirmButton(confirm.focus);
            if let Some(hit) = hits.iter().rev().find(|h| h.id == focused) {
                let radius = p.s(crate::ui::design::radius_md());
                crate::ui::widgets::focus_ring(&mut p, hit.rect, radius, viewport);
            }
        }
        if let Prompt::ApiConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
    }

    /// The dialogs and the menus of SQL, the API client, the settings and the app.
    pub(super) fn draw_section_menus(
        &mut self,
        f: &Frame,
        hits: &mut Vec<HitRegion>,
        overlay_drawn: &mut Option<OverlaySpan>,
    ) {
        let Frame {
            ui_scale, viewport, ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        #[cfg(feature = "sql")]
        if let Prompt::SqlConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlPassword(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::sql::dialog::draw(&mut p, dialog, &self.ui_state, hits, viewport);
        }
        if let Prompt::SettingsMenu(menu) = &mut self.prompt {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlMenu(menu) = &mut self.prompt {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        let api_dialog = match &mut self.prompt {
            Prompt::ApiDialog(d) => Some(d),
            _ => self.api_dialog_behind.as_mut(),
        };
        if let Some(d) = api_dialog {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::api::environments::draw(
                &mut p,
                &mut d.dialog,
                &self.ui_state,
                hits,
                viewport,
            );
        }
        if let Prompt::ApiMenu(menu) = &mut self.prompt {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                &mut menu.menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
        if let Prompt::EditorConfirm(dialog) = &self.prompt {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            crate::ui::confirm_dialog::render(&mut p, &self.ui_state, hits, viewport, dialog);
        }
        if let Some(menu) = &mut self.app_menu {
            self.ui_draw.finish_layer();
            let from = self.ui_draw.mark();
            crate::ui::context_menu::render_context_menu(
                menu,
                &self.ui_state,
                &self.settings.theme,
                viewport,
                ui_scale,
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                hits,
            );
            *overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
        }
    }

    /// Where a detached window docks if it is dropped.
    pub(super) fn draw_drop_zone(&mut self, f: &Frame) {
        let Frame {
            ui_scale,
            viewport,
            drop_zone,
            ..
        } = *f;
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if let Some((zone, hot)) = drop_zone {
            self.ui_draw.finish_layer();
            let mut p = Painter::new(
                renderer,
                &mut self.text_cache,
                &mut self.ui_draw,
                &self.settings.theme,
                ui_scale,
            );
            let t = *p.tokens();
            let fill = if hot {
                crate::ui::layout::rgba(t.accent_soft, 1.0)
            } else {
                crate::ui::layout::rgba(t.surface, 0.92)
            };
            let line = if hot {
                crate::ui::layout::rgba(t.accent, 1.0)
            } else {
                crate::ui::layout::rgba(t.border, 1.0)
            };
            let radius = p.s(crate::ui::design::radius_lg());
            p.rect(zone, fill, Some(line), radius, viewport);
            let label = p.styled(
                "Drop here to dock",
                crate::ui::design::LABEL_STRONG,
                Some(zone.w),
            );
            let fg = p.fg(1.0);
            p.emit_centered_y(
                &label,
                zone.x + ((zone.w - label.width) * 0.5).floor(),
                zone.y,
                zone.h,
                fg,
                viewport,
            );
        }
    }
}
