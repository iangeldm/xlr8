//! Stats › Commands: the most used programs (with their logos) and
//! directories, and the slowest commands.

use std::time::Duration;

use crate::blocks::render::format_duration;
use crate::localtime;
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};

use super::modules::*;
use super::{Ctx, StatsData, TOP_N, abbreviate};

pub(super) fn commands(ctx: &mut Ctx, data: &StatsData<'_>, x0: f32, y: f32, w: f32) -> f32 {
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
        let brand = crate::ui::brands::detect(name);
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
        let brand = crate::ui::brands::detect(first_line);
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
