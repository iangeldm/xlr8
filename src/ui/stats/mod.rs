//! The Stats view (SPEC 09; three sections since SPEC 39): not a dialog but
//! a view that takes the terminal's place between the side panels, like the
//! settings screen. A navigation column on the left, the section on the
//! right with vertical scroll; every value shows its details in a tooltip
//! on hover. Read-only.

mod ai;
mod commands;
mod modules;
mod overview;

pub use modules::{RING_MAX, RING_STEPS, ring_mask};

use std::path::Path;
use std::time::Duration;

use winit::window::CursorIcon;

use crate::config::theme::Theme;
use crate::history::ai_usage::AiStats;
use crate::history::stats::Stats;
use crate::renderer::Renderer;

use super::design::*;
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, WidgetId};
use super::text::TextCache;
use super::widgets::{self, Painter};

const TOP_N: usize = 10;
const DAYS: i64 = 14;

/// A section of the Stats view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatsPage {
    #[default]
    Overview,
    Commands,
    Ai,
}

impl StatsPage {
    pub const ALL: [StatsPage; 3] = [StatsPage::Overview, StatsPage::Commands, StatsPage::Ai];

    pub fn title(self) -> &'static str {
        match self {
            StatsPage::Overview => "Overview",
            StatsPage::Commands => "Commands",
            StatsPage::Ai => "AI",
        }
    }

    fn description(self) -> &'static str {
        match self {
            StatsPage::Overview => "Commands run in xlr8 and the time spent in it.",
            StatsPage::Commands => "What runs most, where, and what takes longest.",
            StatsPage::Ai => {
                "Tokens, estimated cost and active time of the AI agents, read from their local logs."
            }
        }
    }

    fn icon(self) -> Icon {
        match self {
            StatsPage::Overview => Icon::Chart,
            StatsPage::Commands => Icon::SquareTerminal,
            StatsPage::Ai => Icon::Monitor,
        }
    }

    fn index(self) -> u8 {
        StatsPage::ALL.iter().position(|&p| p == self).unwrap_or(0) as u8
    }

    pub fn from_index(i: u8) -> Self {
        StatsPage::ALL
            .get(usize::from(i))
            .copied()
            .unwrap_or_default()
    }
}

/// A tab of the AI section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiTab {
    #[default]
    Usage,
    Models,
    Tasks,
}

impl AiTab {
    pub const ALL: [AiTab; 3] = [AiTab::Usage, AiTab::Models, AiTab::Tasks];

    fn title(self) -> &'static str {
        match self {
            AiTab::Usage => "Usage",
            AiTab::Models => "Models",
            AiTab::Tasks => "Tasks",
        }
    }

    fn description(self) -> &'static str {
        match self {
            AiTab::Usage => "When and with which agent the tokens were used.",
            AiTab::Models => "Every model used, its tokens and its estimated cost.",
            AiTab::Tasks => {
                "A task is a prompt sent to an agent: compare how many you ran with what they cost."
            }
        }
    }
}

/// Interactive state of the open view.
#[derive(Debug, Clone, Default)]
pub struct StatsPanelState {
    pub page: StatsPage,
    pub ai_tab: AiTab,
    /// Page scroll in physical pixels.
    pub scroll: f32,
    pub max_scroll: f32,
    /// The whole view.
    pub modal_rect: Rect,
    /// The scrolling page (its scrollbar).
    pub body_rect: Rect,
    /// The navigation column scrolls in a window too short for it.
    pub nav_scroll: f32,
    pub nav_rect: Rect,
    pub nav_max_scroll: f32,
}

impl StatsPanelState {
    /// Scrolls the navigation column by `delta` pixels.
    pub fn scroll_nav_by(&mut self, delta: f32) -> bool {
        let next = (self.nav_scroll + delta).clamp(0.0, self.nav_max_scroll);
        if (next - self.nav_scroll).abs() < 0.5 {
            return false;
        }
        self.nav_scroll = next;
        true
    }

    /// Scrolls the page by `delta` pixels; returns whether it moved.
    pub fn scroll_by(&mut self, delta: f32) -> bool {
        let next = (self.scroll + delta).clamp(0.0, self.max_scroll);
        if (next - self.scroll).abs() < 0.5 {
            return false;
        }
        self.scroll = next;
        true
    }

    /// Shows `page` from its top.
    pub fn select(&mut self, page: StatsPage) {
        if self.page != page {
            self.page = page;
            self.scroll = 0.0;
        }
    }

    /// Shows the section `delta` places away, around the ends.
    pub fn step_page(&mut self, delta: isize) {
        let n = StatsPage::ALL.len() as isize;
        let next = (self.page.index() as isize + delta).rem_euclid(n);
        self.select(StatsPage::from_index(next as u8));
    }

    pub fn select_tab(&mut self, i: u8) {
        self.ai_tab = AiTab::ALL
            .get(usize::from(i))
            .copied()
            .unwrap_or(self.ai_tab);
    }

    /// Moves between the tabs of the AI section; the ends stop it. Returns
    /// whether it changed.
    pub fn step_tab(&mut self, delta: isize) -> bool {
        if self.page != StatsPage::Ai {
            return false;
        }
        let at = AiTab::ALL.iter().position(|&t| t == self.ai_tab);
        let next = at.unwrap_or(0) as isize + delta;
        let Some(tab) = usize::try_from(next)
            .ok()
            .and_then(|i| AiTab::ALL.get(i).copied())
        else {
            return false;
        };
        self.ai_tab = tab;
        true
    }
}

/// Success rate in percent over finished commands; `None` when empty.
pub fn success_rate(stats: &Stats) -> Option<f64> {
    let t = &stats.totals;
    (t.executed > 0).then_some(t.succeeded as f64 * 100.0 / t.executed as f64)
}

/// Mean duration of the finished commands; `None` when empty.
pub fn average_duration(stats: &Stats) -> Option<Duration> {
    let t = &stats.totals;
    (t.executed > 0).then(|| Duration::from_millis(t.total_duration_ms / t.executed))
}

/// `2h 05m`, `12m`, `45s`.
pub fn format_active(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{secs}s")
    }
}

/// `~/…` for paths under `home`.
fn abbreviate(path: &str, home: Option<&Path>) -> String {
    if let Some(home) = home.map(crate::history::json_path::to_json)
        && !home.is_empty()
        && let Some(rest) = path.strip_prefix(home.as_str())
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return format!("~{rest}");
    }
    path.to_owned()
}

/// What a page draws with: the painter, its clip, the hit regions and the
/// hovered widget, and the next id for a value with details.
struct Ctx<'p, 'a> {
    p: &'p mut Painter<'a>,
    clip: Rect,
    hits: &'p mut Vec<HitRegion>,
    hovered: Option<WidgetId>,
    next_id: u32,
}

impl Ctx<'_, '_> {
    /// Registers `rect` with a tooltip; returns whether it is hovered.
    fn detail(&mut self, rect: Rect, tooltip: String) -> bool {
        let id = WidgetId::StatsItem(self.next_id);
        self.next_id += 1;
        let r = rect.intersect(self.clip);
        if !r.is_empty() {
            self.hits.push(HitRegion {
                id,
                rect: r,
                cursor: CursorIcon::Default,
                tooltip: Some(tooltip),
                enabled: false,
            });
        }
        self.hovered == Some(id)
    }

    fn muted(&self) -> [f32; 4] {
        rgba(self.p.tokens().text_muted, 1.0)
    }
}

/// Everything the view shows.
pub struct StatsData<'a> {
    pub stats: &'a Stats,
    pub ai: Option<&'a AiStats>,
    pub ai_scanning: bool,
    pub home: Option<&'a Path>,
    pub now_secs: i64,
    pub offset: i32,
}

/// Draws the Stats view in `area` (the terminal's place between the side
/// panels): the background, the navigation column, the close button and
/// the selected page with its scroll.
#[allow(clippy::too_many_arguments)]
pub fn render_stats_panel(
    state: &mut StatsPanelState,
    data: &StatsData<'_>,
    ui_hovered: Option<WidgetId>,
    theme: &Theme,
    area: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if area.w <= 0.0 || area.h <= 0.0 {
        state.modal_rect = Rect::default();
        return;
    }
    out.finish_layer();
    let mut painter = Painter::new(renderer, text_cache, out, theme, scale);
    let p = &mut painter;
    let t = *p.tokens();
    state.modal_rect = area;
    p.rect(area, rgba(theme.background, 1.0), None, 0.0, area);
    let area = p.view_frame(area);
    state.modal_rect = area;
    hits.push(HitRegion {
        id: WidgetId::StatsPanel,
        rect: area,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });

    // Navigation column.
    let nav_w = p.s(STATS_NAV_W).min(area.w * 0.4);
    let nav = Rect::new(area.x, area.y, nav_w, area.h);
    let line = p.hairline();
    p.rect(
        Rect::new(nav.right() - line, nav.y, line, nav.h),
        rgba(t.border, 1.0),
        None,
        0.0,
        area,
    );
    let pad = p.s(SPACE[5]);
    let heading = p.styled("Stats", TITLE, None);
    let fg = p.fg(1.0);
    p.emit(&heading, nav.x + pad, nav.y + pad, fg, nav);
    let sub = p.styled("Local and read-only", CAPTION, Some(nav.w - pad * 2.0));
    let muted = rgba(t.text_muted, 1.0);
    p.emit(
        &sub,
        nav.x + pad,
        nav.y + pad + heading.height + p.s(SPACE[1]),
        muted,
        nav,
    );
    let top = nav.y + pad + heading.height + sub.height + p.s(SPACE[5]);
    let row_h = p.s(metric_row_h());
    let inset = p.s(SPACE[3]);
    let step = row_h + p.s(SPACE[1]);
    // Room for the rows between the heading and «Esc to close».
    let room = (nav.bottom() - top - pad * 2.0 - p.s(SPACE[5])).max(0.0);
    state.nav_rect = nav;
    state.nav_max_scroll = (StatsPage::ALL.len() as f32 * step - room).max(0.0);
    state.nav_scroll = state.nav_scroll.clamp(0.0, state.nav_max_scroll);
    let mut y = top - state.nav_scroll;
    for page in StatsPage::ALL {
        let row = Rect::new(nav.x + inset, y, (nav.w - inset * 2.0).max(0.0), row_h);
        let id = WidgetId::StatsNav(page.index());
        let active = state.page == page;
        let hovered = ui_hovered == Some(id);
        if active {
            p.rect(row, rgba(t.accent_soft, 1.0), None, p.s(radius_md()), nav);
        } else if hovered {
            let tint = p.hover_fill(1.0);
            p.rect(row, tint, None, p.s(radius_md()), nav);
        }
        let color = widgets::state_color(p, hovered, active);
        let icon_px = p.s(ICON_SM);
        let icon_slot = Rect::new(row.x + p.s(SPACE[3]), row.y, icon_px, row.h);
        p.icon(page.icon(), icon_slot, icon_px, color, nav);
        let label = p.styled(
            page.title(),
            if active { BODY_MEDIUM } else { BODY },
            Some(row.w),
        );
        let text_color = if active { p.fg(1.0) } else { color };
        p.emit_centered_y(
            &label,
            icon_slot.right() + p.s(SPACE[3]),
            row.y,
            row.h,
            text_color,
            nav,
        );
        hits.push(HitRegion {
            id,
            rect: row.intersect(nav),
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        y += row_h + p.s(SPACE[1]);
    }
    let esc = p.styled("Esc to close", CAPTION, None);
    p.emit(
        &esc,
        nav.x + pad,
        nav.bottom() - pad - esc.height,
        muted,
        nav,
    );

    // The page.
    let page_rect = Rect::new(nav.right(), area.y, (area.w - nav_w).max(0.0), area.h);
    let close = Rect::new(
        page_rect.right() - p.s(SPACE[4]) - p.s(metric_control_h()),
        page_rect.y + p.s(SPACE[4]),
        p.s(metric_control_h()),
        p.s(metric_control_h()),
    );
    state.body_rect = page_rect;
    let content_w = (page_rect.w - p.s(SPACE[7]) * 2.0)
        .min(p.s(STATS_CONTENT_MAX_W))
        .max(0.0);
    let x0 = page_rect.x + ((page_rect.w - content_w) * 0.5).floor();
    let y0 = page_rect.y + p.s(SPACE[7]) - state.scroll;
    let mut ctx = Ctx {
        p,
        clip: page_rect,
        hits,
        hovered: ui_hovered,
        next_id: 0,
    };
    let title = ctx.p.styled(state.page.title(), HEADING, Some(content_w));
    let fg = ctx.p.fg(1.0);
    ctx.p.emit(&title, x0, y0, fg, page_rect);
    let desc = ctx
        .p
        .styled(state.page.description(), BODY, Some(content_w));
    let muted = ctx.muted();
    ctx.p.emit(
        &desc,
        x0,
        y0 + title.height + ctx.p.s(SPACE[2]),
        muted,
        page_rect,
    );
    let top = y0 + title.height + desc.height + ctx.p.s(SPACE[2] + SPACE[6]);
    let bottom = match state.page {
        StatsPage::Overview => overview::overview(&mut ctx, data, x0, top, content_w),
        StatsPage::Commands => commands::commands(&mut ctx, data, x0, top, content_w),
        StatsPage::Ai => match data.ai.filter(|a| !a.is_empty()) {
            Some(stats) => ai::ai(&mut ctx, state.ai_tab, stats, data, x0, top, content_w),
            None => {
                let (title, hint) = if data.ai_scanning {
                    (
                        "Reading the agents' logs…",
                        "Claude Code, Codex CLI, Gemini CLI and OpenCode.",
                    )
                } else {
                    (
                        "No AI usage yet",
                        "Use Claude Code, Codex CLI, Gemini CLI or OpenCode: tokens, cost, time and tasks show up here.",
                    )
                };
                let empty = Rect::new(x0, top, content_w, ctx.p.s(LIST_EMPTY_H * 2.0));
                widgets::empty_state(ctx.p, empty, Icon::Chart, title, hint);
                empty.bottom()
            }
        },
    };
    let content_h = bottom - y0 + ctx.p.s(SPACE[7]);
    state.max_scroll = (content_h - page_rect.h).max(0.0);
    state.scroll = state.scroll.min(state.max_scroll);

    // Close, over the page.
    let id = WidgetId::StatsClose;
    let hovered = ui_hovered == Some(id);
    if hovered {
        let tint = ctx.p.hover_fill(1.0);
        let r = ctx.p.s(radius_md());
        ctx.p.rect(close, tint, None, r, area);
    }
    let color = widgets::state_color(ctx.p, hovered, true);
    let icon_px = ctx.p.s(ICON_MD);
    ctx.p.icon(Icon::Close, close, icon_px, color, area);
    ctx.hits.push(HitRegion {
        id,
        rect: close,
        cursor: CursorIcon::Pointer,
        tooltip: Some("Close (Esc)".to_owned()),
        enabled: true,
    });
    ctx.p.out.finish_layer();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::stats::Totals;

    #[test]
    fn summary_values() {
        let mut stats = Stats::default();
        assert_eq!(success_rate(&stats), None);
        assert_eq!(average_duration(&stats), None);
        stats.totals = Totals {
            executed: 4,
            succeeded: 3,
            failed: 1,
            interrupted: 0,
            total_duration_ms: 1000,
        };
        assert_eq!(success_rate(&stats), Some(75.0));
        assert_eq!(average_duration(&stats), Some(Duration::from_millis(250)));
    }

    #[test]
    fn active_time_format() {
        assert_eq!(format_active(45), "45s");
        assert_eq!(format_active(600), "10m");
        assert_eq!(format_active(7500), "2h 05m");
    }

    #[test]
    fn home_is_abbreviated() {
        let home = if cfg!(windows) {
            Path::new(r"C:\Users\u")
        } else {
            Path::new("/home/u")
        };
        let under = if cfg!(windows) {
            "C:/Users/u/dev"
        } else {
            "/home/u/dev"
        };
        assert_eq!(abbreviate(under, Some(home)), "~/dev");
        assert_eq!(abbreviate("/srv/x", Some(home)), "/srv/x");
        let sibling = if cfg!(windows) {
            "C:/Users/uu"
        } else {
            "/home/uu"
        };
        assert_eq!(abbreviate(sibling, Some(home)), sibling);
    }

    #[test]
    fn scroll_is_bounded() {
        let mut s = StatsPanelState {
            max_scroll: 100.0,
            ..Default::default()
        };
        assert!(s.scroll_by(60.0));
        assert!(s.scroll_by(60.0));
        assert_eq!(s.scroll, 100.0);
        assert!(!s.scroll_by(10.0));
        assert!(s.scroll_by(-500.0));
        assert_eq!(s.scroll, 0.0);
    }
    #[test]
    fn sections_wrap_and_tabs_stop_at_the_ends() {
        let mut s = StatsPanelState::default();
        // The arrows are the AI section's.
        assert!(!s.step_tab(1));
        s.step_page(-1);
        assert_eq!(s.page, StatsPage::Ai);
        assert!(!s.step_tab(-1));
        assert!(s.step_tab(1));
        assert!(s.step_tab(1));
        assert_eq!(s.ai_tab, AiTab::Tasks);
        assert!(!s.step_tab(1));
        s.select_tab(1);
        assert_eq!(s.ai_tab, AiTab::Models);
        s.scroll = 40.0;
        s.step_page(1);
        assert_eq!((s.page, s.scroll), (StatsPage::Overview, 0.0));
        // The tab is remembered while the view is open.
        s.step_page(-1);
        assert_eq!(s.ai_tab, AiTab::Models);
    }
}
