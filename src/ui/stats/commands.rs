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
use crate::history::stats::SlowCommand;

pub(super) const SPANS: [u8; 3] = [6, 6, 12];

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
    let programs = stats.top_programs(TOP_N);
    let max = programs.first().map_or(1, |(_, p)| p.count).max(1);
    let programs = programs
        .iter()
        .map(|(name, prog)| {
            let brand = crate::ui::brands::detect(name);
            let rate = if prog.count > 0 {
                prog.succeeded as f64 * 100.0 / prog.count as f64
            } else {
                0.0
            };
            let avg = Duration::from_millis(prog.total_duration_ms / prog.count.max(1));
            Row {
                lead: brand.map_or(Lead::Icon(Icon::Terminal), Lead::Brand),
                label: (*name).to_owned(),
                mono: true,
                share: prog.count as f32 / max as f32,
                color: bar_fill(ctx, brand),
                value: prog.count.to_string(),
                tip: format!(
                    "{name}: {} · {rate:.0}% succeeded · {} on average · {} in total",
                    plural(prog.count, "run", "runs"),
                    format_duration(avg),
                    format_duration(Duration::from_millis(prog.total_duration_ms))
                ),
            }
        })
        .collect();
    let dirs = stats.top_dirs(TOP_N);
    let max = dirs.first().map_or(1, |(_, n)| *n).max(1);
    let dirs = dirs
        .iter()
        .map(|(dir, n)| Row {
            lead: Lead::Icon(Icon::Folder),
            label: abbreviate(dir, data.home),
            mono: true,
            share: *n as f32 / max as f32,
            color: bar_fill(ctx, None),
            value: n.to_string(),
            tip: format!("{dir} · {}", plural(*n, "command", "commands")),
        })
        .collect();
    let slowest = &stats.slowest[..stats.slowest.len().min(TOP_N)];
    let row = ctx.p.s(BODY.line()) + ctx.p.s(SPACE[1]) + ctx.p.s(CAPTION.line());
    let step = row + ctx.p.s(SPACE[3]);
    let height = slowest.len().max(1) as f32 * step - ctx.p.s(SPACE[3]);
    let modules = vec![
        list(ctx, "Most used programs", programs),
        list(ctx, "Most used directories", dirs),
        Module::new("Slowest commands", height, move |ctx, area| {
            for (i, cmd) in slowest.iter().enumerate() {
                let y = area.y + i as f32 * step;
                slow_row(ctx, cmd, data, Rect::new(area.x, y, area.w, row));
            }
        }),
    ];
    mosaic(ctx, &SPANS, modules, x0, y, w)
}

/// A slow command: its logo, first line and duration, and where and when it
/// ran.
fn slow_row(ctx: &mut Ctx, cmd: &SlowCommand, data: &StatsData<'_>, row: Rect) {
    let strong = TypeStyle {
        weight: WEIGHT_SEMIBOLD,
        ..BODY
    };
    let dur_text = format_duration(Duration::from_millis(cmd.duration_ms));
    let dur = ctx.p.styled(&dur_text, strong, None);
    let first_line = cmd.command.lines().next().unwrap_or("");
    let brand = crate::ui::brands::detect(first_line);
    let logo_w = if brand.is_some() {
        ctx.p.s(ICON_SM + SPACE[2])
    } else {
        0.0
    };
    let line_w = (row.w - dur.width - logo_w - ctx.p.s(SPACE[4])).max(8.0);
    let line = ctx.p.styled(first_line, MONO, Some(line_w));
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
    let meta = ctx.p.styled(&meta_text, CAPTION, Some(row.w));
    let hovered = ctx.detail(row, format!("{} · {dur_text}", cmd.command.trim()));
    let fg = ctx.p.fg(1.0);
    let muted = ctx.muted();
    let h = ctx.p.s(BODY.line());
    if let Some(brand) = brand {
        let px = ctx.p.s(ICON_SM);
        let slot = Rect::new(row.x, row.y, px, h);
        ctx.p.brand(brand, slot, px, 1.0, ctx.clip);
    }
    ctx.p
        .emit_centered_y(&line, row.x + logo_w, row.y, h, fg, ctx.clip);
    let color = if hovered {
        rgba(ctx.p.tokens().accent, 1.0)
    } else {
        fg
    };
    let x = row.right() - dur.width;
    ctx.p.emit_centered_y(&dur, x, row.y, h, color, ctx.clip);
    let y = row.y + h + ctx.p.s(SPACE[1]);
    ctx.p.emit(&meta, row.x, y, muted, ctx.clip);
}
