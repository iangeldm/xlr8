//! Stats › Overview: commands, success rate, durations and focused time, a
//! year of activity and the last 14 days.

use std::time::Duration;

use crate::blocks::render::format_duration;
use crate::ui::icons::Icon;

use super::modules::*;
use super::{Ctx, StatsData, average_duration, format_active, success_rate};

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
