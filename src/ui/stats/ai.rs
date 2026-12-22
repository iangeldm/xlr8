//! Stats › AI: what the AI agents used (`history::ai_usage`). A summary and
//! three tabs: usage per day, agent and hour; every model with its
//! provider's logo; and the tasks (prompts) against what they took.

use winit::window::CursorIcon;

use crate::history::ai_usage::{self, AiStats, Usage, format_cost, format_tokens};
use crate::localtime;
use crate::ui::brands::Brand;
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, WidgetId};
use crate::ui::widgets;

use super::modules::*;
use super::{AiTab, Ctx, StatsData, format_active};

pub(super) const SUMMARY: [u8; 4] = [3, 3, 3, 3];
pub(super) const USAGE: [u8; 4] = [12, 6, 6, 12];
pub(super) const MODELS: [u8; 4] = [3, 5, 4, 12];
pub(super) const TASKS: [u8; 7] = [3, 3, 3, 3, 12, 6, 6];

/// The logo of an agent named as the stats name it (`Claude Code`).
fn tool_brand(tool: &str) -> Option<Brand> {
    crate::ui::brands::detect(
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

/// The section: the summary, the tabs and the open one.
pub(super) fn ai(
    ctx: &mut Ctx,
    tab: AiTab,
    ai: &AiStats,
    data: &StatsData<'_>,
    x0: f32,
    y: f32,
    w: f32,
) -> f32 {
    let total = ai.total();
    let all_time = || "all time".to_owned();
    let summary = vec![
        Module::figure(
            ctx,
            "Tokens",
            format_tokens(total.tokens()),
            all_time(),
            usage_detail(&total),
        ),
        Module::figure(
            ctx,
            "Estimated cost",
            format_cost(total.cost_usd()),
            "at list prices".to_owned(),
            "From each model's list price per million tokens; OpenCode records its own cost.",
        ),
        Module::figure(
            ctx,
            "Active time",
            format_active(total.active_secs),
            plural(total.messages, "message", "messages"),
            "Time between an agent's messages, pauses over 5 minutes left out.",
        ),
        Module::figure(
            ctx,
            "Tasks",
            total.tasks.to_string(),
            all_time(),
            "Prompts sent to the agents, all time.",
        ),
    ];
    let y = mosaic(ctx, &SUMMARY, summary, x0, y, w);
    let y = tabs(ctx, tab, x0, y, w);
    match tab {
        AiTab::Usage => usage_tab(ctx, ai, data, x0, y, w),
        AiTab::Models => models_tab(ctx, ai, x0, y, w),
        AiTab::Tasks => tasks_tab(ctx, ai, data, x0, y, w),
    }
}

/// The row of tabs and what the open one shows; returns the `y` below it.
fn tabs(ctx: &mut Ctx, open: AiTab, x0: f32, y: f32, w: f32) -> f32 {
    let t = *ctx.p.tokens();
    let h = ctx.p.s(metric_control_h());
    let pad = ctx.p.s(SPACE[4]);
    let gap = ctx.p.s(SPACE[1]);
    let radius = ctx.p.s(radius_md());
    let mut x = x0;
    for (i, tab) in AiTab::ALL.into_iter().enumerate() {
        let id = WidgetId::StatsTab(i as u8);
        let active = tab == open;
        let hovered = ctx.hovered == Some(id);
        let label = ctx.p.styled(tab.title(), LABEL, None);
        let rect = Rect::new(x, y, label.width + pad * 2.0, h);
        if active {
            let fill = rgba(t.accent_soft, 1.0);
            ctx.p.rect(rect, fill, None, radius, ctx.clip);
        } else if hovered {
            let tint = ctx.p.hover_fill(1.0);
            ctx.p.rect(rect, tint, None, radius, ctx.clip);
        }
        let color = widgets::state_color(ctx.p, hovered, active);
        ctx.p
            .emit_centered_y(&label, rect.x + pad, rect.y, rect.h, color, ctx.clip);
        ctx.hits.push(HitRegion {
            id,
            rect: rect.intersect(ctx.clip),
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        x = rect.right() + gap;
    }
    let y = y + h + ctx.p.s(SPACE[3]);
    let text = ctx.p.styled(open.description(), CAPTION, Some(w));
    let muted = ctx.muted();
    ctx.p.emit(&text, x0, y, muted, ctx.clip);
    y + text.height + ctx.p.s(SPACE[4])
}

/// The days of the last two weeks as a module.
fn days_module<'m>(ctx: &Ctx, title: &'static str, days: Vec<(String, u64, String)>) -> Module<'m> {
    let accent = bar_fill(ctx, None);
    Module::new(title, columns_height(ctx), move |ctx, area| {
        columns(ctx, &days, 1, accent, area);
    })
}

fn usage_tab(ctx: &mut Ctx, ai: &AiStats, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
    let activity = heatmap(
        ctx,
        "Activity",
        |day| ai.day_total(day).tokens(),
        |n| format!("{} tokens", format_tokens(n)),
        data.now_secs,
        data.offset,
        w,
    );
    let agents = agents(ai);
    let max = agents.iter().map(|(_, u)| u.tokens()).max();
    let max = max.unwrap_or(1).max(1);
    let agents = agents
        .iter()
        .map(|(tool, usage)| {
            let brand = tool_brand(tool);
            Row {
                lead: brand.map_or(Lead::Icon(Icon::Terminal), Lead::Brand),
                label: tool.clone(),
                mono: false,
                share: usage.tokens() as f32 / max as f32,
                color: bar_fill(ctx, brand),
                value: format!(
                    "{} · {} · {} · {}",
                    format_tokens(usage.tokens()),
                    format_cost(usage.cost_usd()),
                    format_active(usage.active_secs),
                    plural(usage.tasks, "task", "tasks")
                ),
                tip: format!("{tool}: {}", usage_detail(usage)),
            }
        })
        .collect();
    let agents = list(ctx, "By agent", agents).note("tokens · cost · time · tasks");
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
    let hours = Module::new(
        "By hour of the day",
        columns_height(ctx),
        move |ctx, area| columns(ctx, &hours, 3, accent, area),
    )
    .note("tokens, all time");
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
    let days = days_module(ctx, "Tokens, last 14 days", days);
    let modules = vec![activity, agents, hours, days];
    mosaic(ctx, &USAGE, modules, x0, y, w)
}

fn models_tab(ctx: &mut Ctx, ai: &AiStats, x0: f32, y: f32, w: f32) -> f32 {
    let models: Vec<(String, Usage)> = ai
        .by_model()
        .into_iter()
        .filter(|(_, u)| u.tokens() > 0)
        .collect();
    let total = ai.total();
    let count = Module::figure(
        ctx,
        "Models",
        models.len().to_string(),
        String::new(),
        "Models with tokens, all time.",
    );
    let accent = bar_fill(ctx, None);
    let ring_h = ctx.p.s(SPACE[7] * 3.0);
    let cache = Module::new("Cache read", ring_h, move |ctx, area| {
        let share = if total.tokens() > 0 {
            total.cache_read as f64 / total.tokens() as f64
        } else {
            0.0
        };
        let label = format!("{:.0}%", share * 100.0);
        let rest = ring(ctx, area, share as f32, &label, accent);
        let h = figure_height(ctx, false);
        let y = rest.y + ((rest.h - h) * 0.5).floor();
        let rest = Rect::new(rest.x, y, rest.w, h);
        let value = format_tokens(total.cache_read);
        figure(ctx, rest, &value, &format!("{label} of tokens"), false);
    })
    .detail("Tokens served from the prompt cache, the cheapest kind.");
    let output = Module::figure(
        ctx,
        "Output",
        format_tokens(total.output),
        String::new(),
        "Tokens the models wrote.",
    );
    let max = models.first().map_or(1, |(_, u)| u.tokens()).max(1);
    let models = models
        .iter()
        .map(|(model, usage)| {
            let name = model.strip_prefix("local:").unwrap_or(model);
            let brand = provider_brand(model);
            Row {
                lead: brand.map_or(Lead::Icon(Icon::FileCog), Lead::Brand),
                label: name.to_owned(),
                mono: true,
                share: usage.tokens() as f32 / max as f32,
                color: bar_fill(ctx, brand),
                value: format!(
                    "{} · {}",
                    format_tokens(usage.tokens()),
                    format_cost(usage.cost_usd())
                ),
                tip: format!(
                    "{name} ({}): {}",
                    ai_usage::provider_of(model),
                    usage_detail(usage)
                ),
            }
        })
        .collect();
    let models = list(ctx, "By model", models).note("tokens · estimated cost");
    let modules = vec![count, cache, output, models];
    mosaic(ctx, &MODELS, modules, x0, y, w)
}

fn tasks_tab(ctx: &mut Ctx, ai: &AiStats, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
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
    let none = || "—".to_owned();
    let recent = Module::figure(
        ctx,
        "Tasks this week",
        week.to_string(),
        format!("{} today", ai.day_tasks(&today)),
        "Prompts sent to the agents in the last 7 days.",
    );
    let tokens = Module::figure(
        ctx,
        "Tokens per task",
        total.tokens_per_task().map_or_else(none, format_tokens),
        String::new(),
        "All tokens divided by the tasks.",
    );
    let cost = Module::figure(
        ctx,
        "Cost per task",
        total.cost_per_task().map_or_else(none, format_cost),
        "estimated".to_owned(),
        "Estimated cost divided by the tasks.",
    );
    let time = total.active_secs.checked_div(total.tasks);
    let time = Module::figure(
        ctx,
        "Time per task",
        time.map_or_else(none, format_active),
        String::new(),
        "The agents' active time divided by the tasks.",
    );
    let per_day = heatmap(
        ctx,
        "Tasks per day",
        |day| ai.day_tasks(day),
        |n| plural(n, "task", "tasks"),
        data.now_secs,
        data.offset,
        w,
    );
    let mut agents = agents(ai);
    agents.sort_by(|a, b| b.1.tasks.cmp(&a.1.tasks).then(a.0.cmp(&b.0)));
    let max = agents.first().map_or(1, |(_, u)| u.tasks).max(1);
    let agents = agents
        .iter()
        .map(|(tool, usage)| {
            let brand = tool_brand(tool);
            let tasks = plural(usage.tasks, "task", "tasks");
            Row {
                lead: brand.map_or(Lead::Icon(Icon::Terminal), Lead::Brand),
                label: tool.clone(),
                mono: false,
                share: usage.tasks as f32 / max as f32,
                color: bar_fill(ctx, brand),
                value: match (usage.tokens_per_task(), usage.cost_per_task()) {
                    (Some(t), Some(c)) => {
                        format!("{tasks} · {} · {}", format_tokens(t), format_cost(c))
                    }
                    _ => tasks,
                },
                tip: format!("{tool}: {}", usage_detail(usage)),
            }
        })
        .collect();
    let agents = list(ctx, "By agent", agents).note("tasks · tokens and cost per task");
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
    let days = days_module(ctx, "Tasks, last 14 days", days).note("hover a day for its cost");
    let modules = vec![recent, tokens, cost, time, per_day, agents, days];
    mosaic(ctx, &TASKS, modules, x0, y, w)
}
