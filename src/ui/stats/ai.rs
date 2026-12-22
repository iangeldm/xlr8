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
    let mut y = y;
    y = tiles(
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
    y = tabs(ctx, tab, x0, y, w);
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

fn usage_tab(ctx: &mut Ctx, ai: &AiStats, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
    let mut y = heatmap(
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

fn models_tab(ctx: &mut Ctx, ai: &AiStats, x0: f32, y: f32, w: f32) -> f32 {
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
