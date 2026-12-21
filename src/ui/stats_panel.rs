//! The Stats view (SPEC 09, redesigned in v0.16.0): not a dialog but a
//! view that takes the terminal's place between the side panels, like the
//! settings screen. A navigation column on the left, the page on the right
//! with vertical scroll; every value shows its details in a tooltip on
//! hover.
//!
//! Pages:
//! - **Overview**: commands, success rate, durations and focused time; a
//!   year of activity and the last 14 days.
//! - **Commands**: the most used programs (with their logos), directories
//!   and the slowest commands.
//! - **AI usage**: tokens, estimated cost, active time and tasks of the AI
//!   agents (`history::ai_usage`), per agent with its logo, per hour and
//!   per day.
//! - **Models**: every model with its provider's logo, its tokens and cost.
//! - **Tasks**: the prompts sent to the agents, per agent and per day,
//!   against the tokens and cost they took.
//!
//! Read-only.

#[allow(unused_imports)]
use crate::ui::design::*;
use std::path::Path;
use std::time::Duration;

use winit::window::CursorIcon;

use crate::blocks::render::format_duration;
use crate::config::theme::Theme;
use crate::history::ai_usage::{self, AiStats, Usage, format_cost, format_tokens};
use crate::history::stats::Stats;
use crate::localtime;
use crate::renderer::Renderer;

use super::brands::Brand;
use super::design::{
    BODY, CAPTION, HEADING, MONO, SPACE, TITLE, TypeStyle, WEIGHT_SEMIBOLD, radius_md, radius_sm,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, WidgetId};
use super::text::TextCache;
use super::widgets::{self, Painter};

const TOP_N: usize = 10;
const DAYS: i64 = 14;

/// A page of the Stats view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatsPage {
    #[default]
    Overview,
    Commands,
    Ai,
    Models,
    Tasks,
}

impl StatsPage {
    pub const ALL: [StatsPage; 5] = [
        StatsPage::Overview,
        StatsPage::Commands,
        StatsPage::Ai,
        StatsPage::Models,
        StatsPage::Tasks,
    ];

    pub fn title(self) -> &'static str {
        match self {
            StatsPage::Overview => "Overview",
            StatsPage::Commands => "Commands",
            StatsPage::Ai => "AI usage",
            StatsPage::Models => "Models",
            StatsPage::Tasks => "Tasks",
        }
    }

    fn description(self) -> &'static str {
        match self {
            StatsPage::Overview => "Commands run in xlr8 and the time spent in it.",
            StatsPage::Commands => "What runs most, where, and what takes longest.",
            StatsPage::Ai => {
                "Tokens, estimated cost and active time of the AI agents, read from their local logs."
            }
            StatsPage::Models => "Every model used, its tokens and its estimated cost.",
            StatsPage::Tasks => {
                "A task is a prompt sent to an agent: compare how many you ran with what they cost."
            }
        }
    }

    fn icon(self) -> Icon {
        match self {
            StatsPage::Overview => Icon::Chart,
            StatsPage::Commands => Icon::SquareTerminal,
            StatsPage::Ai => Icon::Monitor,
            StatsPage::Models => Icon::FileCog,
            StatsPage::Tasks => Icon::History,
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

/// Interactive state of the open view.
#[derive(Debug, Clone, Default)]
pub struct StatsPanelState {
    pub page: StatsPage,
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
}

/// Success rate in percent over finished commands; `None` when empty.
pub fn success_rate(stats: &Stats) -> Option<f64> {
    let t = &stats.totals;
    (t.executed > 0).then(|| t.succeeded as f64 * 100.0 / t.executed as f64)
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
        StatsPage::Overview => overview(&mut ctx, data, x0, top, content_w),
        StatsPage::Commands => commands(&mut ctx, data, x0, top, content_w),
        StatsPage::Ai | StatsPage::Models | StatsPage::Tasks => {
            match data.ai.filter(|a| !a.is_empty()) {
                Some(ai) => match state.page {
                    StatsPage::Ai => ai_page(&mut ctx, ai, data, x0, top, content_w),
                    StatsPage::Models => models_page(&mut ctx, ai, x0, top, content_w),
                    _ => tasks_page(&mut ctx, ai, data, x0, top, content_w),
                },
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
            }
        }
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

/// A summary tile.
struct Tile {
    label: &'static str,
    value: String,
    /// Under the value, muted.
    note: String,
    /// The tooltip.
    detail: String,
}

/// One row of tiles; returns the `y` below it.
fn tiles(ctx: &mut Ctx, items: &[Tile], x0: f32, y: f32, w: f32) -> f32 {
    let t = *ctx.p.tokens();
    let n = items.len().max(1) as f32;
    let gap = ctx.p.s(SPACE[4]);
    let tile_w = ((w - gap * (n - 1.0)) / n).floor().max(0.0);
    let pad = ctx.p.s(SPACE[4]);
    let value_style = TypeStyle {
        size: STATS_TILE_VALUE,
        line_height: STATS_TILE_VALUE_LINE,
        ..TITLE
    };
    let tile_h = ctx
        .p
        .s(CAPTION.line() * 2.0 + STATS_TILE_VALUE_LINE + SPACE[4] * 2.0 + SPACE[2] * 2.0);
    let radius = ctx.p.s(radius_md());
    let fg = ctx.p.fg(1.0);
    let muted = ctx.muted();
    for (i, item) in items.iter().enumerate() {
        let tile = Rect::new(x0 + i as f32 * (tile_w + gap), y, tile_w, tile_h);
        let hovered = ctx.detail(tile, item.detail.clone());
        let border = if hovered { t.accent } else { t.border };
        ctx.p.rect(
            tile,
            rgba(t.surface_elevated, 1.0),
            Some(rgba(border, 1.0)),
            radius,
            ctx.clip,
        );
        let inner_w = (tile.w - pad * 2.0).max(8.0);
        let l = ctx.p.styled(item.label, CAPTION, Some(inner_w));
        ctx.p.emit(&l, tile.x + pad, tile.y + pad, muted, ctx.clip);
        let v = ctx.p.styled(&item.value, value_style, Some(inner_w));
        let vy = tile.y + pad + l.height + ctx.p.s(SPACE[2]);
        ctx.p.emit(&v, tile.x + pad, vy, fg, ctx.clip);
        if !item.note.is_empty() {
            let note = ctx.p.styled(&item.note, CAPTION, Some(inner_w));
            ctx.p.emit(
                &note,
                tile.x + pad,
                vy + v.height + ctx.p.s(SPACE[2]),
                muted,
                ctx.clip,
            );
        }
    }
    y + tile_h + ctx.p.s(SPACE[6])
}

/// Section heading in the foreground with an optional muted note; returns
/// the `y` below it.
fn section(ctx: &mut Ctx, title: &str, note: &str, x: f32, y: f32) -> f32 {
    let style = TypeStyle {
        weight: WEIGHT_SEMIBOLD,
        ..BODY
    };
    let shaped = ctx.p.styled(title, style, None);
    let fg = ctx.p.fg(1.0);
    ctx.p.emit(&shaped, x, y, fg, ctx.clip);
    if !note.is_empty() {
        let n = ctx.p.styled(note, CAPTION, None);
        let muted = ctx.muted();
        ctx.p.emit_centered_y(
            &n,
            x + shaped.width + ctx.p.s(SPACE[3]),
            y,
            shaped.height,
            muted,
            ctx.clip,
        );
    }
    y + shaped.height + ctx.p.s(SPACE[3])
}

/// The bar color: `accent`, or a brand's color.
fn bar_fill(ctx: &Ctx, brand: Option<Brand>) -> [f32; 4] {
    rgba(brand.map_or(ctx.p.tokens().accent, Brand::color), 1.0)
}

/// A year of daily values as weeks × weekdays; every day shows its date
/// and value on hover. Returns the `y` below it.
#[allow(clippy::too_many_arguments)]
fn heatmap(
    ctx: &mut Ctx,
    title: &str,
    value: impl Fn(&str) -> u64,
    format: impl Fn(u64) -> String,
    now_secs: i64,
    offset: i32,
    x0: f32,
    y: f32,
    w: f32,
) -> f32 {
    let t = *ctx.p.tokens();
    let today = (now_secs + i64::from(offset)).div_euclid(86_400);
    // Sunday = 0 (1970-01-01 was a Thursday).
    let weekday = (today + 4).rem_euclid(7);
    let gap = ctx.p.s(SPACE[1] + 1.0).max(2.0);
    let label_w = ctx.p.s(SPACE[6] + SPACE[2]);
    let cell = ctx.p.s(HEATMAP_CELL);
    let step = cell + gap;
    let weeks = (((w - label_w + gap) / step).floor() as i64).clamp(1, 53);
    let first = today - weekday - (weeks - 1) * 7;
    let day_key = |d: i64| localtime::date_string(d * 86_400, 0);
    let values: Vec<u64> = (0..weeks * 7)
        .map(|i| {
            let d = first + i;
            if d > today { 0 } else { value(&day_key(d)) }
        })
        .collect();
    let total: u64 = values.iter().sum();
    let active_days = values.iter().filter(|v| **v > 0).count();
    let y = section(
        ctx,
        title,
        &format!("{} on {active_days} days", format(total)),
        x0,
        y,
    );
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    let muted = ctx.muted();
    let month_h = ctx.p.s(CAPTION.line());
    let grid_y = y + month_h + ctx.p.s(SPACE[1]);
    let mut last_month = String::new();
    let mut last_label_x = f32::MIN;
    for week in 0..weeks {
        let key = day_key(first + week * 7);
        let month = key.get(5..7).unwrap_or("").to_owned();
        let x = x0 + label_w + week as f32 * step;
        if month != last_month {
            if !last_month.is_empty() && x - last_label_x > ctx.p.s(SPACE[7]) {
                let shaped = ctx.p.styled(month_name(&month), CAPTION, None);
                ctx.p.emit(&shaped, x, y, muted, ctx.clip);
                last_label_x = x;
            }
            last_month = month;
        }
    }
    for (row, name) in [(1, "Mon"), (3, "Wed"), (5, "Fri")] {
        let shaped = ctx.p.styled(name, CAPTION, None);
        ctx.p.emit_centered_y(
            &shaped,
            x0,
            grid_y + row as f32 * step,
            cell,
            muted,
            ctx.clip,
        );
    }
    let r = ctx.p.s(radius_sm() * 0.5);
    for (i, v) in values.iter().enumerate() {
        let d = first + i as i64;
        if d > today {
            continue;
        }
        let (week, row) = (i as i64 / 7, i as i64 % 7);
        let rect = Rect::new(
            x0 + label_w + week as f32 * step,
            grid_y + row as f32 * step,
            cell,
            cell,
        );
        let tip = format!("{} {} · {}", weekday_name(d), day_key(d), format(*v));
        let hovered = ctx.detail(rect, tip);
        let color = level_color(&t, *v, max);
        let border = hovered.then(|| ctx.p.fg(1.0));
        ctx.p.rect(rect, color, border, r, ctx.clip);
    }
    let grid_bottom = grid_y + 7.0 * step;
    let less = ctx.p.styled("Less", CAPTION, None);
    let more = ctx.p.styled("More", CAPTION, None);
    let legend_w = less.width + more.width + 5.0 * step + ctx.p.s(SPACE[2]) * 2.0;
    let mut lx = x0 + w - legend_w;
    let ly = grid_bottom + ctx.p.s(SPACE[2]);
    ctx.p.emit_centered_y(&less, lx, ly, cell, muted, ctx.clip);
    lx += less.width + ctx.p.s(SPACE[2]);
    for level in 0..5u64 {
        let color = level_color(&t, level * 25, 100);
        ctx.p
            .rect(Rect::new(lx, ly, cell, cell), color, None, r, ctx.clip);
        lx += step;
    }
    ctx.p.emit_centered_y(
        &more,
        lx + ctx.p.s(SPACE[2]) - gap,
        ly,
        cell,
        muted,
        ctx.clip,
    );
    ly + cell + ctx.p.s(SPACE[6])
}

fn level_color(t: &crate::config::theme::ResolvedUiTokens, v: u64, max: u64) -> [f32; 4] {
    if v == 0 {
        return rgba(t.border, 1.0);
    }
    let f = v as f32 / max as f32;
    let alpha = if f <= 0.25 {
        0.3
    } else if f <= 0.5 {
        0.55
    } else if f <= 0.75 {
        0.8
    } else {
        1.0
    };
    rgba(t.accent, alpha)
}

/// `Mon` … `Sun` of a day number (days since 1970-01-01).
fn weekday_name(day: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

/// Vertical bars of `values` (label under every `label_every`-th), each
/// with its tooltip. Returns the `y` below it.
fn columns(
    ctx: &mut Ctx,
    values: &[(String, u64, String)],
    label_every: usize,
    color: [f32; 4],
    x0: f32,
    y: f32,
    w: f32,
) -> f32 {
    let t = *ctx.p.tokens();
    let chart_h = ctx.p.s(STATS_CHART_H);
    let max = values.iter().map(|(_, v, _)| *v).max().unwrap_or(0).max(1);
    let n = values.len().max(1) as f32;
    let col_w = (w / n).floor();
    let bar_w = (col_w * 0.6).floor().max(2.0);
    let min_bar = ctx.p.s(SPACE[1]);
    let muted = ctx.muted();
    let r = ctx.p.s(radius_sm() * 0.5);
    let line = ctx.p.hairline();
    ctx.p.rect(
        Rect::new(x0, y + chart_h, w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        ctx.clip,
    );
    for (i, (label, v, tip)) in values.iter().enumerate() {
        let col = Rect::new(x0 + i as f32 * col_w, y, col_w, chart_h);
        let hovered = ctx.detail(col, tip.clone());
        if hovered {
            let tint = ctx.p.hover_fill(1.0);
            ctx.p.rect(col, tint, None, r, ctx.clip);
        }
        if *v > 0 {
            let bh = (chart_h * (*v as f32 / max as f32)).round().max(min_bar);
            ctx.p.rect(
                Rect::new(
                    col.x + ((col_w - bar_w) * 0.5).floor(),
                    y + chart_h - bh,
                    bar_w,
                    bh,
                ),
                color,
                None,
                r,
                ctx.clip,
            );
        }
        if label_every > 0 && i % label_every == 0 {
            let l = ctx.p.styled(label, CAPTION, None);
            ctx.p.emit(
                &l,
                col.x + ((col_w - l.width) * 0.5).floor(),
                y + chart_h + ctx.p.s(SPACE[2]),
                muted,
                ctx.clip,
            );
        }
    }
    y + chart_h + ctx.p.s(SPACE[2] + CAPTION.line() + SPACE[6])
}

/// What a list row starts with.
enum Lead {
    Brand(Brand),
    Icon(Icon),
}

/// A row: a logo or icon, the label (mono or not), a bar of its share and
/// the value at the right; the whole row shows `tip` on hover. Returns the
/// `y` below it.
#[allow(clippy::too_many_arguments)]
fn bar_row(
    ctx: &mut Ctx,
    lead: Lead,
    label: &str,
    mono: bool,
    share: f32,
    color: [f32; 4],
    value: &str,
    tip: String,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let t = *ctx.p.tokens();
    let row_h = ctx.p.s(metric_row_h() + SPACE[2]);
    let row = Rect::new(x, y, w, row_h);
    let hovered = ctx.detail(row, tip);
    if hovered {
        let tint = ctx.p.hover_fill(1.0);
        let pad = ctx.p.s(SPACE[2]);
        let radius = ctx.p.s(radius_md());
        ctx.p.rect(
            Rect::new(row.x - pad, row.y, row.w + pad * 2.0, row.h),
            tint,
            None,
            radius,
            ctx.clip,
        );
    }
    let icon_px = ctx.p.s(ICON_MD);
    let text_h = ctx.p.s(BODY.line());
    let slot = Rect::new(row.x, row.y, icon_px, text_h);
    match lead {
        Lead::Brand(b) => ctx.p.brand(b, slot, icon_px, 1.0, ctx.clip),
        Lead::Icon(i) => {
            let muted = ctx.muted();
            let px = ctx.p.s(ICON_SM);
            ctx.p.icon(i, slot, px, muted, ctx.clip);
        }
    }
    let lx = row.x + icon_px + ctx.p.s(SPACE[3]);
    let v = ctx.p.styled(value, CAPTION, None);
    let label_w = (row.right() - v.width - ctx.p.s(SPACE[4]) - lx).max(8.0);
    let style = if mono { MONO } else { BODY_MEDIUM };
    let l = ctx.p.styled(label, style, Some(label_w));
    let fg = ctx.p.fg(1.0);
    ctx.p.emit_centered_y(&l, lx, row.y, text_h, fg, ctx.clip);
    let value_color = if hovered { fg } else { ctx.muted() };
    ctx.p.emit_centered_y(
        &v,
        row.right() - v.width,
        row.y,
        text_h,
        value_color,
        ctx.clip,
    );
    let bar_h = ctx.p.s(SPACE[1]);
    let track = Rect::new(
        lx,
        row.y + text_h + ctx.p.s(SPACE[1]),
        row.right() - lx,
        bar_h,
    );
    ctx.p
        .rect(track, rgba(t.border, 1.0), None, bar_h * 0.5, ctx.clip);
    ctx.p.rect(
        Rect::new(
            track.x,
            track.y,
            (track.w * share.clamp(0.0, 1.0)).max(bar_h),
            bar_h,
        ),
        color,
        None,
        bar_h * 0.5,
        ctx.clip,
    );
    y + row_h + ctx.p.s(SPACE[1])
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The last [`DAYS`] days as columns of `value` (value, tooltip).
fn last_days_of(
    now_secs: i64,
    offset: i32,
    value: impl Fn(&str) -> (u64, String),
) -> Vec<(String, u64, String)> {
    let today = (now_secs + i64::from(offset)).div_euclid(86_400);
    (0..DAYS)
        .rev()
        .map(|back| {
            let day = localtime::date_string(now_secs - back * 86_400, offset);
            let (v, tip) = value(&day);
            (
                day.get(8..).unwrap_or(&day).to_owned(),
                v,
                format!("{} {day} · {tip}", weekday_name(today - back)),
            )
        })
        .collect()
}

fn empty_page(ctx: &mut Ctx, icon: Icon, title: &str, hint: &str, x0: f32, y: f32, w: f32) -> f32 {
    let rect = Rect::new(x0, y, w, ctx.p.s(LIST_EMPTY_H * 2.0));
    widgets::empty_state(ctx.p, rect, icon, title, hint);
    rect.bottom()
}

fn overview(ctx: &mut Ctx, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
    let stats = data.stats;
    if stats.is_empty() {
        return empty_page(
            ctx,
            Icon::Chart,
            "No statistics yet",
            "Run a few commands: counts, durations and usage show up here.",
            x0,
            y,
            w,
        );
    }
    let tot = &stats.totals;
    let focused: u64 = stats.days.values().map(|d| d.active_secs).sum();
    let active_days = stats.days.values().filter(|d| d.commands > 0).count() as u64;
    let mut y = tiles(
        ctx,
        &[
            Tile {
                label: "Commands run",
                value: tot.executed.to_string(),
                note: plural(active_days, "active day", "active days"),
                detail: format!(
                    "{} succeeded · {} failed · {} interrupted",
                    tot.succeeded, tot.failed, tot.interrupted
                ),
            },
            Tile {
                label: "Success rate",
                value: success_rate(stats).map_or_else(|| "—".to_owned(), |r| format!("{r:.1}%")),
                note: format!("{} failed", tot.failed),
                detail: "Commands that exited with 0, of every finished command.".to_owned(),
            },
            Tile {
                label: "Average duration",
                value: average_duration(stats).map_or_else(|| "—".to_owned(), format_duration),
                note: format!(
                    "{} in total",
                    format_duration(Duration::from_millis(tot.total_duration_ms))
                ),
                detail: "Mean time from Enter to the command's end.".to_owned(),
            },
            Tile {
                label: "Focused time",
                value: format_active(focused),
                note: focused
                    .checked_div(active_days)
                    .map_or_else(String::new, |d| format!("{} a day", format_active(d))),
                detail: "Time with xlr8 focused and in use.".to_owned(),
            },
        ],
        x0,
        y,
        w,
    );
    y = heatmap(
        ctx,
        "Activity",
        |day| stats.days.get(day).map_or(0, |d| d.commands),
        |n| plural(n, "command", "commands"),
        data.now_secs,
        data.offset,
        x0,
        y,
        w,
    );
    let days = last_days_of(data.now_secs, data.offset, |day| {
        let d = stats.days.get(day);
        let secs = d.map_or(0, |d| d.active_secs);
        let cmds = d.map_or(0, |d| d.commands);
        (
            secs,
            format!(
                "{} focused · {}",
                format_active(secs),
                plural(cmds, "command", "commands")
            ),
        )
    });
    let total: u64 = days.iter().map(|(_, v, _)| v).sum();
    y = section(
        ctx,
        "Focused time, last 14 days",
        &format_active(total),
        x0,
        y,
    );
    let accent = bar_fill(ctx, None);
    columns(ctx, &days, 1, accent, x0, y, w)
}

fn commands(ctx: &mut Ctx, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
    let stats = data.stats;
    if stats.is_empty() {
        return empty_page(
            ctx,
            Icon::SquareTerminal,
            "No commands yet",
            "The programs you run, where and for how long show up here.",
            x0,
            y,
            w,
        );
    }
    let mut y = section(ctx, "Most used programs", "", x0, y);
    let programs = stats.top_programs(TOP_N);
    let max = programs.first().map_or(1, |(_, p)| p.count).max(1);
    for (name, prog) in &programs {
        let brand = super::brands::detect(name);
        let rate = if prog.count > 0 {
            prog.succeeded as f64 * 100.0 / prog.count as f64
        } else {
            0.0
        };
        let avg = Duration::from_millis(prog.total_duration_ms / prog.count.max(1));
        let tip = format!(
            "{name}: {} · {rate:.0}% succeeded · {} on average · {} in total",
            plural(prog.count, "run", "runs"),
            format_duration(avg),
            format_duration(Duration::from_millis(prog.total_duration_ms))
        );
        let color = bar_fill(ctx, brand);
        y = bar_row(
            ctx,
            brand.map_or(Lead::Icon(Icon::Terminal), Lead::Brand),
            name,
            true,
            prog.count as f32 / max as f32,
            color,
            &prog.count.to_string(),
            tip,
            x0,
            y,
            w,
        );
    }
    y += ctx.p.s(SPACE[5]);
    y = section(ctx, "Most used directories", "", x0, y);
    let dirs = stats.top_dirs(TOP_N);
    let max = dirs.first().map_or(1, |(_, n)| *n).max(1);
    for (dir, n) in &dirs {
        let label = abbreviate(dir, data.home);
        let tip = format!("{dir} · {}", plural(*n, "command", "commands"));
        let color = bar_fill(ctx, None);
        y = bar_row(
            ctx,
            Lead::Icon(Icon::Folder),
            &label,
            true,
            *n as f32 / max as f32,
            color,
            &n.to_string(),
            tip,
            x0,
            y,
            w,
        );
    }
    y += ctx.p.s(SPACE[5]);
    y = section(ctx, "Slowest commands", "", x0, y);
    let strong = TypeStyle {
        weight: WEIGHT_SEMIBOLD,
        ..BODY
    };
    for cmd in stats.slowest.iter().take(TOP_N) {
        let dur_text = format_duration(Duration::from_millis(cmd.duration_ms));
        let dur = ctx.p.styled(&dur_text, strong, None);
        let first_line = cmd.command.lines().next().unwrap_or("");
        let brand = super::brands::detect(first_line);
        let logo_w = if brand.is_some() {
            ctx.p.s(ICON_SM + SPACE[2])
        } else {
            0.0
        };
        let line_w = (w - dur.width - logo_w - ctx.p.s(SPACE[4])).max(8.0);
        let c = ctx.p.styled(first_line, MONO, Some(line_w));
        let when = localtime::date_string(
            i64::try_from(cmd.finished_at).unwrap_or(i64::MAX),
            data.offset,
        );
        let place = cmd
            .cwd
            .as_deref()
            .map(|path| abbreviate(&crate::history::json_path::to_json(path), data.home))
            .unwrap_or_default();
        let meta_text = if place.is_empty() {
            when
        } else {
            format!("{place} · {when}")
        };
        let meta = ctx.p.styled(&meta_text, CAPTION, Some(w));
        let row_h = c.height.max(dur.height);
        let rect = Rect::new(x0, y, w, row_h + meta.height + ctx.p.s(SPACE[1]));
        let hovered = ctx.detail(rect, format!("{} · {dur_text}", cmd.command.trim()));
        let fg = ctx.p.fg(1.0);
        let muted = ctx.muted();
        if let Some(b) = brand {
            let px = ctx.p.s(ICON_SM);
            ctx.p
                .brand(b, Rect::new(x0, y, px, row_h), px, 1.0, ctx.clip);
        }
        ctx.p.emit(&c, x0 + logo_w, y, fg, ctx.clip);
        let dur_color = if hovered {
            rgba(ctx.p.tokens().accent, 1.0)
        } else {
            fg
        };
        ctx.p.emit(&dur, x0 + w - dur.width, y, dur_color, ctx.clip);
        ctx.p
            .emit(&meta, x0, y + row_h + ctx.p.s(SPACE[1]), muted, ctx.clip);
        y += row_h + meta.height + ctx.p.s(SPACE[4]);
    }
    y
}

/// The logo of an agent named as the stats name it (`Claude Code`).
fn tool_brand(tool: &str) -> Option<Brand> {
    super::brands::detect(
        &tool
            .to_ascii_lowercase()
            .replace(" cli", "")
            .replace(" code", ""),
    )
}

/// The logo of a model's provider.
fn provider_brand(model: &str) -> Option<Brand> {
    match ai_usage::provider_of(model) {
        "Anthropic" => Some(Brand::Claude),
        "OpenAI" => Some(Brand::OpenAi),
        "Google" => Some(Brand::Gemini),
        "Local" => Some(Brand::Ollama),
        _ => None,
    }
}

/// The breakdown of a usage, for tooltips.
fn usage_detail(u: &Usage) -> String {
    let mut parts = vec![
        format!("{} input", format_tokens(u.input)),
        format!("{} output", format_tokens(u.output)),
        format!("{} cache read", format_tokens(u.cache_read)),
        format!("{} cache write", format_tokens(u.cache_write)),
        plural(u.messages, "message", "messages"),
        format_cost(u.cost_usd()),
    ];
    if u.tasks > 0 {
        parts.push(plural(u.tasks, "task", "tasks"));
    }
    parts.join(" · ")
}

/// Totals per agent, tasks included.
fn agents(ai: &AiStats) -> Vec<(String, Usage)> {
    ai.by_tool()
        .into_iter()
        .filter(|(_, u)| u.tokens() > 0 || u.tasks > 0)
        .collect()
}

fn ai_page(ctx: &mut Ctx, ai: &AiStats, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
    let total = ai.total();
    let mut y = tiles(
        ctx,
        &[
            Tile {
                label: "Tokens",
                value: format_tokens(total.tokens()),
                note: format!("{} output", format_tokens(total.output)),
                detail: usage_detail(&total),
            },
            Tile {
                label: "Estimated cost",
                value: format_cost(total.cost_usd()),
                note: "at list prices".to_owned(),
                detail: "From each model's list price per million tokens; OpenCode records its own cost.".to_owned(),
            },
            Tile {
                label: "Active time",
                value: format_active(total.active_secs),
                note: plural(total.messages, "message", "messages"),
                detail: "Time between an agent's messages, pauses over 5 minutes left out."
                    .to_owned(),
            },
            Tile {
                label: "Tasks",
                value: total.tasks.to_string(),
                note: total
                    .cost_per_task()
                    .map_or_else(String::new, |c| format!("{} per task", format_cost(c))),
                detail: "Prompts sent to the agents.".to_owned(),
            },
        ],
        x0,
        y,
        w,
    );
    y = heatmap(
        ctx,
        "Activity",
        |day| ai.day_total(day).tokens(),
        |n| format!("{} tokens", format_tokens(n)),
        data.now_secs,
        data.offset,
        x0,
        y,
        w,
    );
    y = section(ctx, "By agent", "tokens · cost · time · tasks", x0, y);
    let list = agents(ai);
    let max = list
        .iter()
        .map(|(_, u)| u.tokens())
        .max()
        .unwrap_or(1)
        .max(1);
    for (tool, usage) in &list {
        let brand = tool_brand(tool);
        let value = format!(
            "{} · {} · {} · {}",
            format_tokens(usage.tokens()),
            format_cost(usage.cost_usd()),
            format_active(usage.active_secs),
            plural(usage.tasks, "task", "tasks")
        );
        let color = bar_fill(ctx, brand);
        y = bar_row(
            ctx,
            brand.map_or(Lead::Icon(Icon::Terminal), Lead::Brand),
            tool,
            false,
            usage.tokens() as f32 / max as f32,
            color,
            &value,
            format!("{tool}: {}", usage_detail(usage)),
            x0,
            y,
            w,
        );
    }
    y += ctx.p.s(SPACE[5]);
    y = section(ctx, "By hour of the day", "tokens, all time", x0, y);
    let hours: Vec<(String, u64, String)> = ai
        .hours
        .iter()
        .enumerate()
        .map(|(h, v)| {
            (
                format!("{h:02}"),
                *v,
                format!("{h:02}:00–{h:02}:59 · {} tokens", format_tokens(*v)),
            )
        })
        .collect();
    let accent = bar_fill(ctx, None);
    y = columns(ctx, &hours, 3, accent, x0, y, w);
    let days = last_days_of(data.now_secs, data.offset, |day| {
        let u = ai.day_total(day);
        (
            u.tokens(),
            format!(
                "{} tokens · {} · {}",
                format_tokens(u.tokens()),
                format_cost(u.cost_usd()),
                plural(ai.day_tasks(day), "task", "tasks")
            ),
        )
    });
    y = section(ctx, "Tokens, last 14 days", "", x0, y);
    columns(ctx, &days, 1, accent, x0, y, w)
}

fn models_page(ctx: &mut Ctx, ai: &AiStats, x0: f32, y: f32, w: f32) -> f32 {
    let models: Vec<(String, Usage)> = ai
        .by_model()
        .into_iter()
        .filter(|(_, u)| u.tokens() > 0)
        .collect();
    let total = ai.total();
    let mut y = tiles(
        ctx,
        &[
            Tile {
                label: "Models",
                value: models.len().to_string(),
                note: String::new(),
                detail: "Models with tokens, all time.".to_owned(),
            },
            Tile {
                label: "Cache read",
                value: format_tokens(total.cache_read),
                note: if total.tokens() > 0 {
                    format!(
                        "{:.0}% of tokens",
                        total.cache_read as f64 * 100.0 / total.tokens() as f64
                    )
                } else {
                    String::new()
                },
                detail: "Tokens served from the prompt cache, the cheapest kind.".to_owned(),
            },
            Tile {
                label: "Output",
                value: format_tokens(total.output),
                note: String::new(),
                detail: "Tokens the models wrote.".to_owned(),
            },
        ],
        x0,
        y,
        w,
    );
    y = section(ctx, "By model", "tokens · estimated cost", x0, y);
    let max = models.first().map_or(1, |(_, u)| u.tokens()).max(1);
    for (model, usage) in &models {
        let name = model.strip_prefix("local:").unwrap_or(model);
        let brand = provider_brand(model);
        let value = format!(
            "{} · {}",
            format_tokens(usage.tokens()),
            format_cost(usage.cost_usd())
        );
        let tip = format!(
            "{name} ({}): {}",
            ai_usage::provider_of(model),
            usage_detail(usage)
        );
        let color = bar_fill(ctx, brand);
        y = bar_row(
            ctx,
            brand.map_or(Lead::Icon(Icon::FileCog), Lead::Brand),
            name,
            true,
            usage.tokens() as f32 / max as f32,
            color,
            &value,
            tip,
            x0,
            y,
            w,
        );
    }
    y
}

fn tasks_page(ctx: &mut Ctx, ai: &AiStats, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
    let total = ai.total();
    let today = localtime::date_string(data.now_secs, data.offset);
    let week: u64 = (0..7)
        .map(|back| {
            ai.day_tasks(&localtime::date_string(
                data.now_secs - back * 86_400,
                data.offset,
            ))
        })
        .sum();
    let mut y = tiles(
        ctx,
        &[
            Tile {
                label: "Tasks",
                value: total.tasks.to_string(),
                note: format!("{} today · {week} this week", ai.day_tasks(&today)),
                detail: "Prompts sent to the agents, all time.".to_owned(),
            },
            Tile {
                label: "Tokens per task",
                value: total
                    .tokens_per_task()
                    .map_or_else(|| "—".to_owned(), format_tokens),
                note: String::new(),
                detail: "All tokens divided by the tasks.".to_owned(),
            },
            Tile {
                label: "Cost per task",
                value: total
                    .cost_per_task()
                    .map_or_else(|| "—".to_owned(), format_cost),
                note: "estimated".to_owned(),
                detail: "Estimated cost divided by the tasks.".to_owned(),
            },
            Tile {
                label: "Time per task",
                value: total
                    .active_secs
                    .checked_div(total.tasks)
                    .map_or_else(|| "—".to_owned(), format_active),
                note: String::new(),
                detail: "The agents' active time divided by the tasks.".to_owned(),
            },
        ],
        x0,
        y,
        w,
    );
    y = heatmap(
        ctx,
        "Tasks per day",
        |day| ai.day_tasks(day),
        |n| plural(n, "task", "tasks"),
        data.now_secs,
        data.offset,
        x0,
        y,
        w,
    );
    y = section(ctx, "By agent", "tasks · tokens and cost per task", x0, y);
    let mut list = agents(ai);
    list.sort_by(|a, b| b.1.tasks.cmp(&a.1.tasks).then(a.0.cmp(&b.0)));
    let max = list.first().map_or(1, |(_, u)| u.tasks).max(1);
    for (tool, usage) in &list {
        let brand = tool_brand(tool);
        let value = match (usage.tokens_per_task(), usage.cost_per_task()) {
            (Some(t), Some(c)) => format!(
                "{} · {} · {}",
                plural(usage.tasks, "task", "tasks"),
                format_tokens(t),
                format_cost(c)
            ),
            _ => plural(usage.tasks, "task", "tasks"),
        };
        let color = bar_fill(ctx, brand);
        y = bar_row(
            ctx,
            brand.map_or(Lead::Icon(Icon::Terminal), Lead::Brand),
            tool,
            false,
            usage.tasks as f32 / max as f32,
            color,
            &value,
            format!("{tool}: {}", usage_detail(usage)),
            x0,
            y,
            w,
        );
    }
    y += ctx.p.s(SPACE[5]);
    let days = last_days_of(data.now_secs, data.offset, |day| {
        let n = ai.day_tasks(day);
        let u = ai.day_total(day);
        let per = if n > 0 {
            format!(" · {} per task", format_cost(u.cost_usd() / n as f64))
        } else {
            String::new()
        };
        (
            n,
            format!(
                "{} · {} tokens · {}{per}",
                plural(n, "task", "tasks"),
                format_tokens(u.tokens()),
                format_cost(u.cost_usd())
            ),
        )
    });
    y = section(
        ctx,
        "Tasks, last 14 days",
        "hover a day for its cost",
        x0,
        y,
    );
    let accent = bar_fill(ctx, None);
    columns(ctx, &days, 1, accent, x0, y, w)
}

fn month_name(mm: &str) -> &'static str {
    match mm {
        "01" => "Jan",
        "02" => "Feb",
        "03" => "Mar",
        "04" => "Apr",
        "05" => "May",
        "06" => "Jun",
        "07" => "Jul",
        "08" => "Aug",
        "09" => "Sep",
        "10" => "Oct",
        "11" => "Nov",
        _ => "Dec",
    }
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
}
