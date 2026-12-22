//! Stats › Overview: commands, success rate, durations and focused time, and
//! a year of activity.

use std::time::Duration;

use crate::blocks::render::format_duration;
use crate::localtime;
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};

use super::modules::*;
use super::{Ctx, StatsData, average_duration, format_active, success_rate};

pub(super) const SPANS: [u8; 5] = [5, 4, 3, 12, 12];

pub(super) fn overview(ctx: &mut Ctx, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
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
    let accent = bar_fill(ctx, None);

    let spark_h = ctx.p.s(SPACE[7] + SPACE[4]);
    let top_h = figure_height(ctx, true) + ctx.p.s(SPACE[3]) + spark_h;
    let commands = Module::new("Commands run", top_h, move |ctx, area| {
        let note = plural(active_days, "active day", "active days");
        figure(ctx, area, &tot.executed.to_string(), &note, true);
        let days = last_days_of(data.now_secs, data.offset, |day| {
            let n = stats.days.get(day).map_or(0, |d| d.commands);
            (n, plural(n, "command", "commands"))
        });
        let spark = Rect::new(area.x, area.bottom() - spark_h, area.w, spark_h);
        columns(ctx, &days, 0, accent, spark);
    })
    .detail(format!(
        "{} succeeded · {} failed · {} interrupted",
        tot.succeeded, tot.failed, tot.interrupted
    ));

    let success = Module::new("Success rate", top_h, move |ctx, area| {
        let t = *ctx.p.tokens();
        let rate = success_rate(stats);
        let label = rate.map_or_else(|| "—".to_owned(), |r| format!("{r:.1}%"));
        let share = rate.map_or(0.0, |r| r as f32 / 100.0);
        let legend = ring(ctx, area, share, &label, rgba(t.success, 1.0));
        let line = ctx.p.s(LABEL.line());
        let dot = ctx.p.s(SPACE[2]);
        let mut y = legend.y + ((legend.h - line * 3.0) * 0.5).floor();
        for (n, name, color) in [
            (tot.succeeded, "succeeded", t.success),
            (tot.failed, "failed", t.error),
            (tot.interrupted, "interrupted", t.warning),
        ] {
            let at = Rect::new(legend.x, y + ((line - dot) * 0.5).floor(), dot, dot);
            ctx.p.rect(at, rgba(color, 1.0), None, dot * 0.5, ctx.clip);
            let x = at.right() + dot;
            let text = format!("{n} {name}");
            let shaped = ctx
                .p
                .styled(&text, CAPTION, Some((legend.right() - x).max(8.0)));
            let muted = ctx.muted();
            ctx.p.emit_centered_y(&shaped, x, y, line, muted, ctx.clip);
            y += line;
        }
    })
    .detail("Commands that exited with 0, of every finished command.");

    let average = Module::figure(
        ctx,
        "Average duration",
        average_duration(stats).map_or_else(|| "—".to_owned(), format_duration),
        format!(
            "{} in total",
            format_duration(Duration::from_millis(tot.total_duration_ms))
        ),
        "Mean time from Enter to the command's end.",
    );

    let focus_h = columns_height(ctx) + ctx.p.s(CAPTION.line() + SPACE[2]);
    let focus = Module::new("Focused time", focus_h, move |ctx, area| {
        let left_w = (area.w * 0.32).floor();
        let average = focused.checked_div(active_days);
        let note = average.map_or_else(String::new, |d| format!("{} a day", format_active(d)));
        let left = Rect::new(area.x, area.y, left_w, area.h);
        figure(ctx, left, &format_active(focused), &note, true);
        // Today against the daily average.
        let day = localtime::date_string(data.now_secs, data.offset);
        let today = stats.days.get(&day).map_or(0, |d| d.active_secs);
        let bar_h = ctx.p.s(SPACE[2]);
        let bar = Rect::new(area.x, area.bottom() - bar_h, left_w, bar_h);
        let share = average.map_or(0.0, |a| today as f32 / a.max(1) as f32);
        meter(ctx, bar, share, accent);
        let text = format!("{} today", format_active(today));
        let shaped = ctx.p.styled(&text, CAPTION, Some(left_w));
        let text_y = bar.y - shaped.height - ctx.p.s(SPACE[2]);
        let muted = ctx.muted();
        ctx.p.emit(&shaped, area.x, text_y, muted, ctx.clip);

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
        let x = left.right() + ctx.p.s(SPACE[6]);
        let right_w = (area.right() - x).max(0.0);
        let text = format!("Last 14 days · {}", format_active(total));
        let shaped = ctx.p.styled(&text, CAPTION, Some(right_w));
        ctx.p.emit(&shaped, x, area.y, muted, ctx.clip);
        let top = area.y + ctx.p.s(CAPTION.line() + SPACE[2]);
        let chart = Rect::new(x, top, right_w, area.bottom() - top);
        columns(ctx, &days, 1, accent, chart);
    })
    .detail("Time with xlr8 focused and in use.");

    let activity = heatmap(
        ctx,
        "Activity",
        |day| stats.days.get(day).map_or(0, |d| d.commands),
        |n| plural(n, "command", "commands"),
        data.now_secs,
        data.offset,
        w,
    );
    let modules = vec![commands, success, average, focus, activity];
    mosaic(ctx, &SPANS, modules, x0, y, w)
}
