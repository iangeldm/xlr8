//! What the Stats sections are drawn with: tiles, heatmaps, columns and
//! rows, each value with its details in a tooltip.

use crate::localtime;
use crate::ui::brands::Brand;
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::widgets;

use super::{Ctx, DAYS};

/// A summary tile.
pub(super) struct Tile {
    pub(super) label: &'static str,
    pub(super) value: String,
    /// Under the value, muted.
    pub(super) note: String,
    /// The tooltip.
    pub(super) detail: String,
}

/// One row of tiles; returns the `y` below it.
pub(super) fn tiles(ctx: &mut Ctx, items: &[Tile], x0: f32, y: f32, w: f32) -> f32 {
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
pub(super) fn section(ctx: &mut Ctx, title: &str, note: &str, x: f32, y: f32) -> f32 {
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
pub(super) fn bar_fill(ctx: &Ctx, brand: Option<Brand>) -> [f32; 4] {
    rgba(brand.map_or(ctx.p.tokens().accent, Brand::color), 1.0)
}

/// A year of daily values as weeks × weekdays; every day shows its date
/// and value on hover. Returns the `y` below it.
#[allow(clippy::too_many_arguments)]
pub(super) fn heatmap(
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

pub(super) fn level_color(
    t: &crate::config::theme::ResolvedUiTokens,
    v: u64,
    max: u64,
) -> [f32; 4] {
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
pub(super) fn weekday_name(day: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

/// Vertical bars of `values` (label under every `label_every`-th), each
/// with its tooltip. Returns the `y` below it.
pub(super) fn columns(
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
pub(super) enum Lead {
    Brand(Brand),
    Icon(Icon),
}

/// A row: a logo or icon, the label (mono or not), a bar of its share and
/// the value at the right; the whole row shows `tip` on hover. Returns the
/// `y` below it.
#[allow(clippy::too_many_arguments)]
pub(super) fn bar_row(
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

pub(super) fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The last [`DAYS`] days as columns of `value` (value, tooltip).
pub(super) fn last_days_of(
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

pub(super) fn empty_page(
    ctx: &mut Ctx,
    icon: Icon,
    title: &str,
    hint: &str,
    x0: f32,
    y: f32,
    w: f32,
) -> f32 {
    let rect = Rect::new(x0, y, w, ctx.p.s(LIST_EMPTY_H * 2.0));
    widgets::empty_state(ctx.p, rect, icon, title, hint);
    rect.bottom()
}

pub(super) fn month_name(mm: &str) -> &'static str {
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
